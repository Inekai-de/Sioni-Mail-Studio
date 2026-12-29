use crate::{
    profile,
    store::{self, rows, s, Store},
    transfer::{self, ImportMeter, Progress},
};
use aes_gcm::{
    aead::{AeadInPlace, KeyInit},
    Aes256Gcm, Nonce, Tag,
};
use anyhow::{anyhow, ensure, Context, Result};
use rand::{rngs::OsRng, RngCore};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
mod stream;
mod handoff;
pub(crate) use handoff::{PreparedRestore, WrittenFile, WrittenFiles};
mod direct;
pub(crate) mod mail_credentials;
#[cfg(test)]
mod direct_tests;
pub(crate) use direct::{defer_removal, Retain};
const MAGIC: &[u8] = b"SIONIMAIL-ENC-1\n";
const OLD: &[&str] = &[
    "mail.sqlite3",
    "mail.sqlite3-wal",
    "mail.sqlite3-shm",
    "raw",
    "attachments",
    "credentials.dpapi.json",
    "openpgp",
];
const NEW: &[&str] = &[
    "mail.sqlite3",
    "raw",
    "attachments",
    "credentials.dpapi.json",
    "openpgp",
];
fn snapshot_reader(path:&Path)->Result<Connection>{
    // The backup is a closed SQLite snapshot. Immutable access avoids creating WAL/SHM sidecars in a staged restore.
    let mut uri = url::Url::from_file_path(path.canonicalize()?)
        .map_err(|_| anyhow!("Ungültiger Datenbankpfad."))?;
    uri.set_query(Some("mode=ro&immutable=1"));
    let db = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    db.pragma_update(None, "trusted_schema", "OFF")?;
    Ok(db)
}
fn references(path:&Path)->Result<BTreeSet<String>>{
    let db=snapshot_reader(path)?;
    ensure!(
        db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? == "ok",
        "Die Datenbank ist beschädigt."
    );
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Datenbankverweise ungültig."
    );
    for t in [
        "accounts",
        "folders",
        "messages",
        "attachments",
        "contacts",
        "events",
        "tasks",
        "rules",
        "settings",
    ] {
        ensure!(
            db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=? AND type='table')",
                [t],
                |r| r.get::<_, bool>(0)
            )?,
            "Tabelle {t} fehlt."
        );
    }
    reference_names(&db)
}
fn reference_names(db:&Connection)->Result<BTreeSet<String>>{
    let mut set = BTreeSet::from(["mail.sqlite3".to_owned()]);
    for (group, q) in [
        (
            "raw/",
            "SELECT DISTINCT raw_path AS path FROM messages WHERE raw_path!=''",
        ),
        ("attachments/", "SELECT DISTINCT path FROM attachments"),
    ] {
        let mut stmt = db.prepare(q)?;
        let mut paths = stmt.query([])?;
        while let Some(row) = paths.next()? {
            let p: String = row.get(0)?;
            ensure!(
                p.starts_with(group)
                    && !p.contains(['\\', ':', '\0'])
                    && p.split('/').all(|x| !matches!(x, "" | "." | "..")),
                "Unsicherer Profilverweis."
            );
            set.insert(p);
        }
    }
    Ok(set)
}
pub(crate) fn digest_stream(from: impl Read, to: impl Write, c: &AtomicBool) -> Result<String> {
    digest_with_progress(from, to, c, |_| {})
}
fn digest_with_progress(mut from: impl Read, mut to: impl Write, c: &AtomicBool, mut observed: impl FnMut(u64)) -> Result<String> {
    copy_hashed(&mut from, &mut to, c, &mut [0u8; 65536], &mut observed)
}
fn copy_hashed(mut from: impl Read, mut to: impl Write, c: &AtomicBool, bytes: &mut [u8], mut observed: impl FnMut(u64)) -> Result<String> {
    let mut processed = 0;
    let mut h = Sha256::new();
    loop {
        ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
        let l = from.read(bytes)?;
        if l == 0 {
            break;
        }
        h.update(&bytes[..l]);
        to.write_all(&bytes[..l])?;
        processed += l as u64;
        observed(processed);
    }
    Ok(format!("{:x}", h.finalize()))
}
fn crypt(input: &Path, output: &Path, password: &str, decrypt: bool, c: &AtomicBool, show: Progress) -> Result<()> {
    use zeroize::Zeroizing;
    ensure!(!password.is_empty(), "Sicherungskennwort erforderlich.");
    let mut source = File::open(input)?;
    let mut replica = OpenOptions::new()
        .create_new(true)
        .read(true)
        .write(true)
        .open(output)?;
    let mut salt = [0; 16];
    let mut nonce = [0; 12];
    let length = source.metadata()?.len();
    let head = MAGIC.len() as u64 + 28;
    let (offset, count) = if decrypt {
        let mut prefix = vec![0; MAGIC.len()];
        source.read_exact(&mut prefix)?;
        ensure!(
            prefix == MAGIC && length > head + 16,
            "Ungültige verschlüsselte Sicherung."
        );
        source.read_exact(&mut salt)?;
        source.read_exact(&mut nonce)?;
        (0, length - head - 16)
    } else {
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut nonce);
        replica.write_all(MAGIC)?;
        replica.write_all(&salt)?;
        replica.write_all(&nonce)?;
        (head, length)
    };
    ensure!(
        count > 0 && count < ((1u64 << 36) - 32),
        "Ungültige verschlüsselte Archivgröße."
    );
    let mut meter = ImportMeter::new(show, "profile-read", "Sicherungsdatei lesen", "bytes", count);
    let mut copied = 0;
    let mut buffer = [0u8; 65536];
    let mut part = (&mut source).take(count);
    while copied < count {
        transfer::check(c)?;
        let n = part.read(&mut buffer)?;
        ensure!(n > 0, "Unvollständige Sicherung.");
        replica.write_all(&buffer[..n])?;
        copied += n as u64;
        meter.update(copied, "", None);
    }
    meter.finish();
    transfer::import_step(show, "profile-auth", "Kennwort und Sicherung prüfen");
    transfer::check(c)?;
    let mut key = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(
        password.as_bytes(),
        &salt,
        &scrypt::Params::new(15, 8, 1, 32)?,
        key.as_mut(),
    )
    .map_err(|_| anyhow!("Schlüsselableitung fehlgeschlagen."))?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref()).unwrap();
    let mut aad = MAGIC.to_vec();
    aad.extend(salt);
    aad.extend(nonce);
    // This mapping belongs to a private, newly-created temporary file. No other writer sees it.
    let mut mmap = unsafe {
        memmap2::MmapOptions::new()
            .offset(offset)
            .len(count.try_into()?)
            .map_mut(&replica)?
    };
    if decrypt {
        let mut tag = [0; 16];
        source.read_exact(&mut tag)?;
        cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce),
                &aad,
                &mut mmap,
                Tag::from_slice(&tag),
            )
            .map_err(|_| anyhow!("Kennwort falsch oder Sicherung verändert."))?;
    } else {
        let tag = cipher
            .encrypt_in_place_detached(Nonce::from_slice(&nonce), &aad, &mut mmap)
            .map_err(|_| anyhow!("Verschlüsselung fehlgeschlagen."))?;
        replica.seek(SeekFrom::End(0))?;
        replica.write_all(&tag)?;
    }
    transfer::check(c)?;
    mmap.flush()?;
    Ok(())
}
pub fn backup(
    store: &Store,
    dest: &Path,
    pass: &str,
    c: &AtomicBool,
    progress: transfer::Progress,
) -> Result<Value> {
    export(store, dest, pass, false, false, c, progress)
}
pub fn export_profile(
    store: &Store,
    dest: &Path,
    pass: &str,
    configuration: bool,
    c: &AtomicBool,
    progress: transfer::Progress,
) -> Result<Value> {
    export(store, dest, pass, true, configuration, c, progress)
}
pub(crate) fn export(
    store: &Store,
    dest: &Path,
    pass: &str,
    portable: bool,
    configuration: bool,
    c: &AtomicBool,
    progress: transfer::Progress,
) -> Result<Value> {
    direct::save(store,dest,pass,portable,configuration,false,c,progress)
}
pub(crate) fn with_years22(store:&Store,dest:&Path,pass:&str,c:&AtomicBool,show:Progress)->Result<Value>{
    ensure!(!pass.trim().is_empty(),"Für Jahresarchive ist ein Kennwort erforderlich.");
    direct::save(store,dest,pass,true,false,true,c,show)
}
fn years22(db:&Connection)->Result<BTreeMap<String,String>>{
    let mut files=BTreeMap::new();
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='vault17' AND type='table')",[],|r|r.get::<_,bool>(0))?{return Ok(files)}
    let mut index:BTreeMap<i64,Vec<Value>>=BTreeMap::new();
    for row in rows(db,"SELECT v.yr,v.mid,v.digest,m.id AS linked FROM vault17 v LEFT JOIN messages m ON m.id=v.mid ORDER BY v.yr,v.mid",[])?{
        let year=store::n(&row,"yr");let key=s(&row,"digest");
        ensure!(row["linked"]==row["mid"] && (1000..=9999).contains(&year)&&key.len()==64&&key.bytes().all(|b|b.is_ascii_hexdigit()&&!b.is_ascii_uppercase()),"Archivverweis ungültig");
        index.entry(year).or_default().push(json!({"mid":row["mid"],"digest":key}));
        files.insert(format!("Jahresarchiv/{year}/{key}.eml"),key.into());
    }
    for (year,entries) in index{
        let doc=serde_json::to_string(&json!({"year":year,"entries":entries}))?;
        ensure!(doc.len()<32000000,"Archivverzeichnis zu groß");
        files.insert(format!("Jahresarchiv/{year}/Sioni-Archiv.json"),doc);
    }
    Ok(files)
}
pub(crate) fn estimate22(st:&Store,db:&Connection)->Result<Value>{
    let mut bytes=0u64;let mut count=0;
    for (path,value) in years22(db)?{
        if path.ends_with(".json"){bytes+=value.len() as u64;continue}
        count+=1;bytes+=st.local_file(&path,"Jahresarchiv")?.metadata()?.len()
    }
    Ok(json!({"bytes":bytes,"count":count}))
}
fn validate(dir: &Path, c: &AtomicBool, show: Progress, written: Option<&WrittenFiles>, confirmed_manifest: bool) -> Result<Value> {
    transfer::check(c)?;
    transfer::import_step(show, "profile-index", "Datenbank und Ordner prüfen");
    let m = profile::read_json(&dir.join("manifest.json"))?;
    ensure!(
        m["format"] == "sioni-mail" && matches!(m["version"].as_u64(), Some(1 | 2 | 3 | 4)),
        "Keine Sioni-Mail-Sicherung."
    );
    let sums = m["files"].as_object().context("Prüfsummen fehlen")?;
    let mut refs: BTreeSet<String> = if confirmed_manifest {
        sums.keys().cloned().collect()
    } else { references(&dir.join("mail.sqlite3"))? };
    if m["details"]["years22"]==true{
        ensure!(m["version"]==2&&m["details"]["mode"]=="full","Ungültige Archivsicherung.");
        let index=years22(&snapshot_reader(&dir.join("mail.sqlite3"))?)?;
        ensure!(!index.is_empty(),"Archiv fehlt");
        for (path,value) in index{
            let expected=if path.ends_with(".json"){format!("{:x}",Sha256::digest(value.as_bytes()))}else{value};
            ensure!(sums.get(&path).and_then(Value::as_str)==Some(expected.as_str()),"Archivmanifest stimmt nicht");
            refs.insert(path);
        }
    }
    if m["version"] != 1 {
        let entry = match (m["version"].as_u64(),s(&m,"credentials")) {
            (Some(2),"portable") => "credentials.transfer.enc",
            (Some(2),"local") | (Some(3),"windows") => "credentials.dpapi.json",
            (Some(4),"mail-portable") => mail_credentials::ENTRY,
            _ => anyhow::bail!("Ungültige Zugangssicherung."),
        };
        refs.insert(entry.to_owned());
        for name in sums.keys() {
            if let Some(key) = name.strip_prefix("openpgp/") {
                ensure!(
                    crate::openpgp::portable_key_file(key),
                    "Unzulässige Datei im Schlüsselbund."
                );
                refs.insert(name.clone());
            }
        }
    }
    ensure!(
        refs.len() == sums.len() && refs.iter().all(|x| sums.contains_key(x)),
        "Sicherungsinhalt unvollständig."
    );
    let dir = dir.canonicalize()?;
    let mut actual = BTreeMap::new();
    let mut dirs = vec![dir.clone()];
    while let Some(root) = dirs.pop() {
        for e in fs::read_dir(&root)? {
            transfer::check(c)?;
            let e = e?;
            let metadata = e.metadata()?;
            ensure!(!handoff::linked(&metadata), "Verknüpfung in der Sicherung.");
            if metadata.is_dir() {
                dirs.push(e.path());
            } else {
                actual.insert(
                    e.path()
                        .strip_prefix(&dir)?
                        .to_string_lossy()
                        .replace('\\', "/"),
                    if confirmed_manifest { handoff::stamp(&e.path(), &metadata) } else { None },
                );
            }
        }
    }
    actual.remove("manifest.json");
    ensure!(actual.keys().eq(refs.iter()), "Unerwartete Dateien in der Sicherung.");
    let mut meter = ImportMeter::new(show, "profile-verify", "Sicherungsdateien prüfen", "files", refs.len() as u64);
    for (index, name) in refs.into_iter().enumerate() {
        transfer::check(c)?;
        if let Some(file) = written.and_then(|files| files.get(&name)) {
            if !confirmed_manifest || (file.stamp.is_some() && actual[&name] == file.stamp && sums[&name].as_str() == Some(file.digest.as_str())) {
                ensure!(sums[&name].as_str() == Some(file.digest.as_str()), "Prüfsumme stimmt nicht: {name}");
                meter.update(index as u64 + 1, &name, None);
                continue;
            }
        }
        let file = File::open(dir.join(&name)).with_context(|| format!("Sicherungsdatei fehlt oder ist nicht lesbar: {name}"))?;
        let size = file.metadata()?.len();
        let digest = digest_with_progress(file, std::io::sink(), c, |bytes| {
            meter.update(index as u64, &name, Some((bytes,size)));
        })?;
        ensure!(
            digest == sums[&name].as_str().unwrap_or(""),
            "Prüfsumme stimmt nicht: {name}"
        );
    }
    transfer::check(c)?;
    meter.finish();
    Ok(m)
}
#[cfg(test)]
pub fn stage(store: &Store, path: &Path, pass: &str, c: &AtomicBool) -> Result<Value> {
    stage_with_progress(store,path,pass,c,&|_| {})
}
pub fn stage_with_progress(store: &Store, path: &Path, pass: &str, c: &AtomicBool, show: Progress) -> Result<Value> {
    ensure!(
        !store.root.join("pending_restore").exists(),
        "Eine Wiederherstellung wartet auf den Neustart."
    );
    let work = tempfile::tempdir_in(&store.root)?;
    let (dir, mut manifest, files) = unpack_checked(path, pass, work.path(), c, show)?;
    if manifest["details"]["years22"]==true{check_year_target22(&store.root)?;}
    transfer::import_step(show, "profile-access", "Konten und Zugangsdaten vorbereiten");
    transfer::check(c)?;
    if manifest["version"] == 2 {
        ensure!(
            manifest["credentials"] == "portable",
            "Diese Sicherung ist bereits für einen anderen Benutzer vorbereitet."
        );
        let bytes = fs::read(dir.join("credentials.transfer.enc"))?;
        let clear = seal_credentials(&bytes, pass, true)?;
        profile::import_secrets(&dir, &clear)?;
        fs::create_dir_all(dir.join("openpgp"))?;
        fs::remove_file(dir.join("credentials.transfer.enc"))?;
        let sums = manifest["files"]
            .as_object_mut()
            .context("Prüfsummen fehlen.")?;
        sums.remove("credentials.transfer.enc");
        sums.insert(
            "credentials.dpapi.json".into(),
            digest_stream(
                File::open(dir.join("credentials.dpapi.json"))?,
                std::io::sink(),
                c,
            )?
            .into(),
        );
        manifest["credentials"] = "local".into();
        profile::write_json(&dir.join("manifest.json"), &manifest)?;
        // Only the vault and its manifest entry changed after full verification in unpack.
        // Startup validates the staged files again before replacing the live profile.
    }
    if manifest["version"]==3 {direct::local_access(&dir,&mut manifest,true,c)?;}
    transfer::import_step(show, "profile-stage", "Übernahme für den Neustart vorbereiten");
    transfer::check(c)?;
    let db = snapshot_reader(&dir.join("mail.sqlite3"))?;
    let messages: i64 = db.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
    let folders: i64 = db.query_row("SELECT count(*) FROM folders", [], |r| r.get(0))?;
    drop(db);
    let ready = PreparedRestore::new(&dir, files)?;
    transfer::check(c)?;
    fs::rename(dir, store.root.join("pending_restore"))?;
    *store.ready_restore.lock().unwrap_or_else(|e| e.into_inner()) = Some(ready);
    Ok(json!({"restart":true,"messages":messages,"folders":folders,"portable":manifest["version"]==2,"details":manifest["details"]}))
}
pub(crate) fn import_error(error: anyhow::Error) -> anyhow::Error {
    let Some(io) = crate::switch_file::os_error(&error) else { return error };
    let help = if crate::switch_file::virus(io) {
        "Der Virenschutz hat eine Datei gesperrt. Prüfe den Schutzverlauf oder wähle eine andere Sicherung."
    } else {
        match io.kind() {
            std::io::ErrorKind::StorageFull => "Auf dem Laufwerk des Datenordners fehlt Speicherplatz. Schaffe freien Platz und versuche es erneut.",
            std::io::ErrorKind::PermissionDenied => "Der Zugriff wurde verweigert. Prüfe die Leserechte der Sicherungsdatei und die Schreibrechte im Datenordner.",
            std::io::ErrorKind::UnexpectedEof => "Die Sicherung endet vorzeitig. Kopiere die fertige Sicherungsdatei erneut oder wähle eine andere Sicherung.",
            _ => return error,
        }
    };
    error.context(help)
}
pub(crate) fn encrypted(path: &Path) -> Result<bool> {
    let mut prefix = Vec::with_capacity(MAGIC.len());
    File::open(path).context("Sicherungsdatei konnte nicht geöffnet werden.")?
        .take(MAGIC.len() as u64).read_to_end(&mut prefix)?;
    Ok(prefix == MAGIC || prefix == stream::MAGIC)
}
trait ArchiveInput: Read + Seek {}
impl<T: Read + Seek> ArchiveInput for T {}

