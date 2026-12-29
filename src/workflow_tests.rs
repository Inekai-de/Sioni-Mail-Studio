use crate::{backup, mime, service, store, workflows};
use anyhow::Result;
use chrono::{Datelike, Days, Local};
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

fn make_mail(db: &rusqlite::Connection, account: Option<i64>, uid: i64) -> Result<i64> {
    let fid = store::folder(db, account, "Posteingang", "inbox", None)?;
    db.execute("INSERT INTO messages(account_id,folder_id,remote_folder_id,uid,uidvalidity,source_key,subject,body_state)
        VALUES(?1,?2,?2,?3,'7',?4,?4,'headers')",
        params![account,fid,uid.to_string(),format!("Testmail {uid}")])?;
    Ok(db.last_insert_rowid())
}

#[test]
fn followups_upgrade_persist_filter_and_survive_restore() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let original = store::Store::open(dir.path())?;
    let old = original.db()?;
    let id = make_mail(&old, None, 1)?;
    // Reproduce a populated 0.1.6 schema that predates both additions.
    old.execute_batch("DROP TABLE mail_followups; DROP TABLE quick_steps; DELETE FROM settings WHERE key='quick_steps_initialized';")?;
    drop(old);
    let profile = store::Store::open(dir.path())?;
    let db = profile.db()?;
    let cancel = AtomicBool::new(false);
    let call = |cmd: &str, a: Value| service::run(&profile, cmd, &a, &cancel, &|_| {});
    assert!(call("mailMarks", json!({"id":id}))?["followup_due"].is_null());
    let flag = |value: Value| call("action", json!({"ids":[id],"op":"followup","value":value}));
    assert!(flag(json!({"date":"2026-02-30"})).is_err());
    assert!(flag(json!({"date":"2026-2-8"})).is_err());
    let today = Local::now().date_naive();
    flag(json!("next_week"))?;
    let monday = today
        .checked_add_days(Days::new(7 - today.weekday().num_days_from_monday() as u64))
        .unwrap();
    assert_eq!(
        call("message", json!({"id":id}))?["followup_due"],
        monday.to_string()
    );
    flag(json!("tomorrow"))?;
    let list = |view: &str| call("list", json!({"kind":"followup","followup_view":view}));
    assert_eq!(list("due")?, json!([]));
    flag(json!({"date":"2000-01-01"}))?;
    assert_eq!(list("due")?[0]["id"], id);
    flag(json!("today"))?;
    let other = make_mail(&db, None, 2)?;
    store::action(&db, other, "followup", &json!({"date":"2000-01-01"}))?;
    assert_eq!(call("followupDay", json!({}))?[0]["id"], other);
    assert_eq!(list("due")?[1]["id"], id);
    assert_eq!(list("due")?[1]["starred"], 0);
    assert_eq!(
        db.query_row("SELECT count(*) FROM remote_operations", [], |r| r
            .get::<_, usize>(0))?,
        0
    );
    flag(json!("done"))?;
    assert_eq!(list("done")?[0]["id"], id);
    assert_eq!(list("")?.as_array().unwrap().len(), 1);
    flag(json!("reopen"))?;
    assert_eq!(
        call("mailMarks", json!({"id":id}))?["followup_due"],
        today.to_string()
    );
    store::action(&db, id, "junk", &Value::Null)?;
    assert_eq!(list("due")?.as_array().unwrap().len(), 1);
    store::action(&db, id, "inbox", &Value::Null)?;
    assert_eq!(list("due")?.as_array().unwrap().len(), 2);
    let step = call(
        "saveQuickStep",
        json!({"data":{"name":"Meine Wiedervorlage","actions":{"followup":"tomorrow","category":"Privat"}}}),
    )?;
    let out = tempfile::tempdir()?;
    let archive = out.path().join("nachverfolgung.sionimail");
    backup::backup(&profile, &archive, "", &cancel, &|_| {})?;
    let dest = tempfile::tempdir()?;
    let clean = store::Store::open(dest.path())?;
    backup::stage(&clean, &archive, "", &cancel)?;
    backup::at_start(&clean.root)?;
    let restored = store::Store::open(&clean.root)?.db()?;
    assert_eq!(workflows::day(&restored, 0)?.len(), 2);
    assert!(workflows::steps(&restored)?
        .iter()
        .any(|s| s["id"] == step && s["name"] == "Meine Wiedervorlage"));
    flag(json!("clear"))?;
    assert!(call("mailMarks", json!({"id":id}))?["followup_due"].is_null());
    store::action(&db, other, "trash", &Value::Null)?;
    store::action(&db, other, "purge", &Value::Null)?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM mail_followups", [], |r| r
            .get::<_, usize>(0))?,
        0
    );
    Ok(())
}

