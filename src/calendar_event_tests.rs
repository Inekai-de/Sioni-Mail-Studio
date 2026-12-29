use crate::{
    dav, organizer,
    store::{self, Store},
    transfer,
};
use anyhow::Result;
use rusqlite::params;
use serde_json::json;
use std::{fs, sync::atomic::AtomicBool};

#[test]
fn priorities_survive_migration_edit_and_calendar_transfer() -> Result<()> {
    let folder = tempfile::tempdir()?;
    let db = Store::open(folder.path())?.db()?;
    db.execute_batch("ALTER TABLE events DROP COLUMN priority")?;
    const RAW:&str="BEGIN:VEVENT\r\nUID:fixture@example.test\r\nSUMMARY:Planung\r\nDTSTART:20301120T100000\r\nDURATION:PT45M\r\nBEGIN:VALARM\r\nPRIORITY:9\r\nEND:VALARM\r\nPRIORITY:2\r\nX-TEST:Behalten\r\nEND:VEVENT\r\n";
    db.execute("INSERT INTO events(uid,title,start,ical_raw) VALUES('fixture@example.test','Planung','2030-11-20T10:00',?)",[RAW])?;
    let id = db.last_insert_rowid();
    drop(db);
    let profile = Store::open(folder.path())?;
    let db = profile.db()?;
    let mut item = store::one(&db, "SELECT * FROM events WHERE id=?", [id])?;
    assert_eq!(item["priority"], 2);
    let export = folder.path().join("Planung.ics");
    let run = || {
        transfer::export(
            &profile,
            "ics",
            &[],
            &export,
            &AtomicBool::new(false),
            &|_| {},
        )
    };
    run()?;
    let source = fs::read_to_string(&export)?;
    let read = dav::parse_items("events", &source)?;
    assert_eq!(read[0]["priority"], 2);
    assert!(source.contains("DURATION:PT45M") && source.contains("X-TEST:Behalten"));
    item["priority"] = 3.into();
    item["end"] = "2030-11-20T11:15".into();
    organizer::save(&db, "events", &item)?;
    run()?;
    let modified = fs::read_to_string(&export)?;
    assert!(modified.contains("PRIORITY:3") && !modified.contains("DURATION:"));
    assert_eq!(dav::parse_items("events", &modified)?[0]["priority"], 3);
    assert_eq!(
        store::one(
            &Store::open(folder.path())?.db()?,
            "SELECT priority FROM events WHERE id=?",
            [id]
        )?["priority"],
        3
    );
    Ok(())
}

#[test]
fn all_day_bounds_and_low_priority_round_trip() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = Store::open(dir.path())?;
    let db = profile.db()?;
    let item = json!({"title":"Termin","start":"2032-12-31","end":"2033-01-02","all_day":true,"priority":9});
    organizer::save(&db, "events", &item)?;
    let ordinary = organizer::save(
        &db,
        "events",
        &json!({"title":"Normal","start":"2032-12-31T09:00","end":"2032-12-31T09:30"}),
    )?;
    assert_eq!(
        db.query_row(
            "SELECT priority FROM events WHERE id=?",
            params![ordinary],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    let path = dir.path().join("Feiertage.ics");
    transfer::export(
        &profile,
        "ics",
        &[],
        &path,
        &AtomicBool::new(false),
        &|_| {},
    )?;
    let raw = fs::read_to_string(path)?;
    assert!(raw.contains("DTEND;VALUE=DATE:20330102") && raw.contains("PRIORITY:9"));
    let imported = dav::parse_items("events", &raw)?;
    let first = imported.iter().find(|e| e["title"] == "Termin").unwrap();
    assert_eq!(first["priority"], 9);
    assert_eq!(first["end"], "2033-01-02");
    Ok(())
}

#[test]
fn local_event_categories_survive_upgrade_and_sync_without_changing_colours() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path())?.db()?;
    db.execute_batch("ALTER TABLE events DROP COLUMN category;
        INSERT INTO events(title,start,color) VALUES('Planung','2030-11-20T10:00','#123456')")?;
    let id = db.last_insert_rowid();
    drop(db);
    let db = Store::open(dir.path())?.db()?;
    let mut event = organizer::list(&db, "events")?.remove(0);
    assert_eq!(event["category"], "");
    assert_eq!(event["color"], "#123456");
    event["category"] = "Kunden & Partner".into();
    organizer::save(&db, "events", &event)?;
    // An appointment refresh omits the private local fields.
    organizer::save(&db, "events", &json!({"id":id, "start":"2030-11-20T10:00", "title":"Neu"}))?;
    drop(db);
    let db = Store::open(dir.path())?.db()?;
    let event = organizer::list(&db, "events")?.remove(0);
    assert_eq!(event["category"], "Kunden & Partner");
    assert_eq!(event["color"], "#123456");
    organizer::save_event_appearance(&db, id, &json!({"category":""}))?;
    let event = organizer::list(&db, "events")?.remove(0);
    assert_eq!(event["category"], "");
    assert_eq!(event["color"], "#123456");
    Ok(())
}
