use crate::{
    mime, service,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::Path,
    sync::atomic::AtomicBool,
};
use zip::{write::SimpleFileOptions, ZipArchive, ZipWriter};

fn run(store: &Store, command: &str, args: Value) -> Result<Value> {
    service::run(store, command, &args, &AtomicBool::new(false), &|_| {})
}

fn account(db: &Connection, id: i64) -> Result<i64> {
    db.execute(
        "INSERT INTO accounts(id,email,enabled) VALUES(?,?,0)",
        params![id, format!("box{id}@example.test")],
    )?;
    store::folder(db, Some(id), "INBOX", "inbox", Some("INBOX"))
}

fn mail(
    store: &Store,
    db: &Connection,
    folder: i64,
    owner: i64,
    sender: &str,
    key: &str,
) -> Result<i64> {
    let raw = format!("From: {sender}\r\nTo: box{owner}@example.test\r\nMessage-ID: <{key}@example.test>\r\nSubject: {key}\r\n\r\nText\r\n");
    mime::store_raw(store, db, raw.as_bytes(), folder, Some(owner), None, None)
}

fn group(db: &Connection, name: &str, color: &str) -> Result<i64> {
    db.execute(
        "INSERT INTO favorite_labels(name,color) VALUES(?,?)",
        params![name, color],
    )?;
    Ok(db.last_insert_rowid())
}

fn raw_index(path: &Path) -> Result<Value> {
    let mut index = String::new();
    ZipArchive::new(fs::File::open(path)?)?
        .by_name("sioni-postfaecher.json")?
        .read_to_string(&mut index)?;
    Ok(serde_json::from_str(&index)?)
}

fn color(db: &Connection, sender: &str) -> Result<String> {
    Ok(db.query_row("SELECT fl.color FROM sender_favorites s JOIN favorite_labels fl ON fl.id=s.label_id WHERE s.sender=?",
        [sender], |r| r.get(0))?)
}

