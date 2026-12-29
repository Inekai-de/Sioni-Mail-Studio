use crate::{
    mime::{self, DuplicatePolicy, ImportMetadata, MailWrite},
    pop3, service,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    io::{self, BufReader, Cursor, Read, Write},
    sync::{atomic::AtomicBool, Arc, Mutex},
};

struct Wire {
    input: Cursor<Vec<u8>>,
    output: Arc<Mutex<Vec<u8>>>,
}
impl Read for Wire {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.input.read(buffer)
    }
}
impl Write for Wire {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.output.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
pub(crate) fn sync(store: &Store, account: i64, uid: &str, header: &str) -> Result<(Value, String)> {
    let db = store.db()?;
    let account = store::account(&db, account)?;
    let reply =
        format!("+OK\r\n1 {uid}\r\n.\r\n+OK\r\n1 9000000\r\n.\r\n+OK\r\n{header}\r\n.\r\n+OK\r\n");
    let output = Arc::new(Mutex::new(Vec::new()));
    let client = pop3::Session(BufReader::new(Wire {
        input: Cursor::new(reply.into_bytes()),
        output: output.clone(),
    }));
    let result = pop3::sync_session(store, &account, client, &AtomicBool::new(false), &|_| {})?;
    let commands = String::from_utf8(output.lock().unwrap().clone())?;
    assert!(!commands.contains("DELE"));
    Ok((result, commands))
}
fn header(mid: &str, subject: &str) -> String {
    format!("From: NASA <news@example.test>\r\nTo: me@example.test\r\nSubject: {subject}\r\nMessage-ID: {mid}\r\nDate: Wed, 18 Nov 2026 17:00:00 +0000\r\n")
}
fn add(
    store: &Store,
    folder: i64,
    h: &str,
    body: &str,
    policy: DuplicatePolicy,
) -> Result<MailWrite> {
    mime::import_raw(
        store,
        &store.db()?,
        format!("{h}\r\n{body}").as_bytes(),
        folder,
        None,
        &ImportMetadata {
            publish: None,
            policy,
            flags: (Some(false), Some(true)),
            opened_at: None, read_by_selection:false,
            favorite: None,
            date: None,
            category: None,
        },
    )
}
fn folder(db: &Connection, owner: i64, name: &str, role: &str) -> Result<i64> {
    store::folder(db, Some(owner), name, role, None)
}
fn setup(db: &Connection) -> Result<()> {
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'work@example.test','pop3'),(2,'home@example.test','pop3'),(3,'imap@example.test','imap')",[])?;
    Ok(())
}
fn linked(db: &Connection, owner: i64, uid: &str) -> Result<i64> {
    Ok(db.query_row(
        "SELECT message_id FROM pop_downloads WHERE account=? AND uidl=?",
        params![owner, uid],
        |r| r.get(0),
    )?)
}
fn command(store: &Store, name: &str, args: Value) -> Result<Value> {
    service::run(store, name, &args, &AtomicBool::new(false), &|_| {})
}

#[test]
fn downloaded_mail_uses_only_the_unique_import_in_its_own_account() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let db = store.db()?;
    setup(&db)?;
    let mid = "<archived@example.test>";
    let h = header(mid, "MUFON");
    let target = folder(&db, 1, "MUFON", "custom")?;
    add(&store, target, &h, "Originaltext", DuplicatePolicy::Skip)?;
    add(
        &store,
        folder(&db, 2, "MUFON", "custom")?,
        &h,
        "Privat",
        DuplicatePolicy::Skip,
    )?;
    let original: i64 =
        db.query_row("SELECT id FROM messages WHERE folder_id=?", [target], |r| {
            r.get(0)
        })?;
    let (res, cmd) = sync(&store, 1, "uid-a", &h.replace(mid, "archived@example.test"))?;
    assert_eq!(res["imported"], 0);
    assert_eq!(res["matched"], 1);
    assert_eq!(linked(&db, 1, "uid-a")?, original);
    assert!(!cmd.contains("RETR"));
    let state: (i64, i64, i64, String) = db.query_row(
        "SELECT folder_id,unread,starred,body_text FROM messages WHERE id=?",
        [original],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    assert_eq!(state, (target, 0, 1, "Originaltext".into()));
    let new_store = Store::open(temp.path())?;
    let (repeat, cmd) = sync(&new_store, 1, "uid-a", &h)?;
    assert_eq!(repeat["matched"], 0);
    assert!(!cmd.contains("TOP"));
    for f in [target, folder(&db, 1, "Zweitordner", "custom")?] {
        add(
            &store,
            f,
            &header("<twice@example.test>", "Kopie"),
            "Zwei Ablagen",
            DuplicatePolicy::Skip,
        )?;
    }
    let (ambiguous, _) = sync(&store, 1, "uid-b", &header("<twice@example.test>", "Kopie"))?;
    assert_eq!(ambiguous["imported"], 1);
    for (m, h2) in [
        (
            "<reused@example.test>",
            header("<reused@example.test>", "Anderer Betreff"),
        ),
        ("ohne-at", header("ohne-at", "Gleicher Betreff")),
    ] {
        add(
            &store,
            target,
            &header(m, "Gleicher Betreff"),
            "Bleibt",
            DuplicatePolicy::Skip,
        )?;
        let (distinct, _) = sync(&store, 1, m, &h2)?;
        assert_eq!(distinct["matched"], 0);
        assert_eq!(distinct["imported"], 1);
    }
    let h = header("<outgoing@example.test>", "Ausgehend");
    add(
        &store,
        folder(&db, 1, "Gesendet", "sent")?,
        &h,
        "Kopie",
        DuplicatePolicy::Skip,
    )?;
    assert_eq!(sync(&store, 1, "uid-c", &h)?.0["imported"], 1);
    Ok(())
}

