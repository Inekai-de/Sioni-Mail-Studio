use crate::{
    mime, protection, rules, spam_similarity,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::{BufReader, Cursor, Read, Write};
use std::sync::{atomic::AtomicBool, Arc, Mutex};

pub(crate) const BODY:&str="Ihre Sendung wartet im Paketzentrum. Bitte bestätigen Sie Ihre aktuelle Lieferadresse und bezahlen Sie die ausstehende Gebühr online über das Kundenportal, um eine erneute Zustellung zu vereinbaren.";

pub(crate) fn parcel(i: usize) -> String {
    format!("From: Zustellung <wechsel{i}@dienst{i}.example>\r\nSubject: Ausstehende Paketgebuehr {i}\r\nMessage-ID: <parcel{i}@test.invalid>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>{BODY}</p><a href=\"https://ziel.test/lieferung?ref={i}\">Jetzt weiter</a>\r\n")
}
fn create(db: &Connection, sender: &str, subject: &str, body: &str) -> Result<i64> {
    let f = store::folder(db, None, "Posteingang", "inbox", None)?;
    db.execute("INSERT INTO messages(folder_id,sender,subject,body_text,source_key) VALUES(?,?,?,?,lower(hex(randomblob(16))))",params![f,sender,subject,body])?;
    Ok(db.last_insert_rowid())
}
pub(crate) fn teach(p: &Store, db: &Connection) -> Result<Vec<i64>> {
    let f = store::folder(db, None, "Posteingang", "inbox", None)?;
    let ids = (1..=2)
        .map(|i| mime::store_raw(p, db, parcel(i).as_bytes(), f, None, None, None))
        .collect::<Result<Vec<_>>>()?;
    rules::mark(db, &ids, true, false)?;
    Ok(ids)
}
fn deliver(p: &Store, db: &Connection, raw: &str, server: i64) -> Result<i64> {
    let h = mime::headers(raw.as_bytes())?;
    let id = create(db, store::s(&h, "sender"), store::s(&h, "subject"), "")?;
    db.execute("UPDATE messages SET body_state='headers' WHERE id=?", [id])?;
    protection::register_header(db, id, &h, server)?;
    rules::incoming(db, &[id], false)?;
    let f = store::n(&store::message(db, id)?, "folder_id");
    mime::store_raw(p, db, raw.as_bytes(), f, None, Some(id), None)?;
    rules::incoming(db, &[id], true)?;
    Ok(id)
}

#[test]
fn campaign_survives_purge_restart_and_handles_correction() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    {
        let p = Store::open(tmp.path())?;
        let mut db = p.db()?;
        let f = store::folder(&db, None, "Posteingang", "inbox", None)?;
        let ids = (1..=2)
            .map(|i| mime::store_raw(&p, &db, parcel(i).as_bytes(), f, None, None, None))
            .collect::<Result<Vec<_>>>()?;
        let mut plan = rules::spam_plan(&db, &ids, true)?;
        plan["scope"] = json!("selected");
        plan["remember"] = json!(false);
        rules::apply_spam_plan(&mut db, &plan, true)?;
        assert_eq!(
            rules::sender_status(&db, 0, "wechsel1@dienst1.example")?,
            None
        );
        for id in ids {
            store::action(&db, id, "trash", &Value::Null)?;
            store::action(&db, id, "purge", &Value::Null)?;
        }
        let patterns: String = db.query_row(
            "SELECT group_concat(pattern) FROM learned_patterns",
            [],
            |r| r.get(0),
        )?;
        for private in ["ziel.test", "wechsel1", "Paketzentrum", "paketgebuehr"] {
            assert!(!patterns.contains(private));
        }
        assert_eq!(
            db.query_row("SELECT count(*) FROM messages", [], |r| r
                .get::<_, usize>(0))?,
            0
        );
    }
    let p = Store::open(tmp.path())?;
    let mut db = p.db()?;
    assert!(rules::body_filters(&db, 0)?.trained_spam);
    let id = deliver(
        &p,
        &db,
        &parcel(3).replace("Lieferadresse", "Liefer\u{200b}adresse"),
        0,
    )?;
    assert_eq!(store::message(&db, id)?["folder_kind"], "junk");
    assert_eq!(protection::known(&db, id)?.1, "campaign");
    assert_eq!(
        store::setting(&db, "spam_model", json!({}))?["spam_docs"],
        2
    );
    rules::correct_spam(&mut db, &[id], "inbox")?;
    let next = deliver(&p, &db, &parcel(4), 0)?;
    assert_eq!(store::message(&db, next)?["folder_kind"], "inbox");
    assert!(!spam_similarity::recurring(
        &db,
        next,
        &store::message(&db, next)?
    )?);
    Ok(())
}

