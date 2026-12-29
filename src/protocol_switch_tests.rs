use super::*;
use crate::{
    pop_import_tests,
    tests::{header, raw, session},
};
use std::sync::atomic::AtomicUsize;
fn setup() -> Result<(tempfile::TempDir, Store, Value)> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let db = store.db()?;
    db.execute("INSERT INTO accounts(id,email,imap_host,smtp_host,username) VALUES(1,'first@example.test','imap.example.test','smtp.example.test','first'),(2,'other@example.test','imap.example.test','smtp.example.test','other')",[])?;
    crate::folder_navigation::initialize(&db)?;
    let old = store::account(&db, 1)?;
    Ok((temp, store, old))
}
fn new_access(old: &Value) -> Result<Value> {
    destination(
        old,
        &json!({"host":"pop.example.test","port":995,"security":"ssl","username":"pop-login"}),
    )
}
#[test]
fn inventory_remains_read_only_and_first_pop_fetch_preserves_folder_identity() -> Result<()> {
    let (_dir, store, old) = setup()?;
    let mut db = store.db()?;
    let stop = AtomicBool::new(false);
    let nasa = store::folder(&db, Some(1), "MUFON", "custom", Some("MUFON"))?;
    let child = store::folder(&db, Some(1), "MUFON/NASA", "custom", Some("MUFON/NASA"))?;
    db.execute(
        "UPDATE folders SET delimiter='/' WHERE id IN (?1,?2)",
        params![nasa, child],
    )?;
    let untouched = store::folder(&db, Some(2), "Personal", "custom", None)?;
    db.execute("INSERT INTO folder_jobs(folder_id,op,argument) VALUES(?1,'create','NASA'),(?2,'create','Personal')",params![child,untouched])?;
    store::set(&db, "default_sender", &json!(1))?;
    db.execute("INSERT INTO contacts(name) VALUES('Testkontakt')", [])?;
    let (first, history) = session(4);
    let result = network::imap_inventory(&store, &old, first, &stop, &|_| {}, true)?;
    assert_eq!(result["downloaded"], 4);
    assert_eq!(result["imported"], 4);
    assert!(
        history.borrow().iter().all(|line| {
            let cmd = line.split_once(' ').unwrap().1;
            [
                "LOGIN ",
                "LIST ",
                "EXAMINE ",
                "UID FETCH ",
                "UID SEARCH ",
                "CAPABILITY",
                "LOGOUT",
            ]
            .iter()
            .any(|x| cmd.starts_with(x))
        }),
        "{:?}",
        history.borrow()
    );
    let mid: i64 = db.query_row(
        "SELECT id FROM messages WHERE message_id='<2@example.test>'",
        [],
        |r| r.get(0),
    )?;
    store::action(&db, mid, "move", &json!(child))?;
    db.execute(
        "UPDATE messages SET unread=0,starred=1,category='Wichtig' WHERE id=?",
        [mid],
    )?;
    let before = store::message(&db, mid)?;
    assert_eq!(n(&before, "folder_id"), child);
    assert_eq!(
        std::fs::read(store.root.join(s(&before, "raw_path")))?,
        raw(2)
    );
    assert!(n(&preview(&db, 1)?, "pending") > 0);
    let dest = new_access(&old)?;
    let result = finish(&mut db, &old, &dest, "pop3:1:test", &stop)?;
    assert_eq!(result["headers"], 0);
    let acct = store::account(&db, 1)?;
    assert_eq!(s(&acct, "protocol"), "pop3");
    let folder_sync = crate::service::run(&store, "syncFolders", &json!({"id":1}), &stop, &|_| {})?;
    assert_eq!(folder_sync["issues"], json!([]));
    assert!(network::connect(&acct, "unused").is_err());
    assert_eq!(s(&acct, "username"), "first");
    assert_eq!(s(&acct, "pop_username"), "pop-login");
    assert_eq!(store::setting(&db, "default_sender", Value::Null)?, 1);
    assert_eq!(
        db.query_row("SELECT count(*) FROM contacts", [], |r| r.get::<_, i64>(0))?,
        1
    );
    assert_eq!(
        db.query_row("SELECT folder_id FROM folder_jobs", [], |r| r
            .get::<_, i64>(0))?,
        untouched
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM remote_operations WHERE account_id=1",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    let complete = store::message(&db, mid)?;
    assert!(complete["uid"].is_null());
    assert_eq!(complete["folder_id"], child);
    assert_eq!(complete["unread"], 0);
    assert_eq!(complete["category"], "Wichtig");
    let next = Store::open(&store.root)?;
    let (first, wire) = pop_import_tests::sync(&next, 1, "pop2", header(2).trim_end())?;
    assert_eq!(first["matched"], 1, "{first}");
    assert_eq!(first["imported"], 0);
    assert!(!wire.contains("DELE"));
    let (second, _) = pop_import_tests::sync(&next, 1, "pop2", header(2).trim_end())?;
    assert_eq!(second["imported"], 0);
    assert_eq!(
        db.query_row(
            "SELECT message_id FROM pop_downloads WHERE account=1 AND uidl='pop2'",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        mid
    );
    crate::mailboxes::change(
        &db,
        &json!({"id":nasa,"account_id":1,"op":"rename","name":"Forschung"}),
    )?;
    assert_eq!(
        db.query_row("SELECT name FROM folders WHERE id=?", [child], |r| r
            .get::<_, String>(0))?,
        "Forschung/NASA"
    );
    assert_eq!(
        db.query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))?,
        "ok"
    );
    Ok(())
}
#[test]
fn cancelled_or_incomplete_capture_keeps_imap_and_resumes_cached_content() -> Result<()> {
    let (_dir, store, old) = setup()?;
    let mut db = store.db()?;
    let stop = AtomicBool::new(false);
    let count = AtomicUsize::new(0);
    let (conn, _) = session(3);
    let _ = network::imap_inventory(
        &store,
        &old,
        conn,
        &stop,
        &|p| {
            if s(&p, "label").contains("Inhalte lokal sichern") {
                count.fetch_add(1, Ordering::Relaxed);
                stop.store(true, Ordering::Release);
            }
        },
        true,
    );
    assert_eq!(count.load(Ordering::Relaxed), 1);
    assert_eq!(s(&store::account(&db, 1)?, "protocol"), "imap");
    assert_eq!(n(&preview(&db, 1)?, "headers"), 3);
    stop.store(false, Ordering::Release);
    let dest = new_access(&old)?;
    assert!(finish(&mut db, &old, &dest, "unused", &stop).is_err());
    assert_eq!(s(&store::account(&db, 1)?, "pop_secret_key"), "");
    let (again, _) = session(3);
    let result = network::imap_inventory(&store, &old, again, &stop, &|_| {}, true)?;
    assert_eq!(result["downloaded"], 3);
    let (third, history) = session(3);
    let result = network::imap_inventory(&store, &old, third, &stop, &|_| {}, true)?;
    assert_eq!(result["downloaded"], 0);
    assert!(history.borrow().iter().all(|s| !s.contains("BODY.PEEK[]")));
    // A header for a no-longer-listed physical folder must never be destroyed by the snapshot.
    let f = store::folder(&db, Some(1), "Ehemalig", "custom", Some("Ehemalig"))?;
    db.execute("INSERT INTO messages(account_id,folder_id,uid,uidvalidity,source_key,body_state,subject) VALUES(1,?,'20','1','legacy-orphan','headers','Historische Mail')",[f])?;
    let error = finish(&mut db, &old, &dest, "unused", &stop)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Historische Mail") && error.contains("Ehemalig"));
    assert_eq!(s(&store::account(&db, 1)?, "protocol"), "imap");
    Ok(())
}
#[test]
fn same_profile_only_blocks_target_and_collisions_roll_back() -> Result<()> {
    let (_dir, store, old) = setup()?;
    let mut db = store.db()?;
    let stop = AtomicBool::new(false);
    let hold = exclusive(&store, 1, &stop)?;
    assert!(using(&store, 1).is_err());
    let other = using(&store, 2)?;
    drop(hold);
    let available = using(&store, 1)?;
    drop((other, available));
    let parent = store::folder(&db, Some(1), "Eigene", "custom", Some("Eigene"))?;
    let id = store::folder(&db, Some(1), "Eigene.&-", "custom", Some("Eigene.&-"))?;
    let local = store::folder(&db, Some(1), "Eigene.&", "custom", None)?;
    db.execute("UPDATE folders SET delimiter='.' WHERE account_id=1", [])?;
    let dest = new_access(&old)?;
    let e = finish(&mut db, &old, &dest, "unused", &stop)
        .unwrap_err()
        .to_string();
    assert!(e.contains("zweimal"));
    assert_eq!(s(&store::account(&db, 1)?, "protocol"), "imap");
    assert_eq!(
        db.query_row(
            "SELECT remote_name FROM folders WHERE id=?",
            [parent],
            |r| r.get::<_, String>(0)
        )?,
        "Eigene"
    );
    db.execute(
        "INSERT INTO import_folder_merges(source,target) VALUES(?,?)",
        params![local, id],
    )?;
    finish(&mut db, &old, &dest, "test", &stop)?;
    assert_eq!(
        db.query_row("SELECT name FROM folders WHERE id=?", [id], |r| r
            .get::<_, String>(0))?,
        "Eigene.&"
    );
    assert!(db
        .query_row("SELECT remote_name FROM folders WHERE id=?", [id], |r| {
            r.get::<_, Option<String>>(0)
        })?
        .is_none());
    Ok(())
}

