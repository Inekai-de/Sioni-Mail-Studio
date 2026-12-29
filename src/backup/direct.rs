use super::*;
use rusqlite::TransactionBehavior;
use std::{
    collections::HashMap,
    io::{self, BufWriter},
    path::PathBuf,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

// A message removed from the UI during a backup can still belong to its snapshot.
// Delay physical unlink only; recheck live references when releasing the snapshot.
static DEFERRED: LazyLock<Mutex<HashMap<PathBuf, BTreeSet<String>>>> =
    LazyLock::new(Mutex::default);
pub(crate) fn defer_removal(store: &Store, path: &str) -> bool {
    let mut map = DEFERRED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(paths) = map.get_mut(&store.root) {
        paths.insert(path.to_owned());
        true
    } else {
        false
    }
}
pub(crate) struct Retain<'a>(&'a Store);
impl<'a> Retain<'a> {
    pub(crate) fn new(store: &'a Store) -> Result<Self> {
        let _files = crate::mime::MAIL_FILES
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut map = DEFERRED.lock().unwrap_or_else(|e| e.into_inner());
        ensure!(
            !map.contains_key(&store.root),
            "Eine Sicherung läuft bereits."
        );
        map.insert(store.root.clone(), BTreeSet::new());
        Ok(Self(store))
    }
}
impl Drop for Retain<'_> {
    fn drop(&mut self) {
        let paths = DEFERRED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0.root)
            .unwrap_or_default();
        if !paths.is_empty() {
            if let Ok(db) = self.0.db() {
                let _ = crate::mime::remove_unreferenced(
                    self.0,
                    &db,
                    &paths.into_iter().collect::<Vec<_>>(),
                );
            }
        }
    }
}
pub(super) fn save(
    store: &Store,
    dest: &Path,
    pass: &str,
    portable: bool,
    configuration: bool,
    years: bool,
    c: &AtomicBool,
    progress: transfer::Progress,
) -> Result<Value> {
    ensure!(!crate::vault20::enabled(&store.root)||!pass.trim().is_empty(),"Geschützte Profile erfordern eine Kennwortsicherung.");
    let parent = dest.parent().context("Zielordner fehlt")?;
    ensure!(
        !dest.exists(),
        "Die Sicherungsdatei existiert bereits. Einen neuen Namen wählen."
    );
    let _retain = Retain::new(store)?;
    let prefix = format!(
        "{}.",
        dest.file_name()
            .context("Dateiname fehlt")?
            .to_string_lossy()
    );
    let mut part = tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".partial")
        .tempfile_in(parent)
        .with_context(|| {
            format!(
                "Sicherungsdatei kann im Zielordner nicht angelegt werden: {}",
                parent.display()
            )
        })?;
    progress(json!({"label":"Sicherung wird geschrieben","path":dest,"partial":part.path()}));
    let drive = BufWriter::with_capacity(128 * 1024, part.as_file_mut());
    if pass.is_empty() {
        archive(store, drive, pass, portable, configuration, years, c, progress)?.flush()?;
    } else {
        let sealed = stream::Sealed::new(drive, pass)?;
        archive(store, sealed, pass, portable, configuration, years, c, progress)?.finish()?;
    }
    ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
    progress(json!({"label":"Sicherung wird abgeschlossen","path":dest}));
    part.as_file().sync_all()?;
    verify_output(part.path(),pass,c,progress)?;transfer::check(c)?;
    let bytes = part.as_file().metadata()?.len();
    ensure!(bytes > 0, "Die Sicherungsdatei ist leer.");
    part.persist_noclobber(dest).with_context(|| {
        format!(
            "Sicherungsdatei konnte nicht fertiggestellt werden: {}",
            dest.display()
        )
    })?;
    let mut report =
        json!({"path":dest,"date":store::now(),"encrypted":!pass.is_empty(),"bytes":bytes,"verified201":true,"full201":!configuration,"device201":portable&&!pass.is_empty()});
    if let Err(e) = store
        .db()
        .and_then(|db| store::set(&db, "last_backup", &report))
    {
        report["warning"] = e.to_string().into();
    }
    Ok(report)
}
fn options() -> zip::write::SimpleFileOptions {
    zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .compression_level(Some(1))
        .large_file(true)
}
fn prune_configuration(db: &Connection) -> Result<()> {
    db.pragma_update(None, "foreign_keys", "ON")?;
    db.execute_batch("DELETE FROM messages; DELETE FROM remote_operations; UPDATE folders SET last_uid=0; DELETE FROM settings WHERE key GLOB 'draft_extra_*';")?;
    for table in ["thread_nodes", "pop_downloads"] {
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)",
            [table],
            |r| r.get::<_, bool>(0),
        )? {
            db.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    db.execute_batch("VACUUM")?;
    Ok(())
}
fn missing(db: &Connection, names: &BTreeSet<String>) -> Result<Vec<Value>> {
    let accounts = rows(
        db,
        "SELECT * FROM accounts ORDER BY id",
        [],
    )?;
    Ok(accounts
        .iter()
        .filter(|a| {
            !names.contains(&crate::switch_access::receive_key(a))
                && !(crate::switch_access::common_identity(a) && names.contains(&store::n(a,"id").to_string()))
        })
        .map(|a| a["email"].clone())
        .collect())
}
fn archive<W: Write>(
    store: &Store,
    drive: W,
    pass: &str,
    portable: bool,
    configuration: bool,
    years: bool,
    c: &AtomicBool,
    progress: transfer::Progress,
) -> Result<W> {
    let mut zip = zip::ZipWriter::new_stream(drive);
    zip.start_file("mail.sqlite3", options())?;
    zip.flush()?;
    progress(json!({"label":"Datenbank wird gesichert"}));
    let mut db = store.db()?;
    if configuration {
        // This mode explicitly excludes mail. Alter only an in-memory SQLite copy.
        let mut clean = Connection::open_in_memory()?;
        if crate::vault20::enabled(&store.root){
            // A keyed pager cannot back up into an unkeyed pager. Read committed pages in RAM.
            let pages=db.serialize("main")?;
            ensure!(pages.len()>=100 && pages.len()<=i32::MAX as usize && pages.starts_with(b"SQLite format 3\0"),"Für diese Datenbank eine vollständige Sicherung wählen.");
            let data=pages[..18].chain(&[1u8,1][..]).chain(&pages[20..]);
            clean.deserialize_read_exact("main",data,pages.len(),false)?;
            clean.create_collation("SIONI_NAME",crate::mail_sort::compare)?;
        }else{
            let copy = rusqlite::backup::Backup::new(&db, &mut clean)?;
            loop {
                use rusqlite::backup::StepResult::*;
                ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
                match copy.step(512)? {
                    Done => break,
                    Busy | Locked => std::thread::sleep(Duration::from_millis(10)),
                    _ => std::thread::yield_now(),
                }
            }
        }
        prune_configuration(&clean)?;
        db = clean;
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    ensure!(tx.query_row("PRAGMA quick_check",[],|row|row.get::<_,String>(0))?=="ok","Datenbankprüfung der Sicherung fehlgeschlagen.");
    // sqlite_dbpage reads through SQLite's pager. One MVCC snapshot includes committed WAL pages
    // while concurrent writers keep using the live profile. No intermediate database or full ZIP.
    let total: i64 = tx.query_row("PRAGMA page_count", [], |r| r.get(0))?;
    let mut hash = Sha256::new();
    let mut page = 0;
    let mut last = Instant::now();
    {
        let mut stmt = tx.prepare("SELECT pgno,data FROM sqlite_dbpage('main') ORDER BY pgno")?;
        let mut pages = stmt.query([])?;
        while let Some(row) = pages.next()? {
            ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
            page += 1;
            ensure!(row.get::<_, i64>(0)? == page, "Datenbankseite fehlt.");
            let bytes = row.get_ref(1)?.as_blob()?;
            zip.write_all(bytes)?;
            hash.update(bytes);
            if last.elapsed() >= Duration::from_millis(250) {
                progress(json!({"label":"Datenbank wird gesichert","current":page,"total":total}));
                last = Instant::now();
            }
        }
    }
    ensure!(
        page == total && total > 0,
        "Datenbanksicherung unvollständig."
    );
    let mut sums = BTreeMap::from([("mail.sqlite3".to_owned(), format!("{:x}", hash.finalize()))]);
    let mut refs = reference_names(&tx)?;
    refs.remove("mail.sqlite3");
    let mut details = json!({});
    let local = portable && pass.is_empty();
    if portable {
        let (file, data, names) = if local {
            let (bytes, names) = mail_credentials::pack(&store.root, &tx)?;
            (mail_credentials::ENTRY, bytes, names)
        } else {
            let (clear, names) = profile::export_secrets(&store.root)?;
            (
                "credentials.transfer.enc",
                seal_credentials(&clear, pass, false)?,
                names,
            )
        };
        zip.start_file(file, options())?;
        sums.insert(file.to_owned(), digest_stream(&data[..], &mut zip, c)?);
        details = json!({"mode":if configuration{"configuration"}else{"full"},"credential_count":names.len(),"missing_logins":missing(&tx,&names)?});
    }
    let year_files=if years{
        ensure!(portable&&!configuration&&!pass.trim().is_empty(),"Verschlüsselte Vollsicherung erforderlich");
        details["years22"]=true.into();
        let data=years22(&tx)?;ensure!(!data.is_empty(),"Keine Jahresarchive vorhanden");data
    }else{BTreeMap::new()};
    tx.commit()?;
    for (name,value) in year_files{
        transfer::check(c)?;
        zip.start_file(&name,options())?;
        let hash=if name.ends_with(".json"){digest_stream(value.as_bytes(),&mut zip,c)?}else{
            let path=store.local_file(&name,"Jahresarchiv")?;
            let got=digest_stream(File::open(path)?,&mut zip,c)?;
            ensure!(got==value,"Beschädigtes Jahresarchiv · {name}");got
        };
        sums.insert(name,hash);
    }
    if portable {
        crate::openpgp::visit_keyring(store, |relative, path| {
            let name = format!("openpgp/{relative}");
            zip.start_file(&name, options())?;
            let hash = if local && relative.contains('/') {
                let clear = zeroize::Zeroizing::new(fs::read(path)?);
                digest_stream(&profile::crypt(&clear, false)?[..], &mut zip, c)?
            } else {
                digest_stream(File::open(path)?, &mut zip, c)?
            };
            sums.insert(name, hash);
            Ok(())
        })?;
    }
    let total = refs.len();
    progress(json!({"label":"Mails und Anhänge werden gesichert","current":0,"total":total}));
    let mut buffer = vec![0u8; 128 * 1024];
    for (i, name) in refs.into_iter().enumerate() {
        let path = store
            .local_file(&name, name.split('/').next().unwrap())
            .with_context(|| format!("Datei im Profil fehlt oder ist nicht lesbar: {name}"))?;
        let file = File::open(&path)?;
        // Starting a deflater for a tiny message costs more than copying its
        // payload. Common compressed attachments already carry their own codec.
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let store_bytes = file.metadata()?.len() <= 384 || matches!(ext.as_str(),
            "zip" | "7z" | "gz" | "jpg" | "jpeg" | "png" | "webp" | "mp3" | "mp4" | "docx" | "xlsx" | "pptx");
        let format = if store_bytes { options().compression_method(zip::CompressionMethod::Stored).compression_level(None) } else { options() };
        zip.start_file(&name, format)?;
        sums.insert(name, copy_hashed(file, &mut zip, c, &mut buffer, |_| {})?);
        if i + 1 == total || last.elapsed() >= Duration::from_millis(250) {
            progress(
                json!({"label":"Mails und Anhänge werden gesichert","current":i+1,"total":total}),
            );
            last = Instant::now();
        }
    }
    zip.start_file("manifest.json", options())?;
    let mut manifest_out = BufWriter::with_capacity(64 * 1024, &mut zip);
    serde_json::to_writer(
        &mut manifest_out,
        &json!({"format":"sioni-mail","version":if local{4}else if portable{2}else{1},"created":store::now(),"credentials":if local{"mail-portable"}else if portable{"portable"}else{"excluded"},"details":details,"files":sums}),
    )?;
    manifest_out.flush()?;
    drop(manifest_out);
    Ok(zip.finish()?.into_inner())
}
pub(super) fn local_access(dir: &Path, m: &mut Value, apply: bool, c: &AtomicBool) -> Result<()> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let path = dir.join("credentials.dpapi.json");
    let mut vault = profile::read_json(&path)?;
    let items = vault.as_object_mut().context("Anmeldedatei ungültig.")?;
    let old = items.len();
    items.retain(|_, v| {
        v.as_str()
            .and_then(|s| STANDARD.decode(s).ok())
            .and_then(|b| profile::crypt(&b, true).ok().map(zeroize::Zeroizing::new))
            .is_some()
    });
    let names = items.keys().cloned().collect();
    let missing_count = old - items.len();
    let db = snapshot_reader(&dir.join("mail.sqlite3"))?;
    m["details"]["missing_logins"] = json!(missing(&db, &names)?);
    drop(db);
    let mut inaccessible = 0;
    let sums = m["files"].as_object_mut().context("Prüfsummen fehlen")?;
    let keys: Vec<_> = sums
        .keys()
        .filter(|n| {
            n.starts_with("openpgp/private-keys-v1.d/")
                || n.starts_with("openpgp/openpgp-revocs.d/")
        })
        .cloned()
        .collect();
    for name in keys {
        ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
        let key = dir.join(&name);
        let encrypted = fs::read(&key)?;
        match profile::crypt(&encrypted, true).map(zeroize::Zeroizing::new) {
            Ok(clear) => {
                if apply {
                    fs::write(&key, &*clear)?;
                    sums.insert(name, json!(digest_stream(&clear[..], io::sink(), c)?));
                }
            }
            Err(_) => {
                inaccessible += 1;
                if apply {
                    fs::remove_file(&key)?;
                    sums.remove(&name);
                }
            }
        }
    }
    if apply {
        if missing_count > 0 {
            profile::write_json(&path, &vault)?;
            sums.insert(
                "credentials.dpapi.json".into(),
                json!(digest_stream(File::open(&path)?, io::sink(), c)?),
            );
        }
        fs::create_dir_all(dir.join("openpgp"))?;
        m["version"] = 2.into();
        m["credentials"] = "local".into();
    }
    m["details"]["unavailableKeys"] = inaccessible.into();
    if apply {
        profile::write_json(&dir.join("manifest.json"), m)?;
    }
    Ok(())
}

