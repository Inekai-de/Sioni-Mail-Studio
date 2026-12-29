use crate::{
    mailboxes, mime, network, rules,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    rc::Rc,
    sync::atomic::AtomicBool,
};
#[derive(Default)]
struct Server {
    folders: BTreeMap<String, u32>,
    commands: Vec<String>,
    inbox: Vec<String>,
    junk: Vec<String>,
    filed: Vec<String>,
    during_move: Option<Box<dyn FnOnce()>>,
    omit_copy_uid: bool,
    deny_rename: bool,
    serve_test_bodies: bool,
    lose_response: bool,
    next_valid: u32,
}
struct Wire {
    state: Rc<RefCell<Server>>,
    input: VecDeque<u8>,
    line: Vec<u8>,
    selected: String,
}
impl Wire {
    fn answer(&mut self, line: &str) -> String {
        let (tag, cmd) = line.split_once(' ').unwrap();
        let mut s = self.state.borrow_mut();
        s.commands.push(cmd.to_owned());
        let mut body = String::new();
        let q: Vec<_> = cmd.split('"').skip(1).step_by(2).collect();
        if cmd.starts_with("LOGIN ") {
        } else if cmd == "CAPABILITY" {
            body += "* CAPABILITY IMAP4rev1 UIDPLUS MOVE\r\n";
        } else if cmd.starts_with("LIST ") {
            for name in s.folders.keys() {
                body += &format!("* LIST () \".\" \"{name}\"\r\n");
            }
        } else if cmd.starts_with("STATUS ") {
            if let Some(v) = s.folders.get(q[0]) {
                body += &format!("* STATUS \"{}\" (UIDVALIDITY {v})\r\n", q[0]);
            } else {
                return format!("{tag} NO missing\r\n");
            }
        } else if cmd.starts_with("CREATE ") {
            if s.folders.contains_key(q[0]) {
                return format!("{tag} NO exists\r\n");
            }
            s.next_valid += 1;
            let v = s.next_valid;
            s.folders.insert(q[0].to_owned(), v);
        } else if cmd.starts_with("RENAME ") {
            if s.deny_rename {
                return format!("{tag} NO denied\r\n");
            }
            if !s.folders.contains_key(q[0]) || s.folders.contains_key(q[1]) {
                return format!("{tag} NO conflict\r\n");
            }
            let old = s.folders.clone();
            for (key, id) in old {
                if key == q[0] || key.starts_with(&format!("{}.", q[0])) {
                    s.folders.remove(&key);
                    s.folders.insert(q[1].to_string() + &key[q[0].len()..], id);
                }
            }
            if s.lose_response {
                s.lose_response = false;
                return String::new();
            }
        } else if cmd.starts_with("EXAMINE ") || cmd.starts_with("SELECT ") {
            self.selected = q[0].to_owned();
            let total = match self.selected.as_str() {
                "INBOX" => s.inbox.len(),
                "Junk" => s.junk.len(),
                "Projekt.Schule" => s.filed.len(),
                _ => 0,
            };
            let uid = s.folders[&self.selected];
            body += &format!("* {total} EXISTS\r\n* OK [UIDVALIDITY {uid}] stable\r\n");
        } else if cmd == "UID SEARCH ALL" {
            let v = match self.selected.as_str() {
                "INBOX" => &s.inbox,
                "Junk" => &s.junk,
                "Projekt.Schule" => &s.filed,
                _ => &s.junk,
            };
            body += "* SEARCH";
            for (i, h) in v.iter().enumerate() {
                if !h.is_empty() && matches!(self.selected.as_str(), "INBOX" | "Junk" | "Projekt.Schule") {
                    body += &format!(" {}", i + 1)
                }
            }
            body += "\r\n";
        } else if cmd.starts_with("UID FETCH ") {
            let words: Vec<_> = cmd.split_whitespace().collect();
            let list = match self.selected.as_str() {
                "INBOX" => &s.inbox,
                "Projekt.Schule" => &s.filed,
                _ => &s.junk,
            };
            for part in words[2].split(',') {
                let uid: usize = part.parse().unwrap();
                let h = &list[uid - 1];
                if s.serve_test_bodies && cmd.contains("BODY.PEEK[HEADER]") {
                    let end=h.find("\r\n\r\n").unwrap()+4;
                    body+=&format!("* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[HEADER]<0> {{{end}}}\r\n{})\r\n",h.len(),&h[..end]);
                } else if s.serve_test_bodies && cmd.contains("BODY.PEEK[]<0.") {
                    body+=&format!("* {uid} FETCH (UID {uid} BODY[]<0> {{{}}}\r\n{h})\r\n",h.len());
                } else if cmd.contains("BODY.PEEK[HEADER]") {
                    let size=h.len()+if h.contains("Grossbrief"){76_000_000}else{22_000_000};
                    body+=&format!("* {uid} FETCH (UID {uid} FLAGS () RFC822.SIZE {} BODY[HEADER]<0> {{{}}}\r\n{h})\r\n",size,h.len());
                } else {
                    assert!(
                        !cmd.contains("BODY.PEEK[]"),
                        "Spam bodies read on mark: {cmd}"
                    );
                    body += &format!("* {uid} FETCH (UID {uid} FLAGS ())\r\n");
                }
            }
        } else if cmd.starts_with("UID MOVE ") {
            let uid: usize = cmd.split_whitespace().nth(2).unwrap().parse().unwrap();
            if let Some(action)=s.during_move.take(){action();}
            let new_uid=match (self.selected.as_str(),q[0]){
                ("INBOX","Projekt.Schule")=>{let h=std::mem::take(&mut s.inbox[uid-1]);assert!(!h.is_empty());s.filed.push(h);s.filed.len()}
                ("INBOX","Junk")=>{let h=std::mem::take(&mut s.inbox[uid-1]);assert!(!h.is_empty());s.junk.push(h);s.junk.len()}
                ("Junk","INBOX")=>{let h=std::mem::take(&mut s.junk[uid-1]);assert!(!h.is_empty());s.inbox.push(h);s.inbox.len()}
                other=>panic!("Unexpected move: {other:?}"),
            };
            if s.omit_copy_uid{return format!("{tag} OK moved\r\n");}
            return format!("{tag} OK [COPYUID {} {uid} {new_uid}] moved\r\n",s.folders[q[0]]);
        } else if cmd.starts_with("UID STORE ") {
            assert!(cmd.contains("FLAGS.SILENT"));
        } else if cmd == "LOGOUT" {
            body += "* BYE done\r\n";
        } else {
            panic!("unexpected {cmd}")
        }
        body + &format!("{tag} OK done\r\n")
    }
}
impl Read for Wire {
    fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
        self.input.read(b)
    }
}
impl Write for Wire {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
        self.line.extend(b);
        while let Some(ix) = self.line.iter().position(|v| *v == b'\n') {
            let command = String::from_utf8(self.line.drain(..=ix).collect()).unwrap();
            let ans = self.answer(command.trim_end());
            self.input.extend(ans.bytes());
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn connect(s: &Rc<RefCell<Server>>) -> imap::Session<Wire> {
    let w = Wire {
        state: s.clone(),
        input: b"* OK ready\r\n".iter().copied().collect(),
        line: vec![],
        selected: String::new(),
    };
    let mut c = imap::Client::new(w);
    c.read_greeting().unwrap();
    c.login("test", "example").map_err(|e| e.0).unwrap()
}
fn mock() -> Rc<RefCell<Server>> {
    let mut s = Server {
        next_valid: 200,
        ..Default::default()
    };
    for (n, v) in [("INBOX", 11), ("Trash", 12), ("Junk", 13)] {
        s.folders.insert(n.to_owned(), v);
    }
    Rc::new(RefCell::new(s))
}
#[test]
fn account_folders_rename_delete_restore_and_resume_after_lost_reply() -> Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path())?;
    let db = store.db()?;
    db.execute(
        "INSERT INTO accounts(email) VALUES('a@example.test'),('b@example.test')",
        [],
    )?;
    let a = mailboxes::create(&db, &json!({"account_id":1,"name":"Kunden"}))?;
    let b = mailboxes::create(&db, &json!({"account_id":2,"name":"Kunden"}))?;
    let local = mailboxes::create(&db, &json!({"name":"Kunden"}))?;
    let sub = mailboxes::create(
        &db,
        &json!({"account_id":1,"name":"Büro & Co","parent_id":a}),
    )?;
    assert!(
        mailboxes::create(&db, &json!({"account_id":2,"name":"Falsch","parent_id":a})).is_err()
    );
    let srv = mock();
    let stop = AtomicBool::new(false);
    let flush = || -> Result<Vec<String>> {
        let mut issues = vec![];
        mailboxes::flush(&db, &mut connect(&srv), 1, &stop, &mut issues)?;
        Ok(issues)
    };
    assert!(flush()?.is_empty());
    let remote = || {
        db.query_row("SELECT remote_name FROM folders WHERE id=?", [sub], |r| {
            r.get::<_, String>(0)
        })
    };
    assert_eq!(remote()?, "Kunden.B&APw-ro &- Co");
    let mid = mime::store_raw(
        &store,
        &db,
        b"From: a@example.test\r\nSubject: Bestand\r\n\r\nABC",
        sub,
        Some(1),
        None,
        None,
    )?;
    let change = |op: &str, name: &str| {
        mailboxes::change(&db, &json!({"account_id":1,"id":a,"op":op,"name":name}))
    };
    assert!(mailboxes::change(&db, &json!({"account_id":2,"id":a,"op":"trash"})).is_err());
    change("rename", "Angebote")?;
    srv.borrow_mut().deny_rename = true;
    assert!(!flush()?.is_empty());
    assert!(remote()?.starts_with("Kunden."));
    srv.borrow_mut().deny_rename = false;
    srv.borrow_mut().lose_response = true;
    let lost = flush()?;
    assert!(!lost.is_empty());
    assert!(
        srv.borrow().folders.contains_key("Angebote"),
        "{lost:?} {:?}",
        srv.borrow().commands
    );
    assert!(flush()?.is_empty());
    assert!(remote()?.starts_with("Angebote."));
    change("trash", "")?;
    assert!(flush()?.is_empty());
    assert!(remote()?.starts_with("Trash.Angebote."));
    assert_eq!(
        store::list(&db, &json!({"kind":"trash","account":1}))?[0]["id"],
        mid
    );
    assert_eq!(store::message(&db, mid)?["folder_kind"], "trash");
    change("restore", "")?;
    assert!(flush()?.is_empty());
    assert!(remote()?.starts_with("Angebote."));
    assert_eq!(store::message(&db, mid)?["folder_id"], sub);
    for id in [b, local] {
        assert_eq!(
            db.query_row("SELECT name FROM folders WHERE id=?", [id], |r| r
                .get::<_, String>(0))?,
            "Kunden"
        );
    }
    let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    assert!(mailboxes::change(&db, &json!({"account_id":1,"id":inbox,"op":"trash"})).is_err());
    Ok(())
}
#[test]
fn marking_spam_files_now_and_filters_the_next_header_in_the_same_sync() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    db.execute(
        "INSERT INTO accounts(email) VALUES('a@example.test'),('b@example.test')",
        [],
    )?;
    rules::sender_rule(&db, 1, "BÜRO@example.test", Some(true))?;
    assert_eq!(
        rules::sender_status(&db, 1, "BÜRO@example.test")?,
        Some(true)
    );
    assert_eq!(
        rules::sender_status(&db, 1, "büro@example.test")?,
        Some(true)
    );
    let folder = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    let mark = mime::store_raw(
        &p,
        &db,
        b"From: Name <NEWS@example.test>\r\nSubject: Alt\r\n\r\nHello",
        folder,
        Some(1),
        None,
        None,
    )?;
    rules::mark(&db, &[mark], true, true)?;
    assert_eq!(store::message(&db, mark)?["folder_kind"], "junk");
    assert_eq!(rules::sender_status(&db, 2, "news@example.test")?, Some(true));
    store::set(&db, "spam_enabled", &json!(false))?;
    let srv = mock();
    for (i, from) in [
        "news@example.test",
        "news@example.test.evil",
        "other@example.test",
    ]
    .iter()
    .enumerate()
    {
        srv.borrow_mut().inbox.push(format!("From: Shop <{from}>\r\nTo: a@example.test\r\nMessage-ID: <{i}@example.test>\r\nSubject: Neu {i}\r\n\r\n"));
    }
    let a = store::account(&db, 1)?;
    let stop = AtomicBool::new(false);
    let r = network::sync_session(&p, &a, connect(&srv), &stop, &|_| {})?;
    assert_eq!(r["issues"], json!([]));
    let inbox = store::list(&db, &json!({"account":1,"kind":"inbox"}))?;
    assert_eq!(inbox.len(), 2);
    let spam = store::list(&db, &json!({"account":1,"kind":"junk"}))?;
    assert_eq!(spam.len(), 2);
    let current = spam.iter().find(|r| r["subject"] == "Neu 0").unwrap();
    assert_eq!(current["body_state"], "headers");
    assert!(srv
        .borrow()
        .commands
        .iter()
        .any(|c| c.starts_with("UID MOVE")));
    assert!(!srv
        .borrow()
        .commands
        .iter()
        .any(|c| c.contains("BODY.PEEK[]")));
    assert_eq!(std::fs::read_dir(p.root.join("raw"))?.count(), 1);
    rules::mark(&db, &[mark], false, true)?;
    assert_eq!(store::message(&db, mark)?["folder_kind"], "inbox");
    let reopened = Store::open(&p.root)?.db()?;
    assert_eq!(
        rules::sender_status(&reopened, 1, "NEWS@example.test")?,
        Some(true)
    );
    assert_eq!(
        db.query_row(
            "SELECT COUNT(*) FROM remote_operations WHERE message_id=?",
            params![store::n(current, "id")],
            |r| r.get::<_, usize>(0)
        )?,
        0
    );
    Ok(())
}