#[test]
fn missing_attachment_aborts_and_protected_copies_stay_blocked() -> Result<()> {
    let (_dir, store, old) = setup()?;
    let db = store.db()?;
    let stop = AtomicBool::new(false);
    let f = store::folder(&db, Some(1), "MUFON", "custom", None)?;
    let raw=b"From: a@example.test\r\nSubject: Versuch\r\nMessage-ID: <attachment@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=B\r\n\r\n--B\r\nContent-Type: text/plain\r\n\r\nHi\r\n--B\r\nContent-Type: application/octet-stream; name=Probe.dat\r\nContent-Disposition: attachment; filename=Probe.dat\r\n\r\n12345\r\n--B--\r\n";
    let id = mime::store_raw(&store, &db, raw, f, Some(1), None, None)?;
    check_files(&store, &db, 1, &stop, &|_| {})?;
    let original_path: String =
        db.query_row("SELECT raw_path FROM messages WHERE id=?", [id], |r| {
            r.get(0)
        })?;
    let original = store.root.join(original_path);
    std::fs::write(&original, vec![b'X'; raw.len()])?;
    assert!(check_files(&store, &db, 1, &stop, &|_| {})
        .unwrap_err()
        .to_string()
        .contains("verändert"));
    std::fs::write(original, raw)?;
    let path = db.query_row(
        "SELECT path FROM attachments WHERE message_id=?",
        [id],
        |r| r.get::<_, String>(0),
    )?;
    std::fs::write(store.root.join(&path), b"12")?;
    assert!(check_files(&store, &db, 1, &stop, &|_| {})
        .unwrap_err()
        .to_string()
        .contains("unvollständig"));
    assert_eq!(store::account(&db, 1)?, old);
    std::fs::remove_file(store.root.join(&path))?;
    assert!(check_files(&store, &db, 1, &stop, &|_| {}).is_err());
    db.execute("UPDATE messages SET body_state='blocked' WHERE id=?", [id])?;
    check_files(&store, &db, 1, &stop, &|_| {})?;
    assert_eq!(preview(&db, 1)?["blocked"], 1);
    Ok(())
}
#[cfg(windows)]
#[test]
fn converted_receive_and_send_logins_survive_restart_in_windows_vault() -> Result<()> {
    let (_dir, store, old) = setup()?;
    let mut db = store.db()?;
    let stop = AtomicBool::new(false);
    profile::save_secret(&store.root, "1", Some("smtp-test"))?;
    profile::save_secret(&store.root, "pop3:1:new", Some("inbound-test"))?;
    profile::save_secret(&store.root, "pop3:1:interrupted", Some("staged"))?;
    finish(&mut db, &old, &new_access(&old)?, "pop3:1:new", &stop)?;
    let r = Store::open(&store.root)?;
    let current = store::account(&r.db()?, 1)?;
    profile::prune_pop_credentials(&r.root, &r.db()?)?;
    assert_eq!(network::credential(&r, &current)?, "smtp-test");
    assert_eq!(pop3::credential(&r, &current)?, "inbound-test");
    assert!(profile::secret(&r.root, "pop3:1:interrupted")?.is_none());
    let protected = std::fs::read_to_string(r.root.join("credentials.dpapi.json"))?;
    assert!(!protected.contains("smtp-test") && !protected.contains("inbound-test"));
    Ok(())
}