// Re-open the completed archive with the same authenticated stream as restore.
// No plaintext staging tree is needed for routine daily checks.
fn verify_output(path:&Path,pass:&str,c:&AtomicBool,show:Progress)->Result<()> {
 show(json!({"label":"Wiederherstellbarkeit prüfen"}));
 let (_,encrypted)=read_archive(path,pass,path.parent().unwrap(),c,show,ArchiveScope::Full,|input|{
    let mut zip=zip::ZipArchive::new(input)?;
    let manifest:Value=serde_json::from_reader(zip.by_name("manifest.json")?)?;
    ensure!(manifest["format"]=="sioni-mail","Unbekanntes Sicherungsformat.");
    let files=manifest["files"].as_object().context("Prüfsummen fehlen.")?;
    ensure!(files.contains_key("mail.sqlite3")&&zip.len()==files.len()+1,"Dateiliste unvollständig.");
    let mut buffer=vec![0;128*1024];
    let mut last=Instant::now();
    for (i,(name,expected)) in files.iter().enumerate(){
        transfer::check(c)?;
        let mut f=zip.by_name(name)?;
        let sum=copy_hashed(&mut f,io::sink(),c,&mut buffer,|_|{})?;
        ensure!(expected==&sum,"Sicherung nicht bestätigt. Datei {name} überprüfen.");
        if i+1==files.len()||last.elapsed()>=Duration::from_millis(300){
            show(json!({"label":"Sicherung prüfen","current":i+1,"total":files.len()}));last=Instant::now();
        }
    }
    if manifest["version"]==2 {
      let mut blob=Vec::new();zip.by_name("credentials.transfer.enc")?.read_to_end(&mut blob)?;
      let clear=seal_credentials(&blob,pass,true)?;
      ensure!(serde_json::from_slice::<serde::de::IgnoredAny>(&clear).is_ok(),"Anmeldedaten nicht lesbar.");
    }
    Ok(())
 })?;
 ensure!(encrypted==!pass.is_empty(),"Sicherungsschutz stimmt nicht.");
 Ok(())
}
