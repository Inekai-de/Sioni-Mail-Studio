use super::*;
use crate::{automatic_backup as schedule, mime};
use std::cell::Cell;

#[test]
fn immediate_passwordless_plan_writes_in_target_and_restores_a_live_snapshot() -> Result<()> {
    let t = tempfile::tempdir()?;
    let store = Store::open(&t.path().join("profile"))?;
    let out = t.path().join("Ziel mit Ä");
    fs::create_dir(&out)?;
    let db = store.db()?;
    let fid = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let raw=b"From: a@example.test\r\nSubject: Testmail\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=parts\r\n\r\n--parts\r\nContent-Type: text/plain\r\n\r\nHallo\r\n--parts\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=test.bin\r\n\r\nTestdaten\r\n--parts--\r\n";
    let id = mime::store_raw(&store, &db, raw, fid, None, None, None)?;
    let names = mime::file_references(&db, id)?;
    assert!(names.len() >= 2);
    let cfg = schedule::configure(
        &store,
        &json!({"folder":out,"keep":5,"enabled":true,"passwordProtected":false}),
    )?;
    assert_eq!(cfg["configured"], true);
    assert_eq!(cfg["passwordProtected"], false);
    assert!(cfg["last"].is_null());
    let stop = AtomicBool::new(false);
    let saw = Cell::new(false);
    let removed = Cell::new(false);
    let progress = |p: Value| {
        if p["label"] == "Datenbank wird gesichert" && !saw.get() {
            let mut files = fs::read_dir(&out).unwrap();
            let f = files.next().unwrap().unwrap();
            assert!(files.next().is_none());
            assert!(f.file_name().to_string_lossy().ends_with(".partial"));
            assert!(f.metadata().unwrap().len() > 0);
            saw.set(true);
        }
        if p["label"] == "Mails und Anhänge werden gesichert" && !removed.replace(true) {
            let other = store.db().unwrap();
            other
                .execute("DELETE FROM messages WHERE id=?", [id])
                .unwrap();
            mime::remove_unreferenced(&store, &other, &names).unwrap();
            assert!(store.root.join(&names[0]).is_file());
        }
    };
    let saved = schedule::run(&store, false, &stop, &progress)?;
    let path = Path::new(s(&saved, "path"));
    assert!(saw.get() && removed.get());
    assert!(path.is_file());
    assert_eq!(fs::read_dir(&out)?.count(), 1);
    assert!(!store.root.join(&names[0]).exists());
    assert!(!encrypted(path)?);
    assert!(schedule::run(&store, false, &stop, &|_| {})?.is_null());
    let dest = Store::open(&t.path().join("restore"))?;
    let info = preview(&dest, path, "", &stop)?;
    assert_eq!(info["messages"], 1);
    stage(&dest, path, "", &stop)?;
    at_start(&dest.root)?;
    assert_eq!(
        fs::read(
            dest.root
                .join(names.iter().find(|n| n.starts_with("raw/")).unwrap())
        )?,
        raw
    );
    assert_eq!(
        dest.db()?
            .query_row("SELECT COUNT(*) FROM attachments", [], |r| r
                .get::<_, i64>(0))?,
        1
    );
    Ok(())
}
#[test]
fn fresh_device_restores_long_attachment_names_and_reports_real_progress() -> Result<()> {
    use std::cell::RefCell;
    let t = tempfile::tempdir()?;
    let source = Store::open(&t.path().join("source"))?;
    let dest = Store::open(&t.path().join("neues Gerät"))?;
    let archive = t.path().join("Familie.sionimail");
    let stop = AtomicBool::new(false);
    let db = source.db()?;
    db.execute("INSERT INTO accounts(id,email,enabled) VALUES(3,'family@example.test',1)", [])?;
    // Simulate a vault entry the destination Windows account cannot decrypt.
    profile::write_json(&source.root.join("credentials.dpapi.json"), &json!({"3":"AA=="}))?;
    let fid = store::folder(&db, Some(3), "Posteingang", "inbox", None)?;
    let attachment = format!("Familienpost{}.pdf", "a".repeat(134));
    let raw = format!("From: a@example.test\r\nSubject: Anhang\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=sep\r\n\r\n--sep\r\nContent-Type: text/plain\r\n\r\nHallo\r\n--sep\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"{attachment}\"\r\n\r\nTestdaten\r\n--sep--\r\n");
    let id = mime::store_raw(&source, &db, raw.as_bytes(), fid, Some(3), None, None)?;
    let stored = mime::file_references(&db, id)?.into_iter().find(|n| n.starts_with("attachments/")).unwrap();
    assert!(stored.rsplit('/').next().unwrap().len()>150);
    export_profile(&source, &archive, "", false, &stop, &|_| {})?;
    let events = RefCell::new(Vec::<Value>::new());
    let note = |p| events.borrow_mut().push(p);
    let info = preview_with_progress(&dest, &archive, "", &stop, &note)?;
    assert_eq!(info["messages"],1);
    assert_eq!(info["details"]["missing_logins"],json!(["family@example.test"]));
    for (phase, total) in [("profile-extract",5), ("profile-verify",4)] {
        let log = events.borrow();
        let measured:Vec<_>=log.iter().filter(|v|v["phase"]==phase).collect();
        assert_eq!(measured.first().unwrap()["current"],0);
        assert_eq!(measured.last().unwrap()["current"],total);
        assert!(measured.iter().all(|v|v["total"]==total));
        let read_payload = measured.iter().any(|v|v["fileCurrent"].as_u64().unwrap_or(0)>0);
        assert_eq!(read_payload, phase == "profile-extract", "The importer should hash each payload while writing");
    }
    assert!(!dest.root.join("pending_restore").exists());
    let cancel = AtomicBool::new(false);
    assert!(stage_with_progress(&dest, &archive, "", &cancel, &|p| {
        if p["phase"]=="profile-extract" && p["fileCurrent"].is_number() {cancel.store(true,Ordering::Release);}
    }).unwrap_err().to_string().contains("Abgebrochen"));
    assert!(!dest.root.join("pending_restore").exists());
    let restored = stage_with_progress(&dest, &archive, "", &stop, &note)?;
    assert_eq!(restored["messages"],1);
    assert_eq!(dest.db()?.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,0);
    fs::remove_file(&archive)?;
    let manifest = ready_to_open(&dest)?;
    install_verified(&dest.root, &manifest)?;
    at_start(&dest.root)?;
    assert_eq!(fs::read(dest.root.join(stored))?,b"Testdaten");
    assert_eq!(dest.db()?.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(dest.db()?.query_row("SELECT enabled FROM accounts WHERE id=3",[],|r|r.get::<_,i64>(0))?,1);
    Ok(())
}
#[test]
fn changed_staged_message_never_replaces_the_live_profile() -> Result<()> {
    let t = tempfile::tempdir()?;
    let source = Store::open(&t.path().join("Quelle"))?;
    let target = Store::open(&t.path().join("Ziel"))?;
    let archive = t.path().join("Post.sionimail");
    let stop = AtomicBool::new(false);
    let db = source.db()?;
    let inbox = store::folder(&db,None,"Posteingang","inbox",None)?;
    mime::store_raw(&source,&db,b"From: qa@example.test\r\nSubject: Archiv\r\n\r\nOriginal",inbox,None,None,None)?;
    let rel: String = db.query_row("SELECT raw_path FROM messages",[],|row|row.get(0))?;
    export_profile(&source,&archive,"",false,&stop,&|_| {})?;
    stage(&target,&archive,"",&stop)?;
    let staged = target.root.join("pending_restore").join(rel);
    let initial_time = staged.metadata()?.modified()?;
    let mut data = fs::read(&staged)?;
    *data.last_mut().unwrap() ^= 1;
    fs::write(&staged, &data)?;
    File::options().write(true).open(&staged)?.set_modified(initial_time)?;
    assert!(ready_to_open(&target).unwrap_err().to_string().contains("Prüfsumme"));
    assert_eq!(target.db()?.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,0);
    assert!(!target.root.join("restore_state.json").exists());
    Ok(())
}
#[cfg(unix)]
#[test]
fn streaming_zip64_records_real_sizes_after_four_gib() -> Result<()> {
    use std::io::{self, Seek, SeekFrom, Write};
    // Only the padding occupies a hole in this test file. All headers, the
    // final mail and the directory are written by the production ZIP writer.
    struct Sparse<'a> { file: File, padding: &'a [u8] }
    impl Write for Sparse<'_> {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if bytes.as_ptr() == self.padding.as_ptr() {
                self.file.seek(SeekFrom::Current(bytes.len() as i64))?;
                return Ok(bytes.len());
            }
            self.file.write(bytes)
        }
        fn flush(&mut self) -> io::Result<()> { self.file.flush() }
    }
    let zeros = vec![0u8; 1024 * 1024];
    let end = (1u64 << 32) + 1;
    let mut writer = zip::ZipWriter::new_stream(Sparse { file:tempfile::tempfile()?, padding:&zeros });
    writer.start_file("padding", zip::write::SimpleFileOptions::default().large_file(true).compression_method(zip::CompressionMethod::Stored))?;
    for _ in 0..4096 { writer.write_all(&zeros)?; }
    writer.write_all(&zeros[..1])?;
    let payload=b"Testmail";
    writer.start_file("mail.eml", zip::write::SimpleFileOptions::default().large_file(true).compression_method(zip::CompressionMethod::Deflated))?;
    writer.write_all(payload)?;
    let mut file=writer.finish()?.into_inner().file;
    let mut reader=zip::ZipArchive::new(&mut file)?;
    {
        let member=reader.by_name("padding")?;
        assert_eq!((member.size(),member.compressed_size()),(end,end));
    }
    let mut member=reader.by_name("mail.eml")?;
    let central=member.central_header_start();
    let compressed=member.compressed_size();
    let offset=member.header_start();
    assert!(offset>end);
    let mut result=Vec::new();
    member.read_to_end(&mut result)?;
    assert_eq!(result,payload);
    drop(member);
    drop(reader);
    // Inspect the central header independently of the ZIP reader.
    file.seek(SeekFrom::Start(central+20))?;
    let mut sizes=[0u8;8];
    file.read_exact(&mut sizes)?;
    assert_eq!(sizes,[255;8]);
    file.seek(SeekFrom::Start(central+46+8))?;
    let mut fields=[0u8;28];
    file.read_exact(&mut fields)?;
    assert_eq!(&fields[..4],&[1,0,24,0]);
    let word=|at:usize|u64::from_le_bytes(fields[at..at+8].try_into().unwrap());
    assert_eq!((word(4),word(12),word(20)),(payload.len() as u64,compressed,offset));
    Ok(())
}
#[test]
fn cancellation_and_missing_destination_leave_no_completed_backup() -> Result<()> {
    let t = tempfile::tempdir()?;
    let st = Store::open(&t.path().join("p"))?;
    let out = t.path().join("Ziel");
    fs::create_dir(&out)?;
    schedule::configure(&st, &json!({"folder":out,"keep":3,"enabled":true}))?;
    let cancel = AtomicBool::new(false);
    assert!(
        schedule::run(&st, true, &cancel, &|v| if v["partial"].is_string() {
            cancel.store(true, Ordering::Release);
        })
        .is_err()
    );
    assert_eq!(fs::read_dir(&out)?.count(), 0);
    assert!(schedule::status(&st)?["last"].is_null());
    fs::remove_dir(&out)?;
    assert!(schedule::run(&st, true, &AtomicBool::new(false), &|_| {}).is_err());
    let info = schedule::status(&st)?;
    assert!(s(&info, "lastError").contains("nicht erreichbar"));
    assert!(info["last"].is_null());
    Ok(())
}
#[test]
fn short_passwords_and_legacy_archives_are_readable_and_tampering_fails() -> Result<()> {
    let t = tempfile::tempdir()?;
    let st = Store::open(&t.path().join("p"))?;
    let p = t.path().join("one.sionimail");
    let c = AtomicBool::new(false);
    export_profile(&st, &p, " ", false, &c, &|_| {})?;
    assert!(encrypted(&p)?);
    let read = Cell::new(0);
    let size = fs::metadata(&p)?.len();
    assert_eq!(preview_with_progress(&st, &p, " ", &c, &|event|{
        if event["phase"]=="profile-decrypt" {
            assert_eq!(event["total"],size);
            assert!(event["current"].as_u64().unwrap()>=read.get());
            read.set(event["current"].as_u64().unwrap());
        }
    })?["version"], 2);
    assert_eq!(read.get(),size);
    assert!(preview(&st, &p, "", &c).is_err());
    assert!(preview(&st, &p, "z", &c).is_err());
    let mut damaged = fs::read(&p)?;
    damaged.pop();
    fs::write(t.path().join("truncated"), damaged)?;
    assert!(preview(&st, &t.path().join("truncated"), " ", &c).is_err());
    let zip = t.path().join("old.zip");
    backup(&st, &zip, "", &c, &|_| {})?;
    let old = t.path().join("old.sionimail");
    crypt(&zip, &old, "ä", false, &c, &|_| {})?;
    assert_eq!(preview(&st, &old, "ä", &c)?["version"], 1);
    Ok(())
}
#[cfg(windows)]
#[test]
fn windows_passwordless_device_backup_rebinds_mail_logins_and_keeps_private_keys_local() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let st = Store::open(&dir.path().join("p"))?;
    let out = dir.path().join("out");
    fs::create_dir(&out)?;
    let db = st.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,enabled) VALUES(3,'family@example.test',1)",
        [],
    )?;
    profile::save_secret(&st.root, "3", Some("not-in-the-archive"))?;
    let pgp = profile::keyring_path(&st.root);
    fs::create_dir_all(pgp.join("private-keys-v1.d"))?;
    let key = "private-keys-v1.d/0123456789ABCDEF0123456789ABCDEF01234567.key";
    fs::write(pgp.join(key), b"test-private-key")?;
    let update = |protect, pass| {
        schedule::configure(
            &st,
            &json!({"folder":out,"keep":5,"enabled":true,"passwordProtected":protect,"password":pass}),
        )
    };
    update(true, "ä")?;
    assert_eq!(update(true, "")?["passwordProtected"], true);
    let c = AtomicBool::new(false);
    let enc = schedule::run(&st, true, &c, &|_| {})?;
    assert_eq!(
        preview(&st, Path::new(s(&enc, "path")), "ä", &c)?["messages"],
        0
    );
    assert_eq!(update(false, "")?["passwordProtected"], false);
    let rep = schedule::run(&st, false, &c, &|_| {})?;
    let file = Path::new(s(&rep, "path"));
    let dest = Store::open(&dir.path().join("restored"))?;
    let source_protected=profile::read_json(&st.root.join("credentials.dpapi.json"))?["3"].clone();
    let mut zip=zip::ZipArchive::new(File::open(file)?)?;
    assert!(zip.by_name("credentials.dpapi.json").is_err());
    let logins:Value=serde_json::from_reader(zip.by_name(mail_credentials::ENTRY)?)?;
    assert_eq!(logins["mail"]["3"],"not-in-the-archive");
    assert!(logins["windows"]["3"].is_null());
    drop(zip);
    let work = tempfile::tempdir()?;
    let (contents, _) = unpack(file, "", work.path(), &c, &|_| {})?;
    assert_ne!(
        fs::read(contents.join("openpgp").join(key))?,
        b"test-private-key"
    );
    assert!(
        !fs::read_to_string(contents.join("credentials.dpapi.json"))?
            .contains("not-in-the-archive")
    );
    assert_ne!(profile::read_json(&contents.join("credentials.dpapi.json"))?["3"],source_protected);
    stage(&dest, file, "", &c)?;
    at_start(&dest.root)?;
    assert_eq!(
        profile::secret(&dest.root, "3")?.as_deref(),
        Some("not-in-the-archive")
    );
    assert_eq!(
        fs::read(profile::keyring_path(&dest.root).join(key))?,
        b"test-private-key"
    );
    Ok(())
}

