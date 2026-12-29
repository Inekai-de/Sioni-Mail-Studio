#[cfg(windows)] pub use access::device_test;
mod access;
#[cfg(windows)] pub use access::startup;
use anyhow::{ensure, Context, Result};
use rand::RngCore;
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};
use zeroize::Zeroizing;
const KEY: &str = ".dbkey20.dpapi";
const REQUEST: &str = ".protect20.request";
const DB: &str = "mail.sqlite3";
type Secret = Zeroizing<Vec<u8>>;
static CACHE: Mutex<Option<(PathBuf, Secret)>> = Mutex::new(None);
extern "C" {
    fn sqlite3_key(db: *mut rusqlite::ffi::sqlite3, key: *const std::ffi::c_void, n: i32) -> i32;
    fn sqlite3_rekey(db: *mut rusqlite::ffi::sqlite3, key: *const std::ffi::c_void, n: i32) -> i32;
}
fn apply(db: &Connection, k: &[u8], change: bool) -> Result<()> {
    ensure!(
        k.len() == 40 && k.starts_with(b"raw:bin:"),
        "Ungültiger Profilschlüssel."
    );
    // SQLite3MC copies the key before returning. Never pass secrets through SQL text.
    let rc = unsafe {
        let p = k.as_ptr().cast();
        if change {
            sqlite3_rekey(db.handle(), p, 40)
        } else {
            sqlite3_key(db.handle(), p, 40)
        }
    };
    ensure!(rc == 0, "Datenbankschutz fehlgeschlagen ({rc}).");
    Ok(())
}
fn fresh() -> Result<Secret> {
    let mut k = Zeroizing::new(vec![0; 40]);
    k[..8].copy_from_slice(b"raw:bin:");
    rand::rngs::OsRng.try_fill_bytes(&mut k[8..])?;
    Ok(k)
}
pub fn enabled(root: &Path) -> bool {
    root.join(KEY).is_file() || access::present(root)
}
fn key(root: &Path) -> Result<Secret> {
    if let Some(k)=access::cached(root){return Ok(k)}
    ensure!(!access::needs_master(root)?,"Datenbank benötigt das Masterpasswort.");
    let mut cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("Schlüsselspeicher gesperrt"))?;
    if let Some((r, k)) = &*cache {
        if r == root {
            return Ok(k.clone());
        }
    }
    let k=Zeroizing::new(crate::profile::crypt(&fs::read(root.join(KEY))?,true)
 .context("Profilschlüssel gehört zu einem anderen Windows-Konto oder ist beschädigt. Kennwortsicherung in einem neuen Profil wiederherstellen.")?);
    *cache = Some((root.into(), k.clone()));
    Ok(k)
}
pub fn unlock(db: &Connection, root: &Path) -> Result<()> {
    if enabled(root) {
        apply(db, &key(root)?, false)?;
    }
    Ok(())
}
fn plain(p: &Path) -> Result<bool> {
    let mut h = [0; 16];
    let mut f = fs::File::open(p)?;
    if f.metadata()?.len() == 0 {
        return Ok(false);
    }
    f.read_exact(&mut h)?;
    Ok(&h == b"SQLite format 3\0")
}
fn verify(db: &Connection) -> Result<i64> {
    db.create_collation("SIONI_NAME", crate::mail_sort::compare)?;
    let result: String = db.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    ensure!(result == "ok", "Integritätsprüfung fehlgeschlagen.");
    Ok(db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?)
}
fn convert(root: &Path, k: &[u8]) -> Result<()> {
    let path = root.join(DB);
    ensure!(
        !path.is_symlink(),
        "Datenbankverknüpfungen werden nicht umgestellt."
    );
    let src = Connection::open(&path)?;
    let busy: i32 = src.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
    ensure!(busy == 0, "Datenbank in Benutzung.");
    let mode: String = src.query_row("PRAGMA journal_mode=DELETE", [], |r| r.get(0))?;
    ensure!(mode == "delete", "Datenbank in Benutzung.");
    let count = verify(&src)?;
    let tmp = tempfile::Builder::new()
        .prefix(".migration20-")
        .tempfile_in(root)?
        .into_temp_path();
    fs::copy(&path, &tmp)?;
    {
        let db = Connection::open(&tmp)?;
        db.create_collation("SIONI_NAME", crate::mail_sort::compare)?;
        apply(&db, k, true)?;
    }
    ensure!(!plain(&tmp)?, "Verschlüsselung nicht bestätigt.");
    {
        let db = Connection::open(&tmp)?;
        apply(&db, k, false)?;
        ensure!(verify(&db)? == count, "Datenbankprüfung fehlgeschlagen.");
    }
    fs::OpenOptions::new().write(true).open(&tmp)?.sync_all()?;
    drop(src);
    tmp.persist(path)?;
    Ok(())
}
fn write_new(root: &Path, n: &str, b: &[u8]) -> Result<()> {
    let mut f = tempfile::NamedTempFile::new_in(root)?;
    f.write_all(b)?;
    f.as_file().sync_all()?;
    f.persist_noclobber(root.join(n))?;
    Ok(())
}
pub fn prepare(root: &Path) -> Result<()> {
    let p = root.join(DB);
    let request = root.join(REQUEST);
    let new = cfg!(all(windows, not(test)))
        && !p.try_exists()?
        && crate::profile::portable_directory()?.is_none();
    if !enabled(root) && (new || request.is_file()) {
        let k = fresh()?;
        write_new(root, KEY, &crate::profile::crypt(&k, false)?)?;
    }
    if enabled(root) && p.try_exists()? && plain(&p)? {
        convert(root, &key(root)?)?;
    }
    if request.is_file() {
        fs::remove_file(request)?;
    }
    Ok(())
}
pub fn copy_key(from: &Path, to: &Path) -> Result<()> {
    if from.join(KEY).is_file() && !to.join(KEY).is_file() {
        write_new(to, KEY, &fs::read(from.join(KEY))?)?;
    }
    access::alias(from,to)
}
pub fn command(store: &crate::store::Store, a: &Value) -> Result<Value> {
    let root = &store.root;
    if a["action"].is_string(){return access::update(root,a)}
    if a["activate"] == true {
        ensure!(
            cfg!(windows) && a["confirmed"] == true,
            "Zuerst eine Kennwortsicherung anlegen."
        );
        let automatic = crate::automatic_backup::status(store)?;
        ensure!(
            automatic["enabled"] != true || automatic["passwordProtected"] == true,
            "Zuerst ein Kennwort für die automatische Sicherung einrichten."
        );
        if !enabled(root) && !root.join(REQUEST).exists() {
            write_new(root, REQUEST, b"20")?;
        }
    }
    #[cfg(windows)]
    if a["efs"] == true {
        ensure!(a["confirmed"] == true, "Zertifikat und Sicherung prüfen.");
        for n in ["raw", "attachments"] {
            efs(&root.join(n))?;
        }
    }
    Ok(access::status(root))
}
#[cfg(windows)]
fn efs(p: &Path) -> Result<()> {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    #[link(name = "advapi32")]
    extern "system" {
        fn EncryptFileW(p: *const u16) -> i32;
    }
    let m = fs::symlink_metadata(p)?;
    ensure!(
        m.file_attributes() & 0x400 == 0,
        "Verknüpfung im Mailordner. EFS-Prüfung abgebrochen."
    );
    if m.is_file() {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Storage::FileSystem::{
            GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
        };
        let file = fs::File::open(p)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        ensure!(
            unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } != 0
                && info.nNumberOfLinks == 1,
            "Datei mit mehreren Verweisen oder nicht prüfbare Datei. EFS abgebrochen."
        );
    }
    if m.file_attributes() & 0x4000 == 0 {
        let name: Vec<u16> = p.as_os_str().encode_wide().chain(Some(0)).collect();
        if unsafe { EncryptFileW(name.as_ptr()) } == 0 {
            return Err(std::io::Error::last_os_error())
                .context("EFS unvollständig. Windows-Edition, NTFS und Zertifikat prüfen.");
        }
        ensure!(
            fs::metadata(p)?.file_attributes() & 0x4000 != 0,
            "Windows hat EFS nicht bestätigt."
        );
    }
    if m.is_dir() {
        for child in fs::read_dir(p)? {
            efs(&child?.path())?;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault20_roundtrip() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let p = root.join(DB);
        let store = crate::store::Store::open(&root)?;
        let db = store.db()?;
        db.execute_batch(
            "CREATE TABLE sample(val);INSERT INTO sample VALUES('sioni-synthetic-20')",
        )?;
        drop(db);
        let k = fresh()?;
        convert(&root, &k)?;
        for attempt in [None, Some(fresh()?)] {
            let db = Connection::open(&p)?;
            if let Some(key) = attempt {
                apply(&db, &key, false)?;
            }
            assert!(verify(&db).is_err());
        }
        *CACHE.lock().unwrap() = Some((root.clone(), k));
        write_new(&root, KEY, b"test marker")?;
        let store = crate::store::Store::open(&root)?;
        let db = store.db()?;
        db.execute_batch("INSERT INTO sample VALUES('sioni-wal-test-20')")?;
        for path in [&p, &root.join("mail.sqlite3-wal")] {
            assert!(!fs::read(path)?.windows(6).any(|s| s == b"sioni-"));
        }
        let other = store.db()?;
        assert_eq!(
            other.query_row("SELECT count(*) FROM sample", [], |r| r.get::<_, usize>(0))?,
            2
        );
        let dest=tempfile::tempdir()?;
        let clone_path=dest.path().join(DB);
        let mut target=Connection::open(&clone_path)?;
        unlock(&target,&root)?;
        rusqlite::backup::Backup::new(&db,&mut target)?.run_to_completion(512,std::time::Duration::from_millis(10),None)?;
        drop(target);
        assert!(!plain(&clone_path)?);
        let cloned=Connection::open(&clone_path)?;
        unlock(&cloned,&root)?;
        verify(&cloned)?;
        assert_eq!(cloned.query_row("SELECT count(*) FROM sample",[],|r|r.get::<_,usize>(0))?,2);
        let stop = std::sync::atomic::AtomicBool::new(false);
        let path = root.join("synthetic.sioni");
        let pass = "Synthetic test 20";
        assert!(crate::backup::backup(&store, &path, "", &stop, &|_| {}).is_err());
        for config in [false, true] {
            crate::backup::export(&store, &path, pass, false, config, &stop, &|_| {})?;
            crate::backup::preview(&store, &path, pass, &stop)?;
            if !config {
                let work=tempfile::tempdir()?;
                let (restored,_)=crate::backup::unpack(&path,pass,work.path(),&stop,&|_|{})?;
                let new_key=fresh()?;
                convert(&restored,&new_key)?;
                let checked=Connection::open(restored.join(DB))?;
                apply(&checked,&new_key,false)?;
                assert_eq!(checked.query_row("SELECT count(*) FROM sample",[],|r|r.get::<_,usize>(0))?,2);
            }
            fs::remove_file(path.clone())?;
        }
        Ok(())
    }
}
#[cfg(windows)]
pub fn self_test() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let p = root.join(DB);
    let db = Connection::open(&p)?;
    db.execute_batch(
        "PRAGMA journal_mode=WAL;CREATE TABLE sentinel(x);INSERT INTO sentinel VALUES(20);",
    )?;
    drop(db);
    write_new(&root, REQUEST, b"20")?;
    prepare(&root)?;
    ensure!(
        !plain(&p)? && verify(&Connection::open(&p)?).is_err(),
        "Unprotected"
    );
    *CACHE.lock().unwrap() = None;
    let db = Connection::open(&p)?;
    unlock(&db, &root)?;
    ensure!(
        db.query_row("SELECT x FROM sentinel", [], |r| r.get::<_, i64>(0))? == 20,
        "Read failed"
    );
    Ok(())
}
#[cfg(test)]
#[test]
#[ignore="Separate timing run without parallel workloads"]
fn latency20()->Result<()>{
    let d=tempfile::tempdir()?;
    let root=d.path().canonicalize()?;
    let store=crate::store::Store::open(&root)?;
    let db=store.db()?;
    db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(1,'qa@example.test',1);
    INSERT INTO folders(id,name,kind,account_id) VALUES(101,'Eingang','inbox',1);
    WITH RECURSIVE seq(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM seq WHERE i<55999)
    INSERT INTO messages(source_key,account_id,folder_id,sender,subject,date,unread,starred)
    SELECT CAST(i AS TEXT),1,101,'a'||(i%130)||'@example.test','Anfrage '||i,datetime(1750000000+i,'unixepoch'),i%17=0,i%113=0 FROM seq;")?;
    drop(db);
    let mut reference=Vec::new();
    let stop=std::sync::atomic::AtomicBool::new(false);
    for encrypted in [false,true]{
        if encrypted{
            let k=fresh()?;let start=std::time::Instant::now();
            convert(&root,&k)?;println!("migration {:?}",start.elapsed());
            *CACHE.lock().unwrap()=Some((root.clone(),k));
            write_new(&root,KEY,b"test marker")?;
        }
        let profile=crate::store::Store::open(&root)?;
        for mode in 0..3{
            let mut a=json!({"kind":"inbox","folder":101,"account":1,"interactive139":true,"limit":101,"offset":0});
            if mode==1{a["unread"]=true.into();}
            if mode==2{a["query"]="Anfrage 50".into();a["search_active"]=true.into();}
            let mut samples=Vec::new();
            for i in 0..110{
                let start=std::time::Instant::now();
                let rows=crate::service::run(&profile,"list",&a,&stop,&|_|{})?;
                let elapsed=start.elapsed().as_micros();
                let ids:Vec<_>=rows.as_array().unwrap().iter().map(|r|r["id"].as_i64().unwrap()).collect();
                assert_eq!(ids.len(),101);
                if i==0&&!encrypted{reference.push(ids.clone());}
                assert_eq!(ids,reference[mode]);
                if i>=10{samples.push(elapsed);}
            }
            samples.sort();
            println!("encrypted={encrypted} mode={mode} median_us={} p95_us={}",(samples[49]+samples[50])/2,samples[94]);
        }
    }
    Ok(())
}

#[cfg(test)]
pub fn fixture201(profile:&crate::store::Store,dir:&tempfile::TempDir)->Result<crate::store::Store>{
    let root=dir.path().canonicalize()?;
    profile.db()?.backup("main",root.join(DB),None)?;
    let k=fresh()?;
    convert(&root,&k)?;
    *CACHE.lock().unwrap()=Some((root.clone(),k));
    write_new(&root,KEY,b"fixture")?;
    crate::store::Store::open(&root)
}