#[test]
fn favorites_roundtrip_selected_mailboxes_order_unused_rules_and_conflicts() -> Result<()> {
    let home = tempfile::tempdir()?;
    let src = Store::open(&home.path().join("source"))?;
    let db = src.db()?;
    let inbox = account(&db, 1)?;
    let other = account(&db, 2)?;
    let id = mail(&src, &db, inbox, 1, "space@example.test", "space")?;
    let personal = mail(&src, &db, inbox, 1, "legacy@example.test", "legacy")?;
    let secondary = mail(&src, &db, other, 2, "private@example.test", "private")?;
    let nasa = group(&db, "NASA", "#20a9ed")?;
    let b_only = group(&db, "Zweites Konto", "#761959")?;
    let empty = group(&db, "Noch leer", "#f5bf28")?;
    crate::favorites::apply(&db, id, nasa)?;
    crate::favorites::apply(&db, secondary, b_only)?;
    let work: i64 = db.query_row(
        "SELECT id FROM favorite_labels WHERE name='Arbeit'",
        [],
        |r| r.get(0),
    )?;
    db.execute(
        "UPDATE favorite_labels SET color='#447733' WHERE id=?",
        [work],
    )?;
    db.execute("UPDATE messages SET starred=1 WHERE id=?", [personal])?;
    db.execute(
        "INSERT INTO message_favorites VALUES(?,?)",
        params![personal, work],
    )?;
    db.execute(
        "INSERT INTO sender_favorites VALUES('future@example.test',?)",
        [empty],
    )?;
    db.execute(
        "INSERT INTO sender_favorites VALUES('plain@example.test',NULL)",
        [],
    )?;
    store::set(
        &db,
        "sidebar_order",
        &json!({"labels":[empty,nasa,0,work,b_only]}),
    )?;
    let one = home.path().join("first.zip");
    let all = home.path().join("all.zip");
    for (file, keys) in [(&one, json!(["1"])), (&all, json!(["0", "1", "2"]))] {
        assert_eq!(
            run(
                &src,
                "exportMailboxes",
                json!({"path":file,"mailboxes":keys})
            )?["issueCount"],
            0
        );
    }
    let partial_index = raw_index(&one)?.to_string();
    for excluded in [
        "Noch leer",
        "Zweites Konto",
        "private@example.test",
        "future@example.test",
        "plain@example.test",
    ] {
        assert!(!partial_index.contains(excluded), "{excluded}");
    }
    let dest = Store::open(&home.path().join("destination"))?;
    let nd = dest.db()?;
    let local_inbox = account(&nd, 9)?;
    let occupied = group(&nd, "NASA", "#bf0040")?;
    let native = mail(&dest, &nd, local_inbox, 9, "local@example.test", "target")?;
    crate::favorites::apply(&nd, native, occupied)?;
    let conflict = mail(
        &dest,
        &nd,
        local_inbox,
        9,
        "space@example.test",
        "already-here",
    )?;
    crate::favorites::apply(&nd, conflict, occupied)?;
    let import = |policy: &str| {
        run(
            &dest,
            "import",
            json!({"path":all,"archive":"Test","mailboxes":["1"],
        "targets":{"1":9},"duplicatePolicy":policy}),
        )
    };
    assert_eq!(import("skip")?["issueCount"], 0);
    assert_eq!(color(&nd, "space@example.test")?, "#bf0040");
    let r = import("replace")?;
    assert_eq!(r["replaced"], 2);
    assert_eq!(color(&nd, "space@example.test")?, "#20a9ed");
    assert_eq!(color(&nd, "local@example.test")?, "#bf0040");
    assert_eq!(store::message(&nd, conflict)?["favorite_color"], "#20a9ed");
    let next = mail(
        &dest,
        &nd,
        local_inbox,
        9,
        "space@example.test",
        "after-import",
    )?;
    assert_eq!(store::message(&nd, next)?["favorite_color"], "#20a9ed");
    let imported_legacy: i64 =
        nd.query_row("SELECT id FROM messages WHERE subject='legacy'", [], |r| {
            r.get(0)
        })?;
    assert_eq!(
        store::message(&nd, imported_legacy)?["favorite_color"],
        "#447733"
    );
    assert!(store::message(&nd, imported_legacy)?["favorite_sender"].is_null());
    assert_eq!(
        nd.query_row(
            "SELECT count(*) FROM favorite_labels WHERE name='Zweites Konto' OR name='Noch leer'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    assert_eq!(nd.query_row("SELECT count(*) FROM sender_favorites WHERE sender IN('private@example.test','future@example.test')",[],|r|r.get::<_,i64>(0))?,0);
    let before: i64 = nd.query_row("SELECT count(*) FROM favorite_labels", [], |r| r.get(0))?;
    assert_eq!(import("skip")?["duplicates"], 2);
    assert_eq!(
        nd.query_row("SELECT count(*) FROM favorite_labels", [], |r| r
            .get::<_, i64>(0))?,
        before
    );

    let clean = Store::open(&home.path().join("fresh"))?;
    assert_eq!(
        run(
            &clean,
            "import",
            json!({"path":all,"archive":"Alles","mailboxes":["0","1","2"]})
        )?["count"],
        3
    );
    let fresh = clean.db()?;
    assert_eq!(color(&fresh, "future@example.test")?, "#f5bf28");
    assert_eq!(color(&fresh, "private@example.test")?, "#761959");
    assert!(fresh.query_row(
        "SELECT label_id IS NULL FROM sender_favorites WHERE sender='plain@example.test'",
        [],
        |r| r.get::<_, bool>(0)
    )?);
    let ordered = crate::sidebar_order::label_order(&fresh)?;
    let first: String = fresh.query_row(
        "SELECT name FROM favorite_labels WHERE id=?",
        [ordered[0]],
        |r| r.get(0),
    )?;
    assert_eq!(first, "Noch leer");
    assert_eq!(ordered[2], 0);
    Ok(())
}

#[test]
fn legacy_package_and_invalid_palette_keep_destination_intact() -> Result<()> {
    let home = tempfile::tempdir()?;
    let store = Store::open(&home.path().join("store"))?;
    let db = store.db()?;
    let folder = account(&db, 1)?;
    let id = mail(&store, &db, folder, 1, "older@example.test", "old")?;
    db.execute("UPDATE messages SET starred=1 WHERE id=?", [id])?;
    let package = home.path().join("test.zip");
    run(
        &store,
        "exportMailboxes",
        json!({"path":package,"mailboxes":["1"]}),
    )?;
    let original = raw_index(&package)?;
    let mut legacy = original.clone();
    legacy.as_object_mut().unwrap().remove("favorites");
    let mut invalid = original;
    invalid["mailboxes"][0]["favorite_senders"] = json!({"sender@example.test":9999});
    for (name, index) in [("old", legacy), ("bad", invalid)] {
        let variant = home.path().join(format!("{name}.zip"));
        let mut src = ZipArchive::new(fs::File::open(&package)?)?;
        let mut dst = ZipWriter::new(fs::File::create(&variant)?);
        for i in 0..src.len() {
            let mut f = src.by_index(i)?;
            dst.start_file(f.name(), SimpleFileOptions::default())?;
            if f.name() == "sioni-postfaecher.json" {
                dst.write_all(&serde_json::to_vec(&index)?)?;
            } else {
                std::io::copy(&mut f, &mut dst)?;
            }
        }
        dst.finish()?;
        let target = Store::open(&home.path().join(name))?;
        let result = run(&target, "import", json!({"path":variant,"archive":"Alt"}));
        let td = target.db()?;
        if name == "bad" {
            assert!(result.is_err());
            assert_eq!(
                td.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?,
                0
            );
        } else {
            assert_eq!(result?["count"], 1);
            assert!(td.query_row(
                "SELECT starred<>0 FROM messages WHERE subject='old'",
                [],
                |r| r.get::<_, bool>(0)
            )?);
        }
        assert_eq!(
            td.query_row("SELECT count(*) FROM sender_favorites", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
    }
    Ok(())
}

#[test]
fn colored_favorites_eml_and_mbox_keep_original_message_and_scope() -> Result<()> {
    let root = tempfile::tempdir()?;
    let src = Store::open(&root.path().join("source"))?;
    let db = src.db()?;
    let folder = account(&db, 1)?;
    let id = mail(&src, &db, folder, 1, "hello@example.test", "example")?;
    let plain = mail(&src, &db, folder, 1, "plain@example.test", "plain")?;
    let local = mail(&src, &db, folder, 1, "solo@example.test", "solo")?;
    let group = group(&db, "Grüße · 蓝", "#5f9dea")?;
    crate::favorites::apply(&db, id, group)?;
    crate::favorites::apply(&db, plain, 0)?;
    db.execute("UPDATE messages SET starred=1 WHERE id=?", [local])?;
    db.execute(
        "INSERT INTO message_favorites VALUES(?,?)",
        params![local, group],
    )?;
    let original = mime::bytes(&src, &store::message(&db, id)?)?;
    for fmt in ["eml", "mbox"] {
        let path = if fmt == "eml" {
            root.path().join("export")
        } else {
            root.path().join("export.mbox")
        };
        let r = run(
            &src,
            "exportMailboxes",
            json!({"path":path,"mailboxes":["1"],"format":fmt}),
        )?;
        assert_eq!(r["count"], 3);
        let dest = Store::open(&root.path().join(fmt))?;
        let result = run(&dest, "import", json!({"path":path,"archive":"Test"}))?;
        assert_eq!(result["count"], 3);
        let td = dest.db()?;
        assert_eq!(color(&td, "hello@example.test")?, "#5f9dea");
        assert!(td.query_row(
            "SELECT label_id IS NULL FROM sender_favorites WHERE sender='plain@example.test'",
            [],
            |r| r.get::<_, bool>(0)
        )?);
        let read = |k: &str| -> Result<Value> {
            store::message(
                &td,
                td.query_row("SELECT id FROM messages WHERE subject=?", [k], |r| r.get(0))?,
            )
        };
        assert_eq!(read("example")?["favorite_name"], "Grüße · 蓝");
        assert_eq!(read("solo")?["favorite_color"], "#5f9dea");
        assert!(read("solo")?["favorite_sender"].is_null());
        let bytes = mime::bytes(&dest, &read("example")?)?;
        assert_eq!(bytes, original);
        assert_eq!(
            run(&dest, "import", json!({"path":path,"archive":"Test"}))?["duplicates"],
            3
        );
    }
    Ok(())
}