enum ArchiveScope { Index, Full }

fn read_archive<T>(path:&Path, pass:&str, work:&Path, stop:&AtomicBool, show:Progress, scope:ArchiveScope,
    consume:impl FnOnce(&mut dyn ArchiveInput)->Result<T>) -> Result<(T,bool)> {
    let mut source=File::open(path).context("Sicherungsdatei konnte nicht geöffnet werden.")?;
    let mut prefix=Vec::with_capacity(MAGIC.len());
    Read::take(&mut source,MAGIC.len() as u64).read_to_end(&mut prefix)?;
    source.rewind()?;
    if prefix==stream::MAGIC {
        let size=source.metadata()?.len();
        let progress=|current:u64|show(json!({"activity":"import","phase":"profile-decrypt","label":"Sicherung entschlüsseln","current":current,"total":size,"unit":"bytes"}));
        progress(0);
        let mut archive=stream::Seekable::new(source,pass,stop)?;
        let result=consume(&mut archive)?;
        // A mailbox picker authenticates the manifest and database it actually reads.
        // A full restore authenticates all frames, including bytes omitted by the ZIP reader.
        if matches!(scope,ArchiveScope::Full) {archive.verify_remaining(stop)?;}
        progress(size);
        Ok((result,true))
    } else if prefix==MAGIC {
        drop(source);
        let file=work.join("sicherung.zip");
        crypt(path,&file,pass,true,stop,show)?;
        let result=consume(&mut File::open(&file)?)?;
        fs::remove_file(file)?;
        Ok((result,true))
    } else {
        Ok((consume(&mut source)?,false))
    }
}