#[test]
fn subfolder_under_standard_inbox_resolves_provider_parent_before_first_sync() -> Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path())?;
    let db = store.db()?;
    db.execute("INSERT INTO accounts(email) VALUES('a@example.test')", [])?;
    crate::folder_navigation::initialize(&db)?;
    let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
    let id = mailboxes::create(
        &db,
        &json!({"account_id":1,"parent_id":inbox,"name":"Projekt"}),
    )?;
    let srv = mock();
    let mut issues = vec![];
    mailboxes::flush(
        &db,
        &mut connect(&srv),
        1,
        &AtomicBool::new(false),
        &mut issues,
    )?;
    assert!(issues.is_empty(), "{issues:?}");
    assert!(srv.borrow().folders.contains_key("INBOX.Projekt"));
    assert_eq!(
        db.query_row("SELECT remote_name FROM folders WHERE id=?", [inbox], |r| r
            .get::<_, String>(0))?,
        "INBOX"
    );
    let folders = store::summary(&db)?["folders"].clone();
    assert_eq!(
        folders
            .as_array()
            .unwrap()
            .iter()
            .find(|f| store::n(f, "id") == id)
            .unwrap()["path"],
        "INBOX.Projekt"
    );
    Ok(())
}

#[test]
fn moving_folder_subtrees_keeps_identities_favorites_and_recovers_lost_reply() -> Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path())?;
    let db = store.db()?;
    db.execute(
        "INSERT INTO accounts(email) VALUES('a@example.test'),('b@example.test')",
        [],
    )?;
    let src = mailboxes::create(&db, &json!({"account_id":1,"name":"Projekte"}))?;
    let sub = mailboxes::create(
        &db,
        &json!({"account_id":1,"name":"Unterlagen","parent_id":src}),
    )?;
    let dest = mailboxes::create(&db, &json!({"account_id":1,"name":"Kunden"}))?;
    let foreign = mailboxes::create(&db, &json!({"account_id":2,"name":"Fremd"}))?;
    let srv = mock();
    let stop = AtomicBool::new(false);
    let flush = || -> Result<Vec<String>> {
        let mut issues = vec![];
        mailboxes::flush(&db, &mut connect(&srv), 1, &stop, &mut issues)?;
        Ok(issues)
    };
    assert!(flush()?.is_empty());
    let mail = mime::store_raw(
        &store,
        &db,
        b"From: x@example.test\r\nSubject: Projekt\r\n\r\nUnterlagen",
        sub,
        Some(1),
        None,
        None,
    )?;
    crate::folder_navigation::favorite(&db, &json!({"id":sub,"op":"add"}))?;
    let mv = |target| {
        mailboxes::change(
            &db,
            &json!({"account_id":1,"id":src,"op":"move","parent_id":target}),
        )
    };
    assert!(mv(src).is_err());
    assert!(mv(sub).is_err());
    assert!(mv(foreign).is_err());
    mv(dest)?;
    assert!(mailboxes::change(
        &db,
        &json!({"account_id":1,"id":dest,"op":"rename","name":"Verändert"})
    )
    .is_err());
    srv.borrow_mut().lose_response = true;
    assert!(!flush()?.is_empty());
    assert!(srv
        .borrow()
        .folders
        .contains_key("Kunden.Projekte.Unterlagen"));
    assert!(flush()?.is_empty());
    assert_eq!(
        db.query_row("SELECT remote_name FROM folders WHERE id=?", [sub], |r| {
            r.get::<_, String>(0)
        })?,
        "Kunden.Projekte.Unterlagen"
    );
    assert_eq!(store::message(&db, mail)?["folder_id"], sub);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM folder_favorites WHERE folder_id=?",
            [sub],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    let collision = mailboxes::create(&db, &json!({"account_id":1,"name":"Projekte"}))?;
    assert!(flush()?.is_empty());
    assert!(mv(0).is_err());
    mailboxes::change(
        &db,
        &json!({"account_id":1,"id":collision,"op":"rename","name":"Alt"}),
    )?;
    assert!(flush()?.is_empty());
    mv(0)?;
    assert!(flush()?.is_empty());
    assert!(srv.borrow().folders.contains_key("Projekte.Unterlagen"));
    let local = mailboxes::create(&db, &json!({"name":"Lokal"}))?;
    let target = mailboxes::create(&db, &json!({"name":"Archiviert"}))?;
    mailboxes::change(&db, &json!({"id":local,"op":"move","parent_id":target}))?;
    assert_eq!(
        db.query_row("SELECT name FROM folders WHERE id=?", [local], |r| r
            .get::<_, String>(0))?,
        "Archiviert/Lokal"
    );
    Ok(())
}

