use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use std::collections::HashMap;
use std::sync::LazyLock;
const SIDE: &str = ".dbkey201.json";
const MASTER: &[u8] = b"Sioni Mail Studio database master v1";
const RESCUE: &[u8] = b"Sioni Mail Studio database recovery v1";
static OPEN: LazyLock<Mutex<HashMap<PathBuf, Secret>>> = LazyLock::new(Default::default);
static CHANGE: Mutex<()> = Mutex::new(());
static DRAFT: Mutex<Option<(PathBuf, Value)>> = Mutex::new(None);
pub(super) fn present(root: &Path) -> bool {
    root.join(SIDE).is_file()
}
fn read(root: &Path) -> Result<Value> {
    let p = root.join(SIDE);
    ensure!(
        fs::metadata(&p)?.len() <= 4096 && !p.is_symlink(),
        "Ungültige Schlüsseldatei."
    );
    let v = crate::profile::read_json(&p)?;
    ensure!(
        v["v"] == 1 && matches!(v["mode"].as_str(), Some("master" | "windows")),
        "Schlüsseldatei nicht lesbar."
    );
    Ok(v)
}
pub(super) fn cached(r: &Path) -> Option<Secret> {
    OPEN.lock().unwrap().get(r).cloned()
}
fn remember(r: &Path, k: &Secret) {
    OPEN.lock().unwrap().insert(r.into(), k.clone());
}
fn slot(v: &Value, password: &str) -> Result<Secret> {
    let (field, label) = if password.starts_with("S201-") {
        ("recovery", RESCUE)
    } else {
        ("master", MASTER)
    };
    let data = STANDARD.decode(v[field].as_str().context("Schlüsseldatei unvollständig.")?)?;
    ensure!(data.len() == 84, "Schlüsseldatei beschädigt.");
    let k=crate::backup::seal_for(&data,password,true,label).map_err(|_|anyhow::anyhow!("Masterpasswort oder Wiederherstellungsschlüssel falsch. Die Datei wurde nicht geändert."))?;
    ensure!(
        k.len() == 40 && k.starts_with(b"raw:bin:"),
        "Ungültiger Schlüssel."
    );
    Ok(k)
}
fn make(k: &Secret, master: &str, mode: &str) -> Result<(Value, Zeroizing<String>)> {
    ensure!(
        master.trim().chars().count() >= 12
            && master.encode_utf16().count() <= 100
            && !master.contains(['\0', '\r', '\n'])
            && !master.starts_with("S201-"),
        "Mindestens 12 und höchstens 100 Zeichen verwenden. S201- ist reserviert."
    );
    ensure!(matches!(mode, "windows" | "master"), "Unbekannter Modus.");
    let mut rnd = Zeroizing::new([0u8; 32]);
    rand::rngs::OsRng.try_fill_bytes(&mut rnd[..])?;
    let mut code = Zeroizing::new(String::with_capacity(80));
    code.push_str("S201");
    use std::fmt::Write as _;
    for (i, b) in rnd.iter().enumerate() {
        if i % 4 == 0 {
            code.push('-');
        }
        write!(code, "{b:02X}")?;
    }
    let seal = |s: &str, label: &[u8]| -> Result<String> {
        Ok(STANDARD.encode(crate::backup::seal_for(k, s, false, label)?.as_slice()))
    };
    let v = json!({"v":1,"mode":mode,"master":seal(master,MASTER)?,"recovery":seal(&code,RESCUE)?});
    Ok((v, code))
}
fn validate(r: &Path, k: &Secret) -> Result<()> {
    let path = r.join(DB);
    if path.is_file() && !plain(&path)? {
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        apply(&db, k, false)?;
        db.query_row("SELECT count(*) FROM sqlite_schema", [], |row| {
            row.get::<_, i64>(0)
        })
        .context("Schlüssel passt nicht zur Datenbank.")?;
    }
    Ok(())
}
fn unlock_with(r: &Path, pass: &str) -> Result<()> {
    let k = slot(&read(r)?, pass)?;
    ensure!(
        r.join(DB).is_file() || r.join("restore_state.json").is_file(),
        "Keine Profildatenbank gefunden."
    );
    validate(r, &k)?;
    remember(r, &k);
    Ok(())
}
fn mode(r: &Path, v: &Value, k: &Secret) -> Result<()> {
    validate(r, k)?;
    let path = r.join(KEY);
    if v["mode"] == "windows" {
        let sealed = crate::profile::crypt(k, false)?;
        let check = Zeroizing::new(crate::profile::crypt(&sealed, true)?);
        ensure!(check == *k, "Windows-Schlüssel nicht bestätigt.");
        let mut f = tempfile::NamedTempFile::new_in(r)?;
        f.write_all(&sealed)?;
        f.as_file().sync_all()?;
        f.persist(&path)?;
    }
    crate::profile::write_json(&r.join(SIDE), v)?;
    remember(r, k);
    if v["mode"] == "master" && path.try_exists()? {
        fs::remove_file(&path)
            .context("Windows-Schlüssel noch vorhanden. Mastermodus erneut speichern.")?;
    }
    Ok(())
}
pub(super) fn alias(from: &Path, to: &Path) -> Result<()> {
    if present(from) {
        let k = key(from)?;
        if !present(to) {
            write_new(to, SIDE, &fs::read(from.join(SIDE))?)?;
        }
        remember(to, &k);
    }
    Ok(())
}
pub(super) fn needs_master(root: &Path) -> Result<bool> {
    Ok(present(root) && read(root)?["mode"] == "master")
}
#[cfg(windows)]
fn prompt() -> Result<Zeroizing<String>> {
    use std::ptr::{null, null_mut};
    #[repr(C)]
    struct Info {
        size: u32,
        owner: usize,
        message: *const u16,
        caption: *const u16,
        banner: usize,
    }
    #[link(name = "credui")]
    extern "system" {
        fn CredUIPromptForCredentialsW(
            info: *const Info,
            target: *const u16,
            reserved: *const u8,
            err: u32,
            user: *mut u16,
            user_len: u32,
            password: *mut u16,
            pass_len: u32,
            save: *mut i32,
            flags: u32,
        ) -> u32;
    }
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
    let title = wide("Sioni Mail Studio");
    let msg=wide("Datenbank öffnen. Im Kennwortfeld das Masterpasswort oder den vollständigen S201-Wiederherstellungsschlüssel eingeben.");
    let info = Info {
        size: std::mem::size_of::<Info>() as u32,
        owner: 0,
        message: msg.as_ptr(),
        caption: title.as_ptr(),
        banner: 0,
    };
    let mut name = wide("Sioni Mail Studio");
    name.resize(514, 0);
    let mut buf = Zeroizing::new([0u16; 256]);
    let rc = unsafe {
        CredUIPromptForCredentialsW(
            &info,
            title.as_ptr(),
            null(),
            0,
            name.as_mut_ptr(),
            514,
            buf.as_mut_ptr(),
            256,
            null_mut(),
            0x40000 | 0x80 | 2 | 0x100000,
        )
    };
    ensure!(
        rc == 0,
        "Entsperren abgebrochen oder nicht verfügbar ({rc})."
    );
    let len = buf
        .iter()
        .position(|v| *v == 0)
        .context("Kennwort zu lang.")?;
    Ok(Zeroizing::new(String::from_utf16(&buf[..len])?))
}
#[cfg(windows)]
pub fn startup(path: &Path) -> Result<()> {
    let root = path.canonicalize()?;
    if !present(&root) || cached(&root).is_some() {
        return Ok(());
    }
    if !needs_master(&root)? && root.join(KEY).is_file() {
        if let Ok(k) = key(&root) {
            if validate(&root, &k).is_ok() {
                return Ok(());
            }
        }
    }
    for _ in 0..3 {
        let pass = prompt()?;
        match unlock_with(&root, &pass) {
            Ok(()) => return Ok(()),
            Err(e) => {
                rfd::MessageDialog::new()
                    .set_title("Sioni Mail Studio")
                    .set_description(e.to_string())
                    .show();
            }
        }
    }
    anyhow::bail!("Datenbank bleibt geschlossen.")
}
fn text<'a>(a: &'a Value, k: &str) -> &'a str {
    a[k].as_str().unwrap_or("")
}
pub(super) fn update(root: &Path, a: &Value) -> Result<Value> {
    let _guard = CHANGE.lock().unwrap();
    let action = text(a, "action");
    if action == "scan" {
        return scan(root);
    }
    ensure!(
        enabled(root),
        "Zuerst die Datenbank verschlüsseln und neu starten."
    );
    let k = key(root)?;
    if action == "saveCode" || action == "commit" {
        let mut d = DRAFT.lock().unwrap();
        let (p, v) = d.as_ref().context("Vorgang neu beginnen.")?;
        ensure!(
            p == root && slot(v, text(a, "code"))? == k,
            "Den neuen Wiederherstellungsschlüssel prüfen."
        );
        if action == "saveCode" {
            #[cfg(windows)]
            {
                let path = rfd::FileDialog::new()
                    .set_title("Außerhalb des Profilordners sicher aufbewahren")
                    .set_file_name("Sioni-Wiederherstellung.txt")
                    .save_file()
                    .context("Speichern abgebrochen.")?;
                let parent = path.parent().context("Ziel fehlt.")?.canonicalize()?;
                ensure!(
                    !parent.starts_with(root),
                    "Außerhalb des Profils speichern."
                );
                let mut file = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path)?;
                writeln!(file,"Sioni Mail Studio · Datenbank\r\n{}\r\nSeparat und vertraulich aufbewahren. Benötigt die passende .dbkey201.json im Profil. Kein Sicherungskennwort oder EFS-Zertifikat.",text(a,"code"))?;
                file.sync_all()?;
                return Ok(json!(true));
            }
            #[cfg(not(windows))]
            anyhow::bail!("Nur unter Windows.");
        }
        mode(root, v, &k)?;
        *d = None;
        return Ok(json!(true));
    }
    if present(root) {
        let mut current = read(root)?;
        ensure!(
            slot(&current, text(a, "current"))? == k,
            "Passwort gehört zu einer anderen Datenbank."
        );
        if action == "mode" {
            ensure!(
                matches!(text(a, "mode"), "master" | "windows"),
                "Auswahl fehlt."
            );
            current["mode"] = a["mode"].clone();
            mode(root, &current, &k)?;
            return Ok(json!(true));
        }
    }
    ensure!(
        action == "begin" && text(a, "pass") == text(a, "repeat"),
        "Passwörter stimmen nicht überein."
    );
    let (v, code) = make(&k, text(a, "pass"), text(a, "mode"))?;
    *DRAFT.lock().unwrap() = Some((root.into(), v));
    Ok(json!({"code":code.as_str()}))
}
pub(super) fn status(root: &Path) -> Value {
    let v = read(root).ok();
    let recovery = v.as_ref().is_some_and(|x| {
        ["master", "recovery"]
            .iter()
            .all(|n| STANDARD.decode(text(x, n)).is_ok_and(|b| b.len() == 84))
    });
    let master = v.as_ref().is_some_and(|x| x["mode"] == "master");
    let local = if master {
        false
    } else {
        root.join(KEY).is_file() && cached(root).is_none()
            || cfg!(windows)
                && root.join(KEY).is_file()
                && fs::read(root.join(KEY))
                    .ok()
                    .and_then(|b| crate::profile::crypt(&b, true).ok())
                    .map(Zeroizing::new)
                    .is_some_and(|b| key(root).is_ok_and(|k| k == b))
    };
    json!({"active":enabled(root),"pending":root.join(REQUEST).exists(),"windows":cfg!(windows),"recovery":recovery,"master":master,"local":local,"stale":master&&root.join(KEY).is_file()})
}
fn scan(root: &Path) -> Result<Value> {
    let mut out = Vec::new();
    for name in [
        "raw",
        "attachments",
        "Jahresarchiv",
        "openpgp",
        "pending_restore",
        "cache",
    ] {
        let dir = root.join(name);
        if !dir.try_exists()? {
            out.push(json!({"name":name,"absent":true}));
            continue;
        }
        let mut todo = vec![dir];
        #[allow(unused_mut)]
        let (mut total, mut encrypted, mut errors) = (0u64, 0u64, 0u64);
        while let Some(p) = todo.pop() {
            let Ok(m) = fs::symlink_metadata(&p) else {
                errors += 1;
                continue;
            };
            if m.is_symlink() {
                errors += 1;
                continue;
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::MetadataExt;
                if m.file_attributes() & 0x400 != 0 {
                    errors += 1;
                    continue;
                }
                if m.is_file() && m.file_attributes() & 0x4000 != 0 {
                    encrypted += 1;
                }
            }
            if m.is_dir() {
                match fs::read_dir(p) {
                    Ok(list) => {
                        for entry in list {
                            match entry {
                                Ok(e) => todo.push(e.path()),
                                Err(_) => errors += 1,
                            }
                        }
                    }
                    Err(_) => errors += 1,
                }
            } else if m.is_file() {
                total += 1;
            }
        }
        out.push(json!({"name":name,"total":total,"encrypted":encrypted,"errors":errors}));
    }
    Ok(json!(out))
}
#[cfg(any(windows, test))]
pub fn device_test() -> Result<()> {
    #[cfg(windows)]
    use crate::profile;
    use crate::{backup, store};
    use std::sync::atomic::AtomicBool;
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().canonicalize()?;
    let stop = AtomicBool::new(false);
    let create = |name: &str| -> Result<store::Store> {
        let first = store::Store::open(&dir.join(name))?;
        let r = &first.root;
        if !enabled(r) {
            let k = fresh()?;
            convert(r, &k)?;
            remember(r, &k);
            write_new(r, KEY, b"test marker")?;
        }
        Ok(first)
    };
    let source = create("PC")?;
    let db = source.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,enabled) VALUES(3,'geraet@example.test',1)",
        [],
    )?;
    let fid = store::folder(&db, Some(3), "Posteingang", "inbox", None)?;
    let raw=b"From: alex@example.test\r\nSubject: Geraetewechsel 201\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=sep\r\n\r\n--sep\r\nContent-Type: text/plain\r\n\r\nHallo\r\n--sep\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=Plan.pdf\r\n\r\nTEST-201\r\n--sep--\r\n";
    let id = crate::mime::store_raw(&source, &db, raw, fid, Some(3), None, None)?;
    let refs = crate::mime::file_references(&db, id)?
        .into_iter()
        .map(|n| Ok((n.clone(), fs::read(source.root.join(n))?)))
        .collect::<Result<Vec<_>>>()?;
    ensure!(
        refs.iter().any(|(n, _)| n.starts_with("attachments/"))
            && refs.iter().any(|(n, _)| n.starts_with("raw/")),
        "Testdateien fehlen."
    );
    store::set(&db, "device_test201", &json!("Gerätewechsel"))?;
    drop(db);
    #[cfg(windows)]
    profile::save_secret(&source.root, "3", Some("synthetic-login-201"))?;
    let master = "Nur im Test 201!";
    let pass = "Testarchiv 201!";
    let k = key(&source.root)?;
    let response = update(
        &source.root,
        &json!({"action":"begin","pass":master,"repeat":master,"mode":"master"}),
    )?;
    let code = response["code"].as_str().context("Testschlüssel fehlt")?;
    ensure!(
        !present(&source.root),
        "Unbestätigter Schlüssel gespeichert"
    );
    update(&source.root, &json!({"action":"commit","code":code}))?;
    #[cfg(windows)]
    let v = read(&source.root)?;
    ensure!(!source.root.join(KEY).exists(), "DPAPI verblieben");
    let path = dir.join("Test.sionimail");
    let report = backup::export_profile(&source, &path, pass, false, &stop, &|_| {})?;
    ensure!(report["verified201"] == true, "Archiv ungeprüft");
    let copy = dir.join("Kopie");
    fs::create_dir(&copy)?;
    for n in [DB, SIDE] {
        fs::copy(source.root.join(n), copy.join(n))?;
    }
    OPEN.lock().unwrap().remove(&source.root);
    fs::remove_dir_all(&source.root)?;
    ensure!(
        unlock_with(&copy, "Falsch").is_err() && cached(&copy).is_none(),
        "Ungültiger Zugang"
    );
    unlock_with(&copy, master)?;
    OPEN.lock().unwrap().remove(&copy);
    unlock_with(&copy, &code)?;
    let copied = store::Store::open(&copy)?;
    ensure!(
        copied
            .db()?
            .query_row("SELECT count(*) FROM messages", [], |row| row
                .get::<_, usize>(0))?
            == 1,
        "Kopie nicht lesbar."
    );
    #[cfg(windows)]
    {
        let mut windows = v.clone();
        windows["mode"] = "windows".into();
        mode(&copy, &windows, &key(&copy)?)?;
        OPEN.lock().unwrap().remove(&copy);
        *CACHE.lock().unwrap() = None;
        validate(&copy, &key(&copy)?)?;
    }
    let target = create("ThinkPad")?;
    let dest = target.root.clone();
    let tk = key(&dest)?;
    ensure!(tk != k, "Ziel hat gleichen Schlüssel.");
    #[cfg(not(windows))]
    {
        let (w, _) = make(&tk, "Anderes Passwort 201!", "master")?;
        mode(&dest, &w, &tk)?;
    }
    ensure!(
        backup::stage_with_progress(&target, &path, "wrong", &stop, &|_| {}).is_err()
            && !dest.join("pending_restore").exists(),
        "Falsches Kennwort akzeptiert"
    );
    let bad = dir.join("kaputt.sionimail");
    fs::copy(&path, &bad)?;
    let file = fs::OpenOptions::new().write(true).open(&bad)?;
    file.set_len(file.metadata()?.len() / 2)?;
    drop(file);
    ensure!(
        backup::stage_with_progress(&target, &bad, pass, &stop, &|_| {}).is_err()
            && !dest.join("pending_restore").exists(),
        "Unvollständige Sicherung akzeptiert"
    );
    ensure!(
        target
            .db()?
            .query_row("SELECT count(*) FROM messages", [], |row| row
                .get::<_, usize>(0))?
            == 0,
        "Ziel vorzeitig geändert"
    );
    backup::stage_with_progress(&target, &path, pass, &stop, &|_| {})?;
    let m = backup::ready_to_open(&target)?;
    backup::install_verified(&dest, &m)?;
    ensure!(
        !plain(&dest.join(DB))?,
        "Import nicht unmittelbar verschlüsselt"
    );
    drop(target);
    for _ in 0..2 {
        #[cfg(not(windows))]
        {
            OPEN.lock().unwrap().remove(&dest);
            unlock_with(&dest, "Anderes Passwort 201!")?;
        }
        #[cfg(windows)]
        {
            OPEN.lock().unwrap().remove(&dest);
            *CACHE.lock().unwrap() = None;
        }
        let restored = store::Store::open(&dest)?;
        ensure!(
            key(&dest)? == tk && !plain(&dest.join(DB))?,
            "Zielschlüssel nicht aktiv"
        );
        let db = restored.db()?;
        ensure!(
            store::setting(&db, "device_test201", Value::Null)? == "Gerätewechsel",
            "Einstellung fehlt"
        );
        ensure!(
            db.query_row("SELECT subject FROM messages WHERE id=?", [id], |row| {
                row.get::<_, String>(0)
            })? == "Geraetewechsel 201",
            "Nachricht fehlt"
        );
        for (n, b) in &refs {
            ensure!(fs::read(dest.join(n))? == *b, "Datei weicht ab.");
        }
        #[cfg(windows)]
        ensure!(
            profile::secret(&dest, "3")?.as_deref() == Some("synthetic-login-201"),
            "Anmeldung fehlt"
        );
        verify(&db)?;
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn vault201_device_restore() -> Result<()> {
    device_test()
}

#[cfg(all(test,not(windows)))]
#[test]
#[ignore="Separate 56k device migration, distinct local keys"]
fn large_device201()->Result<()>{
    use crate::{backup,store};
    use sha2::{Sha256,Digest};
    let temp=tempfile::tempdir()?;
    let base=temp.path().canonicalize()?;
    let stop=std::sync::atomic::AtomicBool::new(false);
    let snap=|db:&Connection| -> Result<Vec<u8>> {
        let mut h=Sha256::new();
        let mut q=db.prepare("SELECT json_array(id,source_key,account_id,folder_id,sender,subject,date,unread,starred) FROM messages ORDER BY id")?;
        let mut rows=q.query([])?;let mut n=0;
        while let Some(row)=rows.next()?{h.update(row.get::<_,String>(0)?.as_bytes());n+=1;}
        ensure!(n==56000,"Nachrichten fehlen.");
        Ok(h.finalize().to_vec())
    };
    let pc=store::Store::open(&base.join("Alt"))?;
    let src=&pc.root;
    let db=pc.db()?;
    db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(1,'qa@example.test',1);
      INSERT INTO folders(id,name,kind,account_id) VALUES(101,'Eingang','inbox',1);
      WITH RECURSIVE seq(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM seq WHERE i<55999)
      INSERT INTO messages(source_key,account_id,folder_id,sender,subject,date,unread,starred)
      SELECT CAST(i AS TEXT),1,101,'a'||(i%130)||'@example.test','Anfrage – Überprüfung '||i,datetime(1750000000+i,'unixepoch'),i%17=0,i%113=0 FROM seq;")?;
    let expected=snap(&db)?;drop(db);
    let a=fresh()?;convert(src,&a)?;remember(src,&a);write_new(src,KEY,b"testonly")?;
    let path=base.join("Komplett.sionimail");
    let pass="Sicherung auf neuem Gerät 201";
    let r=backup::export_profile(&pc,&path,pass,false,&stop,&|_|{})?;
    ensure!(r["verified201"]==true&&r["full201"]==true&&r["device201"]==true,"Prüfung fehlt");
    println!("PC: 56000 rows. Encrypted database, verified full archive. Bytes {}",r["bytes"]);
    OPEN.lock().unwrap().remove(src);fs::remove_dir_all(src)?;drop(a);drop(pc);
    let target=store::Store::open(&base.join("Neu"))?;
    let dst=target.root.clone();
    let b=fresh()?;convert(&dst,&b)?;remember(&dst,&b);
    let (meta,code)=make(&b,"Ein neues Masterpasswort","master")?;mode(&dst,&meta,&b)?;
    drop(b);
    let mut bad=fs::read(&path)?;let mid=bad.len()/2;bad[mid]^=1;let corrupt=base.join("Fehler.sionimail");fs::write(&corrupt,bad)?;
    ensure!(backup::stage(&target,&corrupt,pass,&stop).is_err()&&!dst.join("pending_restore").exists(),"Fehlerhafte Datei angenommen.");
    println!("Source removed. Damaged archive rejected. Target intact.");
    backup::stage(&target,&path,pass,&stop)?;
    let manifest=backup::ready_to_open(&target)?;
    backup::install_verified(&dst,&manifest)?;drop(target);
    ensure!(!plain(&dst.join(DB))?,"Unverschlüsseltes Ziel.");
    for (i,p) in ["Ein neues Masterpasswort",code.as_str()].iter().enumerate(){
        OPEN.lock().unwrap().remove(&dst);unlock_with(&dst,p)?;
        let reopened=store::Store::open(&dst)?;let db=reopened.db()?;
        ensure!(snap(&db)?==expected,"Abweichende Daten");
        verify(&db)?;
        println!("Restart {}: 56000 rows, all nine fields identical, quick_check ok.",i+1);
    }
    Ok(())
}