#[test]
fn multi_account_quick_steps_queue_once_and_roll_back_incompatible_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = store::Store::open(dir.path())?;
    let mut db = profile.db()?;
    db.execute(
        "INSERT INTO accounts(email) VALUES('eins@example.test'),('zwei@example.test')",
        [],
    )?;
    let first = make_mail(&db, Some(1), 1)?;
    let second = make_mail(&db, Some(2), 2)?;
    let dest = store::folder(&db, Some(1), "Rechnungen", "custom", None)?;
    let save =
        |actions: Value, id: i64| json!({"id":id,"name":"Rechnungen ablegen","actions":actions});
    assert!(workflows::save_step(&db, &save(json!({}), 0)).is_err());
    let id = workflows::save_step(
        &db,
        &save(
            json!({"read":true,"star":true,"category":"Rechnungen","followup":"today","destination":{"folder":dest}}),
            0,
        ),
    )?;
    assert!(workflows::save_step(&db, &save(json!({"read":true}), 0)).is_err());
    assert!(workflows::run_step(&mut db, id, vec![first, second]).is_err());
    let a = store::message(&db, first)?;
    assert_eq!(a["unread"], 1);
    assert_eq!(a["starred"], 0);
    assert_eq!(a["category"], "");
    assert_eq!(a["folder_kind"], "inbox");
    assert!(a["followup_due"].is_null());
    assert_eq!(
        db.query_row("SELECT count(*) FROM remote_operations", [], |r| r
            .get::<_, usize>(0))?,
        0
    );
    db.execute("UPDATE messages SET opened_at=unixepoch() WHERE id IN (?,?)",params![first,second])?;
    let actions = json!({"read":true,"star":true,"category":"Rechnungen","followup":"today","destination":"archive"});
    assert_eq!(workflows::save_step(&db, &save(actions, id))?, id);
    assert!(workflows::run_step(&mut db, id, vec![first, 9999]).is_err());
    assert_eq!(
        workflows::run_step(&mut db, id, vec![first, second, first])?,
        2
    );
    workflows::run_step(&mut db, id, vec![first, second])?;
    for (mid, account) in [(first, 1), (second, 2)] {
        let m = store::message(&db, mid)?;
        assert_eq!(m["folder_kind"], "archive");
        assert_eq!(m["category"], "Rechnungen");
        assert_eq!(m["unread"], 0);
        assert_eq!(m["starred"], 1);
        assert_eq!(workflows::day(&db, account)?[0]["id"], mid);
        assert_eq!(
            store::list(&db, &json!({"kind":"followup","account":account}))?.len(),
            1
        );
        assert_eq!(
            db.query_row(
                "SELECT account_id FROM folders WHERE id=?",
                [store::n(&m, "folder_id")],
                |r| r.get::<_, i64>(0)
            )?,
            account
        );
    }
    assert_eq!(
        db.query_row("SELECT count(*) FROM remote_operations", [], |r| r
            .get::<_, usize>(0))?,
        6
    );
    for step in workflows::steps(&db)? {
        workflows::delete_step(&db, store::n(&step, "id"))?;
    }
    drop(db);
    let reopened = store::Store::open(dir.path())?;
    assert!(workflows::steps(&reopened.db()?)?.is_empty());
    assert!(mime::details(&reopened, &reopened.db()?, first)?["followup_due"].is_string());
    Ok(())
}

#[test]
fn preset_names_follow_the_language_but_personal_names_are_preserved() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT);
        CREATE TABLE quick_steps(id INTEGER PRIMARY KEY AUTOINCREMENT,name TEXT,actions TEXT,preset_label INTEGER DEFAULT 0);")?;
    workflows::seed_steps(&db)?;
    assert!(workflows::steps(&db)?.iter().all(|s| s["preset_label"] == 1));

    // Recreate legacy rows with no origin flag, including an already edited example.
    db.execute("UPDATE quick_steps SET preset_label=0", [])?;
    db.execute("UPDATE quick_steps SET name='Meine Ablage' WHERE id=1", [])?;
    db.execute("INSERT INTO quick_steps(name,actions) SELECT name,actions FROM quick_steps WHERE id=2", [])?;
    workflows::identify_original_steps(&db)?;
    let flags = || -> Result<Vec<Value>> { Ok(workflows::steps(&db)?.into_iter().map(|s| s["preset_label"].clone()).collect()) };
    assert_eq!(flags()?, vec![json!(0),json!(1),json!(0)]);
    workflows::save_step(&db, &json!({"id":2,"name":"Mein Termin","actions":{"followup":"tomorrow"}}))?;
    assert_eq!(flags()?, vec![json!(0),json!(0),json!(0)]);
    Ok(())
}