#[test]
fn mark_folder_read_is_scoped_cancelable_and_imap_flags_are_batched() -> Result<()> {
    let d = tempfile::tempdir()?;
    let store = Store::open(d.path())?;
    let db = store.db()?;
    db.execute(
        "INSERT INTO accounts(email) VALUES('a@example.test'),('b@example.test')",
        [],
    )?;
    let one = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    let two = store::folder(&db, Some(2), "Posteingang", "inbox", Some("INBOX"))?;
    let child = store::folder(&db, Some(1), "INBOX.Child", "custom", Some("INBOX.Child"))?;
    db.execute("UPDATE folders SET delimiter='.'", [])?;
    let tx = db.unchecked_transaction()?;
    for uid in 1..=601 {
        tx.execute("INSERT INTO messages(account_id,folder_id,uid,uidvalidity,source_key,body_state,size) VALUES(?, ?,?,'11',?,'headers',1000)",params![if uid==601{2}else{1},if uid==601{two}else{one},uid.to_string(),format!("bulk-{uid}")])?;
    }
    tx.execute("INSERT INTO messages(account_id,folder_id,source_key,body_state,size) VALUES(1,?,'child','headers',2000)",[child])?;
    tx.execute(
        "INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(1,'not-sending',1,'{}')",
        [],
    )?;
    // This fixture exercises explicit bulk marking of previously opened messages.
    tx.execute("UPDATE messages SET opened_at=unixepoch()",[])?;
    tx.commit()?;
    let request = json!({"id":one,"account_id":1});
    assert!(mailboxes::mark_read(&db, &request, &AtomicBool::new(true)).is_err());
    assert_eq!(
        db.query_row("SELECT count(*) FROM messages WHERE unread=1", [], |r| r
            .get::<_, i64>(0))?,
        602
    );
    assert!(mailboxes::mark_read(
        &db,
        &json!({"id":one,"account_id":2}),
        &AtomicBool::new(false)
    )
    .is_err());
    let ids = mailboxes::mark_read(&db, &request, &AtomicBool::new(false))?;
    assert_eq!(ids.len(), 599);
    assert_eq!(
        db.query_row(
            "SELECT unread FROM messages WHERE folder_id=?",
            [two],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    let srv = mock();
    let mut issues = vec![];
    network::flush(
        &db,
        &mut connect(&srv),
        1,
        &AtomicBool::new(false),
        &mut issues,
        None,
    )?;
    assert!(issues.is_empty(), "{issues:?}");
    let commands = &srv.borrow().commands;
    assert_eq!(
        commands
            .iter()
            .filter(|c| c.starts_with("UID STORE "))
            .count(),
        3
    );
    assert!(commands
        .iter()
        .filter(|c| c.starts_with("UID STORE "))
        .all(|c| c.ends_with("+FLAGS.SILENT (\\Seen)")));
    assert!(!commands.iter().any(|c| c.contains("BODY")));
    assert_eq!(
        db.query_row("SELECT count(*) FROM remote_operations", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    assert_eq!(
        mailboxes::mark_read(
            &db,
            &json!({"id":one,"account_id":1,"subfolders":true}),
            &AtomicBool::new(false)
        )?
        .len(),
        1
    );
    db.execute("UPDATE messages SET opened_at=NULL,unread=1 WHERE folder_id=?",[child])?;
    let all = json!({"id":one,"account_id":1,"include_unopened":true,"subfolders":true});
    assert_eq!(mailboxes::mark_read(&db,&all,&AtomicBool::new(false))?.len(),2);
    assert!(mailboxes::mark_read(&db,&all,&AtomicBool::new(false))?.is_empty());
    assert_eq!(db.query_row("SELECT unread,opened_at IS NULL,read_origin FROM messages WHERE folder_id=?",[child],
        |r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?,r.get::<_,String>(2)?)))?,(0,true,"folder_action".into()));
    assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail WHERE message_id=1",[],|r|r.get::<_,i64>(0))?,1);
    let stats = mailboxes::storage(&db)?;
    let folder = stats["folders"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == one)
        .unwrap();
    assert_eq!(folder["total"], 600);
    assert_eq!(folder["bytes"], 600000);
    assert_eq!(folder["loaded_bytes"], 0);
    Ok(())
}

#[test]
fn sender_spam_choices_recheck_confirmed_mail_and_move_per_account() -> Result<()> {
    let tmp=tempfile::tempdir()?;
    let profile=Store::open(tmp.path())?;
    let mut db=profile.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'mein@example.test'),(2,'team@example.test')",[])?;
    let folder=|account,kind|store::folder(&db,Some(account),kind,kind,None);
    let inbox=folder(1,"inbox")?;let archive=folder(2,"archive")?;let trash=folder(2,"trash")?;
    let sent=folder(2,"sent")?; let drafts=folder(2,"drafts")?;let junk=folder(2,"junk")?;
    for (i,(owner,f,sender)) in [
        (1,inbox,"News@Example.test"),(2,archive,"Shop <NEWS@example.test>"),
        (2,archive,"news+liste@example.test"),(2,archive,"news@example.test"),
        (2,trash,"news@example.test"),(2,sent,"news@example.test"),(2,drafts,"news@example.test"),
        (2,junk,"news@example.test"),(2,archive,"Kein Absender"),(2,archive,"Kein Absender")
    ].iter().enumerate() {
        db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender,sender_name,uid,uidvalidity,subject)
                    VALUES(?,?,?,?,'Gleicher Name',?,'8','Prüfung')",params![owner,f,format!("spam21:{i}"),sender,(i+1).to_string()])?;
    }
    let plan=rules::spam_plan(&db,&[1],true)?;
    assert_eq!(plan["ids"],json!([1,2,4]));
    let request=|plan:&serde_json::Value,scope,remember|
        json!({"anchors":plan["anchors"],"ids":plan["ids"],"scope":scope,"remember":remember});
    let one=rules::apply_spam_plan(&mut db,&request(&plan,"selected",false),true)?;
    assert_eq!(one["ids"],json!([1]));
    assert_eq!(store::message(&db,1)?["folder_kind"],"junk");
    assert_eq!(store::message(&db,2)?["folder_kind"],"archive");
    assert_eq!(rules::sender_status(&db,1,"news@example.test")?,None);
    store::action(&db,1,"inbox",&json!(null))?;
    let plan=rules::spam_plan(&db,&[1],true)?;
    db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender) VALUES(2,?,'late','news@example.test')",[archive])?;
    store::action(&db,4,"trash",&json!(null))?;
    let req=request(&plan,"senders",true);
    let moved=rules::apply_spam_plan(&mut db,&req,true)?;
    assert_eq!(moved["ids"],json!([1,2]));
    assert_eq!(store::message(&db,1)?["folder_id"],store::folder(&db,Some(1),"Spam","junk",None)?);
    assert_eq!(store::message(&db,2)?["folder_id"],junk);
    assert_eq!(store::message(&db,4)?["folder_id"],trash);
    assert_eq!(store::message(&db,3)?["folder_kind"],"archive");
    assert_eq!(store::message(&db,11)?["folder_kind"],"archive");
    assert_eq!(rules::sender_status(&db,2,"news@example.test")?,Some(true));
    assert_eq!(rules::apply_spam_plan(&mut db,&req,true)?["count"],0);
    assert_eq!(rules::spam_plan(&db,&[9],true)?["ids"],json!([9]));
    let good=rules::correct_spam(&mut db,&[2,3],"trash")?;
    assert_eq!(good["ids"],json!([2]));
    assert_eq!(store::message(&db,2)?["folder_id"],trash);
    assert_eq!(rules::sender_status(&db,2,"news@example.test")?,Some(true));
    assert_eq!(rules::correct_spam(&mut db,&[2],"trash")?["count"],0);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE message_id=2 AND operation='move'",[],|row|row.get::<_,i64>(0))?,1);
    Ok(())
}