#[test]
fn server_first_and_either_import_policy_keep_identity_uidl_and_folder() -> Result<()> {
    for (policy, first_body, expected) in [
        (DuplicatePolicy::Skip, false, "Importtext"),
        (DuplicatePolicy::Skip, true, "Servertext"),
        (DuplicatePolicy::Replace, true, "Importtext"),
    ] {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path())?;
        let db = store.db()?;
        setup(&db)?;
        let inbox = folder(&db, 1, "Posteingang", "inbox")?;
        let target = folder(&db, 1, "NASA/Missionen", "custom")?;
        let h = header("<x@example.test>", "Apollo");
        assert_eq!(sync(&store, 1, "first", &h)?.0["imported"], 1);
        let id = linked(&db, 1, "first")?;
        if first_body {
            mime::store_raw(
                &store,
                &db,
                format!("{h}\r\nServertext").as_bytes(),
                inbox,
                Some(1),
                Some(id),
                None,
            )?;
        }
        db.execute(
            "UPDATE messages SET unread=1,starred=0,category='Forschung' WHERE id=?",
            [id],
        )?;
        let res = add(&store, target, &h, "Importtext", policy)?;
        assert_eq!(
            res,
            if policy == DuplicatePolicy::Skip {
                MailWrite::Skipped
            } else {
                MailWrite::Replaced
            }
        );
        let state: (i64, String, i64, i64, String) = db.query_row(
            "SELECT folder_id,body_text,unread,starred,category FROM messages WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )?;
        assert_eq!(state, (target, expected.into(), 1, 0, "Forschung".into()));
        assert_eq!(linked(&db, 1, "first")?, id);
        assert_eq!(
            add(&store, target, &h, "Importtext", DuplicatePolicy::Skip)?,
            MailWrite::Skipped
        );
        assert_eq!(
            db.query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?,
            1
        );
        // A second, explicitly imported folder may intentionally contain a copy.
        assert_eq!(
            add(
                &store,
                folder(&db, 1, "Zweitablage", "custom")?,
                &h,
                "Kopie",
                DuplicatePolicy::Skip
            )?,
            MailWrite::Added
        );
    }
    Ok(())
}

