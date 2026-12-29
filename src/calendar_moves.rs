use crate::{calendar_books, calendar_share, organizer, store::{self, n, s}};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, Transaction, TransactionBehavior};
use serde_json::{json, Value};

const CHANGED: &str = "Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.";

fn local_id(db: &Connection, key: &str) -> Result<Option<i64>> {
    if key == "main" { return Ok(None); }
    let id = key.strip_prefix("local:").and_then(|v| v.parse::<i64>().ok())
        .filter(|id| *id > 0).context("Bitte einen lokalen Kalender wählen.")?;
    ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM local_calendars WHERE id=?)", [id], |r| r.get::<_,bool>(0))?,
        "Der Kalender ist nicht mehr vorhanden.");
    Ok(Some(id))
}

fn key(id: Option<i64>) -> String {
    id.map_or_else(|| "main".to_owned(), |id| format!("local:{id}"))
}

fn audience(db: &Connection, id: Option<i64>) -> Result<Vec<i64>> {
    let mut query = db.prepare_cached("SELECT id FROM calendar_shares WHERE side='owner'
        AND phase IN ('offered','active') AND source=? ORDER BY id")?;
    let ids = query.query_map([-id.unwrap_or(0)], |r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

pub(crate) fn check_audience(db: &Connection, target: Option<i64>, expected: &Value) -> Result<()> {
    ensure!(json!(audience(db,target)?) == *expected, CHANGED);
    Ok(())
}

fn event(db: &Connection, id: i64) -> Result<Value> {
    store::one(db, "SELECT e.id,e.local_calendar,e.uid,coalesce(e.series_origin,e.local_calendar,0) AS origin,
        i.account,i.organizer FROM events e LEFT JOIN meeting_inbox i ON i.event=e.id WHERE e.id=?
        AND NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='events' AND l.item=e.id)", [id])
        .context("Dieser Termin ist nicht mehr im lokalen Kalender vorhanden.")
}

// Keep event IDs, invitation bindings, original iCalendar data and snoozed reminders intact.
// An imported exception is a separate row with the same UID and invitation identity.
fn move_family(db: &Connection, row: &Value, target: Option<i64>) -> Result<usize> {
    let source = row["local_calendar"].as_i64();
    if source == target { return Ok(0); }
    if s(row,"uid").is_empty() {
        return Ok(db.execute("UPDATE events SET local_calendar=? WHERE id=?", params![target,n(row,"id")])?);
    }
    Ok(db.execute("UPDATE events SET series_origin=coalesce(series_origin,local_calendar,0),local_calendar=?1
        WHERE id IN (SELECT e.id FROM events e LEFT JOIN meeting_inbox i ON i.event=e.id
          WHERE e.local_calendar IS ?2 AND e.uid=?3 AND coalesce(e.series_origin,e.local_calendar,0)=?4
            AND i.account IS ?5 AND i.organizer IS ?6
            AND NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='events' AND l.item=e.id))",
        params![target,source,s(row,"uid"),n(row,"origin"),row["account"].as_i64(),row["organizer"].as_str()])?)
}

pub fn move_event(db: &mut Connection, args: &Value) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let row = event(&tx,n(args,"id"))?;
    let source = row["local_calendar"].as_i64();
    let target = local_id(&tx,s(args,"target"))?;
    ensure!(key(source)==s(args,"from") && source!=target,CHANGED);
    check_audience(&tx,target,&args["audience"])?;
    let previous=crate::calendar_actions::history::previous(&tx,n(args,"id"))?;
    let moved = move_family(&tx,&row,target)?;
    crate::calendar_actions::history::changed(&tx,previous,args)?;
    tx.commit()?;
    Ok(json!(moved))
}

pub fn save_local(db: &Connection, data: &Value) -> Result<i64> {
    let tx = Transaction::new_unchecked(db,TransactionBehavior::Immediate)?;
    calendar_books::validate_assignment(&tx,data)?;
    let previous=crate::calendar_actions::history::previous(&tx,n(data,"id"))?;
    if n(data,"id")>0 && data.get("local_calendar").is_some() {
        let row=event(&tx,n(data,"id"))?;
        let source=row["local_calendar"].as_i64();
        let target=data["local_calendar"].as_i64();
        if let Some(from)=data.get("from_calendar").and_then(Value::as_str) {
            ensure!(key(source)==from,CHANGED);
        }
        if source!=target {
            if let Some(expected)=data.get("calendar_audience") { check_audience(&tx,target,expected)?; }
            move_family(&tx,&row,target)?;
        }
    }
    let id=organizer::save(&tx,"events",data)?;
    if let Some(source)=data.get("review_followup") {
        ensure!(n(data,"id")==0 && n(data,"dav_source")==0,"Bitte einen neuen lokalen Folgetermin wählen.");
        crate::meeting_extras::attach_followup(&tx,source,id,data)?;
    }
    crate::calendar_actions::history::changed(&tx,previous,data)?;
    tx.commit()?;
    Ok(id)
}

pub fn removal_info(db: &Connection, source: &str) -> Result<Value> {
    let id = local_id(db,source)?.context("Der Hauptkalender bleibt erhalten.")?;
    let name: String = db.query_row("SELECT name FROM local_calendars WHERE id=?", [id], |r|r.get(0))?;
    let count: i64 = db.query_row("SELECT count(*) FROM events e WHERE local_calendar=?
        AND NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='events' AND l.item=e.id)", [id], |r|r.get(0))?;
    let default = store::setting(db,"calendar_default",json!("main"))? == source;
    Ok(json!({"name":name,"events":count,"shares":audience(db,Some(id))?,"default":default}))
}

pub fn remove(db: &mut Connection, args: &Value) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let source = s(args,"key");
    let info = removal_info(&tx,source)?;
    ensure!(info==args["preview"],CHANGED);
    let id = local_id(&tx,source)?.context("Der Hauptkalender bleibt erhalten.")?;
    let target = local_id(&tx,s(args,"target"))?;
    ensure!(Some(id)!=target,"Bitte einen anderen Kalender wählen.");
    if n(&info,"events")>0 { check_audience(&tx,target,&args["audience"])?; }
    calendar_share::end_source(&tx,-id)?;
    let count=tx.execute("UPDATE events SET series_origin=coalesce(series_origin,local_calendar,0),local_calendar=?
        WHERE local_calendar=? AND NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='events' AND l.item=events.id)",params![target,id])?;
    tx.execute("DELETE FROM local_calendars WHERE id=?",[id])?;
    tx.execute("DELETE FROM calendar_appearance WHERE key=?",[source])?;
    if info["default"]==true { store::set(&tx,"calendar_default",&json!(key(target)))?; }
    calendar_books::forget_order(&tx)?;
    tx.commit()?;
    Ok(json!(count))
}
