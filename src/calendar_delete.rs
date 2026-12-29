// Local trash and the session undo stack share one snapshot. Only the explicitly
// selected local rows may disappear, and the complete batch is atomic.
use super::{get, n, s, store, BTreeSet, Connection, Context, Result, Value, CHANGED};
use anyhow::ensure;
use rusqlite::params;
use serde_json::json;

const HOST: &str = "Bitte die organisierte Besprechung öffnen und absagen.";
const PENDING: &str = "Eine Nachricht zu diesem Termin liegt im Postausgang.";

pub(crate) fn remove_row(db:&Connection,row:&mut Value)->Result<()> {
    let id=n(row,"id");
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_hosts WHERE event=?)",[id],|r|r.get::<_,bool>(0))?,HOST);
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_queue WHERE event=?1)
       OR EXISTS(SELECT 1 FROM meeting_inbox i JOIN invite_pending p
        ON p.account=i.account AND p.uid=i.uid AND p.organizer=i.organizer WHERE i.event=?1)",
        [id],|r|r.get::<_,bool>(0))?,PENDING);
    // Keep references only. The linked tasks and source mail themselves are
    // never deleted. An incoming invitation may be removed from this calendar
    // without modifying the organizer's meeting or sending a reply.
    row["removed"]=json!({
        "review":store::rows(db,"SELECT notes,revision FROM meeting_review WHERE event=?",[id])?,
        "minutes":db.query_row("SELECT (SELECT content FROM meeting_minutes WHERE event=?)",
            [id],|r|r.get::<_,Option<String>>(0))?,
        "blocks":store::rows(db,"SELECT task FROM task_blocks WHERE event=?",[id])?,
        "tasks":store::rows(db,"SELECT task FROM meeting_actions WHERE event=? ORDER BY task",[id])?,
        "alerts":store::rows(db,"SELECT slot,due,wake,dismissed,alerted,active,occurrence,popup_shown FROM reminder_entries WHERE kind='events' AND item=?",[id])?,
        "details":db.query_row("SELECT EXISTS(SELECT 1 FROM event_details WHERE event=?)",[id],|r|r.get::<_,bool>(0))?,
        "inbox":store::rows(db,"SELECT account,uid,organizer,slot,sequence,stamp,cancelled FROM meeting_inbox WHERE event=?",[id])?,
        "declined":store::rows(db,"SELECT previous_show FROM declined_invites WHERE event=?",[id])?,
        "followed":store::rows(db,"SELECT previous_show,after_id FROM followed_invites WHERE event=?",[id])?
    });
    ensure!(db.execute("DELETE FROM events WHERE id=? AND NOT EXISTS
        (SELECT item FROM dav_links WHERE kind='events' AND item=events.id)",[id])?==1, CHANGED);
    Ok(())
}

pub(super) fn remove(db:&Connection,a:&Value)->Result<Value>{
    let version:i64=db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get(0))?;
    ensure!(version==n(a,"revision"),CHANGED);
    let list=a["ids"].as_array().context(CHANGED)?;
    ensure!(!list.is_empty(),CHANGED);
    let mut ids=BTreeSet::new();
    let mut before=Vec::new();
    for raw in list {
        let id=raw.as_i64().context(CHANGED)?;
        ensure!(id>0 && ids.insert(id),CHANGED);
        let mut row=get(db,id)?.context(CHANGED)?;
        ensure!(s(&row,"recurrence").is_empty() &&
            !s(&row,"ical_raw").lines().any(|l|["RRULE","RDATE","RECURRENCE-ID"].iter()
                .any(|k|l.split([';',':']).next().is_some_and(|field|field.eq_ignore_ascii_case(k)))),
            "Bitte diesen Serientermin einzeln bearbeiten.");
        remove_row(db,&mut row)?;
        super::history::archive(db,id,std::slice::from_ref(&row))?;
        before.push(row);
    }
    Ok(json!({"before":before,"after":[]}))
}

