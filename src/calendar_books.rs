use crate::store::{n, rows, s, set, setting};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(crate) mod team_books;

pub fn catalog(db: &Connection) -> Result<Value> {
    Ok(json!({
        "default": setting(db,"calendar_default",json!("main"))?,
        "local": rows(db, "SELECT id,name FROM local_calendars ORDER BY name COLLATE NOCASE,id", [])?,
        "order": ordered_keys(db)?,
        "teams": team_books::catalog(db)?,
        "outgoing": rows(db, "SELECT id,source FROM calendar_shares WHERE side='owner' AND phase IN ('offered','active') AND source<=0 ORDER BY id", [])?,
        "appearance": rows(db, "SELECT key,color,visible FROM calendar_appearance", [])?,
        "layout": setting(db,"calendar_layout",json!("auto"))?
    }))
}

pub fn change(db: &mut Connection, args: &Value) -> Result<Value> {
    let tx=db.transaction()?;
    if let Some(layout)=args.get("layout") {
        ensure!(matches!(layout.as_str(),Some("together"|"beside"|"comparison"|"timeline")), "Unbekannte Kalenderansicht.");
        set(&tx,"calendar_layout",layout)?;
    } else {
        let mut key=s(args,"key").to_string();
        let name=args.get("name").and_then(Value::as_str).map(str::trim);
        if let Some(name)=name {
            ensure!(!name.is_empty() && name.chars().count()<=100 && !name.chars().any(char::is_control),"Bitte einen Kalendernamen mit höchstens 100 Zeichen eingeben.");
            if key.is_empty() {
                tx.execute("INSERT INTO local_calendars(name) VALUES(?)",[name]).context("Der Kalendername ist bereits vergeben.")?;
                key=format!("local:{}",tx.last_insert_rowid());
                forget_order(&tx)?;
            } else {
                let id=key.strip_prefix("local:").and_then(|v|v.parse::<i64>().ok()).context("Nur lokale Kalender lassen sich hier umbenennen.")?;
                ensure!(tx.execute("UPDATE local_calendars SET name=? WHERE id=?",params![name,id]).context("Der Kalendername ist bereits vergeben.")?==1,"Kalender fehlt.");
            }
        }
        if key!="main" {
            let (kind,num)=key.split_once(':').context("Ungültige Kalenderauswahl.")?;
            let id=num.parse::<i64>()?;
            let source=match kind {
                "local"=>"SELECT EXISTS(SELECT 1 FROM local_calendars WHERE id=?)",
                "dav"=>"SELECT EXISTS(SELECT 1 FROM dav_sources WHERE id=? AND kind='events')",
                "share"=>"SELECT EXISTS(SELECT 1 FROM calendar_shares WHERE id=?)",
                _=>bail!("Unbekannter Kalendertyp.")
            };
            ensure!(id>0 && tx.query_row(source,[id],|r|r.get::<_,bool>(0))?,"Der Kalender ist nicht mehr vorhanden.");
        }
        if args.get("default").is_some_and(|flag|flag==true){
            ensure!(!key.starts_with("share:"),"Dieser Kalender ist schreibgeschützt.");
            if let Some(id)=key.strip_prefix("dav:"){
                ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM ms_calendars WHERE source=? AND editable=0)",[id],|r|r.get::<_,bool>(0))?,"Dieser Kalender ist schreibgeschützt.");
            }
            set(&tx,"calendar_default",&json!(key))?;
        }
        if let Some(color)=args.get("color") {
            let color=color.as_str().context("Ungültige Farbe.")?;
            ensure!(color.len()==7 && color.starts_with('#') && color[1..].bytes().all(|b|b.is_ascii_hexdigit()),"Bitte eine gültige Kalenderfarbe wählen.");
            tx.execute("INSERT INTO calendar_appearance(key,color) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET color=excluded.color",params![key,color])?;
        }
        if let Some(visible)=args.get("visible") {
            ensure!(!key.starts_with("share:"),"Sichtbarkeit geteilter Kalender über die Freigabe ändern.");
            let visible=visible.as_bool().context("Ungültige Sichtbarkeit.")?;
            tx.execute("INSERT INTO calendar_appearance(key,visible) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET visible=excluded.visible",params![key,visible])?;
        }
        tx.commit()?;
        return Ok(json!(key));
    }
    tx.commit()?;
    Ok(Value::Null)
}
pub fn validate_assignment(db:&Connection, data:&Value) -> Result<()> {
    if let Some(book)=data.get("local_calendar").filter(|v|!v.is_null()) {
        let id=book.as_i64().context("Ungültiger lokaler Kalender.")?;
        ensure!(n(data,"dav_source")==0 && id>0 && db.query_row("SELECT EXISTS(SELECT 1 FROM local_calendars WHERE id=?)",[id],|r|r.get::<_,bool>(0))?, "Dieser lokale Kalender steht nicht zur Verfügung.");
    }
    Ok(())
}

const ORDER: &str = "calendar_order";

// Merge saved keys with the current catalog so new connections appear and removed ones disappear.
fn ordered_keys(db: &Connection) -> Result<Vec<String>> {
    use std::collections::HashSet;
    let mut query = db.prepare_cached("SELECT key FROM (
        SELECT 'main' AS key,0 AS kind,'' AS name,0 AS id
        UNION ALL SELECT 'local:'||id,1,name,id FROM local_calendars
        UNION ALL SELECT 'dav:'||id,2,name,id FROM dav_sources WHERE kind='events'
        UNION ALL SELECT 'share:'||id,3,'',id FROM calendar_shares WHERE side='reader' AND phase='active'
    ) ORDER BY kind,name COLLATE NOCASE,id")?;
    let current = query.query_map([], |r| r.get::<_,String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    let saved = setting(db,ORDER,json!([]))?;
    let mut available: HashSet<&str> = current.iter().map(String::as_str).collect();
    let mut ordered = Vec::with_capacity(current.len());
    for key in saved.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if available.remove(key) { ordered.push(key.to_owned()); }
    }
    ordered.extend(current.iter().filter(|key| available.contains(key.as_str())).cloned());
    Ok(ordered)
}

pub fn reorder(db: &mut Connection,args:&Value) -> Result<Value> {
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (key,anchor,side)=(s(args,"key"),s(args,"anchor"),s(args,"side"));
    ensure!(key!=anchor && matches!(side,"before"|"after"),"Ungültige Kalenderauswahl.");
    let mut order=ordered_keys(&tx)?;
    let from=order.iter().position(|value|value==key).context("Der Kalender ist nicht mehr vorhanden.")?;
    let moving=order.remove(from);
    let to=order.iter().position(|value|value==anchor).context("Der Kalender ist nicht mehr vorhanden.")?;
    order.insert(to+usize::from(side=="after"),moving);
    set(&tx,ORDER,&json!(order))?;
    tx.commit()?;
    Ok(Value::Null)
}

pub(crate) fn forget_order(db:&Connection) -> Result<()> {
    if setting(db,ORDER,Value::Null)?.is_array() {
        set(db,ORDER,&json!(ordered_keys(db)?))?;
    }
    Ok(())
}
