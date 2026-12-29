use crate::{
    backup, compose, images, mime, network, service,
    store::{self, Store},
    transfer,
};
use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fs,
    io::{Read, Write},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
};

fn profile() -> Result<(tempfile::TempDir, Store)> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    Ok((dir, store))
}
pub(crate) fn header(uid: u32) -> String {
    format!("From: Testpost <post@example.test>\r\nTo: reader@example.test\r\nDate: Tue, 17 Nov 2026 10:00:00 +0000\r\nMessage-ID: <{uid}@example.test>\r\nSubject: Rundbrief {uid}\r\nContent-Type: text/html; charset=UTF-8\r\n\r\n")
}
pub(crate) fn raw(uid: u32) -> Vec<u8> {
    format!(
        "{}<table width=\"600\"><tr><td>Beispiel {uid}</td></tr></table>",
        header(uid)
    )
    .into_bytes()
}

// Drive the production IMAP client through its actual command and response parser.
// Only its byte transport and the server's synthetic inbox are replaced.
#[derive(Debug)]
pub(crate) struct Mailbox {
    output: VecDeque<u8>,
    pending: Vec<u8>,
    count: u32,
    flags: Vec<(u32, &'static str)>,
    folders: &'static [&'static str],
    validity: u32,
    commands: Rc<RefCell<Vec<String>>>,
}
impl Mailbox {
    fn answer(&self, line: &str) -> String {
        let (tag, cmd) = line.split_once(' ').unwrap();
        let mut out = String::new();
        if cmd.starts_with("LOGIN ") {
        } else if cmd == "CAPABILITY" {
            out.push_str("* CAPABILITY IMAP4rev1 UIDPLUS MOVE\r\n");
        } else if cmd.starts_with("LIST ") {
            for folder in self.folders {
                out.push_str(&format!("* LIST (\\HasNoChildren) \"/\" \"{folder}\"\r\n"));
            }
        } else if cmd.starts_with("EXAMINE ") || cmd.starts_with("SELECT ") {
            out.push_str(&format!(
                "* {} EXISTS\r\n* FLAGS (\\Seen \\Flagged)\r\n* OK [UIDVALIDITY {}] identity\r\n",
                self.count,self.validity
            ));
        } else if cmd == "UID SEARCH ALL" {
            out.push_str("* SEARCH");
            for id in 1..=self.count {
                out.push_str(&format!(" {id}"));
            }
            out.push_str("\r\n");
        } else if let Some(fields) = cmd.strip_prefix("UID FETCH ") {
            let (set, what) = fields.split_once(' ').unwrap();
            for uid in set.split(',').map(|x| x.parse::<u32>().unwrap()) {
                let flags = self.flags.iter().find(|f| f.0 == uid).map_or("", |f| f.1);
                let structure = if self.count==3 && what.contains("BODYSTRUCTURE") {
                    if uid==2 { r#" BODYSTRUCTURE (("TEXT" "PLAIN" NIL NIL NIL "7BIT" 3 1)("APPLICATION" "PDF" ("NAME" "Plan.pdf") NIL NIL "BASE64" 16 NIL ("ATTACHMENT" ("FILENAME" "Plan.pdf"))) "MIXED")"# }
                    else { r#" BODYSTRUCTURE ("TEXT" "HTML" NIL NIL NIL "7BIT" 30 1)"# }
                } else { "" };
                if what.contains("BODY.PEEK[HEADER]") {
                    let mut h = header(uid);
                    if self.count==3 && uid==2 { h=h.replace("text/html; charset=UTF-8","multipart/mixed; boundary=x"); }
                    if self.count == 70001 { h = format!("X-Long: {}\r\nReceived: second\r\n\r\n", "a".repeat(70000)); }
                    let (offset,limit) = what.split_once("]<").and_then(|(_,v)|v.split_once('>'))
                        .and_then(|(v,_)|v.split_once('.')).map(|(a,b)|(a.parse::<usize>().unwrap(),b.parse::<usize>().unwrap())).unwrap_or((0,h.len()));
                    let bytes = &h[offset.min(h.len())..offset.saturating_add(limit).min(h.len())];
                    out+=&format!("* {uid} FETCH (UID {uid} FLAGS ({flags}) RFC822.SIZE {}{structure} BODY[HEADER]<{offset}> {{{}}}\r\n{bytes})\r\n",raw(uid).len(),bytes.len());
                } else if what.contains("BODYSTRUCTURE") {
                    out+=&format!("* {uid} FETCH (UID {uid}{structure})\r\n");
                } else if what.contains("BODY.PEEK[]") {
                    let bytes = raw(uid);
                    out += &format!(
                        "* {uid} FETCH (UID {uid} BODY[]<0> {{{}}}\r\n{})\r\n",
                        bytes.len(),
                        String::from_utf8(bytes).unwrap()
                    );
                } else {
                    out += &format!("* {uid} FETCH (UID {uid} FLAGS ({flags}))\r\n");
                }
            }
        } else if cmd.starts_with("UID EXPUNGE ") {
        } else if cmd == "LOGOUT" {
            out.push_str("* BYE testing\r\n");
        } else if !cmd.contains("FLAGS.SILENT") {
            panic!("Unbekanntes Testkommando {cmd}");
        }
        out + &format!("{tag} OK completed\r\n")
    }
}
impl Read for Mailbox {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.output.read(buf)
    }
}
impl Write for Mailbox {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.pending.extend_from_slice(buf);
        while let Some(pos) = self.pending.iter().position(|&b| b == b'\n') {
            let line = String::from_utf8(self.pending.drain(..=pos).collect()).unwrap();
            let line = line.trim_end();
            self.commands.borrow_mut().push(line.to_owned());
            self.output.extend(self.answer(line).bytes());
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
pub(crate) fn session(count: u32) -> (imap::Session<Mailbox>, Rc<RefCell<Vec<String>>>) {
    flagged_session(count, &[])
}
fn flagged_session(count:u32, flags:&[(u32,&'static str)]) -> (imap::Session<Mailbox>, Rc<RefCell<Vec<String>>>) {
    folder_session(count, flags, &["INBOX"], 73)
}
fn folder_session(count:u32, flags:&[(u32,&'static str)], folders:&'static [&'static str], validity:u32)
    -> (imap::Session<Mailbox>, Rc<RefCell<Vec<String>>>) {
    let history = Rc::new(RefCell::new(vec![]));
    let wire = Mailbox {
        output: b"* OK synthetic mailbox\r\n".iter().copied().collect(),
        pending: vec![],
        count,
        flags: flags.to_vec(),
        folders,validity,
        commands: history.clone(),
    };
    let mut c = imap::Client::new(wire);
    c.read_greeting().unwrap();
    (c.login("test", "dummy").unwrap(), history)
}
fn seed_account(db: &rusqlite::Connection) -> Result<Value> {
    let mut a = network::discovery("konto@freenet.de", "");
    a["id"] = store::save_account(db, &a)?.into();
    Ok(a)
}

#[test]
fn read_status_imap_sends_only_confirmed_opens_per_account() -> Result<()> {
    let (_dir, profile) = profile()?;
    let db = profile.db()?;
    let a = seed_account(&db)?["id"].as_i64().unwrap();
    db.execute("INSERT INTO accounts(email) VALUES('other@example.test')", [])?;
    let b = db.last_insert_rowid();
    let stop = AtomicBool::new(false);
    let run = |cmd, args| service::run(&profile, cmd, &args, &stop, &|_| {});
    let sync = |aid, count, flags:&[(u32,&'static str)]| -> Result<Vec<String>> {
        let (wire, log) = flagged_session(count, flags);
        let result=network::sync_session(&profile, &store::account(&db,aid)?, wire, &stop, &|_|{})?;
        assert_eq!(result["issues"],json!([]));
        let commands=log.borrow().clone();
        Ok(commands)
    };
    let flags = [(1,r"\Seen"),(3,r"\Seen \Flagged")];
    let message = |aid, uid| store::one(&db,"SELECT * FROM messages WHERE account_id=? AND uid=?",params![aid,uid]);
    sync(a,2,&flags)?;
    sync(b,2,&flags)?;
    let m1=message(a,"1")?;
    let m2=message(a,"2")?;
    assert_eq!(m1["unread"],1);
    assert_eq!(m2["unread"],1);
    assert_eq!(m1["read_origin"],"imap_arrival");
    assert_eq!(m2["read_origin"],"imap_arrival");
    let mark=|id:&Value, op, value| run("action",json!({"ids":[id],"op":op,"value":value}));
    let open=|message:&Value| -> Result<Value>{
        db.execute("UPDATE messages SET body_state='full' WHERE id=?",[message["id"].as_i64().unwrap()])?;
        run("markDisplayedRead",json!({"id":message["id"],"view":"reader","revision":message["read_revision"]}))
    };
    assert_eq!(open(&m1)?,true);
    mark(&m1["id"],"read",false)?;
    mark(&m2["id"],"star",true)?;
    let other=message(b,"1")?;
    assert_eq!(open(&other)?,true);
    mark(&other["id"],"read",false)?;
    db.execute("INSERT INTO messages(folder_id,account_id,source_key,sync_state) VALUES(?,?,'unrelated-job','pending')",
        params![m1["folder_id"].as_i64(),a])?;
    run("setImapReadMode",json!({"id":a,"local":true}))?;
    assert_eq!(store::one(&db,"SELECT sync_state FROM messages WHERE source_key='unrelated-job'",[])?["sync_state"],"pending");
    assert_eq!(store::rows(&db,"SELECT operation FROM remote_operations WHERE account_id=?",[a])?,vec![json!({"operation":"flag_starred"})]);
    assert_eq!(store::rows(&db,"SELECT operation FROM remote_operations WHERE account_id=?",[b])?,vec![json!({"operation":"flag_unread"})]);
    let cmds=sync(a,3,&flags)?;
    assert!(cmds.iter().any(|c|c.contains("STORE") && c.contains(r"\Flagged")));
    assert!(cmds.iter().all(|c|!c.contains("STORE") || !c.contains(r"\Seen")));
    assert_eq!(message(a,"1")?["unread"],1);
    let m3=message(a,"3")?;
    assert_eq!(m3["unread"],1);
    assert_eq!(m3["starred"],1);
    assert_eq!(m3["read_origin"],"imap_local");
    assert_eq!(message(a,"1")?["read_origin"],"manual");
    assert_eq!(mark(&m3["id"],"read",true)?["unopened"],1);
    assert_eq!(open(&m3)?,true);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE account_id=? AND operation='flag_unread'",[a],|r|r.get::<_,i64>(0))?,0);
    let reopened=Store::open(&profile.root)?;
    let (wire, _) = flagged_session(3,&[(1,r"\Seen")]);
    network::sync_session(&reopened,&store::account(&db,a)?,wire,&stop,&|_|{})?;
    assert_eq!(message(a,"3")?["unread"],0);
    assert_eq!(message(a,"3")?["starred"],0);
    assert_eq!(message(a,"3")?["read_origin"],"reader");
    run("setImapReadMode",json!({"id":a,"local":false}))?;
    let cmds=sync(a,3,&flags[..1])?;
    assert!(cmds.iter().all(|c|!c.contains("STORE")));
    assert_eq!(message(a,"1")?["unread"],1);
    assert_eq!(message(a,"3")?["unread"],0);
    assert_eq!(message(a,"3")?["read_origin"],"reader");
    Ok(())
}

#[test]
fn read_status_waits_for_a_displayed_body_and_respects_manual_changes() -> Result<()> {
    let (_dir, profile) = profile()?;
    let db = profile.db()?;
    let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
    let id=mime::store_raw(&profile,&db,&raw(1),inbox,None,None,None)?;
    let stop=AtomicBool::new(false);
    let run=|cmd,args|service::run(&profile,cmd,&args,&stop,&|_|{});
    let pref=|mode:&str|run("setting",json!({"key":"read_mark_mode","value":mode}));
    let displayed=|view:&str,rev:i64|run("markDisplayedRead",json!({"id":id,"view":view,"revision":rev}));
    assert_eq!(displayed("preview",0)?,false);
    run("action",json!({"ids":[id],"op":"read","value":false}))?;
    assert_eq!(displayed("reader",0)?,false);
    assert_eq!(run("message",json!({"id":id}))?["read_revision"],1);
    for body in ["headers","blocked","missing"] {
        db.execute("UPDATE messages SET body_state=? WHERE id=?",params![body,id])?;
        assert_eq!(displayed("reader",1)?,false);
    }
    db.execute("UPDATE messages SET body_state='full' WHERE id=?",[id])?;
    assert_eq!(displayed("reader",1)?,true);
    assert_eq!(run("readStatus",json!({"id":id}))?["read_origin"],"reader");
    run("action",json!({"ids":[id],"op":"read","value":false}))?;
    assert_eq!(displayed("reader",1)?,false);
    pref("manual")?;
    assert_eq!(run("snapshot",json!({}))?["prefs"]["read_mark_mode"], "manual");
    assert_eq!(displayed("reader",3)?,false);
    assert!(pref("incorrect").is_err());
    assert!(pref("preview").is_err());
    assert_eq!(displayed("preview",3)?,false);
    assert_eq!(run("readStatus",json!({"id":id}))?["read_origin"],"manual");
    let other=mime::store_raw(&profile,&db,&raw(2),inbox,None,None,None)?;
    assert_eq!(run("action",json!({"ids":[other],"op":"read","value":true}))?["unopened"],1);
    assert_eq!(run("markDisplayedRead",json!({"id":other,"view":"reader","revision":0}))?,true);
    assert_eq!(run("readStatus",json!({"id":other}))?["unread"],1);
    assert!(run("readStatus",json!({"id":other}))?["opened_at"].as_i64().is_some());
    assert_eq!(run("action",json!({"ids":[other],"op":"read","value":true}))?["unopened"],0);
    assert_eq!(run("readStatus",json!({"id":other}))?["unread"],0);
    Ok(())
}

#[test]
fn imap_attachment_metadata_is_available_without_downloading_mail() -> Result<()> {
    let (_dir, profile) = profile()?;
    let db = profile.db()?;
    let account = seed_account(&db)?;
    let cancel = AtomicBool::new(false);
    let (connection, _) = session(3);
    let result = network::sync_session(&profile, &account, connection, &cancel, &|_| {})?;
    assert_eq!(result["issues"], json!([]));
    let attached = || -> Result<i64> {
        Ok(db.query_row("SELECT count(*) FROM messages WHERE uid='2' AND has_attachments=1 AND attachment_checked=1 AND body_state='headers'", [], |r|r.get(0))?)
    };
    assert_eq!(attached()?, 1);
    db.execute(
        "UPDATE messages SET has_attachments=0,attachment_checked=0 WHERE uid='2'",
        [],
    )?;
    let (again, trace) = session(3);
    network::sync_session(&profile, &account, again, &cancel, &|_| {})?;
    assert_eq!(attached()?, 1);
    let commands = trace.borrow();
    assert!(commands
        .iter()
        .any(|s| s.contains("UID FETCH 2 (UID BODYSTRUCTURE)")));
    assert!(commands.iter().all(|s| !s.contains("BODY.PEEK[]")));
    assert_eq!(std::fs::read_dir(profile.root.join("raw"))?.count(), 0);
    Ok(())
}

#[test]
fn large_mailbox_headers_first_cancel_resume_and_open_one_mail() -> Result<()> {
    let (_dir, store) = profile()?;
    let db = store.db()?;
    let a = seed_account(&db)?;
    let cancel = AtomicBool::new(false);
    let (initial, h) = session(8441);
    let first = network::sync_session(&store, &a, initial, &cancel, &|_| {
        cancel.store(true, Ordering::Relaxed)
    })?;
    assert_eq!(first["issues"], json!([]));
    assert_eq!(first["cancelled"], true);
    assert_eq!(first["imported"], 40);
    assert_eq!(
        h.borrow()
            .iter()
            .filter(|x| x.contains("BODY.PEEK[HEADER]"))
            .count(),
        1
    );
    assert!(h
        .borrow()
        .iter()
        .any(|x| x.contains("UID FETCH 8441,8440,")));
    cancel.store(false, Ordering::Relaxed);
    let (resume, history) = session(8441);
    let pages = RefCell::new(vec![]);
    let res = network::sync_session(&store, &a, resume, &cancel, &|p| {
        let conn = store.db().unwrap();
        pages.borrow_mut().push((
            p["current"].as_i64().unwrap_or(0),
            store::list(&conn, &json!({"kind":"inbox"})).unwrap().len(),
        ));
    })?;
    assert_eq!(res["issues"], json!([]));
    assert_eq!(res["imported"], 8401);
    assert!(pages.borrow().iter().any(|(_, rows)| *rows == 100));
    assert_eq!(fs::read_dir(store.root.join("raw"))?.count(), 0);
    let seen = history.borrow();
    assert!(seen.iter().all(|x| !x.contains("BODY.PEEK[]")));
    assert!(seen
        .iter()
        .filter(|x| x.contains("BODY.PEEK[HEADER]"))
        .all(|x| x.split_whitespace().nth(3).unwrap().split(',').count() <= 40));
    drop(seen);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM messages WHERE body_state='headers'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        8441
    );
    assert_eq!(
        store::list(&db, &json!({"offset":8400,"kind":"inbox"}))?.len(),
        41
    );
    let id: i64 = db.query_row("SELECT id FROM messages WHERE uid='8321'", [], |r| r.get(0))?;
    let m = store::message(&db, id)?;
    let (mut open, h) = session(8441);
    let buf = network::fetch_body(
        &mut open,
        8321,
        m["size"].as_u64().unwrap() as usize,
        &cancel,
    )?;
    mime::store_raw(
        &store,
        &db,
        &buf,
        store::n(&m, "folder_id"),
        Some(store::n(&a, "id")),
        Some(id),
        None,
    )?;
    assert_eq!(fs::read_dir(store.root.join("raw"))?.count(), 1);
    assert!(h
        .borrow()
        .iter()
        .any(|line| line.contains("BODY.PEEK[]<0.262144>")));
    assert!(store::s(&mime::details(&store, &db, id)?, "body_html").contains("Beispiel 8321"));
    let clean = network::sync_session(&store, &a, session(8441).0, &cancel, &|_| {})?;
    assert_eq!(clean["imported"], 0);
    assert_eq!(clean["issues"], json!([]));
    Ok(())
}
#[test]
fn images_are_per_sender_and_quarantine_survives_reopening() -> Result<()> {
    let (dir, store) = profile()?;
    let db = store.db()?;
    let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let id = mime::store_raw(&store, &db, &raw(8), inbox, None, None, None)?;
    let stop = AtomicBool::new(false);
    let run = |cmd: &str, a: Value| service::run(&store, cmd, &a, &stop, &|_| {});
    assert_eq!(run("message", json!({"id":id}))?["auto_images"], false);
    run("trust", json!({"email":"POST@example.test"}))?;
    run(
        "setting",
        json!({"key":"reading_pane_enabled","value":false}),
    )?;
    let reopened = Store::open(dir.path())?;
    let reopened_db = reopened.db()?;
    assert_eq!(
        store::summary(&reopened_db)?["prefs"]["reading_pane_enabled"],
        false
    );
    assert_eq!(
        mime::details(&reopened, &reopened_db, id)?["auto_images"],
        true
    );
    assert!(!images::automatic(
        &db,
        &json!({"sender":"post@example.test.evil","folder_kind":"inbox","body_state":"full"})
    )?);
    store::action(&db, id, "junk", &json!(true))?;
    assert_eq!(mime::details(&store, &db, id)?["auto_images"], false);
    let m = store::message(&db, id)?;
    fs::remove_file(store.root.join(store::s(&m, "raw_path")))?;
    let blocked = mime::details(&store, &db, id)?;
    assert_eq!(blocked["body_state"], "blocked");
    assert_eq!(blocked["body_html"], "");
    assert_eq!(blocked["attachments"], json!([]));
    assert!(mime::store_raw(&store, &db, &raw(8), inbox, None, None, None).is_err());
    Ok(())
}
#[test]
fn account_actions_persist_and_never_cross_folder_identities() -> Result<()> {
    let (_dir, store) = profile()?;
    let db = store.db()?;
    let a = seed_account(&db)?;
    let aid = store::n(&a, "id");
    let f = store::folder(&db, Some(aid), "Posteingang", "inbox", Some("INBOX"))?;
    let id = mime::store_raw(&store, &db, &raw(33), f, Some(aid), None, None)?;
    db.execute(
        "UPDATE messages SET uid='33',uidvalidity='7',remote_folder_id=? WHERE id=?",
        params![f, id],
    )?;
    db.execute("UPDATE messages SET opened_at=unixepoch() WHERE id=?",[id])?;
    store::action(&db, id, "read", &true.into())?;
    store::action(&db, id, "star", &true.into())?;
    store::action(&db, id, "archive", &Value::Null)?;
    let operations = store::rows(&db, "SELECT * FROM remote_operations ORDER BY id", [])?;
    assert_eq!(operations.len(), 3);
    assert!(operations
        .iter()
        .all(|op| op["source_folder_id"] == f && op["uid"] == "33"));
    let other = store::folder(&db, None, "Privat", "custom", None)?;
    assert!(store::action(&db, id, "move", &other.into()).is_err());
    let pending = store::folder(&db, Some(aid), "Büro & Co", "custom", None)?;
    assert_eq!(
        store::folder(
            &db,
            Some(aid),
            "Büro & Co",
            "custom",
            Some("B&APw-ro &- Co")
        )?,
        pending
    );
    Ok(())
}
#[test]
fn draft_replacement_and_encrypted_backup_round_trip() -> Result<()> {
    let (_dir, store) = profile()?;
    let output = tempfile::tempdir()?;
    let c = AtomicBool::new(false);
    let mut form = json!({"to":"leser@example.test","subject":"Entwurf A","text":"Eine Zeile","html":"<p>Eine Zeile</p>","bcc":"kopie@example.test"});
    let draft = compose::deliver(&store, &form, true)?;
    let old = store::n(&draft, "id");
    let db = store.db()?;
    store::action(&db, old, "followup", &json!({"date":"2032-10-11"}))?;
    store::action(&db, old, "category", &json!("Projekte"))?;
    store::action(&db, old, "star", &json!(true))?;
    let task = crate::planning::save_task(
        &db,
        &json!({"title":"Entwurf prüfen", "source_message":old, "notes":"Rückfrage", "steps":[{"text":"Anlagen", "done":false}], "remind_at":chrono::Utc::now().timestamp()-20}),
    )?;
    form["draft_id"] = draft["id"].clone();
    form["subject"] = "Entwurf B".into();
    let draft = compose::deliver(&store, &form, true)?;
    assert_eq!(
        store::list(&store.db()?, &json!({"kind":"drafts"}))?.len(),
        1
    );
    let m = store::message(&store.db()?, store::n(&draft, "id"))?;
    assert_eq!(m["subject"], "Entwurf B");
    assert_eq!(
        crate::planning::tasks(&db)?
            .iter()
            .find(|v| store::n(v, "id") == task)
            .unwrap()["source_message"],
        draft["id"]
    );
    assert_eq!(m["followup_due"], "2032-10-11");
    assert_eq!(m["category"], "Projekte");
    assert_eq!(m["starred"], 1);
    assert_eq!(m["extra"]["bcc"], "kopie@example.test");
    let dest = output.path().join("test.sionimail");
    backup::backup(&store, &dest, "lokaler-test", &c, &|_| {})?;
    let (_dd, fresh) = profile()?;
    assert!(backup::stage(&fresh, &dest, "falsches-kennwort", &c).is_err());
    backup::stage(&fresh, &dest, "lokaler-test", &c)?;
    backup::at_start(&fresh.root)?;
    let reopened = Store::open(&fresh.root)?;
    let task_again = crate::planning::tasks(&reopened.db()?)?
        .into_iter()
        .find(|v| store::n(v, "id") == task)
        .unwrap();
    assert_eq!(task_again["notes"], "Rückfrage");
    assert_eq!(task_again["steps"][0]["text"], "Anlagen");
    assert_eq!(
        crate::planning::reminders(&reopened.db()?, chrono::Utc::now().timestamp(), true)?["fresh"],
        1
    );
    assert_eq!(
        store::list(&reopened.db()?, &json!({"query":"Entwurf"}))?.len(),
        1
    );
    Ok(())
}
#[test]
fn import_and_export_eml_preserves_raw_bytes() -> Result<()> {
    let (_dir, store) = profile()?;
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("newsletter.eml");
    fs::write(&file, raw(123))?;
    let stop = AtomicBool::new(false);
    transfer::import(&store, &file, &stop, &|_| {})?;
    transfer::import(&store, &file, &stop, &|_| {})?;
    let list = store::list(&store.db()?, &json!({"kind":"all"}))?;
    assert_eq!(list.len(), 1);
    let out = tmp.path().join("export");
    let result = transfer::export(
        &store,
        "eml",
        &[store::n(&list[0], "id")],
        &out,
        &stop,
        &|_| {},
    )?;
    assert_eq!(result["count"], 1);
    let restored = fs::read(fs::read_dir(out)?.next().unwrap()?.path())?;
    assert_eq!(restored, raw(123));
    Ok(())
}

#[test]
#[ignore = "Interaktive IPC-Gegenstelle für den automatisierten Oberflächentest"]
fn ui_test_bridge() -> Result<()> {
    use std::io::{self, BufRead};
    let (_dir, temporary) = profile()?;
    let existing = std::env::var_os("SIONI_QA_PROFILE");
    let profile = if let Some(path) = &existing {
        let root = std::path::Path::new(path);
        if std::env::var_os("SIONI_QA_STARTUP").is_some() { backup::at_start(root)?; }
        store::Store::open(root)?
    } else {
        temporary
    };
    if existing.is_none() {
        let db = profile.db()?;
        let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
        let f=concat!("From: Sioni Redaktion <news@example.test>\r\nTo: leser@example.test\r\nSubject: Wochenprogramm\r\nDate: Tue, 17 Nov 2026 10:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n",
       "<!DOCTYPE html><html><head><style>.story{background-color:#e7edf4} @media(max-width:650px){.outer{width:100%!important}}</style></head><body><table class=\"outer\" align=\"center\" width=\"620\" cellpadding=\"18\"><tr><td class=\"story\" style=\"color:#123456\"><h1>Das Wochenprogramm</h1><img alt=\"Titelbild\" src=\"https://media.example.test/banner.png\" width=\"560\"><p>Diese Nachricht zeigt den gesamten Newsletter.</p><a href=\"https://example.test/ausgabe\">Ausgabe ansehen</a><script>parent.danger=true</script><img src=\"file:///etc/passwd\" onerror=\"parent.danger=true\"></td></tr></table></body></html>");
        mime::store_raw(&profile, &db, f.as_bytes(), inbox, None, None, None)?;
        if std::env::var_os("SIONI_UI_MAILBOX_FIXTURE").is_some() {
            for (id, mail) in [(1, "buero@example.test"), (2, "privat@example.test")] {
                db.execute(
                    "INSERT INTO accounts(id,email,enabled) VALUES(?,?,0)",
                    params![id, mail],
                )?;
                for (name, kind) in store::FOLDERS {
                    store::folder(&db, Some(id), name, kind, None)?;
                }
            }
        }

        crate::folder_navigation::initialize(&db)?;
        if std::env::var_os("SIONI_UI_TREE_FIXTURE").is_some() {
            db.execute("UPDATE accounts SET enabled=1", [])?;
            for owner in [1, 2] {
                let inbox = store::folder(&db, Some(owner), "Posteingang", "inbox", Some("INBOX"))?;
                db.execute(
                    "UPDATE folders SET delimiter=? WHERE id=?",
                    params![if owner == 1 { "." } else { "/" }, inbox],
                )?;
                mime::store_raw(&profile,&db,format!("From: Team <team@example.test>\r\nTo: test@example.test\r\nSubject: Nur Postfach {owner}\r\n\r\nKontogetrennte Mail").as_bytes(),inbox,Some(owner),None,None)?;
            }
            let child = store::folder(
                &db,
                Some(1),
                "INBOX.Projekte",
                "custom",
                Some("INBOX.Projekte"),
            )?;
            db.execute("UPDATE folders SET delimiter='.' WHERE id=?", [child])?;
            let sent = store::folder(&db, Some(1), "Gesendet", "sent", Some("Sent"))?;
            let other = store::folder(&db, Some(1), "Gesendet", "sent", Some("Sent Items"))?;
            assert_ne!(sent, other);
            let draft = store::folder(&db, Some(2), "Entwürfe", "drafts", None)?;
            mime::store_raw(
                &profile,
                &db,
                b"From: privat@example.test\r\nSubject: Privater Entwurf\r\n\r\nText",
                draft,
                Some(2),
                None,
                None,
            )?;
        }

        if std::env::var_os("SIONI_UI_DISPATCH_FIXTURE").is_some() {
            db.execute("UPDATE accounts SET enabled=1 WHERE id=1", [])?;
            store::set(&db, "demo_mode", &json!(true))?;
        }
    }
    let stop = AtomicBool::new(false);
    let isolated=tempfile::tempdir()?;
    let profile=if std::env::var_os("SIONI_TEST_VAULT201").is_some(){crate::vault20::fixture201(&profile,&isolated)?}else{profile};
    println!("\nSIONI_READY");
    std::io::stdout().flush()?;
    for line in io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line?)?;
        let cmd=store::s(&request,"cmd");
        let local_test_secret=|account:&Value| -> Result<String> {
            anyhow::ensure!(store::s(account,"imap_host")=="localhost" && store::s(account,"smtp_host")=="localhost","Lokales Testpostfach erforderlich.");
            Ok("test".into())
        };
        let local_transport=std::env::var_os("SIONI_TEST_CALENDAR_LOCAL").is_some();
        let args=&request["args"];
        let result=if cmd=="account" && std::env::var_os("SIONI_QA_ONBOARDING").is_some()
            && store::s(&args["data"],"imap_host")=="onboarding.invalid"
            && store::s(&args["data"],"smtp_host")=="onboarding.invalid" {
            // Isolate connectivity and Windows DPAPI. Exercise the production account transaction and importer.
            service::commit_verified_account(&profile,&mut profile.db()?,&args["data"],args.get("initialImport"),
                &stop,&|v|println!("SIONI_PROGRESS {v}"),|_,_|Ok(()))
        } else if cmd=="qaRestoreHandoff" {
            backup::ready_to_open(&profile).and_then(|manifest| {
                backup::install_verified(&profile.root, &manifest)?;
                Ok(json!(true))
            })
        } else if cmd=="desktopViewChanged" {
            // The native host persists the workspace view outside the SQLite service.
            Ok(Value::Null)
        } else if cmd=="shareTick" && local_transport {
            crate::calendar_transport::tick_with_credentials(&profile,&request["args"],&stop,local_test_secret)
        } else if cmd=="dispatchMail" && local_transport {
            crate::outbox::dispatch_with_credentials(&profile,local_test_secret)
        } else {service::run(
            &profile,
            store::s(&request, "cmd"),
            &request["args"],
            &stop,
            &|event| { if std::env::var_os("SIONI_QA_PROGRESS").is_some() { println!("SIONI_PROGRESS {event}"); } },
        )};
        let response=match result {
            Ok(v) => json!({"value":v}),
            Err(e) => json!({"error":format!("{e:#}")}),
        };
        println!("SIONI_REPLY {response}");
        std::io::stdout().flush()?;
    }
    Ok(())
}

#[test]
fn ispdb_uses_encrypted_endpoints_and_provider_username() -> Result<()> {
    let xml = r#"<clientConfig><emailProvider><incomingServer type="pop3"><hostname>pop.example.test</hostname></incomingServer><incomingServer type="imap"><hostname>imap.example.test</hostname><port>143</port><socketType>plain</socketType></incomingServer><incomingServer type="imap"><hostname>imap.example.test</hostname><port>993</port><socketType>SSL</socketType><username>%EMAILLOCALPART%</username></incomingServer><outgoingServer type="smtp"><hostname>smtp.example.test</hostname><port>587</port><socketType>STARTTLS</socketType></outgoingServer></emailProvider></clientConfig>"#;
    let mut a = json!({});
    network::apply_ispdb(&mut a, xml, "mail@example.test")?;
    assert_eq!(a["username"], "mail");
    assert_eq!(a["imap_port"], 993);
    assert_eq!(a["smtp_security"], "starttls");
    Ok(())
}

#[test]
fn calendar_recurrence_overrides_timezones_and_contact_extras_survive_export() -> Result<()> {
    let (_dir, profile) = profile()?;
    let db = profile.db()?;
    let out = tempfile::tempdir()?;
    let stop = AtomicBool::new(false);
    let calendar="BEGIN:VCALENDAR\r\nBEGIN:VTIMEZONE\r\nTZID:Europe/Berlin\r\nEND:VTIMEZONE\r\nBEGIN:VEVENT\r\nUID:serie@example.test\r\nDTSTART;TZID=Europe/Berlin:20261117T180000\r\nSUMMARY:A\r\nRRULE:FREQ=WEEKLY\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nUID:serie@example.test\r\nRECURRENCE-ID;TZID=Europe/Berlin:20261124T180000\r\nDTSTART;TZID=Europe/Berlin:20261124T190000\r\nSUMMARY:B\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nEND:VALARM\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
    transfer::import_cards(&db, calendar)?;
    transfer::import_cards(&db, calendar)?;
    assert_eq!(
        db.query_row("SELECT COUNT(*) FROM events", [], |r| r.get::<_, i64>(0))?,
        2
    );
    db.execute("UPDATE events SET title='Verschoben' WHERE title='B'", [])?;
    let path = out.path().join("termine.ics");
    transfer::export(&profile, "ics", &[], &path, &stop, &|_| {})?;
    let data = fs::read_to_string(path)?;
    for required in [
        "BEGIN:VTIMEZONE",
        "RECURRENCE-ID;TZID=Europe/Berlin:20261124T180000",
        "DTSTART;TZID=Europe/Berlin:20261124T190000",
        "BEGIN:VALARM",
        "RRULE:FREQ=WEEKLY",
        "SUMMARY:Verschoben",
    ] {
        assert!(data.contains(required), "missing {required}");
    }
    let card="BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Leser\r\nEMAIL;TYPE=HOME:a@example.test\r\nEMAIL;TYPE=WORK:b@example.test\r\nBDAY:20000101\r\nEND:VCARD\r\n";
    transfer::import_cards(&db, card)?;
    let path = out.path().join("personen.vcf");
    transfer::export(&profile, "vcf", &[], &path, &stop, &|_| {})?;
    let text = fs::read_to_string(path)?;
    assert!(text.contains("EMAIL;TYPE=WORK:b@example.test") && text.contains("BDAY:20000101"));
    Ok(())
}
#[test]
fn image_transport_reads_a_raster_and_rejects_a_redirect_to_loopback() -> Result<()> {
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::time::Duration;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let peer = listener.local_addr()?;
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        for attempt in 0..2 {
            let (mut sock, _) = listener.accept()?;
            sock.set_read_timeout(Some(Duration::from_secs(3)))?;
            let mut reader = BufReader::new(sock.try_clone()?);
            let mut line = String::new();
            reader.read_line(&mut line)?;
            assert!(line.starts_with("GET /tile.png "));
            loop {
                line.clear();
                if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                    break;
                }
            }
            if attempt == 0 {
                let bytes = include_bytes!("../assets/logo.png");
                write!(sock,"HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len())?;
                sock.write_all(bytes)?;
            } else {
                sock.write_all(b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1/private\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
            }
        }
        Ok(())
    });
    // Only the test DNS maps the synthetic host to this local fixture.
    let agent = ureq::AgentBuilder::new()
        .resolver(move |_: &str| Ok(vec![peer]))
        .redirects(0)
        .timeout(Duration::from_secs(4))
        .build();
    let image = images::download(&agent, "http://media.example.test/tile.png")?;
    assert!(images::data_image(&image)
        .unwrap()
        .starts_with("data:image/png;base64,"));
    assert!(images::download(&agent, "http://media.example.test/tile.png").is_err());
    assert!(images::download(&agent, "file:///tmp/read").is_err());
    server.join().expect("Bildserver")?;
    Ok(())
}

#[test]
fn complete_original_header_keeps_folding_duplicates_markup_and_large_fields() -> Result<()> {
    let (_dir, p) = profile()?;
    let db = p.db()?;
    let inbox = store::folder(&db,None,"Posteingang","inbox",None)?;
    let header = format!("From: s@example.test\r\nReceived: first\r\nReceived: second\r\nX-Long: {}\r\n\tcontinued <button>text</button>\r\nSubject: =?UTF-8?Q?Gr=C3=BC=C3=9Fe?=\r\n", "x".repeat(70112));
    let raw = format!("{header}\r\nBODY_MUST_BE_ABSENT\r\n");
    let id = mime::store_raw(&p,&db,raw.as_bytes(),inbox,None,None,None)?;
    let stop = AtomicBool::new(false);
    assert_eq!(mime::original_headers(&p,&db,id,&stop)?, header);
    mime::cache_complete_header(&db,id,&raw.as_bytes()[..16000])?;
    assert_eq!(db.query_row("SELECT count(*) FROM original_message_headers",[],|r|r.get::<_,i64>(0))?,0);
    mime::cache_complete_header(&db,id,raw.as_bytes())?;
    db.execute("UPDATE messages SET raw_path='',body_state='headers' WHERE id=?", [id])?;
    assert_eq!(mime::original_headers(&p,&db,id,&stop)?,header);
    let (mut c,log) = session(70001);
    let bytes = network::fetch_header(&mut c,1,&stop)?;
    assert_eq!(bytes,format!("X-Long: {}\r\nReceived: second\r\n\r\n","a".repeat(70000)).as_bytes());
    assert_eq!(log.borrow().iter().filter(|q|q.contains("BODY.PEEK[HEADER]")).count(),3);
    assert!(!log.borrow().iter().any(|q|q.contains("BODY.PEEK[]")));
    Ok(())
}
#[test]
fn trash_snapshot_scope_retry_server_identities_and_shared_files() -> Result<()> {
    let (_dir, p) = profile()?;
    let db = p.db()?;
    let stop = AtomicBool::new(false);
    let run = |cmd:&str,a:Value|service::run(&p,cmd,&a,&stop,&|_|{});
    for id in [1,2] { db.execute("INSERT INTO accounts(id,email) VALUES(?,?)",params![id,format!("p{id}@example.test")])?; }
    let junk = store::folder(&db,Some(1),"Spam","junk",Some("Junk"))?;
    let other = store::folder(&db,Some(2),"Spam","junk",Some("Junk"))?;
    let local = store::folder(&db,None,"Spam","junk",None)?;
    let inbox = store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
    let trash = store::folder(&db,Some(1),"Papierkorb","trash",Some("Trash"))?;
    let insert = |folder:i64,owner:Option<i64>,uid:i64| -> Result<i64> {
        db.execute("INSERT INTO messages(account_id,folder_id,uid,uidvalidity,unread,subject,source_key) VALUES(?,?,?,'73',?,?,?)",
            params![owner,folder,uid.to_string(),uid%2,format!("Brief {uid}"),format!("mail:{folder}:{uid}")])?;
        Ok(db.last_insert_rowid())
    };
    let mut ids=Vec::new();
    for uid in 1..=225 { ids.push(insert(junk,Some(1),uid)?); }
    let alien=insert(other,Some(2),1)?;
    let offline=insert(local,None,1)?;
    let query=json!({"folder":junk,"account":1,"unread":true});
    assert_eq!(run("selectionIds",query)?.as_array().unwrap().len(),113);
    let mut a=json!({"source":"folder","op":"trash","owner":1,"folder":junk});
    let planned=run("deletionPlan",a.clone())?;
    assert_eq!(planned["count"],225);
    a["ids"]=planned["ids"].clone();
    a["ids"].as_array_mut().unwrap().extend([json!(alien),json!(offline)]);
    let arrived=insert(junk,Some(1),500)?;
    db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![inbox,ids[1]])?;
    assert_eq!(run("applyDeletion",a.clone())?["count"],224);
    assert_eq!(run("applyDeletion",a)?["count"],0);
    for (id,f) in [(alien,other),(offline,local),(arrived,junk),(ids[1],inbox)] {
        assert_eq!(db.query_row("SELECT folder_id FROM messages WHERE id=?",[id],|r|r.get::<_,i64>(0))?, f);
    }
    let raw="From: p@example.test\r\nSubject: Shared\r\n\r\nGleicher Inhalt";
    let saved=mime::store_raw(&p,&db,raw.as_bytes(),inbox,Some(1),None,None)?;
    let shared:String=db.query_row("SELECT raw_path FROM messages WHERE id=?",[saved],|r|r.get(0))?;
    db.execute("UPDATE messages SET raw_path=? WHERE id=?",params![shared,ids[0]])?;
    let mut purge=json!({"source":"folder","op":"purge","owner":1,"folder":0});
    purge["ids"]=run("deletionPlan",purge.clone())?["ids"].clone();
    assert!(run("applyDeletion",json!({"source":"folder","op":"purge","owner":1,"folder":0})).is_err());
    let late_trash=insert(trash,Some(1),600)?;
    assert_eq!(run("applyDeletion",purge.clone())?["count"],224);
    assert_eq!(run("applyDeletion",purge)?["count"],0);
    assert!(p.local_file(&shared,"raw")?.is_file());
    assert_eq!(db.query_row("SELECT folder_id FROM messages WHERE id=?",[late_trash],|r|r.get::<_,i64>(0))?,trash);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE source_folder_id=? AND operation='delete'",[junk],|r|r.get::<_,i64>(0))?,224);
    let (mut conn,log)=session(225);
    network::flush(&db,&mut conn,1,&stop,&mut Vec::new(),None)?;
    let log=log.borrow();
    assert_eq!(log.iter().filter(|q|q.contains("UID EXPUNGE")).count(),2);
    assert!(!log.iter().any(|q|q.ends_with(" EXPUNGE")));
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    let local_trash=store::folder(&db,None,"Papierkorb","trash",None)?;
    let second_trash=store::folder(&db,Some(2),"Trash","trash",Some("Trash"))?;
    insert(local_trash,None,900)?;
    insert(second_trash,Some(2),901)?;
    let options=crate::desktop_settings::Options {empty_trash_on_exit:true, ..Default::default()};
    crate::deletion::clean_on_exit(&p,&options)?;
    crate::deletion::clean_on_exit(&p,&options)?;
    let ids_left=|fid:i64| db.query_row("SELECT count(*) FROM messages WHERE folder_id=?",[fid],|r|r.get::<_,i64>(0));
    for fid in [trash,local_trash,second_trash] { assert_eq!(ids_left(fid)?,0); }
    for fid in [inbox,local,other,junk] { assert!(ids_left(fid)?>0); }
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE operation='delete'",[],|r|r.get::<_,i64>(0))?,2);
    let old_options=crate::desktop_settings::Options::from_value(&json!({"close_mode":"minimize"}))?;
    assert!(old_options.remember_reader && old_options.remember_composer && !old_options.empty_trash_on_exit);
    Ok(())
}


#[test]
fn exit_cleanup_only_purges_current_spam_folders_and_preserves_remote_identity() -> Result<()> {
    use crate::desktop_settings::{Options, SpamCleanup};
    let (_dir,p)=profile()?;
    let db=p.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'first@example.test','imap'),(2,'second@example.test','pop3')",[])?;
    let junk=store::folder(&db,Some(1),"Spam","junk",Some("Junk"))?;
    let second=store::folder(&db,Some(1),"Werbemüll","junk",Some("Quarantine"))?;
    let pop=store::folder(&db,Some(2),"Unerwünscht","junk",None)?;
    let local=store::folder(&db,None,"Spam","junk",None)?;
    let custom=store::folder(&db,None,"Spam-Recherche","custom",None)?;
    let reclassified=store::folder(&db,Some(1),"Andere","junk",Some("Other"))?;
    let inbox=store::folder(&db,Some(1),"Eingang","inbox",Some("INBOX"))?;
    let trash=store::folder(&db,Some(1),"Papierkorb","trash",Some("Trash"))?;
    let add=|folder,account:Option<i64>,uid:Option<&str>,key:&str| -> Result<i64>{
        db.execute("INSERT INTO messages(account_id,folder_id,uid,uidvalidity,source_key) VALUES(?,?,?,'37',?)",params![account,folder,uid,key])?;
        Ok(db.last_insert_rowid())
    };
    let a=add(junk,Some(1),Some("19"),"selected-remote")?;
    let b=add(second,Some(1),Some("20"),"second-remote")?;
    let c=add(pop,Some(2),None,"pop:2:once")?;
    db.execute("INSERT INTO pop_downloads(account,uidl,message_id) VALUES(2,'once',?)",[c])?;
    let d=add(local,None,None,"selected-local")?;
    let e=add(custom,None,None,"ordinary")?;
    let f=add(reclassified,Some(1),None,"reclassified")?;
    let g=add(trash,Some(1),None,"trash")?;
    let h=add(inbox,Some(1),None,"inbox")?;
    // A just-filed IMAP message still has its UID in its previous server folder.
    db.execute("UPDATE messages SET remote_folder_id=? WHERE id=?",params![inbox,a])?;
    db.execute("UPDATE folders SET kind='custom' WHERE id=?",[reclassified])?;
    let mut prefs=Options::from_value(&json!({"empty_trash_on_exit":false,"close_mode":"minimize"}))?;
    assert_eq!(prefs.spam_cleanup,SpamCleanup::Off);
    assert!(Options::from_value(&json!({"spam_cleanup":"unknown"})).is_err());
    assert!(Options::from_value(&json!({"spam_folder_ids":[-1]})).is_err());
    let exists=|id:i64|db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)",[id],|r|r.get::<_,bool>(0));
    crate::deletion::clean_on_exit(&p,&prefs)?;
    prefs.spam_cleanup=SpamCleanup::Selected;
    crate::deletion::clean_on_exit(&p,&prefs)?;
    for id in [a,b,c,d,e,f,g,h] { assert!(exists(id)?); }
    assert!(store::action(&db,a,"purge",&Value::Null).is_err());
    prefs.spam_folder_ids=vec![junk,local,custom,reclassified,trash,999999];
    crate::deletion::clean_on_exit(&p,&prefs)?;
    crate::deletion::clean_on_exit(&p,&prefs)?;
    for id in [a,d] { assert!(!exists(id)?); }
    for id in [b,c,e,f,g,h] { assert!(exists(id)?); }
    assert_eq!(db.query_row("SELECT source_folder_id FROM remote_operations WHERE operation='delete' AND uid='19'",[],|r|r.get::<_,i64>(0))?,inbox);
    // All dynamically includes folders created after setting the preference.
    prefs.spam_cleanup=SpamCleanup::All;
    let newer=store::folder(&db,Some(1),"Neuer Spam","junk",Some("NewJunk"))?;
    let new_mail=add(newer,Some(1),Some("9"),"new-spam")?;
    crate::deletion::clean_on_exit(&p,&prefs)?;
    for id in [b,c,new_mail] { assert!(!exists(id)?); }
    for id in [e,f,g,h] { assert!(exists(id)?); }
    assert_eq!(db.query_row("SELECT count(*) FROM pop_downloads WHERE account=2 AND uidl='once' AND message_id IS NULL",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE operation='delete'",[],|r|r.get::<_,i64>(0))?,3);
    assert_eq!(db.query_row("SELECT kind FROM folders WHERE id=?",[junk],|r|r.get::<_,String>(0))?,"junk");
    prefs.empty_trash_on_exit=true;
    crate::deletion::clean_on_exit(&p,&prefs)?;
    assert!(!exists(g)? && exists(h)? && exists(e)? && exists(f)?);
    Ok(())
}

#[test]
fn read_status_legacy_mailbox_and_automation_are_reported_without_side_effects() -> Result<()> {
    let (_directory, profile) = profile()?;
    let db = profile.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'business@example.test'),(2,'private@example.test')", [])?;
    let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    let local = store::folder(&db, None, "Familie/Termine", "custom", None)?;
    db.execute("INSERT INTO messages(account_id,folder_id,uid,uidvalidity,source_key,recipient,body_state)
        VALUES(1,?,'17','2','legacy','alias@example.test','headers')",[inbox])?;
    let mid = db.last_insert_rowid();
    let stop = AtomicBool::new(false);
    let run = |cmd, args| service::run(&profile, cmd, &args, &stop, &|_| {});
    let status = || run("readStatus",json!({"id":mid}));
    let old = status()?;
    assert_eq!(old["mailbox"],"business@example.test");
    assert_eq!(old["folder"],"Posteingang");
    assert_eq!(old["unread"],1);
    assert!(old["read_origin"].is_null() && old["read_origin_at"].is_null());
    assert_eq!(status()?,old);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(run("markFolderRead",json!({"id":inbox,"account_id":1}))?["count"],0);
    assert_eq!(status()?,old);
    let rule=json!({"actions":[{"type":"mark_read"},{"type":"category","value":"Behalten"}]});
    crate::rules::apply(&db,&json!({"id":mid}),&rule)?;
    assert_eq!(status()?,old);
    assert_eq!(store::message(&db,mid)?["category"],"Behalten");
    db.execute("UPDATE messages SET body_state='full' WHERE id=?",[mid])?;
    assert_eq!(run("markDisplayedRead",json!({"id":mid,"view":"reader","revision":0}))?,true);
    let step=run("saveQuickStep",json!({"data":{"name":"Ungelesen ablegen","actions":{"read":false}}}))?;
    run("applyQuickStep",json!({"id":step,"ids":[mid]}))?;
    assert_eq!(status()?["read_origin"],"quick_step");
    crate::rules::apply(&db,&json!({"id":mid}),&rule)?;
    assert_eq!(status()?["unread"],1);
    assert_eq!(run("markFolderRead",json!({"id":inbox,"account_id":1}))?["count"],1);
    assert_eq!(status()?["read_origin"],"folder_action");
    run("action",json!({"ids":[mid],"op":"read","value":false}))?;
    let manual = status()?;
    assert_eq!(manual["read_origin"],"manual");
    assert!(manual["read_origin_at"].as_i64().unwrap() > 0);
    db.execute("UPDATE messages SET read_origin_at=1234 WHERE id=?",[mid])?;
    run("action",json!({"ids":[mid],"op":"read","value":false}))?;
    assert_eq!(status()?["read_origin_at"],1234);
    assert_eq!(store::read_status(&Store::open(&profile.root)?.db()?,mid)?,status()?);
    db.execute("INSERT INTO messages(folder_id,source_key) VALUES(?,'local-legacy')",[local])?;
    let details = store::read_status(&db,db.last_insert_rowid())?;
    assert!(details["mailbox"].is_null());
    assert_eq!(details["folder"],"Familie/Termine");
    Ok(())
}

#[test]
fn read_status_import_duplicates_and_pop_delivery_keep_the_current_source() -> Result<()> {
    let (_directory, profile) = profile()?;
    let db = profile.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'private@example.test','pop3')",[])?;
    let folder = store::folder(&db,Some(1),"NASA","custom",None)?;
    let opts = mime::ImportMetadata {publish:None, policy:mime::DuplicatePolicy::Skip, flags:(Some(false),None), opened_at:None, read_by_selection:false, favorite:None, date:None, category:None};
    assert_eq!(mime::import_raw(&profile,&db,&raw(1),folder,None,&opts)?,mime::MailWrite::Added);
    let mid = db.query_row("SELECT id FROM messages WHERE folder_id=?",[folder],|r|r.get::<_,i64>(0))?;
    let check = || store::read_status(&db,mid);
    assert_eq!(check()?["read_origin"],"import");
    assert_eq!(check()?["unread"],0);
    store::action(&db,mid,"read",&json!(false))?;
    db.execute("UPDATE messages SET read_origin_at=100 WHERE id=?",[mid])?;
    let reference = check()?;
    for policy in [mime::DuplicatePolicy::Skip,mime::DuplicatePolicy::Replace] {
        let options = mime::ImportMetadata {policy,..opts};
        mime::import_raw(&profile,&db,&raw(1),folder,None,&options)?;
        assert_eq!(check()?,reference);
    }
    crate::pop_import_tests::sync(&profile,1,"copy",&header(1))?;
    assert_eq!(check()?,reference);
    crate::pop_import_tests::sync(&profile,1,"new",&header(2))?;
    let received = db.query_row("SELECT message_id FROM pop_downloads WHERE uidl='new'",[],|r|r.get::<_,i64>(0))?;
    assert_eq!(store::read_status(&db,received)?["read_origin"],"pop3");
    Ok(())
}

#[test]
fn read_status_all_imap_accounts_keep_first_and_later_arrivals_unread_through_restart() -> Result<()> {
    let (directory, profile) = profile()?;
    let db = profile.db()?;
    let a = seed_account(&db)?["id"].as_i64().unwrap();
    db.execute("INSERT INTO accounts(email) VALUES('second@example.test')", [])?;
    let b = db.last_insert_rowid();
    let stop = AtomicBool::new(false);
    let sync = |profile: &Store, owner, count, flags: &[(u32, &'static str)]| -> Result<Vec<String>> {
        let (wire, history) = flagged_session(count, flags);
        let result = network::sync_session(profile, &store::account(&db, owner)?, wire, &stop, &|_| {})?;
        assert_eq!(result["issues"], json!([]));
        let sent = history.borrow().clone();
        Ok(sent)
    };
    let status = |owner, uid| store::one(&db,
        "SELECT id, unread, read_origin, hold_unread, starred, read_revision FROM messages WHERE account_id=? AND uid=?",
        params![owner,uid]);
    service::run(&profile, "setImapReadMode", &json!({"id":b,"mode":"sync"}), &stop, &|_| {})?;
    for owner in [a,b] {
        sync(&profile, owner, 2, &[(1,r"\Seen")])?;
        assert_eq!(status(owner,"1")?["unread"],1); // First sync, even with server Seen.
        assert_eq!(status(owner,"2")?["unread"],1);
    }
    let flags = [(1,r"\Seen"),(2,r"\Seen"),(3,r"\Seen \Flagged")];
    let restarted = Store::open(directory.path())?;
    for active in [&profile,&restarted] {
        for owner in [a,b] {
            let commands = sync(active, owner, 3, &flags)?;
            assert!(commands.iter().all(|cmd|!cmd.contains("STORE")));
            assert_eq!(status(owner,"1")?["unread"],1);
            assert_eq!(status(owner,"2")?["unread"],1);
            assert_eq!(status(owner,"3")?["unread"],1);
            assert_eq!(status(owner,"3")?["starred"],1);
        }
    }
    let newest = status(a,"3")?;
    assert_eq!(newest["read_origin"],"imap_arrival");
    assert_eq!(newest["hold_unread"],1);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    db.execute("UPDATE messages SET body_state='full' WHERE id=?", [newest["id"].as_i64().unwrap()])?;
    assert_eq!(service::run(&profile,"markDisplayedRead",&json!({"id":newest["id"],"view":"reader","revision":newest["read_revision"]}),&stop,&|_|{})?,true);
    let sent=sync(&profile,a,3,&flags)?;
    assert!(sent.iter().any(|cmd|cmd.contains("STORE") && cmd.contains(r"\Seen")));
    assert_eq!(status(a,"3")?["read_origin"],"reader");
    assert_eq!(status(a,"3")?["unread"],0);
    assert_eq!(status(a,"3")?["hold_unread"],0);
    assert_eq!(status(a,"2")?["unread"],1);
    Ok(())
}

#[test]
fn read_status_recovery_requires_current_server_origin_selected_mailbox_and_revision() -> Result<()> {
    let (_directory, profile) = profile()?;
    let mut db = profile.db()?;
    let a = seed_account(&db)?["id"].as_i64().unwrap();
    db.execute("INSERT INTO accounts(email) VALUES('other@example.test')", [])?;
    let b = db.last_insert_rowid();
    let inbox = store::folder(&db,Some(a),"Posteingang","inbox",Some("INBOX"))?;
    let other = store::folder(&db,Some(b),"Posteingang","inbox",Some("INBOX"))?;
    let sent = store::folder(&db,Some(a),"Gesendet","sent",Some("Sent"))?;
    for (i,(owner,fid,source,age)) in [(a,inbox,"imap",0),(a,inbox,"imap",0),(a,inbox,"imap",0),
        (a,inbox,"manual",0),(a,inbox,"imap",-172800),(b,other,"imap",0),(a,sent,"imap",0)].into_iter().enumerate() {
        db.execute("INSERT INTO messages(id,account_id,folder_id,source_key,unread,read_origin,read_origin_at)
            VALUES(?1,?2,?3,?1,0,?4,unixepoch()+?5)",params![i as i64+1,owner,fid,source,age])?;
    }
    let candidates=store::recent_server_reads(&db,a,&json!({}))?;
    assert_eq!(candidates.len(),3);
    assert_eq!(store::recent_server_reads(&db,a,&json!({"days":7}))?.len(),4);
    let first=&candidates[0];
    assert_eq!(store::recent_server_reads(&db,a,&json!({"after":{"at":first["read_origin_at"],"id":first["id"]}}))?.len(),2);
    let selection = json!(candidates);
    db.execute("UPDATE messages SET read_revision=read_revision+1 WHERE id=2",[])?;
    db.execute("UPDATE messages SET folder_id=? WHERE id=3",[sent])?;
    assert_eq!(store::restore_server_reads(&mut db,b,&selection)?,0);
    assert_eq!(store::restore_server_reads(&mut db,a,&selection)?,1);
    assert_eq!(store::restore_server_reads(&mut db,a,&selection)?,0);
    assert_eq!(store::read_status(&db,1)?["read_origin"],"read_correction");
    assert_eq!(db.query_row("SELECT sum(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}

#[test]
fn read_status_background_headers_body_rules_and_restarts_are_isolated_across_imap_and_pop3() -> Result<()> {
    let (dir,profile)=profile()?;
    let db=profile.db()?;
    let stop=AtomicBool::new(false);
    store::set(&db,"offline_bodies",&json!(true))?;
    crate::organizer::save(&db,"rules",&json!({
        "name":"Filter nach Nachrichtentext","enabled":true,"owner":-1,
        "conditions":[{"field":"body","operator":"not_contains","value":"Ausgeschlossener Text"}],
        "actions":[{"type":"mark_read"},{"type":"category","value":"Text geprüft"}]
    }))?;
    let mut owners=Vec::new();
    for (index,protocol) in ["imap","pop3","imap","pop3"].into_iter().enumerate() {
        let address=format!("konto{index}@example.test");
        let mut data=json!({"email":address,"name":address,"username":address,"protocol":protocol,
            "imap_host":"incoming.example.test","imap_port":993,"imap_security":"ssl",
            "smtp_host":"outgoing.example.test","smtp_port":587,"smtp_security":"starttls",
            "auth_type":"password","enabled":1});
        if protocol=="pop3"{data["imap_port"]=995.into();}
        let owner=store::save_account(&db,&data)?;
        owners.push((owner,protocol));
        let live=Store::open(dir.path())?;
        if protocol=="imap" {
            let (wire,history)=folder_session(1,&[(1,r"\Seen")],&["INBOX","News"],73);
            let result=network::sync_session(&live,&store::account(&db,owner)?,wire,&stop,&|_|{})?;
            assert_eq!(result["issues"],json!([]));
            assert!(history.borrow().iter().any(|cmd|cmd.contains("BODY.PEEK[]")));
            assert!(history.borrow().iter().all(|cmd|!cmd.contains("STORE")));
        } else {
            assert!(crate::pop_import_tests::receive_full(&live,owner,"same-uid",true)?.contains("RETR 1"));
        }
        let mails=store::rows(&db,"SELECT m.* ,f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id=?",[owner])?;
        assert_eq!(mails.len(),if protocol=="imap"{2}else{1});
        for m in mails {
            assert_eq!(m["body_state"],"full");
            assert_eq!(m["unread"],1);
            assert!(m["opened_at"].is_null());
            if m["kind"]=="inbox" {assert_eq!(m["category"],"Text geprüft","Konto {index} {protocol}, Queue {}, Regel getroffen {}",m["rule_queue"],m["rule_hit"]);}
        }
    }
    // The IMAP UIDs repeat across accounts and folders, as do the POP3 UIDLs and Message-IDs.
    let inboxes=store::rows(&db,"SELECT m.id,m.account_id FROM messages m JOIN folders f ON f.id=m.folder_id WHERE f.kind='inbox' ORDER BY m.account_id",[])?;
    assert_eq!(inboxes.len(),4);
    let id=store::n(&inboxes[0],"id");
    assert_eq!(service::run(&profile,"markDisplayedRead",&json!({"id":id,"view":"preview","revision":0}),&stop,&|_|{})?,false);
    assert_eq!(service::run(&profile,"markDisplayedRead",&json!({"id":id,"view":"reader","revision":0}),&stop,&|_|{})?,true);
    let restart=Store::open(dir.path())?;
    for (owner,protocol) in owners {
        if protocol=="imap" {
            let (wire,history)=folder_session(1,&[(1,r"\Seen \Flagged")],&["INBOX","News"],73);
            let result=network::sync_session(&restart,&store::account(&db,owner)?,wire,&stop,&|_|{})?;
            assert_eq!(result["issues"],json!([]));
            assert_eq!(history.borrow().iter().filter(|c|c.contains("STORE") && c.contains(r"\Seen")).count(),usize::from(owner==store::n(&inboxes[0],"account_id")));
        } else {
            let sent=crate::pop_import_tests::receive_full(&restart,owner,"same-uid",false)?;
            assert!(!sent.contains("TOP") && !sent.contains("RETR"));
        }
    }
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE unread=0 AND opened_at IS NOT NULL AND id=?",[id],|r|r.get::<_,usize>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE unread=1 AND opened_at IS NULL",[],|r|r.get::<_,usize>(0))?,5);
    Ok(())
}

#[test]
fn read_status_new_imap_folder_identity_never_adopts_seen_in_received_folders() -> Result<()> {
    let (_directory,profile)=profile()?;
    let db=profile.db()?;
    let account=seed_account(&db)?;
    let stop=AtomicBool::new(false);
    for validity in [73,91] {
        let (wire,history)=folder_session(1,&[(1,r"\Seen \Flagged")],&["INBOX","News","Spam","Sent"],validity);
        let result=network::sync_session(&profile,&account,wire,&stop,&|_|{})?;
        assert_eq!(result["issues"],json!([]));
        assert!(history.borrow().iter().all(|cmd|!cmd.contains("STORE")));
        let rows=store::rows(&db,"SELECT f.kind,m.unread,m.starred,m.opened_at FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.uidvalidity=?",[validity.to_string()])?;
        assert_eq!(rows.len(),4);
        for row in rows {
            assert_eq!(row["starred"],1);
            assert_eq!(row["unread"],i64::from(row["kind"]!="sent"));
            assert!(row["opened_at"].is_null());
        }
    }
    Ok(())
}

#[test]
fn read_status_follows_the_message_when_a_rule_moves_it_before_marking() -> Result<()> {
    let (_dir,profile)=profile()?;
    let mut db=profile.db()?;
    let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
    let sent=store::folder(&db,None,"Gesendet","sent",None)?;
    let mid=mime::store_raw(&profile,&db,&raw(8),inbox,None,None,None)?;
    let actions=json!({"actions":[{"type":"move","value":sent},{"type":"mark_read"},{"type":"category","value":"Abgelegt"}]});
    crate::rules::apply(&db,&json!({"id":mid}),&actions)?;
    let mail=store::message(&db,mid)?;
    assert_eq!(mail["folder_id"],sent);
    assert_eq!(mail["category"],"Abgelegt");
    assert_eq!(mail["unread"],1);
    assert!(mail["opened_at"].is_null());
    let stop=AtomicBool::new(false);
    let selection=json!({"id":sent,"account_id":0});
    assert!(crate::mailboxes::mark_read(&db,&selection,&stop)?.is_empty());
    assert_eq!(service::run(&profile,"action",&json!({"ids":[mid],"op":"read","value":true}),&stop,&|_|{})?["unopened"],1);
    assert!(store::record_open(&mut db,mid,0,"reader")?);
    assert_eq!(store::message(&db,mid)?["unread"],0);
    Ok(())
}

#[test]
fn desktop_arrivals_only_include_new_inbox_mail_across_polls_and_live_protocols() -> Result<()> {
    let (root,first)=profile()?;
    let db=first.db()?;
    let account=|email:&str,protocol:&str|store::save_account(&db,&json!({"email":email,"name":"Post","protocol":protocol,
        "imap_host":"incoming.example.test","imap_port":993,"username":email,"imap_security":"ssl",
        "smtp_host":"outgoing.example.test","smtp_port":587,"smtp_security":"starttls","auth_type":"password","enabled":1}));
    let imap=account("imap@example.test","imap")?;
    let pop=account("pop@example.test","pop3")?;
    let poll=|total,valid|->Result<Value>{
        let (wire,_)=folder_session(total,&[],&["INBOX","Archiv","Junk"],valid);
        let result=network::sync_session(&Store::open(root.path())?,&store::account(&db,imap)?,wire,&AtomicBool::new(false),&|_|{})?;
        assert_eq!(result["issues"],json!([]));
        Ok(result["arrivals"].clone())
    };
    assert_eq!(poll(1,73)?["count"],0);
    let next=poll(3,73)?;
    assert_eq!(next["count"],2);
    assert_eq!(next["ids"].as_array().unwrap().len(),2);
    assert_eq!(next["sender"],"Testpost");
    assert!(next["subject"].as_str().unwrap().starts_with("Rundbrief "));
    assert_eq!(poll(3,73)?["count"],0);
    assert_eq!(poll(3,74)?["count"],0);
    assert_eq!(poll(4,74)?["count"],1);
    let pop_poll=|uid:&str,n:u32|->Result<Value>{
        Ok(crate::pop_import_tests::sync(&Store::open(root.path())?,pop,uid,&header(n))?.0["arrivals"].clone())
    };
    assert_eq!(pop_poll("original",81)?["count"],0);
    let next_pop=pop_poll("further",82)?;
    assert_eq!(next_pop["count"],1); assert_eq!(next_pop["subject"],"Rundbrief 82");
    assert_eq!(pop_poll("further",82)?["count"],0);
    let mut combined:crate::desktop_settings::Arrival=serde_json::from_value(next)?;
    combined.merge(serde_json::from_value(next_pop)?);assert_eq!(combined.count,3);
    let id=db.query_row("SELECT id FROM messages WHERE account_id=? AND subject='Rundbrief 82'",[pop],|r|r.get::<_,i64>(0))?;
    assert!(combined.ids.contains(&id));
    assert_eq!(combined.ids.len(),3);
    let same=crate::desktop_settings::Arrival::from_messages(&db,&[id,id])?;
    assert_eq!(same.ids,vec![id]);
    combined.merge(same);
    assert_eq!(combined.count,3);
    let one=json!({"kind":"arrivals","arrival_ids":[id],"threads":true});
    assert_eq!(store::list(&db,&one)?[0]["id"],id);
    assert!(store::list(&db,&json!({"kind":"arrivals","arrival_ids":[]}))?.is_empty());
    store::action(&db,id,"junk",&Value::Null)?;
    assert_eq!(crate::desktop_settings::Arrival::from_messages(&db,&[id])?.count,0);
    assert!(store::list(&db,&one)?.is_empty());
    Ok(())
}


#[test]
fn selection_read_covers_all_matches_and_preserves_open_history() -> Result<()> {
    let (_root,store)=profile()?;
    let mut db=store.db()?;
    let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
    let tx=db.transaction()?;
    {
        let mut insert=tx.prepare("INSERT INTO messages(folder_id,source_key,unread) VALUES(?,?,?)")?;
        for i in 1..=19266 {
            insert.execute(params![inbox,format!("select-{i}"),i<=181 || i==19266])?;
        }
    }
    tx.commit()?;
    let args=json!({"ids":(1..=19265).collect::<Vec<_>>()});
    let stop=AtomicBool::new(false);
    let mark=||service::run(&store,"markSelectionRead",&args,&stop,&|_|{});
    assert_eq!(mark()?["count"],181);
    assert_eq!(mark()?["count"],0);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE opened_at IS NOT NULL",[],|r|r.get::<_,usize>(0))?,0);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE unread=1 AND source_key='select-19266'",[],|r|r.get::<_,usize>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE read_origin='selection'",[],|r|r.get::<_,usize>(0))?,181);
    Ok(())
}

#[test]
fn selection_read_respects_each_imap_accounts_server_preference() -> Result<()> {
    let (_root,store)=profile()?;
    let db=store.db()?;
    let a=seed_account(&db)?["id"].as_i64().unwrap();
    db.execute("INSERT INTO accounts(email,local_read_status) VALUES('private@example.test',1)",[])?;
    let b=db.last_insert_rowid();
    let stop=AtomicBool::new(false);
    for id in [a,b] {
        let (wire,_)=flagged_session(1,&[(1,r"\Seen")]);
        network::sync_session(&store,&store::account(&db,id)?,wire,&stop,&|_|{})?;
    }
    let ids=store::rows(&db,"SELECT id FROM messages WHERE unread=1",[])?.into_iter().map(|v|v["id"].clone()).collect::<Vec<_>>();
    assert_eq!(ids.len(),2);
    assert_eq!(service::run(&store,"markSelectionRead",&json!({"ids":ids}),&stop,&|_|{})?["count"],2);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE account_id=? AND operation='flag_unread' AND json_extract(payload,'$.value')=0",[a],|r|r.get::<_,usize>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE account_id=?",[b],|r|r.get::<_,usize>(0))?,0);
    Ok(())
}

fn offline_account(email:&str) -> Value {
    let mut config=network::discovery(email,"");
    config["imap_host"]="imap.example.test".into();
    config["smtp_host"]="smtp.example.test".into();
    config
}

#[test]
fn onboarding_keeps_mail_locally_and_recovers_from_import_failure() -> Result<()> {
    let (_root,store)=profile()?;
    let mut db=store.db()?;
    let dir=tempfile::tempdir()?;
    let path=dir.path().join("Test.emlx");
    let raw=raw(231);
    let mut file=format!("{}\n",raw.len()).into_bytes();
    file.extend_from_slice(&raw);
    file.extend_from_slice(b"\n<plist><dict><key>flags</key><integer>1</integer></dict></plist>");
    fs::write(&path,file)?;
    let stop=AtomicBool::new(false);
    let events=RefCell::new(Vec::new());
    let mut config=offline_account("new@example.test");
    config["enabled"]=false.into();
    let args=json!({"path":path,"archive":"Test","duplicatePolicy":"skip"});
    let first=service::commit_verified_account(&store,&mut db,&config,Some(&args),&stop,&|e|events.borrow_mut().push(e),|_,_|Ok(()))?;
    let new=store::n(&first,"id");
    assert_eq!(first["initialImportResult"]["count"],1,"{first}");
    assert_eq!(events.borrow()[0]["accountSaved"],new);
    let m=store::one(&db,"SELECT account_id,raw_path,unread,opened_at FROM messages WHERE subject='Rundbrief 231'",[])?;
    assert_eq!(m["account_id"],new);
    assert_eq!(m["unread"],0);
    assert!(m["opened_at"].is_null());
    assert_eq!(fs::read(store.root.join(store::s(&m,"raw_path")))?,raw);
    let mut again=args.clone();
    again["targetAccount"]=new.into();
    assert_eq!(transfer::import_request(&store,&again,&stop,&|_|{})?["duplicates"],1);
    assert!(service::commit_verified_account(&store,&mut db,&config,Some(&args),&stop,&|_|{},|_,_|Ok(())).is_err());
    config["email"]="second@example.test".into();
    let missing=json!({"path":dir.path().join("missing.eml")});
    let next=service::commit_verified_account(&store,&mut db,&config,Some(&missing),&stop,&|_|{},|_,_|Ok(()))?;
    assert!(next["initialImportError"].is_string() || store::n(&next["initialImportResult"],"issueCount")>0);
    assert_eq!(db.query_row("SELECT count(*) FROM accounts",[],|r|r.get::<_,usize>(0))?,2);
    Ok(())
}


#[test]
fn encrypted_backup_import_preserves_folders_color_and_explicit_read_in_chosen_mailbox() -> Result<()> {
    let (_old,source)=profile()?;
    let mut sdb=source.db()?;
    let selected=seed_account(&sdb)?["id"].as_i64().unwrap();
    let other=store::save_account(&sdb,&offline_account("other@example.test"))?;
    let inbox=store::folder(&sdb,Some(selected),"Posteingang","inbox",Some("INBOX"))?;
    let id=mime::store_raw(&source,&sdb,&raw(876),inbox,Some(selected),None,None)?;
    crate::favorites::change_label(&mut sdb,&json!({"op":"save","name":"Schule","color":"#269c77","ids":[id]}))?;
    store::action_with_read_origin(&sdb,id,"read",&json!(true),"selection")?;
    store::folder(&sdb,Some(selected),"Schule/Archiv/Leer","custom",None)?;
    let other_inbox=store::folder(&sdb,Some(other),"Posteingang","inbox",Some("INBOX"))?;
    mime::store_raw(&source,&sdb,&raw(877),other_inbox,Some(other),None,None)?;
    let files=tempfile::tempdir()?;
    let path=files.path().join("Abbild.sionimail");
    let stop=AtomicBool::new(false);
    backup::backup(&source,&path,"secret-demo",&stop,&|_|{})?;
    let before=fs::read(&path)?;
    let catalogue=|pass:&str|transfer::import_sources_request(&path,pass,&stop);
    assert_eq!(catalogue("")?["needsPassword"],true);
    assert!(catalogue("wrong-demo").is_err());
    assert_eq!(catalogue("secret-demo")?["mailboxes"].as_array().unwrap().len(),3);
    let (_new,target)=profile()?;
    let db=target.db()?;
    let destination=store::save_account(&db,&offline_account("new@example.test"))?;
    let mut opt=json!({"path":path,"archive":"Archiv","mailboxes":[selected.to_string()],"targetAccount":destination,"duplicatePolicy":"skip","backupPassword":"secret-demo"});
    let steps=RefCell::new(Vec::new());
    let first=transfer::import_request(&target,&opt,&stop,&|e|steps.borrow_mut().push(e))?;
    assert_eq!(first["count"],1,"{first}");
    assert!(steps.borrow().iter().any(|v|v["phase"]=="filing" && v["current"]==1 && v["total"]==1));
    assert_eq!(db.query_row("SELECT count(*) FROM accounts",[],|r|r.get::<_,usize>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE subject='Rundbrief 877'",[],|r|r.get::<_,usize>(0))?,0);
    let mail=store::one(&db,"SELECT m.raw_path,m.unread,m.opened_at,m.account_id,l.name,l.color FROM mail_with_favorites m JOIN favorite_labels l ON l.id=m.favorite_id WHERE subject='Rundbrief 876'",[])?;
    assert_eq!(fs::read(target.root.join(store::s(&mail,"raw_path")))?,raw(876));
    assert_eq!((mail["name"].as_str(),mail["color"].as_str()),(Some("Schule"),Some("#269c77")));
    assert_eq!((&mail["account_id"],&mail["unread"],&mail["opened_at"]),(&json!(destination),&json!(0),&Value::Null));
    assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE account_id=? AND name LIKE '%Schule/Archiv/Leer')",[destination],|r|r.get::<_,bool>(0))?);
    assert_eq!(transfer::import_request(&target,&opt,&stop,&|_|{})?["duplicates"],1);
    opt["duplicatePolicy"]="replace".into();
    assert_eq!(transfer::import_request(&target,&opt,&stop,&|_|{})?["replaced"],1);
    assert_eq!(before,fs::read(&path)?);
    Ok(())
}
