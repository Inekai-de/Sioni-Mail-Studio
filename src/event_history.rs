//! Durable local calendar history. All deleted components of a series live in a
//! single record. The snapshots never come from the web view and restoring one
//! reuses the same identity, reminder and calendar checks as the regular undo.
use super::{deletion, get, n, s, store, undo, CHANGED};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const OWN: &str = "Der Änderungsverlauf ist nur für eigene lokale Einzeltermine verfügbar.";
const DUPLICATE: &str = "Ein Termin mit derselben Kennung ist bereits vorhanden.";

pub(crate) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS event_history(
        id INTEGER PRIMARY KEY AUTOINCREMENT, event INTEGER NOT NULL,
        deleted INTEGER NOT NULL CHECK(deleted IN (0,1)), stamp INTEGER NOT NULL,
        title TEXT NOT NULL, starts TEXT NOT NULL, payload TEXT NOT NULL);
        CREATE INDEX IF NOT EXISTS event_history_event ON event_history(event,deleted,id);
        CREATE INDEX IF NOT EXISTS event_history_bin ON event_history(deleted,id);
        CREATE UNIQUE INDEX IF NOT EXISTS event_history_once ON event_history(event) WHERE deleted=1;")?;
    Ok(())
}

fn eligible(db: &Connection, row: &Value) -> Result<bool> {
    let owned:bool=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=?1)
        AND NOT EXISTS(SELECT 1 FROM meeting_hosts WHERE event=?1)
        AND NOT EXISTS(SELECT 1 FROM meeting_queue WHERE event=?1)
        AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=?1)",
        [n(row,"id")],|r|r.get(0))?;
    Ok(owned && s(row,"recurrence").is_empty() &&
       !s(row,"ical_raw").lines().filter_map(|line|line.split([';',':']).next())
        .any(|k|matches!(k.to_ascii_uppercase().as_str(),"RRULE"|"RDATE"|"RECURRENCE-ID")))
}

// Called only inside the same immediate transaction as the local edit.
pub(crate) fn previous(db: &Connection, id: i64) -> Result<Option<Value>> {
    if id<=0 {return Ok(None);}
    if let Some(row)=get(db,id)? {
        if eligible(db,&row)? {return Ok(Some(row));}
    }
    Ok(None)
}
fn save(db:&Connection, master:&Value, deleted:bool, rows:&[Value])->Result<()> {
    db.execute("INSERT INTO event_history(event,deleted,stamp,title,starts,payload) VALUES(?,?,?,?,?,?)",
        params![n(master,"id"),deleted,chrono::Utc::now().timestamp(),s(master,"title"),s(master,"start"),
            serde_json::to_string(rows)?])?;
    Ok(())
}
pub(crate) fn changed(db:&Connection, before:Option<Value>, request:&Value)->Result<()> {
    if let Some(row)=before {
        let now=get(db,n(&row,"id"))?.context(CHANGED)?;
        let changed=["reminder_minutes","second_minutes","source_message"].iter()
            .any(|key|request.get(*key).is_some_and(|v|v!=&row[*key]));
        if (row!=now || changed) && eligible(db,&now)? {
            save(db,&row,false,std::slice::from_ref(&row))?;
        }
    }
    Ok(())
}

pub(crate) fn archive(db:&Connection, id:i64, rows:&[Value])->Result<()> {
    let master=rows.iter().find(|row|n(row,"id")==id).context(CHANGED)?;
    // Received invitations have their own cancellation and response state.
    if rows.iter().any(|r| r["removed"]["inbox"].as_array().is_none_or(|v|!v.is_empty())) {return Ok(());}
    save(db,master,true,rows)
}

// The generic deleteItem entry point is also used by legacy calendar views.
pub(crate) fn remove_single(db:&Connection,id:i64)->Result<()> {
    let tx=db.unchecked_transaction()?;
    let revision=revision(&tx)?;
    deletion::remove(&tx,&json!({"ids":[id],"revision":revision}))?;
    tx.commit()?;
    Ok(())
}
fn revision(db:&Connection)->Result<i64> {
    Ok(db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get(0))?)
}
fn list(db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"event");
    let offset=n(a,"offset").max(0);
    if id!=0 {ensure!(previous(db,id)?.is_some(),OWN);}
    let mut list=store::rows(db,"SELECT id,event,deleted,stamp,title,starts FROM event_history
        WHERE deleted=?1 AND (?2=0 OR event=?2) ORDER BY id DESC LIMIT 26 OFFSET ?3",
        params![id==0,id,offset])?;
    let more=list.len()>25;
    list.truncate(25);
    Ok(json!({"rows":list,"more":more,"revision":revision(db)?}))
}