#[test]
fn multi_selection_corrects_only_confirmed_junk_in_each_mailbox() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let profile=Store::open(dir.path())?;
    let mut db=profile.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'a@example.test'),(2,'b@example.test')",[])?;
    let junk1=store::folder(&db,Some(1),"Spam","junk",None)?;
    let junk2=store::folder(&db,Some(2),"Spam","junk",None)?;
    let trash1=store::folder(&db,Some(1),"Papierkorb","trash",None)?;
    let trash2=store::folder(&db,Some(2),"Papierkorb","trash",None)?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    db.execute("INSERT INTO folders(account_id,kind,name,trash_root) VALUES(1,'junk','Entfernter Ordner',?)",[trash1])?;
    let hidden=db.last_insert_rowid();
    for (i,(owner,folder,addr)) in [(1,junk1,"Redaktion@EXAMPLE.test"),(2,junk2,"Team <redaktion@example.test>"),
        (1,junk1,"team@example.test"),(2,junk2,"TEAM@example.test"),(1,inbox,"redaktion@example.test"),
        (1,hidden,"redaktion@example.test"),(1,junk1,"redaktion+test@example.test"),(1,junk1,"Unbekannt"),(1,junk1,"Unbekannt")].iter().enumerate() {
        db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender,subject) VALUES(?,?,?,?,'QA')",params![owner,folder,format!("correction:{i}"),addr])?;
    }
    let req=|plan:&Value,scope|json!({"anchors":plan["anchors"],"ids":plan["ids"],"scope":scope});
    let plan=rules::spam_plan(&db,&[1,3,5,6],false)?;
    assert_eq!(plan["ids"],json!([1,2,3,4]));
    let selected=rules::apply_spam_plan(&mut db,&req(&plan,"selected"),false)?;
    assert_eq!(selected["ids"],json!([1,3]));
    assert_eq!(store::message(&db,1)?["folder_id"],trash1);
    assert_eq!(store::message(&db,4)?["folder_id"],junk2);
    store::action(&db,1,"junk",&Value::Null)?;
    let wide=rules::spam_plan(&db,&[1,4],false)?;
    db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender) VALUES(2,?,'later','team@example.test')",[junk2])?;
    store::action(&db,2,"archive",&Value::Null)?;
    let request=req(&wide,"senders");
    assert_eq!(rules::apply_spam_plan(&mut db,&request,false)?["ids"],json!([1,4]));
    assert_eq!(store::message(&db,4)?["folder_id"],trash2);
    assert_eq!(store::message(&db,10)?["folder_id"],junk2);
    assert_eq!(rules::apply_spam_plan(&mut db,&request,false)?["count"],0);
    assert_eq!(rules::spam_plan(&db,&[8],false)?["ids"],json!([8]));
    Ok(())
}