#[test]
fn existing_pop_pairs_require_a_current_preview_and_only_selected_folders_change() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let db = store.db()?;
    setup(&db)?;
    let target = folder(&db, 1, "MUFON", "custom")?;
    let other = folder(&db, 1, "NASA", "custom")?;
    let inbox = folder(&db, 1, "Posteingang", "inbox")?;
    for (i, f) in [(0, target), (1, other), (2, target), (3, target)] {
        let mid = format!("<legacy{i}@example.test>");
        let h = header(&mid, "Archivmail");
        add(&store, f, &h, "Archivinhalt", DuplicatePolicy::Skip)?;
        let id=db.query_row("INSERT INTO messages(account_id,folder_id,message_id,sender,subject,source_key,body_state,unread) VALUES(1,?,?,'news@example.test','Archivmail',?,'headers',0) RETURNING id",params![inbox,mid,format!("pop:1:legacy{i}")],|r|r.get::<_,i64>(0))?;
        db.execute(
            "INSERT INTO pop_downloads(account,uidl,message_id) VALUES(1,?,?)",
            params![format!("legacy{i}"), id],
        )?;
        if i == 0 {
            db.execute("UPDATE messages SET unread=1 WHERE folder_id=? AND message_id=?",params![f,mid])?;
        }
        if i == 2 {
            db.execute(
                "INSERT INTO mail_followups(message_id,due) VALUES(?,'2026-12-01')",
                [id],
            )?;
        }
        if i == 3 {
            mime::store_raw(
                &store,
                &db,
                format!("{h}\r\nAnderer tatsächlicher Inhalt").as_bytes(),
                inbox,
                Some(1),
                Some(id),
                None,
            )?;
        }
    }
    let preview = || command(&store, "popImportReview", json!({"account":1}));
    let first = preview()?;
    assert_eq!(first["count"], 2);
    assert_eq!(first["groups"].as_array().unwrap().len(), 2);
    let old = linked(&db, 1, "legacy0")?;
    db.execute("UPDATE messages SET subject='Geändert' WHERE id=?", [old])?;
    let args = json!({"account":1,"token":first["token"],"folders":[target]});
    assert!(command(&store, "popImportRepair", args.clone()).is_err());
    assert_eq!(linked(&db, 1, "legacy0")?, old);
    db.execute("UPDATE messages SET subject='Archivmail' WHERE id=?", [old])?;
    let ok = command(&store, "popImportRepair", args.clone())?;
    assert_eq!(ok["count"], 1);
    assert!(command(&store, "popImportRepair", args).is_err());
    let kept = linked(&db, 1, "legacy0")?;
    assert_ne!(old, kept);
    assert_eq!(db.query_row("SELECT unread FROM messages WHERE id=?",[kept],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(
        db.query_row("SELECT folder_id FROM messages WHERE id=?", [kept], |r| r
            .get::<_, i64>(
            0
        ))?,
        target
    );
    assert_eq!(preview()?["count"], 1);
    assert!(command(&store, "popImportReview", json!({"account":3})).is_err());
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    Ok(())
}

// A complete POP3 exchange for a first download, or the same UIDL on a later poll.
pub(crate) fn receive_full(store:&Store, account:i64, uid:&str, first:bool)->Result<String>{
    let db=store.db()?;
    let bytes=crate::tests::raw(1);
    let mut wire=format!("+OK\r\n1 {uid}\r\n.\r\n+OK\r\n1 {}\r\n.\r\n",bytes.len());
    if first {
        wire.push_str(&format!("+OK\r\n{}.\r\n",crate::tests::header(1)));
        wire.push_str(&format!("+OK\r\n{}\r\n.\r\n",String::from_utf8(bytes)?));
    }
    wire.push_str("+OK\r\n");
    let output=Arc::new(Mutex::new(Vec::new()));
    let stream=pop3::Session(BufReader::new(Wire{input:Cursor::new(wire.into_bytes()),output:output.clone()}));
    let result=pop3::sync_session(store,&store::account(&db,account)?,stream,&AtomicBool::new(false),&|_|{})?;
    assert_eq!(result["issues"],json!([]));
    assert_eq!(result["imported"],if first {1} else {0});
    let commands=String::from_utf8(output.lock().unwrap().clone())?;
    Ok(commands)
}

#[test]
fn desktop_alerts_skip_a_partial_pop_baseline_across_restarts() -> Result<()> {
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;
    let account=store::save_account(&store.db()?,&json!({"email":"pop@example.test","name":"Test","protocol":"pop3",
        "username":"pop","imap_host":"incoming.example.test","imap_port":995,"imap_security":"ssl",
        "smtp_host":"outgoing.example.test","smtp_port":587,"smtp_security":"starttls","auth_type":"password","enabled":1}))?;
    let poll=|uids:&[&str],fetched:Option<&str>|->Result<Value>{
        let mut response=String::from("+OK\r\n");
        for (i,uid) in uids.iter().enumerate(){response.push_str(&format!("{} {}\r\n",i+1,uid));}
        response.push_str(".\r\n+OK\r\n");
        for i in 1..=uids.len(){response.push_str(&format!("{i} 9000000\r\n"));}
        response.push_str(".\r\n");
        if let Some(name)=fetched {
            response.push_str("-ERR TOP unavailable\r\n+OK\r\n");
            response.push_str(&header(&format!("<{name}@example.test>"),name));response.push_str("\r\ncontent\r\n.\r\n");
        }else{response.push_str("+OK\r\n");}
        let client=pop3::Session(BufReader::new(Wire{input:Cursor::new(response.into_bytes()),output:Arc::new(Mutex::new(vec![]))}));
        let restored=Store::open(dir.path())?;
        let result=pop3::sync_session(&restored,&store::account(&restored.db()?,account)?,client,&AtomicBool::new(false),&|_|{})?;
        Ok(result["arrivals"].clone())
    };
    assert_eq!(poll(&["a","b"],Some("b"))?["count"],0);
    assert_eq!(poll(&["a","b","c"],Some("c"))?["subject"],"c");
    assert_eq!(poll(&["a","b","c"],Some("a"))?["count"],0);
    assert_eq!(poll(&["a","b","c"],None)?["count"],0);
    Ok(())
}