pub(super) fn command(db:&Connection,a:&Value)->Result<Value> {
    let op=s(a,"op");
    if op=="list" {return list(db,a);}
    ensure!(n(a,"revision")==revision(db)?,CHANGED);
    let entry=store::one(db,"SELECT id,event,deleted,payload FROM event_history WHERE id=?",[n(a,"id")])?;
    let id=n(&entry,"event");
    let deleted=n(&entry,"deleted")==1;
    let mut rows:Vec<Value>=serde_json::from_str(s(&entry,"payload"))?;
    let main=rows.iter().find(|row|n(row,"id")==id).context(CHANGED)?;
    let mut after=vec![];
    if deleted {
        for row in &rows {
            ensure!(get(db,n(row,"id"))?.is_none(),CHANGED);
        }
    } else {
        ensure!(rows.len()==1,CHANGED);
        let current=previous(db,id)?.context(OWN)?;
        ensure!(main["uid"]==current["uid"] && main["source_key"]==current["source_key"],CHANGED);
        after.push(current);
    }
    if op=="preview" {
        return Ok(json!({"id":id,"deleted":deleted,"count":rows.len(),"title":main["title"],
            "start":main["start"],"end":main["end"],"location":main["location"],
            "description":main["description"],"category":main["category"],"local_calendar":main["local_calendar"],
            "all_day":main["all_day"],"reminder_minutes":main["reminder_minutes"],
            "second_minutes":main["second_minutes"],"priority":main["priority"],
            "private":crate::organizer::is_private(main)}));
    }
    if op=="discard" {
        ensure!(deleted && a["confirmed"]==true,CHANGED);
        for row in &rows {
            db.execute("DELETE FROM event_history WHERE event=?",[n(row,"id")])?;
        }
        // Invalidate any other open calendar views before a stale decision.
        db.execute("UPDATE calendar_revision SET version=version+1 WHERE id=1",[])?;
        return Ok(json!(true));
    }
    ensure!(op=="restore" && a["confirmed"]==true,CHANGED);
    let target=match s(a,"target") {
        "main"=>None,
        name=>Some(name.strip_prefix("local:").and_then(|v|v.parse::<i64>().ok()).filter(|v|*v>0).context(CHANGED)?),
    };
    if !s(main,"uid").is_empty() || !s(main,"source_key").is_empty() {
        let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM events e WHERE id<>?1 AND local_calendar IS ?2
          AND ((?3<>'' AND uid=?3) OR (?4<>'' AND source_key=?4))
          AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=e.id))",
          params![id,target,s(main,"uid"),s(main,"source_key")],|r|r.get(0))?;
        ensure!(!exists,DUPLICATE);
    }
    for row in &mut rows {
        row["local_calendar"]=json!(target);
        if let Some(mid)=row["source_message"].as_i64() {
            if !db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)",[mid],|r|r.get::<_,bool>(0))? {
                row["source_message"]=Value::Null;
            }
        }
    }
    // A restore itself is reversible. Never replace the live notes, task links
    // or meeting status with an out-of-date version during a field edit.
    if let Some(current)=after.first() {
        if current==&rows[0] {return Ok(json!(id));}
        save(db,current,false,&after)?;
    }
    undo(db,&json!({"before":rows,"after":after,"audiences":a["audiences"]}))?;
    Ok(json!(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{calendar_actions::command as perform,calendar_moves,organizer,store::Store};

    #[test]
    fn history_bin_and_snapshots_survive_a_profile_restart() -> Result<()> {
        let home=tempfile::tempdir()?;
        let (id,task,trash,ver);
        {
            let profile=Store::open(home.path())?;
            let mut db=profile.db()?;
            task=organizer::save(&db,"tasks",&json!({"title":"Beleg"}))?;
            id=calendar_moves::save_local(&db,&json!({"title":"Erste Fassung","start":"2028-07-14T09:00","end":"2028-07-14T10:00","calendar_private":true}))?;
            db.execute("INSERT INTO event_reminder_preferences(event,minutes) VALUES(?,45)",[id])?;
            db.execute("INSERT INTO meeting_review(event,notes,revision) VALUES(?,'Vertraulich',2)",[id])?;
            db.execute("INSERT INTO task_blocks(event,task) VALUES(?,?)",params![id,task])?;
            calendar_moves::save_local(&db,&json!({"id":id,"title":"Neue Fassung","start":"2028-07-14T09:00","end":"2028-07-14T10:00"}))?;
            let versions=list(&db,&json!({"event":id}))?;
            ver=n(&versions["rows"][0],"id");
            assert!(ver>0);
            let revision=revision(&db)?;
            perform(&mut db,"calendarDelete",&json!({"ids":[id],"revision":revision}))?;
            let bin=list(&db,&json!({}))?;
            assert_eq!(bin["rows"][0]["title"],"Neue Fassung");
            trash=n(&bin["rows"][0],"id");
            assert!(trash>0);
        }
        let profile=Store::open(home.path())?;
        let mut db=profile.db()?;
        let mut args=json!({"id":trash,"op":"restore","target":"main","confirmed":true,
          "revision":revision(&db)?,"audiences":{"main":[1]}});
        assert!(perform(&mut db,"eventHistory",&args).is_err());
        assert!(get(&db,id)?.is_none());
        args["audiences"]["main"]=json!([]);
        perform(&mut db,"eventHistory",&args)?;
        assert!(perform(&mut db,"eventHistory",&args).is_err());
        assert_eq!(list(&db,&json!({}))?["rows"],json!([]));
        assert_eq!(get(&db,id)?.unwrap()["reminder_minutes"],45);
        assert_eq!(db.query_row("SELECT task FROM task_blocks WHERE event=?",[id],|r|r.get::<_,i64>(0))?,task);
        args["id"]=json!(ver);
        args["revision"]=json!(revision(&db)?);
        perform(&mut db,"eventHistory",&args)?;
        assert_eq!(get(&db,id)?.unwrap()["title"],"Erste Fassung");
        assert_eq!(db.query_row("SELECT notes FROM meeting_review WHERE event=?",[id],|r|r.get::<_,String>(0))?,"Vertraulich");
        let versions=list(&db,&json!({"event":id}))?;
        assert_eq!(versions["rows"][0]["title"],"Neue Fassung");
        Ok(())
    }

    #[test]
    fn history_atomic_undo_conflicting_uid_and_permanent_delete() -> Result<()> {
        let home=tempfile::tempdir()?;
        let profile=Store::open(home.path())?;
        let mut db=profile.db()?;
        let id=organizer::save(&db,"events",&json!({"title":"Vortrag","start":"2027-09-10"}))?;
        db.execute("UPDATE events SET uid='example-126' WHERE id=?",[id])?;
        let ver=revision(&db)?;
        let mut change=perform(&mut db,"calendarDelete",&json!({"ids":[id],"revision":ver}))?;
        assert_eq!(list(&db,&json!({}))?["rows"].as_array().unwrap().len(),1);
        change["audiences"]=json!({"main":[]});
        perform(&mut db,"calendarUndo",&change)?;
        assert_eq!(list(&db,&json!({}))?["rows"],json!([]));
        remove_single(&db,id)?;
        db.execute("INSERT INTO events(title,start,uid) VALUES('Schutz','2027-09-10','example-126')",[])?;
        let bin=list(&db,&json!({}))?;
        let mut args=json!({"op":"restore","id":bin["rows"][0]["id"],"target":"main",
            "audiences":{"main":[]},"confirmed":true,"revision":revision(&db)?});
        assert!(perform(&mut db,"eventHistory",&args).is_err());
        assert!(get(&db,id)?.is_none());
        args["op"]=json!("discard");
        args["confirmed"]=json!(false);
        assert!(perform(&mut db,"eventHistory",&args).is_err());
        args["confirmed"]=json!(true);
        perform(&mut db,"eventHistory",&args)?;
        assert_eq!(list(&db,&json!({}))?["rows"],json!([]));
        assert_eq!(db.query_row("SELECT title FROM events",[],|r|r.get::<_,String>(0))?,"Schutz");
        Ok(())
    }
}