#[test]
fn quarantined_original_can_stay_blocked_across_switch_and_pop_restart() -> Result<()> {
    let (_profile,store,old)=setup()?;
    let mut db=store.db()?;
    let stop=AtomicBool::new(false);
    let (server,_)=session(4);
    network::imap_inventory(&store,&old,server,&stop,&|_|{},true)?;
    let id:i64=db.query_row("SELECT id FROM messages WHERE message_id='<2@example.test>'",[],|r|r.get(0))?;
    let before=store::message(&db,id)?;
    let path=s(&before,"raw_path");
    let sample=tempfile::tempdir()?;
    // A harmless test file is moved out of the data folder after a successful IMAP fetch.
    std::fs::rename(store.root.join(path),sample.path().join("isolated.txt"))?;
    let error=check_files(&store,&db,1,&stop,&|_|{}).unwrap_err();
    let issue=error.downcast_ref::<crate::switch_file::FileIssue>().unwrap();
    let question=crate::switch_file::review(&store,&db,1,issue)?;
    let review=&question["fileReview"];
    assert_eq!(review["file"],path);
    assert_eq!(review["subject"],before["subject"]);
    assert_eq!(store::account(&db,1)?,old);
    assert!(crate::switch_file::confirm(&store,&db,2,s(review,"token")).is_err());
    assert!(crate::switch_file::confirm(&store,&db,1,"wrong").is_err());
    assert_eq!(store::message(&db,id)?["body_state"],"full");

    crate::switch_file::confirm(&store,&db,1,s(review,"token"))?;
    assert!(crate::switch_file::confirm(&store,&db,1,s(review,"token")).is_err());
    let marked=store::message(&db,id)?;
    assert_eq!(marked["body_state"],"blocked");
    assert_eq!(marked["unread"],before["unread"]);
    assert_eq!(marked["folder_id"],before["folder_id"]);
    assert_eq!(marked["raw_path"],"");
    assert_eq!(marked["body_text"],"");
    assert!(!store.root.join(path).exists());
    let (server,trace)=session(4);
    network::imap_inventory(&store,&old,server,&stop,&|_|{},true)?;
    assert!(!trace.borrow().iter().any(|s|s.to_ascii_uppercase().contains("BODY.PEEK[]")));
    check_files(&store,&db,1,&stop,&|_|{})?;
    let completed=finish(&mut db,&old,&new_access(&old)?,"test-pop",&stop)?;
    assert_eq!(completed["blocked"],1);
    assert_eq!(completed["messages"],4);
    let reopened=Store::open(&store.root)?;
    let (pop,wire)=pop_import_tests::sync(&reopened,1,"hold-2",header(2).trim_end())?;
    assert_eq!(pop["matched"],1,"{pop}");
    assert!(!wire.contains("RETR") && !wire.contains("DELE"),"{wire}");
    assert_eq!(store::message(&db,id)?["body_state"],"blocked");
    assert!(!store.root.join(path).exists());
    let full:i64=db.query_row("SELECT count(*) FROM messages WHERE account_id=1 AND body_state='full'",[],|r|r.get(0))?;
    assert_eq!(full,3);
    Ok(())
}