#[test]
fn sender_trust_rules_disabled_sort_and_unrelated_content_are_respected() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    teach(&p, &db)?;
    rules::sender_rule(&db, 0, "wechsel3@dienst3.example", Some(false))?;
    let check = |raw: &str, server| -> Result<()> {
        let id = deliver(&p, &db, raw, server)?;
        assert_eq!(store::message(&db, id)?["folder_kind"], "inbox");
        Ok(())
    };
    check(&parcel(3), 0)?;
    check(&parcel(4), -1)?;
    for (i, key) in ["spam_enabled", "guard_sort"].iter().enumerate() {
        store::set(&db, key, &json!(false))?;
        assert!(!rules::body_filters(&db, 0)?.trained_spam);
        check(&parcel(5 + i), 0)?;
        store::set(&db, key, &json!(true))?;
    }
    check(
        &parcel(7).replace(
            BODY,
            "Ihr Zugang zur Bücherei wurde verlängert. Es fallen keine Gebühren an.",
        ),
        0,
    )?;
    check(&parcel(8).replace(BODY, ""), 0)?;
    let id = create(&db, "other@example.test", "Ausstehende Paketgebuehr", BODY)?;
    protection::register_header(&db, id, &json!({}), 0)?;
    db.execute("UPDATE messages SET rule_hit=1 WHERE id=?", [id])?;
    rules::incoming(&db, &[id], true)?;
    assert_eq!(store::message(&db, id)?["folder_kind"], "inbox");
    let archive = create(&db, "old@example.test", "Ausstehende Paketgebuehr", BODY)?;
    rules::incoming(&db, &[archive], true)?;
    assert_eq!(store::message(&db, archive)?["folder_kind"], "inbox");
    Ok(())
}

#[test]
fn same_sender_requires_strong_evidence_and_respects_sensitivity() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let f = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let a = mime::store_raw(&p, &db, parcel(1).as_bytes(), f, None, None, None)?;
    rules::mark(&db, &[a], true, false)?;
    let kind = |raw: String| -> Result<Value> {
        let id = deliver(&p, &db, &raw, 0)?;
        Ok(store::message(&db, id)?["folder_kind"].clone())
    };
    let same = |i: usize| {
        parcel(i).replace(
            &format!("wechsel{i}@dienst{i}.example"),
            "wechsel1@dienst1.example",
        )
    };
    assert_eq!(kind(same(2))?, "junk");
    assert_eq!(
        kind(same(3).replace(BODY, "Die Bestellung wurde storniert."))?,
        "inbox"
    );
    assert_eq!(kind(parcel(4))?, "inbox");
    store::set(&db, "spam_level", &json!("high"))?;
    assert_eq!(kind(parcel(5))?, "junk");
    store::set(&db, "spam_level", &json!("low"))?;
    assert_eq!(kind(same(6))?, "inbox");
    Ok(())
}

#[test]
fn wanted_learning_is_explicit_atomic_and_survives_a_spam_flood() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let mut db = p.db()?;
    let ham = (0..10)
        .map(|i| {
            create(
                &db,
                "team@example.test",
                &format!("Projekt {i}"),
                "Terminplan Abteilung",
            )
        })
        .collect::<Result<Vec<_>>>()?;
    let mut bad = ham.clone();
    bad.push(123456);
    assert!(rules::learn_wanted(&mut db, &bad).is_err());
    assert_eq!(store::setting(&db, "spam_model", Value::Null)?, Value::Null);
    rules::learn_wanted(&mut db, &ham[..9])?;
    let spam=(0..510).map(|i|create(&db,&format!("n{i}@ads.test"),&format!("Werbung {i}"),"Jubel Sonderrabatt Gutschein Sonderangebot Bonus Gewinn Rabatt Aktion Sonderaktion")).collect::<Result<Vec<_>>>()?;
    rules::mark(&db, &spam, true, false)?;
    assert!(!rules::body_filters(&db, 0)?.trained_spam);
    rules::learn_wanted(&mut db, &ham)?;
    let info = store::setting(&db, "spam_model", Value::Null)?;
    assert_eq!(info["ham_docs"], 10);
    assert_eq!(info["spam_docs"], 500);
    assert!(rules::body_filters(&db, 0)?.trained_spam);
    assert_eq!(store::message(&db, ham[0])?["folder_kind"], "inbox");
    assert_eq!(rules::sender_status(&db, 0, "team@example.test")?, None);
    let id=deliver(&p,&db,"From: neu@ads.test\r\nSubject: Werbung\r\n\r\nJubel Sonderrabatt Gutschein Sonderangebot Bonus Gewinn Rabatt Aktion Sonderaktion",0)?;
    assert_eq!(protection::known(&db, id)?.1, "learned");
    Ok(())
}

