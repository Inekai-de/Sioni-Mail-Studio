use super::*;
use crate::tests::{raw, session};

fn mailbox() -> Result<(tempfile::TempDir, Store)> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,protocol,imap_host,imap_port,smtp_host,username) VALUES
        (1,'test@example.test','pop3','pop.example.test',995,'smtp.example.test','test'),
        (2,'other@example.test','imap','mail.other.test',993,'smtp.other.test','other')",
        [],
    )?;
    crate::folder_navigation::initialize(&db)?;
    Ok((dir, store))
}
fn target(old: &Value) -> Result<Value> {
    checked_target(
        old,
        &json!({"host":"imap.example.test","port":993,"security":"ssl","username":"test-imap"}),
        false,
    )
}
fn review(db: &Connection, count: u32) -> Result<Review> {
    let (mut connection, wire) = session(count);
    let stop = AtomicBool::new(false);
    let (boxes, messages) = inventory(&mut connection, true, &stop, &|_| {})?;
    assert!(wire.borrow().iter().all(|line| {
        let cmd = line.split_once(' ').unwrap().1;
        ["LOGIN ", "LIST ", "EXAMINE ", "UID SEARCH ", "UID FETCH "]
            .iter()
            .any(|prefix| cmd.starts_with(prefix))
            && (!cmd.starts_with("UID FETCH ") || cmd.contains("BODY.PEEK[HEADER]"))
    }));
    let (mut again, commands) = session(count);
    assert_eq!(inventory(&mut again, false, &stop, &|_| {})?.0, boxes);
    assert!(!commands.borrow().iter().any(|line| line.contains("FETCH")));
    let local = Local::read(db, 1)?;
    Ok(Review {
        token: "test".into(),
        time: Instant::now(),
        account: store::account(db, 1)?,
        settings: Value::Null,
        local_hash: local.fingerprint()?,
        plan: plan(&local, &boxes, &messages),
        boxes,
    })
}
#[test]
fn preview_then_return_to_imap_preserves_local_filing_and_next_sync_matches_uid() -> Result<()> {
    let (_dir, store) = mailbox()?;
    let mut db = store.db()?;
    let custom = store::folder(&db, Some(1), "Büro", "custom", None)?;
    let matched = mime::store_raw(&store, &db, &raw(1), custom, Some(1), None, Some("pop-one"))?;
    let local = mime::store_raw(
        &store,
        &db,
        &raw(7),
        custom,
        Some(1),
        None,
        Some("pop-seven"),
    )?;
    db.execute(
        "UPDATE messages SET unread=0,starred=1,category='Privat' WHERE id=?",
        [matched],
    )?;
    db.execute(
        "INSERT INTO folder_favorites(folder_id,position) VALUES(?,91)",
        [custom],
    )?;
    let old = store::account(&db, 1)?;
    let other = store::account(&db, 2)?;
    let review = review(&db, 2)?;
    let summary = review.plan.summary(&review.boxes, "test");
    assert_eq!(
        (
            n(&summary, "matched"),
            n(&summary, "missing"),
            n(&summary, "serverOnly")
        ),
        (1, 1, 1)
    );
    assert_eq!(store::account(&db, 1)?, old);
    let stop = AtomicBool::new(false);
    let tx = db.transaction()?;
    assert_eq!(
        n(
            &apply(
                &tx,
                &old,
                &target(&old)?,
                "separate",
                &review,
                &HashSet::new(),
                &stop
            )?,
            "queued"
        ),
        0
    );
    tx.commit()?;
    let account = store::account(&db, 1)?;
    assert_eq!(s(&account, "protocol"), "imap");
    assert_eq!(
        (
            s(&account, "imap_username"),
            s(&account, "username"),
            s(&account, "smtp_host")
        ),
        ("test-imap", "test", "smtp.example.test")
    );
    assert_eq!(store::account(&db, 2)?, other);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM protocol_endpoints WHERE account=1",
            [],
            |row| row.get::<_, usize>(0)
        )?,
        2
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM import_server_folders", [], |row| {
            row.get::<_, usize>(0)
        })?,
        0
    );
    let (sync, wire) = session(2);
    network::imap_inventory(&store, &account, sync, &stop, &|_| {}, false)?;
    assert!(!wire
        .borrow()
        .iter()
        .any(|line| line.contains("APPEND") || line.contains("CREATE ")));
    let m = store::message(&db, matched)?;
    assert_eq!(
        (
            n(&m, "folder_id"),
            s(&m, "uid"),
            n(&m, "unread"),
            n(&m, "starred"),
            s(&m, "category")
        ),
        (custom, "1", 0, 1, "Privat")
    );
    assert!(store::message(&db, local)?["uid"].is_null());
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM messages WHERE account_id=1",
            [],
            |row| row.get::<_, usize>(0)
        )?,
        3
    );
    let reopened = Store::open(&store.root)?;
    let db = reopened.db()?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM folder_favorites WHERE folder_id=?",
            [custom],
            |row| row.get::<_, usize>(0)
        )?,
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM imported_imap_mail WHERE publish<>0",
            [],
            |row| row.get::<_, usize>(0)
        )?,
        0
    );
    Ok(())
}
#[test]
fn optional_upload_only_queues_selected_mails_and_creates_missing_parents() -> Result<()> {
    let (_dir, store) = mailbox()?;
    let mut db = store.db()?;
    let nested = store::folder(&db, Some(1), "Familie/Schule/Briefe", "custom", None)?;
    let other = store::folder(&db, Some(1), "Privat", "custom", None)?;
    let chosen = mime::store_raw(&store, &db, &raw(7), nested, Some(1), None, None)?;
    let skipped = mime::store_raw(&store, &db, &raw(8), other, Some(1), None, None)?;
    let old = store::account(&db, 1)?;
    let r = review(&db, 0)?;
    let tx = db.transaction()?;
    assert!(apply(
        &tx,
        &old,
        &target(&old)?,
        "test",
        &r,
        &HashSet::from([321000]),
        &AtomicBool::new(false)
    )
    .is_err());
    let res = apply(
        &tx,
        &old,
        &target(&old)?,
        "test",
        &r,
        &HashSet::from([nested]),
        &AtomicBool::new(false),
    )?;
    tx.commit()?;
    assert_eq!(n(&res, "queued"), 1);
    assert_eq!(
        db.query_row(
            "SELECT message FROM imported_imap_mail WHERE publish=1",
            [],
            |row| row.get::<_, i64>(0)
        )?,
        chosen
    );
    assert!(store::message(&db, skipped)?["uid"].is_null());
    let chain=store::rows(&db,"WITH RECURSIVE above(folder,parent,leaf,depth) AS (SELECT folder,parent,leaf,1 FROM import_server_folders WHERE folder=?
      UNION ALL SELECT q.folder,q.parent,q.leaf,depth+1 FROM import_server_folders q JOIN above ON q.folder=above.parent)
      SELECT leaf FROM above ORDER BY depth DESC",[nested])?;
    assert_eq!(
        chain.iter().map(|v| s(v, "leaf")).collect::<Vec<_>>(),
        ["Familie", "Schule", "Briefe"]
    );
    Ok(())
}
#[test]
fn ambiguous_local_copies_stay_local_and_cancel_rolls_back_both_endpoints() -> Result<()> {
    let (_dir, store) = mailbox()?;
    let mut db = store.db()?;
    let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
    for i in 1..=2 {
        for tag in ["a", "b"] {
            let mut body = raw(i);
            body.extend_from_slice(tag.as_bytes());
            mime::store_raw(
                &store,
                &db,
                &body,
                inbox,
                Some(1),
                None,
                Some(&format!("copy-{i}-{tag}")),
            )?;
        }
    }
    let old = store::account(&db, 1)?;
    let r = review(&db, 1)?;
    assert_eq!(n(&r.plan.summary(&r.boxes, "test"), "uncertain"), 4);
    {
        let tx = db.transaction()?;
        assert!(apply(
            &tx,
            &old,
            &target(&old)?,
            "unused",
            &r,
            &HashSet::new(),
            &AtomicBool::new(true)
        )
        .is_err());
    }
    assert_eq!(store::account(&db, 1)?, old);
    assert_eq!(
        db.query_row("SELECT count(*) FROM protocol_endpoints", [], |row| row
            .get::<_, usize>(
            0
        ))?,
        0
    );
    Ok(())
}
#[test]
fn cached_endpoint_is_scoped_to_the_account_host_and_username() -> Result<()> {
    let (_dir, store) = mailbox()?;
    let db = store.db()?;
    let old = store::account(&db, 1)?;
    let imap = target(&old)?;
    switch_access::remember(&db, &imap)?;
    let defaults = switch_access::defaults(&store, 1)?;
    assert_eq!(
        (
            s(&defaults, "host"),
            s(&defaults, "username"),
            on(&defaults["reuse"])
        ),
        ("imap.example.test", "test-imap", true)
    );
    assert!(switch_access::password(
        &store,
        &old,
        &json!({"host":"other.test","username":"test-imap"}),
        "imap"
    )
    .is_err());
    assert!(switch_access::password(
        &store,
        &old,
        &json!({"host":"imap.example.test","username":"other"}),
        "imap"
    )
    .is_err());
    Ok(())
}
