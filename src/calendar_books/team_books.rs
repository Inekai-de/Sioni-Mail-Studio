//! Team groups are a local view over calendars that are already available.
//! No share is established, renewed, accepted or revoked by this module.
use crate::store::{n, rows, s};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap,BTreeSet};

const STALE:&str="Die Kalenderauswahl hat sich geändert. Bitte öffne die Gruppe erneut.";
const EMPTY:&str="Wähle mindestens einen verfügbaren Kalender.";
const NAME:&str="Bitte einen Gruppennamen mit höchstens 100 Zeichen eingeben.";
const DUPLICATE:&str="Dieser Gruppenname ist schon vergeben.";

fn setup(db:&Connection)->Result<()> {
    // ID zero in the membership table is the last selection. Cascades also
    // remove obsolete selection records when a provider recycles an ID.
    db.execute_batch("CREATE TABLE IF NOT EXISTS calendar_team_groups(
        id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, folded TEXT NOT NULL UNIQUE,
        expected INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS calendar_team_members(
        team INTEGER NOT NULL, book TEXT NOT NULL, identity_key TEXT NOT NULL, shown INTEGER NOT NULL,
        local INTEGER REFERENCES local_calendars(id) ON DELETE CASCADE,
        dav INTEGER REFERENCES dav_sources(id) ON DELETE CASCADE,
        share INTEGER REFERENCES calendar_shares(id) ON DELETE CASCADE,
        PRIMARY KEY(team,book));")?;
    Ok(())
}

#[derive(Default)]
struct Snapshot {
    // map of permitted calendar IDs to (source fingerprint, current display)
    books:BTreeMap<String,(String,bool)>,
    teams:Vec<Value>,
    previous:BTreeMap<String,bool>,
}
impl Snapshot {
    fn read(db:&Connection)->Result<Self> {
        let mut current=Self::default();
        let data=rows(db,"SELECT b.key,b.identity_key,coalesce(b.shown,a.visible,1) AS visible FROM (
            SELECT 'main' AS key,'' AS identity_key,NULL AS shown
            UNION ALL SELECT 'local:'||id,'',NULL FROM local_calendars
            UNION ALL SELECT 'dav:'||d.id,json_array(d.url,d.username,m.owner,m.calendar_id),NULL
              FROM dav_sources d LEFT JOIN ms_calendars m ON m.source=d.id WHERE d.kind='events'
            UNION ALL SELECT 'share:'||id,json_array(account,channel,peer),visible FROM calendar_shares
              WHERE side='reader' AND phase='active'
        ) b LEFT JOIN calendar_appearance a ON a.key=b.key",[])?;
        for book in data {
            let identity=crate::mime::digest(s(&book,"identity_key").as_bytes());
            current.books.insert(s(&book,"key").to_owned(),(identity,n(&book,"visible")!=0));
        }
        let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='calendar_team_groups')",[], |r|r.get(0))?;
        if !exists {return Ok(current);}
        let mut links=BTreeMap::<i64,Vec<String>>::new();
        for row in rows(db,"SELECT team,book,identity_key,shown FROM calendar_team_members ORDER BY team,book",[])? {
            let key=s(&row,"book");
            if !current.books.get(key).is_some_and(|(identity,_)|identity==s(&row,"identity_key")) {continue;}
            let team=n(&row,"team");
            if team==0 {current.previous.insert(key.to_owned(),n(&row,"shown")!=0);}
            else {links.entry(team).or_default().push(key.to_owned());}
        }
        current.teams=rows(db,"SELECT id,name,expected FROM calendar_team_groups ORDER BY name COLLATE SIONI_NAME,id",[])?;
        for team in &mut current.teams {
            let keys=links.remove(&n(team,"id")).unwrap_or_default();
            team["missing"]=(n(team,"expected")-keys.len() as i64).max(0).into();
            team["keys"]=keys.into();
        }
        Ok(current)
    }

    fn revision(&self)->Result<String> {
        Ok(crate::mime::digest(&serde_json::to_vec(&(&self.books,&self.teams,&self.previous))?))
    }

    fn record<'a>(&self,db:&Connection,id:i64,keys:impl Iterator<Item=&'a String>)->Result<()> {
        db.execute("DELETE FROM calendar_team_members WHERE team=?",[id])?;
        let mut insert=db.prepare("INSERT INTO calendar_team_members(team,book,identity_key,shown,local,dav,share) VALUES(?,?,?,?,?,?,?)")?;
        for key in keys {
            let (identity,visible)=self.books.get(key).context(STALE)?;
            let code=|kind:&str|key.strip_prefix(kind).and_then(|v|v.parse::<i64>().ok());
            insert.execute(params![id,key,identity,visible,code("local:"),code("dav:"),code("share:")])?;
        }
        Ok(())
    }

    fn update(&self,db:&Connection,args:&Value)->Result<()> {
        ensure!(s(args,"revision")==self.revision()?,STALE);
        let id=n(args,"id");
        let group=self.teams.iter().find(|g|n(g,"id")==id);
        let op=s(args,"op");
        if op=="save" {
            let name=s(args,"name").trim();
            ensure!(!name.is_empty() && name.chars().count()<=100 && !name.chars().any(char::is_control),NAME);
            let keys=args["keys"].as_array().context(EMPTY)?;
            ensure!(!keys.is_empty(),EMPTY);
            let mut selected=BTreeSet::new();
            for key in keys {
                let key=key.as_str().context(STALE)?;
                ensure!(self.books.contains_key(key) && selected.insert(key.to_owned()),STALE);
            }
            let target=if id==0 {
                db.execute("INSERT INTO calendar_team_groups(name,folded,expected) VALUES(?,?,?)",
                    params![name,name.to_lowercase(),selected.len() as i64]).context(DUPLICATE)?;
                db.last_insert_rowid()
            } else {
                ensure!(group.is_some(),STALE);
                db.execute("UPDATE calendar_team_groups SET name=?,folded=?,expected=? WHERE id=?",
                    params![name,name.to_lowercase(),selected.len() as i64,id]).context(DUPLICATE)?;
                id
            };
            return self.record(db,target,selected.iter());
        }
        if op=="delete" {
            ensure!(args["confirmed"]==true && group.is_some(),STALE);
            db.execute("DELETE FROM calendar_team_members WHERE team=?",[id])?;
            db.execute("DELETE FROM calendar_team_groups WHERE id=?",[id])?;
            return Ok(());
        }
        let mut changes=BTreeMap::new();
        match op {
            "restore" => {
                ensure!(!self.previous.is_empty(),STALE);
                changes=self.previous.clone();
            }
            "showAll"|"hideAll" => {
                changes.extend(self.books.keys().map(|k|(k.clone(),op=="showAll")));
            }
            "show"|"hide"|"only" => {
                let keys=group.context(STALE)?["keys"].as_array().context(STALE)?;
                ensure!(!keys.is_empty(),EMPTY);
                if op=="only" {changes.extend(self.books.keys().map(|k|(k.clone(),false)));}
                for key in keys {changes.insert(key.as_str().context(STALE)?.to_owned(),op!="hide");}
            }
            _=>bail!("Ungültige Kalenderauswahl."),
        }
        changes.retain(|key,value|self.books.get(key).is_some_and(|(_,old)|*old!=*value));
        if op=="restore" {db.execute("DELETE FROM calendar_team_members WHERE team=0",[])?;}
        else if !changes.is_empty(){self.record(db,0,self.books.keys())?;}
        for (key,visible) in changes {
            if let Some(share)=key.strip_prefix("share:") {
                ensure!(db.execute("UPDATE calendar_shares SET visible=? WHERE id=? AND side='reader' AND phase='active'",
                    params![visible,share])?==1,STALE);
            } else {
                db.execute("INSERT INTO calendar_appearance(key,visible) VALUES(?,?)
                    ON CONFLICT(key) DO UPDATE SET visible=excluded.visible",params![key,visible])?;
            }
        }
        Ok(())
    }
}

pub(super) fn catalog(db:&Connection)->Result<Value> {
    let snap=Snapshot::read(db)?;
    Ok(json!({"revision":snap.revision()?,"groups":snap.teams,"restore":!snap.previous.is_empty(),
        "keys":snap.books.keys().collect::<Vec<_>>()}))
}
pub(crate) fn change(db:&mut Connection,args:&Value)->Result<Value> {
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    setup(&tx)?;
    Snapshot::read(&tx)?.update(&tx,args)?;
    tx.commit()?;
    Ok(Value::Null)
}