#[test]
fn comfort_undo_in_flight_preserves_physical_uid_and_never_marks_read()->Result<()>{
    for omit in [false,true]{
        let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let mut db=store.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(1,'a@example.test')",[])?;
        store::set(&db,"spam_enabled",&json!(false))?;
        let srv=mock();
        srv.borrow_mut().inbox.push("From: Test <x@example.test>\r\nTo: a@example.test\r\nMessage-ID: <comfort-a@example.test>\r\nSubject: Unterwegs\r\n\r\n".into());
        let stop=AtomicBool::new(false);
        let account=store::account(&db,1)?;
        let sync=||network::sync_session(&store,&account,connect(&srv),&stop,&|_|{});
        assert_eq!(sync()?["issues"],json!([]));
        let mid:i64=db.query_row("SELECT id FROM messages WHERE subject='Unterwegs'",[],|r|r.get(0))?;
        let inbox:i64=db.query_row("SELECT folder_id FROM messages WHERE id=?",[mid],|r|r.get(0))?;
        let junk:i64=db.query_row("SELECT id FROM folders WHERE kind='junk' AND account_id=1",[],|r|r.get(0))?;
        let filed=crate::move_rules::file(&mut db,&json!({"ids":[mid],"folder":junk}))?;
        let mut concurrent=store.db()?;
        srv.borrow_mut().omit_copy_uid=omit;
        srv.borrow_mut().during_move=Some(Box::new(move||{
            let undo=crate::move_rules::undo(&mut concurrent,&filed).unwrap();assert_eq!(undo["ids"],json!([mid]));
        }));
        let mut issues=vec![];network::flush(&db,&mut connect(&srv),1,&stop,&mut issues,None)?;
        assert!(issues.is_empty(),"{issues:?}");
        assert_eq!(store::message(&db,mid)?["folder_id"],inbox);
        for _ in 0..3{let r=sync()?;assert_eq!(r["issues"],json!([]),"{r:?}");}
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE message_id='<comfort-a@example.test>'",[],|r|r.get::<_,i64>(0))?,1);
        assert_eq!(db.query_row("SELECT count(*) FROM remote_operations WHERE operation='move'",[],|r|r.get::<_,i64>(0))?,0);
        let after=store::one(&db,"SELECT uid,remote_folder_id,folder_id,unread,opened_at FROM messages WHERE id=?",[mid])?;
        assert_eq!(after["folder_id"],inbox);assert_eq!(after["remote_folder_id"],inbox);assert!(after["uid"].is_string());
        assert_eq!(after["unread"],1);assert!(after["opened_at"].is_null());
        let state=srv.borrow();assert_eq!(state.inbox.iter().filter(|s|!s.is_empty()).count(),1);
        assert!(state.junk.iter().all(String::is_empty));assert_eq!(state.commands.iter().filter(|c|c.starts_with("UID MOVE ")).count(),2);
        assert!(!state.commands.iter().any(|c|c.contains("\\Seen")));
    }
    Ok(())
}