#[test]
fn general_storage_or_stale_message_does_not_authorize_an_exception() -> Result<()> {
    let (_dir,store,old)=setup()?;
    let db=store.db()?;
    let stop=AtomicBool::new(false);
    let (server,_)=session(2);
    network::imap_inventory(&store,&old,server,&stop,&|_|{},true)?;
    let m=store::one(&db,"SELECT id,raw_path FROM messages WHERE account_id=1 ORDER BY id LIMIT 1",[])?;
    let (id,raw)=(n(&m,"id"),s(&m,"raw_path"));
    let denied=anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    let issue=crate::switch_file::isolated(&store,id,raw,raw,&denied,true).unwrap();
    assert!(crate::switch_file::isolated(&store,id,raw,"../outside",&denied,true).is_none());
    let review=crate::switch_file::review(&store,&db,1,&issue)?;
    db.execute("UPDATE messages SET source_key=source_key||'-changed' WHERE id=?",[id])?;
    assert!(crate::switch_file::confirm(&store,&db,1,s(&review["fileReview"],"token")).is_err());
    std::fs::rename(store.root.join("raw"),store.root.join("raw-unmounted"))?;
    assert!(crate::switch_file::isolated(&store,id,raw,raw,&denied,false).is_none());
    assert!(check_files(&store,&db,1,&stop,&|_|{}).unwrap_err().downcast_ref::<crate::switch_file::FileIssue>().is_none());
    assert_eq!(store::account(&db,1)?,old);
    assert_eq!(preview(&db,1)?["blocked"],0);
    assert!(!crate::switch_file::virus(&std::io::Error::from_raw_os_error(5)));
    for code in [225,226] {assert!(crate::switch_file::virus(&std::io::Error::from_raw_os_error(code)));}
    Ok(())
}

