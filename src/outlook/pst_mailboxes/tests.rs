use super::*;
use rusqlite::params;

fn setup(store: &Store) -> Result<(i64, i64, i64, Vec<u8>)> {
    let db = store.db()?;
    db.execute("INSERT INTO accounts(id,name,email,enabled) VALUES(1,'Familie','a@example.test',0),(2,'Firma','b@example.test',0)",[])?;
    let family = store::folder(
        &db,
        Some(1),
        "Privat/Schule",
        "custom",
        Some("Privat/Schule"),
    )?;
    store::folder(&db, Some(1), "Privat/Leer", "custom", Some("Privat/Leer"))?;
    let other = store::folder(
        &db,
        Some(2),
        "Privat/Schule",
        "custom",
        Some("Privat/Schule"),
    )?;
    let raw=b"From: Schule <s@example.test>\r\nTo: a@example.test\r\nBcc: b@example.test\r\nDate: Sat, 21 Nov 2026 08:12:53 +0100\r\nSubject: Elternbrief\r\nMessage-ID: <same@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=f\r\n\r\n--f\r\nContent-Type: text/plain\r\n\r\nBitte lesen.\r\n--f\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=Termin.bin\r\nContent-Transfer-Encoding: base64\r\n\r\nAQIDBA==\r\n--f--\r\n".to_vec();
    db.execute(
        "UPDATE folders SET delimiter='/' WHERE remote_name IS NOT NULL",
        [],
    )?;
    let message = mime::store_raw(store, &db, &raw, family, Some(1), None, None)?;
    mime::store_raw(store, &db, &raw, other, Some(2), None, None)?;
    db.execute(
        "UPDATE messages SET unread=0,starred=1,category='Schule' WHERE id=?",
        [message],
    )?;
    let lid = db.query_row(
        "INSERT INTO favorite_labels(name,color) VALUES('Familienpost','#117755') RETURNING id",
        [],
        |r| r.get::<_, i64>(0),
    )?;
    db.execute(
        "INSERT INTO message_favorites VALUES(?,?)",
        params![message, lid],
    )?;
    Ok((family, other, message, raw))
}

#[test]
fn snapshot_keeps_accounts_separate_and_preserves_raw_attachments_flags_and_color() -> Result<()> {
    let t = tempfile::tempdir()?;
    let app = Store::open(&t.path().join("Quelle"))?;
    let (folder, _, mid, raw) = setup(&app)?;
    let stop = AtomicBool::new(false);
    let work = tempfile::tempdir()?;
    let mut db = app.db()?;
    let _keep = backup::Retain::new(&app)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let plan = Plan::read(&tx, 1, "Familie")?;
    assert_eq!(plan.ids, vec![(mid, folder)]);
    assert!(plan.folders.values().any(|p| p == &["Privat", "Leer"]));
    assert!(plan.folders.values().any(|p| p == &["Privat", "Schule"]));
    // A read-state change on the live connection during export must not split the snapshot.
    app.db()?
        .execute("UPDATE messages SET unread=1 WHERE id=?", [mid])?;
    plan.write(work.path())?;
    let mut pages = Pages {
        store: &app,
        db: &tx,
        plan: &plan,
        work: work.path(),
        next: 0,
        sequence: 0,
        original_bytes: 0,
        proof: BufWriter::new(File::create_new(work.path().join("proof"))?),
    };
    pages.fill(&stop)?;
    let v: Value = serde_json::from_slice(&fs::read(work.path().join("page-00000000.jsonl"))?)?;
    let proof: Value = serde_json::from_slice(&fs::read(work.path().join("proof"))?)?;
    assert_eq!(v["unread"], false);
    assert_eq!(v["bcc"], "b@example.test");
    assert_eq!(v["category"], "Schule");
    assert_eq!(v["favorite"]["label"]["color"], "#117755");
    assert_eq!(fs::read(v["raw"].as_str().unwrap())?, raw);
    assert_eq!(proof["sha"], mime::digest(&raw));
    assert_eq!(proof["parts"][0]["sha"], mime::digest(&[1, 2, 3, 4]));
    assert_eq!(proof["parts"][0]["filename"], "Termin.bin");
    let actual = app
        .db()?
        .query_row("SELECT unread FROM messages WHERE id=?", [mid], |r| {
            r.get::<_, i64>(0)
        })?;
    assert_eq!(actual, 1);
    Ok(())
}

#[test]
fn blocked_or_headers_only_mailbox_is_never_reported_complete() -> Result<()> {
    let t = tempfile::tempdir()?;
    let app = Store::open(t.path())?;
    let (_, _, mid, _) = setup(&app)?;
    let db = app.db()?;
    db.execute(
        "UPDATE messages SET body_state='headers',raw_path='' WHERE id=?",
        [mid],
    )?;
    assert_eq!(inventory(&db, 1)?["headers"], 1);
    assert!(Plan::read(&db, 1, "Familie").is_err());
    db.execute("UPDATE messages SET body_state='blocked' WHERE id=?", [mid])?;
    assert_eq!(inventory(&db, 1)?["unavailable"], 1);
    assert!(Plan::read(&db, 1, "Familie").is_err());
    assert_eq!(Plan::read(&db, 2, "Firma")?.ids.len(), 1);
    Ok(())
}

#[test]
fn publish_preserves_existing_files_and_cancellation_preserves_the_last_copy() -> Result<()> {
    let t = tempfile::tempdir()?;
    let dest = t.path();
    let existing = dest.join("mail@example.test.pst");
    fs::write(&existing, b"bestehende Datei")?;
    let staged = dest.join("work.tmp");
    fs::write(&staged, b"neue Datei")?;
    let path = publish(&staged, dest, "mail@example.test", &AtomicBool::new(false))?;
    assert_eq!(path.file_name().unwrap(), "mail@example.test (2).pst");
    assert_eq!(fs::read(existing)?, b"bestehende Datei");
    assert_eq!(fs::read(&path)?, b"neue Datei");
    fs::write(&staged, b"unvollstaendig")?;
    assert!(publish(&staged, dest, "mail@example.test", &AtomicBool::new(true)).is_err());
    assert_eq!(fs::read(path)?, b"neue Datei");
    assert_eq!(next_file(dest, "NUL", 1), dest.join("_NUL.pst"));
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "requires a configured classic Outlook installation and the packaged adapters beside the Windows test executable"]
fn classic_outlook_writes_reopens_and_reimports_unchanged_mime() -> Result<()> {
    let t = tempfile::tempdir()?;
    let app = Store::open(&t.path().join("Quelle"))?;
    let (_, _, _, raw) = setup(&app)?;
    let stop = AtomicBool::new(false);
    let owners = vec![(1, "a@example.test".into()), (2, "b@example.test".into())];
    let result = export(&app, &owners, t.path(), &stop, &|_| {})?;
    assert_eq!(result["issues"], json!([]), "{result}");
    assert_eq!(result["files"].as_array().unwrap().len(), 2);
    let out = t.path().join("Import");
    fs::create_dir(&out)?;
    crate::outlook::extract(
        &t.path().join("a@example.test.pst"),
        &out,
        &stop,
        &|_| {},
        &mut |_| Ok(()),
    )?;
    let mut dirs = vec![out];
    let mut found = 0;
    while let Some(dir) = dirs.pop() {
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|x| x == "eml") {
                assert_eq!(fs::read(path)?, raw);
                found += 1;
            }
        }
    }
    assert_eq!(found, 1);
    Ok(())
}