#[test]
fn device_restore_keeps_account_and_sync_choices_and_records_missing_logins() -> Result<()> {
    let temp=tempfile::tempdir()?;
    let profile=Store::open(temp.path())?;
    let db=profile.db()?;
    db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(1,'on@example.test',1),(2,'off@example.test',0)")?;
    store::set(&db,"sync_enabled",&json!(false))?;
    neutralize(&profile.root,true,&json!(["on@example.test","off@example.test"]))?;
    assert_eq!(store::account(&db,1)?["enabled"],1);
    assert_eq!(store::account(&db,2)?["enabled"],0);
    assert_eq!(store::setting(&db,"sync_enabled",Value::Null)?,false);
    assert_eq!(store::setting(&db,"last_restore",Value::Null)?["kept_account_states"],true);
    Ok(())
}

#[test]
fn old_restore_defaults_to_resume_only_for_unresolved_accounts() -> Result<()> {
    let temp=tempfile::tempdir()?;
    let profile=Store::open(temp.path())?;
    let db=profile.db()?;
    db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(1,'missing@example.test',0),(2,'paused@example.test',0),(3,'later@example.test',0);
        INSERT INTO mail_activity(account,finished) VALUES(3,'2026-06-02')")?;
    store::set(&db,"last_restore",&json!({"date":"2026-06-01","portable":true,"missing_logins":["missing@example.test","later@example.test"]}))?;
    drop(db);
    let reopened=Store::open(temp.path())?;
    let state=crate::service::run(&reopened,"snapshot",&json!({}),&AtomicBool::new(false),&|_|{})?;
    assert_eq!(state["accounts"][0]["restore_pending"],1);
    assert_eq!(state["accounts"][1]["restore_pending"],0);
    assert_eq!(state["accounts"][2]["restore_pending"],0);
    Ok(())
}

