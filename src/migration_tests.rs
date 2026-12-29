use crate::{
    backup, folder_navigation, mailboxes, mime, profile,
    store::{self, Store},
};
use anyhow::Result;
use serde_json::json;
use std::{fs, sync::atomic::AtomicBool};

#[test]
fn device_backup_configuration_full_tamper_and_existing_profile() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = Store::open(&dir.path().join("source"))?;
    let db = source.db()?;
    db.execute(
        "INSERT INTO accounts(email,enabled) VALUES('office@example.test',1)",
        [],
    )?;
    folder_navigation::initialize(&db)?;
    let folder = mailboxes::create(&db, &json!({"name":"Privat"}))?;
    folder_navigation::favorite(&db, &json!({"id":folder,"op":"add"}))?;
    let mail = mime::store_raw(
        &source,
        &db,
        b"From: x@example.test\r\nSubject: Umzug\r\n\r\nBestand",
        folder,
        None,
        None,
        None,
    )?;
    db.execute("INSERT INTO favorite_labels(name,color) VALUES('Studio','#1ab7c9')", [])?;
    let favorite = db.last_insert_rowid();
    crate::favorites::apply(&db, mail, favorite)?;
    db.execute("UPDATE folders SET last_uid=88", [])?;
    store::set(&db, "signature_1", &json!("Viele Grüße\nChris"))?;
    store::set(&db, "mail_image_senders", &json!(["images@example.test"]))?;
    store::set(&db, "collapsed_folders", &json!([format!("f{folder}")]))?;
    store::set(
        &db,
        &format!("draft_extra_{mail}"),
        &json!({"bcc":"copy@example.test"}),
    )?;
    crate::rules::sender_rule(&db, 1, "blocked@example.test", Some(true))?;
    let task = crate::planning::save_task(
        &db,
        &json!({"title":"Nachfassen","source_message":mail,"notes":"Bleibt erhalten","steps":[{"text":"Anrufen","done":false}]}),
    )?;
    let pgp = source.root.join("test-openpgp");
    fs::create_dir_all(pgp.join("private-keys-v1.d"))?;
    fs::write(pgp.join("pubring.kbx"), b"fixture-public")?;
    fs::write(
        pgp.join("private-keys-v1.d/0123456789ABCDEF0123456789ABCDEF01234567.key"),
        b"fixture-private",
    )?;
    fs::write(pgp.join("gpg.conf"), b"not portable")?;
    let stop = AtomicBool::new(false);
    for configuration in [false, true] {
        let target = dir.path().join(if configuration {
            "configuration.sionimail"
        } else {
            "full.sionimail"
        });
        backup::export_profile(
            &source,
            &target,
            "Gerätewechsel-Test-2026",
            configuration,
            &stop,
            &|_| {},
        )?;
        assert!(!fs::read(&target)?
            .windows(b"office@example.test".len())
            .any(|x| x == b"office@example.test"));
        let dest = Store::open(&dir.path().join(if configuration {
            "config-destination"
        } else {
            "full-destination"
        }))?;
        let local = store::folder(&dest.db()?, None, "Posteingang", "inbox", None)?;
        mime::store_raw(
            &dest,
            &dest.db()?,
            b"From: old@example.test\r\nSubject: Vorher\r\n\r\nAlt",
            local,
            None,
            None,
            None,
        )?;
        assert!(backup::stage(&dest, &target, "falsch", &stop).is_err());
        assert!(!dest.root.join("pending_restore").exists());
        assert_eq!(store::list(&dest.db()?, &json!({"kind":"all"}))?.len(), 1);
        let info = backup::preview(&dest, &target, "Gerätewechsel-Test-2026", &stop)?;
        assert_eq!(info["accounts"][0]["email"], "office@example.test");
        assert_eq!(info["messages"], if configuration { 0 } else { 1 });
        assert!(!dest.root.join("pending_restore").exists());
        backup::stage(&dest, &target, "Gerätewechsel-Test-2026", &stop)?;
        backup::at_start(&dest.root)?;
        let reopened = Store::open(&dest.root)?;
        let other = reopened.db()?;
        let restored_color: String = other.query_row(
            "SELECT l.color FROM sender_favorites f JOIN favorite_labels l ON l.id=f.label_id WHERE f.sender='x@example.test' AND l.name='Studio'",
            [], |r| r.get(0))?;
        assert_eq!(restored_color, "#1ab7c9");
        if !configuration { assert_eq!(store::message(&other,mail)?["favorite_color"],"#1ab7c9"); }
        assert_eq!(
            store::setting(&other, "signature_1", json!(null))?,
            "Viele Grüße\nChris"
        );
        assert_eq!(
            crate::rules::sender_status(&other, 1, "blocked@example.test")?,
            Some(true)
        );
        assert!(store::summary(&other)?["favorite_folders"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["folder_id"] == folder));
        assert_eq!(
            store::list(&other, &json!({"kind":"all"}))?.len(),
            if configuration { 0 } else { 1 }
        );
        let restored = crate::planning::tasks(&other)?
            .into_iter()
            .find(|v| v["id"] == task)
            .unwrap();
        assert_eq!(restored["notes"], "Bleibt erhalten");
        assert_eq!(restored["steps"][0]["text"], "Anrufen");
        if configuration {
            assert!(restored["source_message"].is_null());
            assert_eq!(
                other.query_row("SELECT max(last_uid) FROM folders", [], |r| r
                    .get::<_, i64>(0))?,
                0
            );
        }
        assert_eq!(
            fs::read(reopened.root.join("openpgp/pubring.kbx"))?,
            b"fixture-public"
        );
        assert!(!reopened.root.join("openpgp/gpg.conf").exists());
        let previous = fs::read_dir(&dest.root)?
            .filter_map(|e| e.ok())
            .find(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("Vor_Wiederherstellung_")
            })
            .unwrap()
            .path();
        assert_eq!(
            store::list(&Store::open(&previous)?.db()?, &json!({"kind":"all"}))?[0]["subject"],
            "Vorher"
        );
        let mut bad = fs::read(&target)?;
        let at = bad.len() / 2;
        bad[at] ^= 1;
        let corrupt = dir.path().join(if configuration {
            "bad-config"
        } else {
            "bad-full"
        });
        fs::write(&corrupt, bad)?;
        assert!(backup::stage(&reopened, &corrupt, "Gerätewechsel-Test-2026", &stop).is_err());
        assert!(!reopened.root.join("pending_restore").exists());
    }
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "Windows-DPAPI integration for release packaging"]
fn portable_credentials_reprotected_with_windows_dpapi() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = Store::open(&dir.path().join("old-device"))?;
    let db = source.db()?;
    db.execute("INSERT INTO accounts(email,auth_type,enabled) VALUES('password@example.test','password',1),('oauth@example.test','oauth2',1)",[])?;
    folder_navigation::initialize(&db)?;
    store::set(&db, "sync_enabled", &json!(true))?;
    for (key, value) in [
        ("1", "fixture-pass-öä-2026"),
        ("oauth:2", "{\"refresh_token\":\"fixture-refresh-token\"}"),
        ("oauth-app:google", "{\"client_id\":\"fixture-client\"}"),
        ("dav:7", "fixture-dav-password"),
    ] {
        profile::save_secret(&source.root, key, Some(value))?;
    }
    let inbox = store::folder(&db, Some(1), "Entwürfe", "drafts", None)?;
    let queued=mime::store_raw(&source,&db,b"From: password@example.test\r\nTo: nobody@example.test\r\nSubject: Wartend\r\n\r\nNicht senden",inbox,Some(1),None,None)?;
    db.execute("INSERT INTO scheduled_mail(message_id,token,due,state,envelope) VALUES(?,'fixture-token',1,'ready','{}')",[queued])?;
    let path = dir.path().join("device.sionimail");
    let stop = AtomicBool::new(false);
    backup::export_profile(
        &source,
        &path,
        "portable-test-password",
        false,
        &stop,
        &|_| {},
    )?;
    let fresh = Store::open(&dir.path().join("new-device"))?;
    let info = backup::preview(&fresh, &path, "portable-test-password", &stop)?;
    assert_eq!(info["details"]["credential_count"], 4);
    assert_eq!(info["details"]["missing_logins"], json!([]));
    backup::stage(&fresh, &path, "portable-test-password", &stop)?;
    assert_ne!(
        fs::read(source.root.join("credentials.dpapi.json"))?,
        fs::read(fresh.root.join("pending_restore/credentials.dpapi.json"))?
    );
    backup::at_start(&fresh.root)?;
    let reopened = Store::open(&fresh.root)?;
    let db = reopened.db()?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM accounts WHERE enabled=1", [], |r| r
            .get::<_, i64>(
            0
        ))?,
        2
    );
    assert_eq!(
        profile::secret(&reopened.root, "1")?.as_deref(),
        Some("fixture-pass-öä-2026")
    );
    assert_eq!(
        profile::secret(&reopened.root, "oauth:2")?.as_deref(),
        Some("{\"refresh_token\":\"fixture-refresh-token\"}")
    );
    assert_eq!(
        profile::secret(&reopened.root, "dav:7")?.as_deref(),
        Some("fixture-dav-password")
    );
    assert_eq!(store::setting(&db, "sync_enabled", json!(false))?, true);
    assert_eq!(
        db.query_row(
            "SELECT state FROM scheduled_mail WHERE message_id=?",
            [queued],
            |r| r.get::<_, String>(0)
        )?,
        "error"
    );
    Ok(())
}