#[test]
fn marking_a_header_then_loading_it_trains_once() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let id = create(
        &db,
        "wechsel1@dienst1.example",
        "Ausstehende Paketgebuehr 1",
        "",
    )?;
    db.execute("UPDATE messages SET body_state='headers' WHERE id=?", [id])?;
    rules::mark(&db, &[id], true, false)?;
    assert!(!spam_similarity::has_spam(&db)?);
    let f = store::n(&store::message(&db, id)?, "folder_id");
    mime::store_raw(&p, &db, parcel(1).as_bytes(), f, None, Some(id), None)?;
    assert!(spam_similarity::has_spam(&db)?);
    assert_eq!(
        store::setting(&db, "spam_model", Value::Null)?["spam_docs"],
        1
    );
    rules::complete_pending(&db, id)?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM pending_spam_training", [], |r| r
            .get::<_, usize>(0))?,
        0
    );
    Ok(())
}

#[test]
fn pop3_campaign_gets_classified_locally_without_deleting_server_mail() -> Result<()> {
    struct Wire(Cursor<Vec<u8>>, Arc<Mutex<Vec<u8>>>);
    impl Read for Wire {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(out)
        }
    }
    impl Write for Wire {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.1.lock().unwrap().extend(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,protocol) VALUES(1,'m@example.test','pop3')",
        [],
    )?;
    teach(&p, &db)?;
    let raw = parcel(9);
    let head = raw.split_once("\r\n\r\n").unwrap().0;
    let replies=format!("+OK\r\n1 ABC\r\n.\r\n+OK\r\n1 {}\r\n.\r\n+OK\r\n{head}\r\n\r\n.\r\n+OK\r\n{raw}.\r\n+OK\r\n",raw.len());
    let sent = Arc::new(Mutex::new(Vec::new()));
    let wire = crate::pop3::Session(BufReader::new(Wire(
        Cursor::new(replies.into_bytes()),
        sent.clone(),
    )));
    let account = store::account(&db, 1)?;
    let r = crate::pop3::sync_session(&p, &account, wire, &AtomicBool::new(false), &|_| {})?;
    assert_eq!(r["imported"], 1);
    let commands = String::from_utf8(sent.lock().unwrap().clone())?;
    assert!(commands.contains("RETR 1") && !commands.contains("DELE"));
    let junk = store::list(&db, &json!({"account":1,"kind":"junk"}))?;
    assert_eq!(junk.len(), 1);
    assert_eq!(
        protection::known(&db, store::n(&junk[0], "id"))?.1,
        "campaign"
    );
    Ok(())
}

#[test]
fn old_patterns_migrate_once_and_rollback_on_error() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    {
        let db = p.db()?;
        let id = create(&db, "legacy@example.test", "Seriennachricht", BODY)?;
        db.execute("DELETE FROM settings WHERE key='spam_patterns_v2'", [])?;
        db.execute("INSERT INTO campaign_samples VALUES(?,?)",params![id,json!({"subject":"anstehende gebühren","phrases":[1,2,3,4,5,6],"hosts":["beispiel.test"]}).to_string()])?;
        db.execute_batch(
            "CREATE TRIGGER stop_migration BEFORE INSERT ON learned_phrases
            BEGIN SELECT RAISE(ABORT,'test rollback'); END;",
        )?;
        assert!(Store::open(tmp.path()).is_err());
        assert_eq!(
            db.query_row("SELECT count(*) FROM campaign_samples", [], |row| row
                .get::<_, usize>(0))?,
            1
        );
        assert!(store::setting(&db, "spam_patterns_v2", Value::Null)?.is_null());
        assert!(!spam_similarity::has_spam(&db)?);
        db.execute_batch("DROP TRIGGER stop_migration;")?;
    }
    for _ in 0..2 {
        let db = Store::open(tmp.path())?.db()?;
        assert_eq!(
            db.query_row("SELECT count(*) FROM learned_patterns", [], |r| r
                .get::<_, usize>(0))?,
            1
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM learned_phrases", [], |r| r
                .get::<_, usize>(0))?,
            6
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
                r.get::<_, usize>(0)
            })?,
            0
        );
    }
    Ok(())
}