#[test]
fn switch_reuses_only_matching_incoming_server_family_and_username() -> Result<()> {
    use crate::switch_access;
    let temp=tempfile::tempdir()?;
    let store=Store::open(temp.path())?;
    let db=store.db()?;
    db.execute_batch("INSERT INTO accounts(id,email,protocol,imap_host,username) VALUES
        (1,'login@gmx.de','imap','imap.gmx.net','login@gmx.de'),
        (2,'other@gmx.de','pop3','pop.gmx.net','other@gmx.de')")?;
    let a=switch_access::defaults(&store,1)?;
    let b=switch_access::defaults(&store,2)?;
    assert_eq!((s(&a,"host"),&a["reuse"]),("pop.gmx.net",&Value::Bool(true)));
    assert_eq!((s(&b,"host"),&b["reuse"]),("imap.gmx.net",&Value::Bool(true)));
    let account=store::account(&db,1)?;
    for (host,user) in [("pop.gmx.net.invalid","login@gmx.de"),("pop.gmx.net","other@gmx.de")]{
        let e=switch_access::password(&store,&account,&json!({"host":host,"username":user}),"pop3").unwrap_err();
        assert!(e.to_string().contains("für diesen Server"));
    }
    Ok(())
}

#[test]
fn encrypted_years22()->Result<()>{
    let t=tempfile::tempdir()?;
    let st=Store::open(&t.path().join("source22"))?;
    let dest=Store::open(&t.path().join("target22"))?;
    let db=st.db()?;
    let fid=store::folder(&db,None,"Archiv","archive",None)?;
    let raw=b"From: a@example.test\r\nSubject: Jahre 22\r\n\r\nArchivtest\r\n";
    let mid=mime::store_raw(&st,&db,raw,fid,None,None,None)?;
    let key=mime::digest(raw);
    let rel=format!("Jahresarchiv/2025/{key}.eml");
    fs::create_dir_all(st.root.join("Jahresarchiv/2025"))?;
    fs::write(st.root.join(&rel),raw)?;
    let cmd=|q:Value|->Result<Value>{let mut other=st.db()?;crate::studio16::run(&st,&mut other,&q)};
    cmd(json!({"op":"estimate22"}))?;
    db.execute("INSERT INTO vault17(mid,folder,rev,digest,yr,parts) VALUES(?,?,0,?,2025,0)",rusqlite::params![mid,fid,key])?;
    assert_eq!(estimate22(&st,&db)?["bytes"].as_u64().unwrap()>raw.len() as u64,true);
    let q=json!({"op":"read22","folders":[fid]});
    assert_eq!(cmd(q.clone())?["ok"],1);
    let path=t.path().join("2025.sionimail");
    let stop=AtomicBool::new(false);
    assert!(with_years22(&st,&path,"",&stop,&|_|{}).is_err());
    let pass="Test-Archiv-22!";
    with_years22(&st,&path,pass,&stop,&|_|{})?;
    assert!(encrypted(&path)?);
    let source=st.root.join(format!("raw/{key}.eml"));
    fs::write(&source,b"corrupt")?;assert_eq!(cmd(q.clone())?["bad"],1);
    fs::remove_file(source)?;assert_eq!(cmd(q)?["missing"],1);
    drop(db);drop(st);
    fs::remove_dir_all(t.path().join("source22"))?;
    stage(&dest,&path,pass,&stop)?;
    let staged=dest.root.join("pending_restore").join(&rel);
    fs::write(&staged,b"tamper")?;
    assert!(ready_to_open(&dest).is_err());
    fs::write(&staged,raw)?;
    let m=ready_to_open(&dest)?;
    let target=dest.root.join("Jahresarchiv");
    fs::create_dir(&target)?;fs::write(target.join("old"),b"keep")?;
    assert!(install_verified(&dest.root,&m).is_err());
    assert_eq!(fs::read(target.join("old"))?,b"keep");
    fs::rename(&target,dest.root.join("old-year"))?;
    install_verified(&dest.root,&m)?;
    assert_eq!(fs::read(dest.root.join(rel))?,raw);
    let mut db=dest.db()?;
    let result=crate::studio16::run(&dest,&mut db,&json!({"op":"migrate17","year":2025}))?;
    assert_eq!(result["ok"],1);assert_eq!(result["bad"],0);
    println!("Manifest nach Gerätewechsel {result}");
    Ok(())
}
