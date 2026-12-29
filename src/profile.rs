use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{Map, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
};
use tempfile::NamedTempFile;
static VAULT: Mutex<()> = Mutex::new(());
pub fn preferences_path() -> Result<PathBuf> {
    Ok(dirs::data_local_dir()
        .context("Benutzerprofil fehlt")?
        .join("Sioni/MailStudio/preferences.json"))
}
pub fn read_json(file: &Path) -> Result<Value> {
    match fs::read(file) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes)
            .with_context(|| format!("Datei nicht lesbar: {}", file.display()))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Value::Object(Map::new())),
        Err(e) => Err(e.into()),
    }
}
pub fn write_json(path: &Path, data: &Value) -> Result<()> {
    let parent = path.parent().context("Zielordner fehlt")?;
    fs::create_dir_all(parent)?;
    let mut tmp = NamedTempFile::new_in(parent)?;
    serde_json::to_writer_pretty(&mut tmp, data)?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn portable_directory() -> Result<Option<PathBuf>> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context("Programmordner fehlt.")?;
    Ok(dir.join("portable.flag").try_exists()?.then(|| dir.to_owned()))
}
fn has_mail_profile(dir: &Path) -> Result<bool> {
    for name in ["mail.sqlite3","restore_state.json","pending_restore","credentials.dpapi.json","mail.sqlite3-wal","raw","attachments","SioniMailStudio.lock"] {
        if dir.join(name).try_exists()? {return Ok(true);}
    }
    Ok(false)
}
pub(crate) fn portable_profile(dir: &Path) -> Result<PathBuf> {
    if !has_mail_profile(dir)? {
        let legacy=dir.join("Daten");
        if has_mail_profile(&legacy)? {return Ok(legacy);}
    }
    Ok(dir.to_owned())
}
/// The bundled GnuPG program lives in "OpenPGP". Windows ignores letter case,
/// so an in-place portable profile must use a different name for its keyring.
pub(crate) fn keyring_path(root: &Path) -> PathBuf {
    if root.join("portable.flag").is_file() {root.join("Schluesselbund")} else {root.join("openpgp")}
}
pub fn location() -> Result<(PathBuf, bool)> {
    let mut argv = std::env::args_os().skip(1);
    let mut explicit = None;
    let mut demo = false;
    while let Some(k) = argv.next() {
        if k == "--data-dir" {
            explicit = Some(PathBuf::from(argv.next().context("Datenpfad fehlt")?))
        } else if k == "--demo" {
            demo = true
        }
    }
    if let Some(path) = explicit {
        return Ok((path, demo));
    }
    if demo {
        return Ok((std::env::temp_dir().join("SioniMailStudio_Rust_Demo"), true));
    }
    Ok((standard_directory()?, false))
}
fn standard_directory() -> Result<PathBuf> {
    if let Some(dir)=portable_directory()? {
        return portable_profile(&dir);
    }
    let pref = read_json(&preferences_path()?)?;
    if let Some(config) = pref["data_directory"].as_str().filter(|p| !p.is_empty()) {
        return Ok(config.into());
    }
    Ok(dirs::document_dir()
            .or_else(|| dirs::home_dir().map(|d| d.join("Documents")))
            .context("Dokumentenordner nicht verfügbar")?
            .join("Sioni Mail Studio"))
}