#[test]
fn custom_move_rule_files_at_first_arrival_and_survives_later_syncs() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'imap@example.test','imap'),(2,'pop@example.test','pop3')",[])?;
    store::set(&db,"spam_enabled",&json!(false))?;
    let imap_folder=store::folder(&db,Some(1),"Projekt/Schule","custom",Some("Projekt.Schule"))?;
    let pop_folder=store::folder(&db,Some(2),"Briefe","custom",None)?;
    for (owner,target) in [(1,imap_folder),(2,pop_folder)] {
        crate::organizer::save(&db,"rules",&json!({"name":"Schulpost","owner":owner,"enabled":true,
            "conditions":[{"field":"sender","operator":"equals","value":"post@example.test"}],
            "actions":[{"type":"move","value":target}]}))?;
    }
    let header="From: Sekretariat <post@example.test>\r\nTo: me@example.test\r\nSubject: Grossbrief\r\nMessage-ID: <gross@example.test>\r\n\r\n";
    let srv=mock();
    srv.borrow_mut().folders.insert("Projekt.Schule".into(),41);
    srv.borrow_mut().inbox.push(header.into());
    let account=store::account(&db,1)?;
    let stop=AtomicBool::new(false);
    for _ in 0..3 {
        let result=network::sync_session(&store,&account,connect(&srv),&stop,&|_|{})?;
        assert_eq!(result["issues"],json!([]),"{result}");
        let row=store::one(&db,"SELECT folder_id,remote_folder_id,unread,size FROM messages WHERE account_id=1",[])?;
        assert_eq!(row["folder_id"],imap_folder);
        assert_eq!(row["remote_folder_id"],imap_folder);
        assert_eq!(row["unread"],1);
        assert!(row["size"].as_i64().unwrap()>64_000_000);
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id=1",[],|r|r.get::<_,i64>(0))?,1);
        assert!(srv.borrow().inbox.iter().all(String::is_empty));
        assert_eq!(srv.borrow().filed.len(),1);
    }
    assert_eq!(srv.borrow().commands.iter().filter(|s|s.starts_with("UID MOVE ")).count(),1);
    assert!(!srv.borrow().commands.iter().any(|s|s.contains("BODY.PEEK[]")||s.contains("\\Seen")));
    crate::pop_import_tests::sync(&store,2,"gross",header)?;
    let pop=store::one(&db,"SELECT folder_id,unread FROM messages WHERE account_id=2",[])?;
    assert_eq!(pop["folder_id"],pop_folder);
    assert_eq!(pop["unread"],1);
    Ok(())
}