#[cfg(unix)]
#[test]
fn denied_file_offers_review_but_denied_folder_stops_the_switch() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let (_dir,store,old)=setup()?;
    let db=store.db()?;
    let stop=AtomicBool::new(false);
    let (server,_)=session(2);
    network::imap_inventory(&store,&old,server,&stop,&|_|{},true)?;
    let raw:String=db.query_row("SELECT raw_path FROM messages WHERE account_id=1 ORDER BY id LIMIT 1",[],|r|r.get(0))?;
    let file=store.root.join(&raw);
    let dir=store.root.join("raw");
    let check=|p:&std::path::Path| -> Result<Option<anyhow::Error>> {
        let old=std::fs::metadata(p)?.permissions();
        std::fs::set_permissions(p,std::fs::Permissions::from_mode(0o000))?;
        let error=check_files(&store,&db,1,&stop,&|_|{}).err();
        std::fs::set_permissions(p,old)?;
        Ok(error)
    };
    if let Some(single)=check(&file)? { // A privileged Unix test runner can read mode 000.
        assert!(single.downcast_ref::<crate::switch_file::FileIssue>().is_some());
        let folder=check(&dir)?.expect("denied folder");
        assert!(folder.downcast_ref::<crate::switch_file::FileIssue>().is_none());
    }
    assert_eq!(preview(&db,1)?["blocked"],0);
    assert_eq!(store::account(&db,1)?,old);
    Ok(())
}

#[cfg(windows)]
#[test]
fn win32_access_denied_can_name_only_the_affected_message() -> Result<()> {
    let (_dir,store,old)=setup()?;
    let db=store.db()?;
    let (server,_)=session(2);
    network::imap_inventory(&store,&old,server,&AtomicBool::new(false),&|_|{},true)?;
    let m=store::one(&db,"SELECT id,raw_path FROM messages WHERE account_id=1 ORDER BY id LIMIT 1",[])?;
    let raw=s(&m,"raw_path");
    let path=store.root.join(raw);
    let original=std::fs::metadata(&path)?.permissions();
    let mut protected=original.clone();
    protected.set_readonly(true);
    std::fs::set_permissions(&path,protected)?;
    let result=std::fs::OpenOptions::new().write(true).open(&path);
    std::fs::set_permissions(&path,original)?;
    let error=result.unwrap_err();
    assert_eq!(error.raw_os_error(),Some(5));
    let issue=crate::switch_file::isolated(&store,n(&m,"id"),raw,raw,&error.into(),true).expect("single-file access denial");
    let review=crate::switch_file::review(&store,&db,1,&issue)?;
    assert_eq!(review["fileReview"]["file"],raw);
    assert_eq!(preview(&db,1)?["blocked"],0);
    Ok(())
}