#[test]
fn portable_folder_follows_the_executable_and_recognizes_older_profiles() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Mail Studio Portable");
    fs::create_dir_all(root.join("OpenPGP/bin"))?;
    fs::write(root.join("portable.flag"), b"")?;
    assert_eq!(profile::portable_profile(&root)?, root);
    let old = root.join("Daten");
    fs::create_dir_all(&old)?;
    fs::write(old.join("mail.sqlite3"), b"existing")?;
    assert_eq!(profile::portable_profile(&root)?, old);
    fs::rename(old.join("mail.sqlite3"), old.join("mail.sqlite3-wal"))?;
    assert_eq!(profile::portable_profile(&root)?, old);
    fs::write(root.join("mail.sqlite3"), b"direct")?;
    assert_eq!(profile::portable_profile(&root)?, root);
    let moved = tmp.path().join("USB Kopie");
    fs::rename(root, &moved)?;
    assert_eq!(profile::portable_profile(&moved)?, moved);
    assert_eq!(fs::read(moved.join("Daten/mail.sqlite3-wal"))?, b"existing");
    Ok(())
}

#[test]
fn restoring_portable_keyring_keeps_the_bundled_program_and_profile_path() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("Portable");
    fs::create_dir_all(root.join("OpenPGP/bin"))?;
    fs::write(root.join("portable.flag"), b"")?;
    let program = root.join("OpenPGP/bin/gpg.exe");
    fs::write(&program, b"bundled program")?;
    let store = Store::open(&root)?;
    let ring = profile::keyring_path(&root);
    assert_eq!(ring, root.join("Schluesselbund"));
    fs::create_dir(&ring)?;
    let keys = ring.join("pubring.kbx");
    fs::write(&keys, b"test keys")?;
    let stop = AtomicBool::new(false);
    let package = tmp.path().join("keys.sionimail");
    let pass = "local-test-2026";
    backup::export_profile(&store, &package, pass, false, &stop, &|_| {})?;
    fs::write(&keys, b"intervening data")?;
    backup::stage(&store, &package, pass, &stop)?;
    backup::at_start(&root)?;
    assert_eq!(fs::read(&program)?, b"bundled program");
    assert_eq!(fs::read(&keys)?, b"test keys");
    assert_eq!(profile::portable_profile(&root)?, root);
    Ok(())
}