#[test]
fn imap_campaign_moves_before_opening_and_respects_cancellation() -> Result<()> {
    use crate::spam_learning_tests::{parcel, teach};
    let temp = tempfile::tempdir()?;
    let profile = Store::open(temp.path())?;
    let db = profile.db()?;
    db.execute("INSERT INTO accounts(email) VALUES('box@example.test')", [])?;
    teach(&profile, &db)?;
    let server = mock();
    server.borrow_mut().serve_test_bodies = true;
    server.borrow_mut().inbox.push(parcel(123));
    let account = store::account(&db, 1)?;
    let run = |stop| network::sync_session(&profile, &account, connect(&server), &AtomicBool::new(stop), &|_| {});
    let _cancelled = run(true);
    assert!(server.borrow().junk.is_empty());
    assert!(!server.borrow().commands.iter().any(|c| c.contains("BODY.PEEK[]")));
    let result = run(false)?;
    assert_eq!(result["issues"], json!([]));
    let rows = store::list(&db, &json!({"account":1,"kind":"junk"}))?;
    assert_eq!(rows.len(), 1);
    let id = store::n(&rows[0], "id");
    assert_eq!(crate::protection::known(&db, id)?.1, "campaign");
    assert!(store::message(&db, id)?["opened_at"].is_null());
    assert_eq!(server.borrow().junk.len(), 1);
    run(false)?;
    let s = server.borrow();
    assert_eq!(s.commands.iter().filter(|c| c.starts_with("UID MOVE")).count(), 1);
    assert!(s.commands.iter().any(|c| c.contains("BODY.PEEK[]")));
    Ok(())
}