// Preview only the signed-in user's chosen file. Large raw messages need not be extracted twice.
pub(crate) fn mail_index(path: &Path, pass: &str, work: &Path, c: &AtomicBool) -> Result<Connection> {
    let (_, encrypted) = read_archive(path,pass,work,c,&|_|{},ArchiveScope::Index,|input| {
        transfer::extract_entries(input, work, c, |name| matches!(name, "manifest.json"|"mail.sqlite3"), &|_|{}, None)
    })?;
    let manifest = profile::read_json(&work.join("manifest.json"))?;
    ensure!(manifest["format"] == "sioni-mail" && matches!(manifest["version"].as_u64(), Some(1 | 2 | 3 | 4)), "Keine Sioni-Mail-Sicherung.");
    ensure!(manifest["version"] != 2 || encrypted, "Eine Gerätesicherung muss verschlüsselt sein.");
    ensure!(manifest["details"]["mode"] != "configuration", "Diese Einrichtungssicherung enthält keine Mails. Wähle ein Postfachpaket oder eine vollständige Sicherung.");
    let database = work.join("mail.sqlite3");
    let hash = digest_stream(File::open(&database)?, std::io::sink(), c)?;
    ensure!(manifest["files"]["mail.sqlite3"] == hash, "Die Prüfsumme der gesicherten Datenbank stimmt nicht.");
    let db=snapshot_reader(&database)?;
    Ok(db)
}
pub(crate) fn unpack(
    path: &Path, pass: &str, work: &Path, c: &AtomicBool, show: Progress,
) -> Result<(std::path::PathBuf, Value)> {
    let (dir, manifest, _) = unpack_checked(path, pass, work, c, show)?;
    Ok((dir, manifest))
}
fn unpack_checked(
    path: &Path, pass: &str, work: &Path, c: &AtomicBool, show: Progress,
) -> Result<(std::path::PathBuf, Value, WrittenFiles)> {
    transfer::check(c)?;
    transfer::import_step(show, "profile-open", "Sicherungsdatei öffnen");
    let dir = work.join("inhalt");
    fs::create_dir(&dir)?;
    let (mut files, encrypted) = read_archive(path, pass, work, c, show, ArchiveScope::Full, |input| {
        transfer::extract_checked_reader(input, &dir, c, show)
    })?;
    let mut manifest = validate(&dir, c, show, Some(&files), false)?;
    ensure!(
        manifest["version"] != 2 || encrypted,
        "Eine Gerätesicherung muss verschlüsselt sein."
    );
    if manifest["version"] == 4 { mail_credentials::finish(&dir, &mut manifest, &mut files, c)?; }
    Ok((dir, manifest, files))
}
#[cfg(test)]
pub fn preview(store: &Store, path: &Path, pass: &str, c: &AtomicBool) -> Result<Value> {
    preview_with_progress(store,path,pass,c,&|_| {})
}
pub fn preview_with_progress(store: &Store, path: &Path, pass: &str, c: &AtomicBool, show: Progress) -> Result<Value> {
    let work = tempfile::tempdir_in(&store.root)?;
    let (dir, mut manifest) = unpack(path, pass, work.path(), c, show)?;
    transfer::import_step(show, "profile-summary", "Sicherungsübersicht erstellen");
    transfer::check(c)?;
    if manifest["version"]==3 {direct::local_access(&dir,&mut manifest,false,c)?;}
    let db=snapshot_reader(&dir.join("mail.sqlite3"))?;
    let result = json!({"version":manifest["version"],"created":manifest["created"],"details":manifest["details"],
        "accounts":rows(&db,"SELECT email,name,enabled FROM accounts ORDER BY id",[])?,
        "messages":db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,
        "folders":db.query_row("SELECT count(*) FROM folders",[],|r|r.get::<_,i64>(0))?});
    transfer::check(c)?;
    Ok(result)
}
// Credentials never enter the temporary ZIP as cleartext. The portable envelope
// is authenticated independently, decrypted only in memory, and rebound by DPAPI.
fn seal_credentials(input:&[u8],pass:&str,decrypt:bool)->Result<zeroize::Zeroizing<Vec<u8>>>{seal_for(input,pass,decrypt,b"Sioni portable credentials v1")}
pub(crate) fn seal_for(
    input: &[u8],
    pass: &str,
    decrypt: bool, label:&[u8],
) -> Result<zeroize::Zeroizing<Vec<u8>>> {
    use zeroize::Zeroizing;
    ensure!(
        !pass.is_empty() && input.len() <= 8 * 1024 * 1024,
        "Ungültige Anmeldesicherung."
    );
    let mut salt = [0u8; 16];
    let mut nonce = [0u8; 12];
    let mut data = if decrypt {
        ensure!(input.len() >= 44, "Anmeldesicherung unvollständig.");
        salt.copy_from_slice(&input[..16]);
        nonce.copy_from_slice(&input[16..28]);
        Zeroizing::new(input[28..input.len() - 16].to_vec())
    } else {
        OsRng.fill_bytes(&mut salt);
        OsRng.fill_bytes(&mut nonce);
        Zeroizing::new(input.to_vec())
    };
    let mut key = Zeroizing::new([0u8; 32]);
    scrypt::scrypt(
        pass.as_bytes(),
        &salt,
        &scrypt::Params::new(15, 8, 1, 32)?,
        key.as_mut(),
    )
    .map_err(|_| anyhow!("Schlüsselableitung fehlgeschlagen."))?;
    let cipher = Aes256Gcm::new_from_slice(key.as_ref()).unwrap();
    if decrypt {
        cipher
            .decrypt_in_place_detached(
                Nonce::from_slice(&nonce),
                label,
                &mut data,
                Tag::from_slice(&input[input.len() - 16..]),
            )
            .map_err(|_| {
                anyhow!("Anmeldesicherung ist beschädigt oder das Kennwort stimmt nicht.")
            })?;
        Ok(data)
    } else {
        let tag = cipher
            .encrypt_in_place_detached(
                Nonce::from_slice(&nonce),
                label,
                &mut data,
            )
            .map_err(|_| anyhow!("Anmeldedaten konnten nicht verschlüsselt werden."))?;
        let mut result = Zeroizing::new(Vec::with_capacity(data.len() + 44));
        result.extend(salt);
        result.extend(nonce);
        result.extend_from_slice(&data);
        result.extend_from_slice(&tag);
        Ok(result)
    }
}
// Older device restores turned off accounts for which the Windows login was unavailable.
// Only recover accounts recorded by that restore and subsequently signed into on this device.
pub(crate) fn recover_account_access(db: &Connection, root: &Path) -> Result<()> {
    let previous = store::setting(db, "last_restore", Value::Null)?;
    if previous["portable"] != true || previous["kept_account_states"] == true {return Ok(());}
    let Some(missing)=previous["missing_logins"].as_array() else {return Ok(());};
    let when=s(&previous,"date");
    for address in missing.iter().filter_map(Value::as_str) {
        let accounts=rows(db,"SELECT a.* FROM accounts a WHERE a.email=?1 COLLATE NOCASE AND a.enabled=0
            AND NOT EXISTS(SELECT 1 FROM mail_activity m WHERE m.account=a.id AND m.finished>?2)",
            rusqlite::params![address,when])?;
        for a in accounts {
            let id=store::n(&a,"id");
            let login=if s(&a,"auth_type")=="oauth2" && crate::switch_access::receive_key(&a)==format!("oauth:{id}") {
                profile::secret(root,&format!("oauth:{id}")).ok().flatten()
            } else {
                let key=crate::switch_access::receive_key(&a);
                profile::secret(root,&key).ok().flatten().or_else(|| {
                    (key != id.to_string() && crate::switch_access::common_identity(&a)).then(||profile::secret(root,&id.to_string()).ok().flatten()).flatten()
                })
            }.map(zeroize::Zeroizing::new);
            if login.is_some_and(|login|!login.is_empty()) {
                db.execute("UPDATE accounts SET enabled=1 WHERE id=?",[id])?;
            }
        }
    }
    // Migrate once, so a later deliberate pause is respected. For accounts still missing
    // a login the existing account form can use the restore record on a verified save.
    let mut updated=previous;
    updated["kept_account_states"]=true.into();
    let pending=rows(db,"SELECT id,email FROM accounts WHERE enabled=0 AND email COLLATE NOCASE IN (SELECT value FROM json_each(?1))
        AND NOT EXISTS(SELECT 1 FROM mail_activity m WHERE m.account=accounts.id AND m.finished>?2)",
        rusqlite::params![updated["missing_logins"].to_string(),s(&updated,"date")])?;
    updated["pending_accounts"]=pending.into();
    store::set(db,"last_restore",&updated)
}
fn neutralize(root: &Path, portable: bool, missing: &Value) -> Result<()> {
    let mut db = Connection::open(root.join("mail.sqlite3"))?;
    db.pragma_update(None, "trusted_schema", "OFF")?;
    let tx = db.transaction()?;
    for table in ["remote_operations", "pending_folder_creates", "folder_jobs"] {
        if tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name=?)",
            [table],
            |r| r.get::<_, bool>(0),
        )? {
            tx.execute(&format!("DELETE FROM {table}"), [])?;
        }
    }
    if !portable {
        tx.execute("UPDATE accounts SET enabled=0", [])?;
        store::set(&tx, "sync_enabled", &json!(false))?;
    }
    tx.execute_batch("UPDATE messages SET sync_state='local' WHERE sync_state IN('pending','local-change','awaiting-uid');DELETE FROM settings WHERE key GLOB 'last_sync_*';")?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='scheduled_mail')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        tx.execute("UPDATE scheduled_mail SET state='error',error='Nach Gerätewechsel bitte prüfen und erneut zum Versand freigeben.'",[])?;
    }
    let messages: i64 = tx.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
    store::set(&tx, "restore_notice", &json!({"messages":messages}))?;
    store::set(
        &tx,
        "last_restore",
        &json!({"date":store::now(),"portable":portable,"missing_logins":missing,"kept_account_states":true}),
    )?;
    tx.commit()?;
    Ok(())
}
// Backup names are stable across releases. Only the live keyring location varies.
fn live_file(root:&Path,name:&str)->std::path::PathBuf {
    if name=="openpgp" {profile::keyring_path(root)} else {root.join(name)}
}
fn recover(root: &Path) -> Result<bool> {
    let j = root.join("restore_state.json");
    if !j.exists() {
        return Ok(false);
    }
    let v = profile::read_json(&j)?;
    let name = s(&v, "previous");
    ensure!(
        name.starts_with("Vor_Wiederherstellung_")
            && name.len() <= 80
            && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_'),
        "Ungültiger Sicherheitsordner."
    );
    let previous = root.join(name);
    let stage = root.join("pending_restore");
    ensure!(
        previous.is_dir() && !previous.is_symlink() && !stage.is_symlink(),
        "Sicherheitsordner fehlt."
    );
    if v["phase"] == "committed" {
        crate::vault20::copy_key(root,&previous)?;
        crate::app_lock::preserve_on_restore(&previous.join("mail.sqlite3"),&root.join("mail.sqlite3"))?;
        neutralize(root, store::on(&v["portable"]), &v["missing_logins"])?;
        if stage.exists() {
            fs::remove_dir_all(stage)?
        }
        fs::remove_file(j)?;
        if crate::vault20::enabled(root){crate::vault20::prepare(root)?;}
        return Ok(true);
    }
    ensure!(
        matches!(s(&v, "phase"), "installing" | "backing_up") && stage.is_dir(),
        "Unerwarteter Wiederherstellungsstand."
    );
    if v["phase"] == "installing" {
        if v["years22"]==true && !stage.join("Jahresarchiv").exists() && root.join("Jahresarchiv").exists(){
            fs::rename(root.join("Jahresarchiv"),stage.join("Jahresarchiv"))?;
        }
        for n in NEW.iter().rev() {
            if live_file(root,n).exists() && !stage.join(n).exists() {
                fs::rename(live_file(root,n), stage.join(n))?
            }
        }
    }
    for n in OLD.iter().rev() {
        if previous.join(n).exists() {
            ensure!(
                !live_file(root,n).exists(),
                "Vorheriger Datenstand ist widersprüchlich."
            );
            fs::rename(previous.join(n), live_file(root,n))?;
        }
    }
    fs::remove_file(j)?;
    fs::remove_dir(previous)?;
    Ok(false)
}
pub fn at_start(root: &Path) -> Result<()> {
    if recover(root)? {
        return Ok(());
    }
    let stage = root.join("pending_restore");
    if !stage.exists() {
        return Ok(());
    }
    let manifest = checked_stage(&stage, None)?;
    install_verified(root, &manifest)
}
fn checked_stage(stage: &Path, ready: Option<&PreparedRestore>) -> Result<Value> {
    let metadata = fs::symlink_metadata(stage)?;
    ensure!(metadata.is_dir() && !handoff::linked(&metadata), "Ungültiger Sicherungsordner.");
    if let Some(ready) = ready {
        ensure!(ready.matches_manifest(stage)?, "Die vorbereitete Sicherung wurde verändert.");
    }
    validate(stage, &AtomicBool::new(false), &|_| {}, ready.map(|r| &r.files), ready.is_some())
}
pub(crate) fn ready_to_open(store: &Store) -> Result<Value> {
    let ready = store.ready_restore.lock().unwrap_or_else(|e| e.into_inner());
    checked_stage(&store.root.join("pending_restore"), ready.as_ref())
}
fn check_year_target22(root:&Path)->Result<()>{
    ensure!(fs::symlink_metadata(root.join("Jahresarchiv")).is_err_and(|e|e.kind()==std::io::ErrorKind::NotFound),"Jahresarchiv am Ziel vorhanden. Bitte zuerst getrennt sichern und verschieben.");
    Ok(())
}
pub(crate) fn install_verified(root: &Path, manifest: &Value) -> Result<()> {
    let stage = root.join("pending_restore");
    let years=manifest["details"]["years22"]==true;
    if years{check_year_target22(root)?;}
    let name = format!(
        "Vor_Wiederherstellung_{}_{}",
        chrono::Local::now().format("%Y%m%d_%H%M%S"),
        &uuid::Uuid::new_v4().simple().to_string()[..6]
    );
    let previous = root.join(&name);
    fs::create_dir(&previous)?;
    let journal = |phase: &str| {
        profile::write_json(
            &root.join("restore_state.json"),
            &json!({"version":1,"phase":phase,"years22":years,"previous":name,"portable":manifest["version"]==2,"missing_logins":manifest["details"]["missing_logins"]}),
        )
    };
    journal("backing_up")?;
    for n in OLD {
        if live_file(root,n).exists() {
            fs::rename(live_file(root,n), previous.join(n))?
        }
    }
    journal("installing")?;
    for n in NEW {
        if stage.join(n).exists() {
            fs::rename(stage.join(n), live_file(root,n))?
        }
    }
    if years{
        check_year_target22(root)?;
        fs::rename(stage.join("Jahresarchiv"),root.join("Jahresarchiv"))?;
    }
    journal("committed")?;
    recover(root)?;
    Ok(())
}
pub fn copy_profile(store: &Store, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let dest = dest.canonicalize()?;
    ensure!(
        !dest.starts_with(&store.root)
            && !store.root.starts_with(&dest)
            && dest.read_dir()?.next().is_none(),
        "Bitte einen leeren, separaten Zielordner wählen."
    );
    let prefs_path = profile::preferences_path()?;
    let mut prefs = profile::read_json(&prefs_path)?;
    let tmp = tempfile::tempdir_in(dest.parent().context("Ungültiges Ziel")?)?;
    let snap = tmp.path().join("mail.sqlite3");
    let names=if crate::vault20::enabled(&store.root){
        let db=store.db()?;
        let mut target=Connection::open(&snap)?;
        crate::vault20::unlock(&target,&store.root)?;
        rusqlite::backup::Backup::new(&db,&mut target)?.run_to_completion(512,std::time::Duration::from_millis(10),None)?;
        drop(target);
        crate::vault20::copy_key(&store.root,tmp.path())?;
        let check=Connection::open(&snap)?;
        crate::vault20::unlock(&check,tmp.path())?;
        check.create_collation("SIONI_NAME",crate::mail_sort::compare)?;
        ensure!(check.query_row("PRAGMA quick_check",[],|r|r.get::<_,String>(0))?=="ok","Profilkopie fehlerhaft.");
        reference_names(&check)?
    }else{
        store.db()?.backup("main", &snap, None)?;
        references(&snap)?
    };
    for name in names {
        if name == "mail.sqlite3" {
            continue;
        }
        let from = store.local_file(&name, name.split('/').next().unwrap())?;
        let to = tmp.path().join(&name);
        fs::create_dir_all(to.parent().unwrap())?;
        fs::copy(from, to)?;
    }
    let vault = store.root.join("credentials.dpapi.json");
    if vault.is_file() {
        fs::copy(vault, tmp.path().join("credentials.dpapi.json"))?;
    }
    crate::openpgp::copy_keyring(store, &tmp.path().join("openpgp"))?;
    fs::remove_dir(&dest)?;
    fs::rename(tmp.path(), &dest)?;
    prefs["data_directory"] = dest.to_string_lossy().as_ref().into();
    if let Some(p) = prefs.as_object_mut() {
        p.remove("pending_move");
    }
    profile::write_json(&prefs_path, &prefs)
}

#[cfg(test)]
mod portability_tests {
    use super::*;
    #[test]
    fn portable_credential_envelope_authenticates_password_and_content() -> Result<()> {
        let clear = br#"{"1":"credential-test","oauth:2":"token-test"}"#;
        let encrypted = seal_credentials(clear, "portable-test-password", false)?;
        assert_eq!(
            &*seal_credentials(&encrypted, "portable-test-password", true)?,
            clear
        );
        assert!(seal_credentials(&encrypted, "incorrect", true).is_err());
        let mut changed = encrypted.to_vec();
        changed[29] ^= 1;
        assert!(seal_credentials(&changed, "portable-test-password", true).is_err());
        Ok(())
    }
}
