use crate::{calendar_books,calendar_moves,calendar_share,dav,service,store::{self,Store},transfer};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json,Value};
use std::sync::atomic::AtomicBool;

fn run(store:&Store,cmd:&str,args:Value) -> Result<Value> {
    service::run(store,cmd,&args,&AtomicBool::new(false),&|_|{})
}
fn invite(db:&Connection,source:i64,peer:&str) -> Result<i64> {
    calendar_share::invite(db,&json!({"account":1,"peer":peer,"source":source,
        "spec":{"group":"Arbeit","period":"laufend","from":"","until":"","calendar":""}}))
}
fn placement(db:&Connection,id:i64) -> Result<(Option<i64>,Option<i64>)> {
    Ok(db.query_row("SELECT local_calendar,series_origin FROM events WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?)))?)
}

#[test]
fn order_persists_with_hidden_and_connected_books_and_recovers_after_disconnect() -> Result<()> {
    let folder=tempfile::tempdir()?;
    let profile=Store::open(folder.path())?;
    let mut db=profile.db()?;
    db.execute_batch("INSERT INTO local_calendars(id,name) VALUES(1,'Privat'),(2,'Arbeit');
        INSERT INTO calendar_appearance(key,visible) VALUES('local:2',0);
        INSERT INTO dav_sources(id,kind,name,url) VALUES(4,'events','Team','https://example.test/dav');
        INSERT INTO accounts(id,email) VALUES(1,'mail@example.test');
        INSERT INTO calendar_shares(id,account,side,channel,local_email,peer,spec,secret,phase)
        VALUES(8,1,'reader','channel','mail@example.test','other@example.test','{}','','active')")?;
    let order=|db:&Connection|->Result<Value>{Ok(calendar_books::catalog(db)?["order"].clone())};
    assert_eq!(order(&db)?,json!(["main","local:2","local:1","dav:4","share:8"]));
    calendar_books::reorder(&mut db,&json!({"key":"share:8","anchor":"main","side":"before"}))?;
    calendar_books::reorder(&mut db,&json!({"key":"dav:4","anchor":"local:1","side":"after"}))?;
    assert!(calendar_books::reorder(&mut db,&json!({"key":"dav:4","anchor":"local:999","side":"after"})).is_err());
    calendar_books::change(&mut db,&json!({"name":"AAA"}))?;
    drop(db);
    let reopened=Store::open(folder.path())?;
    let db=reopened.db()?;
    assert_eq!(order(&db)?,json!(["share:8","main","local:2","local:1","dav:4","local:3"]));
    assert_eq!(db.query_row("SELECT visible FROM calendar_appearance WHERE key='local:2'",[],|r|r.get::<_,i64>(0))?,0);
    let offer=invite(&db,4,"site@example.test")?;
    dav::disconnect(&reopened,4)?;
    assert_eq!(db.query_row("SELECT op FROM calendar_share_queue WHERE share=?",[offer],|r|r.get::<_,String>(0))?,"revoke");
    db.execute("INSERT INTO dav_sources(id,kind,name,url) VALUES(4,'events','Anderer Kalender','https://example.test/b')",[])?;
    assert_eq!(order(&db)?,json!(["share:8","main","local:2","local:1","local:3","dav:4"]));
    Ok(())
}

#[test]
fn local_events_move_with_exceptions_without_touching_matching_copies_or_reminders() -> Result<()> {
    let folder=tempfile::tempdir()?;let profile=Store::open(folder.path())?;let db=profile.db()?;
    db.execute_batch("INSERT INTO local_calendars(id,name) VALUES(1,'Privat'),(2,'Arbeit');
        INSERT INTO events(id,local_calendar,uid,title,start,recurrence) VALUES
        (1,1,'series','Master','2026-11-20T10:00','FREQ=DAILY;COUNT=3'),(2,1,'series','Ausnahme','2026-11-21T11:00',''),
        (3,2,'series','Unabhängige Kopie','2026-11-21T14:00',''),(4,1,'series','Eingeladen','2026-11-21T12:00',''),
        (5,NULL,'series','Server','2026-11-21T12:00','');
        INSERT INTO dav_sources VALUES(1,'events','DAV','https://example.test/','','');
        INSERT INTO dav_objects VALUES(1,1,'date.ics','etag','body');
        INSERT INTO dav_links VALUES(1,'events',5,'slot');
        INSERT INTO meeting_inbox VALUES(4,'sender@example.test','series','',4,1,'',0);
        INSERT INTO event_reminder_preferences VALUES(2,45);
        INSERT INTO reminder_entries(kind,item,slot,due,wake) VALUES('events',2,'slot',1000,2000)")?;
    let args=json!({"id":2,"from":"local:1","target":"local:2","audience":[]});
    assert_eq!(run(&profile,"moveCalendarEvent",args.clone())?,2);
    assert!(run(&profile,"moveCalendarEvent",args).is_err());
    assert_eq!(placement(&db,1)?,(Some(2),Some(1)));assert_eq!(placement(&db,2)?,(Some(2),Some(1)));
    assert_eq!(placement(&db,3)?,(Some(2),None));assert_eq!(placement(&db,4)?,(Some(1),None));assert_eq!(placement(&db,5)?,(None,None));
    assert!(run(&profile,"moveCalendarEvent",json!({"id":5,"from":"main","target":"local:2","audience":[]})).is_err());
    let invalid=json!({"id":1,"title":"","start":"2026-11-20T10:00","local_calendar":null,"from_calendar":"local:2"});
    assert!(run(&profile,"saveItem",json!({"table":"events","data":invalid})).is_err());
    assert_eq!(placement(&db,2)?.0,Some(2));
    let saved=json!({"id":1,"title":"Aktualisiert","start":"2026-11-20T10:00","local_calendar":null,"from_calendar":"local:2","calendar_audience":[]});
    run(&profile,"saveItem",json!({"table":"events","data":saved}))?;
    assert_eq!(placement(&db,1)?,(None,Some(1)));assert_eq!(placement(&db,2)?,(None,Some(1)));
    assert_eq!(db.query_row("SELECT p.minutes,r.wake FROM event_reminder_preferences p JOIN reminder_entries r ON r.item=p.event WHERE p.event=2",[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?)))?,(45,2000));
    let ics="BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:imported\r\nDTSTART:20261120T100000\r\nSUMMARY:Serie\r\nRRULE:FREQ=DAILY;COUNT=3\r\nEND:VEVENT\r\nEND:VCALENDAR";
    assert_eq!(transfer::import_cards(&db,ics)?,1);
    let master=db.last_insert_rowid();
    run(&profile,"moveCalendarEvent",json!({"id":master,"from":"main","target":"local:1","audience":[]}))?;
    let extra=ics.replace("DTSTART:20261120T100000","RECURRENCE-ID:20261121T100000\r\nDTSTART:20261121T120000").replace("RRULE:FREQ=DAILY;COUNT=3\r\n","");
    assert_eq!(transfer::import_cards(&db,&extra)?,1);
    assert_eq!(placement(&db,db.last_insert_rowid())?,(Some(1),Some(0)));
    Ok(())
}

#[test]
fn retiring_book_preserves_events_and_revokes_only_its_own_shares_atomically() -> Result<()> {
    let folder=tempfile::tempdir()?;let profile=Store::open(folder.path())?;let mut db=profile.db()?;
    calendar_books::change(&mut db,&json!({"name":"Alt","color":"#68a8f6","default":true}))?;
    calendar_books::change(&mut db,&json!({"name":"Ziel"}))?;
    db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'owner@example.test');
        INSERT INTO events(id,local_calendar,title,start) VALUES(1,1,'Alt','2026-11-20'),(2,2,'Ziel','2026-11-20')")?;
    let retired=invite(&db,-1,"old@example.test")?;let recipient=invite(&db,-2,"team@example.test")?;
    let preview=calendar_moves::removal_info(&db,"local:1")?;
    assert_eq!(preview,json!({"name":"Alt","events":1,"shares":[retired],"default":true}));
    let mut args=json!({"key":"local:1","target":"local:2","preview":preview,"audience":[]});
    assert!(calendar_moves::remove(&mut db,&args).is_err());
    args["audience"]=json!([recipient]);
    db.execute("INSERT INTO events(local_calendar,title,start) VALUES(1,'Weiterer','2026-11-21')",[])?;
    assert!(calendar_moves::remove(&mut db,&args).is_err());
    args["preview"]=calendar_moves::removal_info(&db,"local:1")?;
    db.execute_batch("CREATE TRIGGER stop_remove BEFORE DELETE ON local_calendars BEGIN SELECT RAISE(ABORT,'fixture'); END")?;
    assert!(calendar_moves::remove(&mut db,&args).is_err());
    assert_eq!(placement(&db,1)?.0,Some(1));
    let queued=|id|->Result<String>{Ok(db.query_row("SELECT op FROM calendar_share_queue WHERE share=?",[id],|r|r.get(0))?)};
    assert_eq!(queued(retired)?,"invite");
    db.execute_batch("DROP TRIGGER stop_remove")?;
    assert_eq!(calendar_moves::remove(&mut db,&args)?,2);assert!(calendar_moves::remove(&mut db,&args).is_err());
    for id in 1..=3 {assert_eq!(placement(&db,id)?.0,Some(2));}
    for (id,op) in [(retired,"revoke"),(recipient,"invite")] {
        assert_eq!(db.query_row("SELECT op FROM calendar_share_queue WHERE share=?",[id],|r|r.get::<_,String>(0))?,op);
    }
    assert_eq!(store::setting(&db,"calendar_default",Value::Null)?,"local:2");
    assert_eq!(db.query_row("SELECT count(*) FROM calendar_appearance WHERE key='local:1'",[],|r|r.get::<_,i64>(0))?,0);
    for other in ["main","dav:1","share:1","local:1"] {assert!(calendar_moves::removal_info(&db,other).is_err());}
    let new=calendar_books::change(&mut db,&json!({"name":"Alt"}))?;
    assert_eq!(new,"local:3");
    let empty=calendar_moves::removal_info(&db,"local:3")?;
    assert_eq!(calendar_moves::remove(&mut db,&json!({"key":"local:3","target":"main","preview":empty,"audience":[]}))?,0);
    Ok(())
}