#[test]
fn unified_spam_only_returns_selected_active_mail_to_its_own_inbox() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = Store::open(dir.path())?;
    let mut db = profile.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES
        (1,'first@example.test','imap'),(2,'other@example.test','imap'),(3,'pop@example.test','pop3')", [])?;
    let mut inboxes = Vec::new();
    for (i, owner) in [Some(1), Some(2), Some(3), None].into_iter().enumerate() {
        let junk = store::folder(&db, owner, "Spam", "junk", None)?;
        inboxes.push(store::folder(&db, owner, "Posteingang", "inbox", None)?);
        let uid = (i < 2).then_some("42");
        db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender,subject,unread,uid,uidvalidity)
            VALUES(?,?,?,'shop@example.test','Rechnung',?,?,'7')",
            params![owner,junk,format!("spam-global-{i}"),i % 2,uid])?;
    }
    let one_junk = store::folder(&db, Some(1), "Spam", "junk", None)?;
    let trash = store::folder(&db, Some(1), "Papierkorb", "trash", None)?;
    db.execute("INSERT INTO folders(account_id,kind,name,trash_root) VALUES(1,'junk','Entfernt',?)",[trash])?;
    let removed = db.last_insert_rowid();
    db.execute("INSERT INTO messages(account_id,folder_id,source_key,sender) VALUES
        (1,?,'unselected','shop@example.test'),(1,?,'normal','shop@example.test'),(1,?,'removed','shop@example.test')",
        params![one_junk, inboxes[0], removed])?;
    let view = json!({"kind":"junk","account":0,"folder":0,"local_only":false});
    let mut ids = store::selection_ids(&db, &view)?;
    ids.sort_unstable();
    assert_eq!(ids, vec![1,2,3,4,5]);
    assert!(rules::correct_spam_scope(&mut db, &[1], "trash", true).is_err());
    let selected = [4,1,1,3,2,6,7,999];
    let result = rules::correct_spam_scope(&mut db, &selected, "inbox", true)?;
    assert_eq!(result["ids"], json!([1,2,3,4]));
    assert_eq!(result["queued"], true);
    assert_eq!(rules::correct_spam_scope(&mut db, &selected, "inbox", true)?["count"], 0);
    assert_eq!(store::selection_ids(&db, &view)?, vec![5]);
    for (i, target) in inboxes.into_iter().enumerate() {
        let id = (i+1) as i64;
        let row = store::one(&db, "SELECT m.folder_id,m.unread,s.reviewed FROM messages m
            JOIN mail_screening s ON s.message=m.id WHERE m.id=?", [id])?;
        assert_eq!(row["folder_id"], target);
        assert_eq!(row["unread"], i % 2);
        assert_eq!(row["reviewed"], -1);
        assert_eq!(rules::sender_status(&db, id % 4, "shop@example.test")?, None);
    }
    assert_eq!(store::message(&db,7)?["folder_id"], removed);
    let queued = store::rows(&db, "SELECT account_id,message_id,json_extract(payload,'$.folder_id') AS target
        FROM remote_operations WHERE operation='move' ORDER BY account_id", [])?;
    assert_eq!(queued.len(), 2);
    for operation in queued {
        assert_eq!(operation["message_id"],operation["account_id"]);
        assert_eq!(operation["target"],store::message(&db,store::n(&operation,"message_id"))?["folder_id"]);
    }
    Ok(())
}

#[test]
fn unified_spam_imap_move_survives_sync_with_and_without_copyuid() -> Result<()> {
    for omit in [false, true] {
        let dir = tempfile::tempdir()?;
        let profile = Store::open(dir.path())?;
        let mut db = profile.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(1,'a@example.test')", [])?;
        store::set(&db, "spam_enabled", &json!(false))?;
        let srv = mock();
        srv.borrow_mut().omit_copy_uid = omit;
        srv.borrow_mut().junk.push("From: Test <qa@example.test>\r\nTo: a@example.test\r\nMessage-ID: <quick@example.test>\r\nSubject: Rechnung\r\n\r\n".into());
        let stop = AtomicBool::new(false);
        let account = store::account(&db,1)?;
        let sync = || network::sync_session(&profile,&account,connect(&srv),&stop,&|_|{});
        assert_eq!(sync()?["issues"], json!([]));
        let ids = store::selection_ids(&db, &json!({"kind":"junk"}))?;
        assert_eq!(ids.len(),1);
        // Existing local inbox from account creation, not yet linked to the server.
        db.execute("UPDATE folders SET remote_name=NULL WHERE kind='inbox' AND account_id=1", [])?;
        let fixed = rules::correct_spam_scope(&mut db,&ids,"inbox",true)?;
        assert_eq!(fixed["queued"], true);
        assert_eq!(store::message(&db,ids[0])?["folder_kind"], "inbox");
        let mut issues = vec![];
        network::flush(&db,&mut connect(&srv),1,&stop,&mut issues,Some(&fixed["ids"].to_string()))?;
        assert!(issues.is_empty(), "{issues:?}");
        for _ in 0..2 {
            assert_eq!(sync()?["issues"], json!([]));
        }
        assert_eq!(store::selection_ids(&db,&json!({"kind":"inbox"}))?,ids);
        assert!(store::selection_ids(&db,&json!({"kind":"junk"}))?.is_empty());
        assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
        let state = srv.borrow();
        assert_eq!(state.inbox.len(),1);
        assert!(state.junk.iter().all(String::is_empty));
        assert_eq!(state.commands.iter().filter(|cmd|cmd.starts_with("UID MOVE ")).count(),1);
        assert!(!state.commands.iter().any(|cmd|cmd.starts_with("CREATE ") || cmd.contains("\\Seen") || cmd.contains("BODY.PEEK[]")));
    }
    Ok(())
}

#[test]
fn unified_spam_recognizes_provider_folders_without_matching_custom_paths() {
    for (name, sep) in [
        ("INBOX.spamverdacht", "."),
        ("INBOX/Spam-Verdacht", "/"),
        ("Junk-E-Mail", "/"),
        ("Junk Email", "."),
        ("[Gmail]/Spam", "/"),
    ] {
        assert_eq!(network::kind(name, &[], Some(sep)), "junk", "{name}");
    }
    for name in ["Projekte/Spamverdacht", "INBOX/Projekt/Junk Email", "Kein Spam", "Spamverdacht alt"] {
        assert_eq!(network::kind(name, &[], Some("/")), "custom", "{name}");
    }
}

#[test]
fn unified_spam_recognizes_cached_imap_before_sync_without_moving_any_mail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    {
        let db = Store::open(dir.path())?.db()?;
        db.execute("INSERT INTO accounts(id,email,protocol) VALUES
            (1,'first@example.test','imap'),(2,'pop@example.test','pop3')", [])?;
        for (i,(owner,wire,delimiter)) in [
            (Some(1),Some("INBOX.spamverdacht"),Some(".")),
            (Some(1),Some("INBOX/Spamverdacht"),Some("/")),
            (Some(1),Some("INBOX.Spam-Verdacht"),None),
            (Some(2),Some("INBOX.spamverdacht"),Some(".")),
            (None,None,Some(".")),
            (Some(1),None,Some(".")),
            (Some(1),Some("Team.spamverdacht"),Some(".")),
            (Some(1),Some("INBOX.Spamverdacht"),Some("/")),
            (Some(1),Some("INBOX.Junk Email"),Some("")),
        ].into_iter().enumerate() {
            db.execute("INSERT INTO folders(account_id,kind,name,remote_name,delimiter)
                VALUES(?,'custom','Spamverdacht',?,?)", params![owner,wire,delimiter])?;
            let folder = db.last_insert_rowid();
            db.execute("INSERT INTO messages(account_id,folder_id,unread,source_key)
                VALUES(?,?,0,?)",params![owner,folder,format!("cached-{i}-{folder}")])?;
        }
    }
    for _ in 0..2 {
        let db = Store::open(dir.path())?.db()?;
        let mut ids = store::selection_ids(&db,&json!({"kind":"junk"}))?;
        ids.sort_unstable();
        assert_eq!(ids,vec![1,2,3]);
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE unread=0
            AND source_key='cached-'||(id-1)||'-'||folder_id", [], |r|r.get::<_,i64>(0))?,9);
        assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    }
    Ok(())
}