#[path="profile_selector.rs"]
mod selector;
pub use selector::{control, ensure_main_move};
#[cfg(windows)]
pub use selector::{choose, restart, cache_directory, mark_version};
#[cfg(windows)]
pub(crate) fn wait_for_previous(pid: u32) -> Result<()> {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE, INFINITE};
    ensure!(pid != 0 && pid != std::process::id(), "Ungültiger Programmneustart.");
    unsafe {
        let handle = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if handle.is_null() {
            let error = std::io::Error::last_os_error();
            if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) { return Ok(()); }
            return Err(error.into());
        }
        let status = WaitForSingleObject(handle, INFINITE);
        CloseHandle(handle);
        ensure!(status == WAIT_OBJECT_0, "Vorheriges Programm konnte nicht beendet werden.");
    }
    Ok(())
}
pub struct ProfileLock {
    _file: File,
    #[cfg(not(windows))]
    path: PathBuf,
}
impl ProfileLock {
    pub fn acquire(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let path = root.join("SioniMailStudio.lock");
        let mut opt = OpenOptions::new();
        opt.read(true).write(true).create(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opt.share_mode(0).custom_flags(0x04000000);
        }
        let mut f = opt
            .open(&path)
            .context("Dieser Datenordner ist bereits geöffnet oder schreibgeschützt.")?;
        f.try_lock()
            .context("Der Datenordner ist schon geöffnet.")?;
        f.set_len(0)?;
        writeln!(
            f,
            "{}\nSioniMailStudio.exe\n{}",
            std::process::id(),
            std::env::var("COMPUTERNAME").unwrap_or_default()
        )?;
        Ok(Self {
            _file: f,
            #[cfg(not(windows))]
            path,
        })
    }
}
#[cfg(not(windows))]
impl Drop for ProfileLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
#[cfg(windows)]
pub(crate) fn crypt(bytes: &[u8], decrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if decrypt {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    ensure!(
        ok != 0,
        "Windows konnte die Anmeldung nicht schützen oder entsperren. Bitte erneut anmelden."
    );
    let result = unsafe {
        let v = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        if decrypt {use zeroize::Zeroize; std::slice::from_raw_parts_mut(output.pbData,output.cbData as usize).zeroize();}
        LocalFree(output.pbData as _);
        v
    };
    Ok(result)
}
#[cfg(not(windows))]
pub(crate) fn crypt(_: &[u8], _: bool) -> Result<Vec<u8>> {
    anyhow::bail!("Kontozugänge verwenden Windows-DPAPI.")
}
pub fn secret(root: &Path, key: &str) -> Result<Option<String>> {
    let _guard = VAULT.lock().unwrap();
    let v = read_json(&root.join("credentials.dpapi.json"))?;
    v.get(key)
        .map(|v| {
            let b = STANDARD.decode(v.as_str().context("Ungültiger Zugang")?)?;
            Ok(String::from_utf8(crypt(&b, true)?)?)
        })
        .transpose()
}
pub fn save_secret(root: &Path, key: &str, value: Option<&str>) -> Result<()> {
    save_secrets(root,&[(key,value)])
}
pub fn save_secrets(root: &Path, entries: &[(&str, Option<&str>)]) -> Result<()> {
    let _guard = VAULT.lock().unwrap();
    let path = root.join("credentials.dpapi.json");
    let mut blob = read_json(&path)?;
    let map = blob.as_object_mut().context("Anmeldedatei ungültig")?;
    for &(key,value) in entries {
        if let Some(v)=value {map.insert(key.into(),STANDARD.encode(crypt(v.as_bytes(),false)?).into());}
        else {map.remove(key);}
    }
    write_json(&path, &blob)
}
pub fn prune_pop_credentials(root:&Path,db:&rusqlite::Connection)->Result<()> {
    let file=root.join("credentials.dpapi.json");
    if !file.is_file(){return Ok(());}
    let _guard=VAULT.lock().unwrap();
    let mut blob=read_json(&file)?;let items=blob.as_object_mut().context("Anmeldedatei ungültig.")?;
    let mut query=db.prepare("SELECT pop_secret_key FROM accounts UNION SELECT imap_secret_key FROM accounts UNION SELECT secret_key FROM protocol_endpoints")?;
    let live=query.query_map([],|row|row.get::<_,String>(0))?.collect::<rusqlite::Result<std::collections::HashSet<_>>>()?;
    let before=items.len();items.retain(|key,_|!(key.starts_with("pop3:") || key.starts_with("imap:"))||live.contains(key));
    if before!=items.len(){write_json(&file,&blob)?;}Ok(())
}
pub fn export_secrets(
    root: &Path,
) -> Result<(
    zeroize::Zeroizing<Vec<u8>>,
    std::collections::BTreeSet<String>,
)> {
    let _guard = VAULT.lock().unwrap();
    let blob = read_json(&root.join("credentials.dpapi.json"))?;
    let entries = blob.as_object().context("Anmeldedatei ungültig.")?;
    let mut output = zeroize::Zeroizing::new(Vec::new());
    output.push(b'{');
    for (i, (key, value)) in entries.iter().enumerate() {
        if i > 0 {
            output.push(b',');
        }
        serde_json::to_writer(&mut *output, key)?;
        output.push(b':');
        let cipher = STANDARD.decode(value.as_str().context("Ungültiger Zugang.")?)?;
        let clear = zeroize::Zeroizing::new(crypt(&cipher, true)?);
        serde_json::to_writer(&mut *output, std::str::from_utf8(&clear)?)?;
    }
    output.push(b'}');
    Ok((output, entries.keys().cloned().collect()))
}
pub fn import_secrets(root: &Path, bytes: &[u8]) -> Result<usize> {
    let _guard = VAULT.lock().unwrap();
    ensure!(bytes.len() <= 8 * 1024 * 1024, "Anmeldedaten sind zu groß.");
    // Reprotect for the destination Windows user, then erase every cleartext string.
    let mut values: std::collections::BTreeMap<String, String> = serde_json::from_slice(bytes)?;
    let mut protected = Map::new();
    let result = (|| -> Result<()> {
        for (key, value) in &mut values {
            use zeroize::Zeroize;
            let plain = zeroize::Zeroizing::new(std::mem::take(value));
            let sealed = crypt(plain.as_bytes(), false)?;
            value.zeroize();
            protected.insert(key.clone(), STANDARD.encode(sealed).into());
        }
        write_json(
            &root.join("credentials.dpapi.json"),
            &Value::Object(protected),
        )
    })();
    use zeroize::Zeroize;
    for value in values.values_mut() {
        value.zeroize();
    }
    result?;
    Ok(values.len())
}
pub fn external(url: &str) -> Result<()> {
    use url::Url;
    let u = Url::parse(url)?;
    ensure!(
        matches!(u.scheme(), "http" | "https" | "mailto")
            && u.username().is_empty()
            && u.password().is_none()
            && !url.chars().any(char::is_control),
        "Unzulässiger Link."
    );
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        let wide = std::ffi::OsStr::new(url)
            .encode_wide()
            .chain([0])
            .collect::<Vec<_>>();
        let p = std::ptr::null();
        ensure!(
            (unsafe { ShellExecuteW(std::ptr::null_mut(), p, wide.as_ptr(), p, p, 1) } as isize)
                > 32,
            "Der Standardbrowser konnte nicht geöffnet werden."
        );
    }
    #[cfg(not(windows))]
    {
        std::process::Command::new("xdg-open").arg(url).spawn()?;
    }
    Ok(())
}