pub(super) fn restore(db:&Connection,id:i64,old:&Value)->Result<()> {
    let snapshot=&old["removed"];
    if snapshot.is_null(){return Ok(());}
    if snapshot["details"]==true {
        db.execute("INSERT OR IGNORE INTO event_details(event) VALUES(?)",[id])?;
    }
    // Never resurrect an invitation if it was changed, replaced or cancelled.
    for r in snapshot["inbox"].as_array().context(CHANGED)? {
        ensure!(db.execute("UPDATE meeting_inbox SET event=? WHERE event IS NULL
            AND account=? AND uid=? AND organizer=? AND slot=? AND sequence=? AND stamp=? AND cancelled=?",
            params![id,n(r,"account"),s(r,"uid"),s(r,"organizer"),s(r,"slot"),n(r,"sequence"),s(r,"stamp"),n(r,"cancelled")])?==1,CHANGED);
    }
    for r in snapshot["declined"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO declined_invites(event,previous_show) VALUES(?,?)",params![id,s(r,"previous_show")])?;
    }
    for r in snapshot["followed"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO followed_invites(event,previous_show,after_id) VALUES(?,?,?)",
            params![id,s(r,"previous_show"),n(r,"after_id")])?;
    }
    for r in snapshot["review"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO meeting_review(event,notes,revision) VALUES(?,?,?)",
            params![id,s(r,"notes"),n(r,"revision")])?;
    }
    // Before 1.3.0 a trash snapshot had no minutes field. An explicitly
    // cleared document must stay empty instead of regenerating a template.
    if !snapshot["minutes"].is_null() {
        let content=snapshot["minutes"].as_str().context(CHANGED)?;
        db.execute("INSERT INTO meeting_minutes(event,content) VALUES(?,?)",params![id,content])?;
    }
    for r in snapshot["tasks"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO meeting_actions(event,task) SELECT ?,id FROM tasks WHERE id=?",params![id,n(r,"task")])?;
    }
    for r in snapshot["blocks"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO task_blocks(event,task) SELECT ?,id FROM tasks WHERE id=?",params![id,n(r,"task")])?;
    }
    // A restore via Ctrl+Z consumes the very same trash record as a restore
    // from the persistent list. The master consumes a complete series.
    db.execute("DELETE FROM event_history WHERE event=? AND deleted=1",[id])?;
    for r in snapshot["alerts"].as_array().context(CHANGED)? {
        db.execute("INSERT INTO reminder_entries(kind,item,slot,due,wake,dismissed,alerted,active,occurrence,popup_shown)
                   VALUES('events',?,?,?,?,?,?,?,?,?)",params![id,s(r,"slot"),n(r,"due"),n(r,"wake"),n(r,"dismissed"),n(r,"alerted"),n(r,"active"),n(r,"occurrence"),n(r,"popup_shown")])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{calendar_actions::command, organizer, store::Store};
    use anyhow::Result;
    use rusqlite::Connection;
    use serde_json::json;

    fn rev(db:&Connection)->Result<i64>{
        Ok(db.query_row("SELECT version FROM calendar_revision",[],|r|r.get(0))?)
    }

    #[test]
    fn atomic_selection_recovers_private_notes_links_and_snoozes() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=Store::open(home.path())?;
        let mut db=store.db()?;
        db.execute_batch("INSERT INTO events(id,title,start,calendar_private,meeting_type) VALUES
          (5,'Besuch','2028-04-04T10:00',1,'onsite'),(6,'Buch','2028-04-04T08:00',0,'online');
          INSERT INTO tasks(id,title) VALUES(3,'Milch');
          INSERT INTO meeting_actions(event,task) VALUES(5,3);
          INSERT INTO meeting_review(event,notes,revision) VALUES(5,'Notizen',12);
          INSERT INTO meeting_minutes(event,content) VALUES(5,'Beschluss');
          INSERT INTO event_details(event,second_minutes) VALUES(5,40);
          INSERT INTO event_reminder_preferences(event,minutes) VALUES(5,15);
          INSERT INTO reminder_entries(kind,item,slot,due,wake,alerted,popup_shown)
          VALUES('events',5,'main',1,789,1,1);")?;
        let version=rev(&db)?;
        let before=organizer::list(&db,"events")?;
        for invalid in [json!({"revision":version+1,"ids":[5]}),json!({"revision":version,"ids":[5,5]}),json!({"revision":version,"ids":[5,9]})] {
            assert!(command(&mut db,"calendarDelete",&invalid).is_err());
            assert_eq!(organizer::list(&db,"events")?,before);
            assert_eq!(rev(&db)?,version);
        }
        let mut change=command(&mut db,"calendarDelete",&json!({"revision":version,"ids":[5,6]}))?;
        assert!(organizer::list(&db,"events")?.is_empty());
        assert_eq!(db.query_row("SELECT COUNT(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
        assert!(command(&mut db,"calendarUndo",&change).is_err());
        change["audiences"]=json!({"main":[]});
        command(&mut db,"calendarUndo",&change)?;
        assert_eq!(organizer::list(&db,"events")?,before);
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_actions WHERE event=5 AND task=3)
            AND EXISTS(SELECT 1 FROM meeting_review WHERE event=5 AND revision=12 AND notes='Notizen')
            AND EXISTS(SELECT 1 FROM meeting_minutes WHERE event=5 AND content='Beschluss')
            AND EXISTS(SELECT 1 FROM reminder_entries WHERE item=5 AND wake=789 AND alerted=1 AND popup_shown=1)",[],|r|r.get::<_,bool>(0))?);
        assert!(command(&mut db,"calendarUndo",&change).is_err());
        Ok(())
    }

    #[test]
    fn minutes_survive_trash_restart_and_legacy_snapshots_still_restore() -> Result<()> {
        let home=tempfile::tempdir()?;
        for minutes in [Some("Ergebnis\nZweite Zeile"),Some(""),None] {
            let (id,trash)={
                let profile=Store::open(home.path())?;
                let mut db=profile.db()?;
                let id=organizer::save(&db,"events",&json!({"title":"Sitzung","start":"2025-03-01T10:00"}))?;
                let mut data=json!({"id":id,"op":"save","title":"Sitzung","start":"2025-03-01T10:00",
                    "revision":0,"notes":"Privat"});
                if let Some(text)=minutes {data["minutes"]=json!(text);}
                crate::meeting_extras::review(&mut db,&data)?;
                let revision=rev(&db)?;
                command(&mut db,"calendarDelete",&json!({"ids":[id],"revision":revision}))?;
                assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_minutes WHERE event=?)",
                    [id],|r|r.get::<_,bool>(0))?);
                let trash=db.query_row("SELECT id FROM event_history WHERE event=? AND deleted=1",
                    [id],|r|r.get::<_,i64>(0))?;
                if minutes.is_none(){
                    db.execute("UPDATE event_history SET payload=json_remove(payload,'$[0].removed.minutes') WHERE id=?",[trash])?;
                }
                (id,trash)
            };
            let profile=Store::open(home.path())?;
            let mut db=profile.db()?;
            let revision=rev(&db)?;
            command(&mut db,"eventHistory",&json!({"op":"restore","id":trash,"target":"main",
                "confirmed":true,"revision":revision,"audiences":{"main":[]}}))?;
            let restored=crate::meeting_extras::review(&mut db,&json!({"id":id,"op":"load"}))?;
            assert_eq!(restored["minutes"],json!(minutes));
            assert_eq!(restored["notes"],"Privat");
            assert_eq!(restored["revision"],1);
        }
        Ok(())
    }

    #[test]
    fn received_meeting_cannot_be_restored_over_newer_reply() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=Store::open(home.path())?;
        let mut db=store.db()?;
        db.execute_batch("INSERT INTO events(id,title,start) VALUES(3,'Meeting','2028-04-04T10:00');
          INSERT INTO meeting_inbox(account,organizer,uid,slot,event,sequence,stamp)
          VALUES(2,'person@example.test','saved-123','',3,4,'');
          INSERT INTO followed_invites(event,previous_show,after_id) VALUES(3,'busy',100);")?;
        let version=rev(&db)?;
        let mut change=command(&mut db,"calendarDelete",&json!({"revision":version,"ids":[3]}))?;
        change["audiences"]=json!({"main":[]});
        command(&mut db,"calendarUndo",&change)?;
        assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=3)
            AND EXISTS(SELECT 1 FROM followed_invites WHERE event=3 AND previous_show='busy' AND after_id=100)",[],|r|r.get::<_,bool>(0))?);
        let version=rev(&db)?;
        let mut change=command(&mut db,"calendarDelete",&json!({"revision":version,"ids":[3]}))?;
        change["audiences"]=json!({"main":[]});
        db.execute("UPDATE meeting_inbox SET sequence=5,cancelled=1",[])?;
        assert!(command(&mut db,"calendarUndo",&change).is_err());
        assert!(organizer::list(&db,"events")?.is_empty());
        Ok(())
    }
}
