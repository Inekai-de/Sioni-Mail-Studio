use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};
fn security_addin(text: &str) -> bool {
    let s = text.to_lowercase();
    [
        "bitdefender",
        "bitdefen",
        "bdoffice",
        "bdoutlook",
        "antispam",
        "anti-spam",
        "anti spam",
        "eset",
        "kaspersky",
        "avast",
        "avg add",
        "avgoutlook",
        "norton",
        "sophos",
        "trend micro",
        "g data",
        "spamfighter",
        "spamihilator",
    ]
    .iter()
    .any(|w| s.contains(w))
}
fn bounded_file(path: &Path, max: u64) -> Option<String> {
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    if len > max {
        return None;
    }
    let mut s = String::new();
    f.take(max + 1).read_to_string(&mut s).ok()?;
    (s.len() as u64 <= max).then_some(s)
}
fn thunderbird(base: &Path) -> Vec<Value> {
    let Some(raw) = bounded_file(&base.join("profiles.ini"), 256 * 1024) else {
        return vec![];
    };
    let mut profiles = Vec::new();
    let mut path = String::new();
    let mut relative = true;
    let mut profile = false;
    for line in raw.lines().chain(std::iter::once("[End]")) {
        let line = line.trim().trim_start_matches('\u{feff}');
        if line.starts_with('[') {
            if profile
                && !path.is_empty()
                && !path.starts_with(['\\', '/'])
                && !path.split(['\\', '/']).any(|p| p == "..")
            {
                let raw = PathBuf::from(&path);
                if relative && raw.is_relative() {
                    profiles.push(base.join(raw));
                } else if !relative && raw.is_absolute() {
                    profiles.push(raw);
                }
            }
            path.clear();
            relative = true;
            profile = line.starts_with("[Profile");
            if profiles.len() >= 20 {
                break;
            }
        } else if let Some(v) = line.strip_prefix("Path=") {
            path = v.trim().into();
        } else if let Some(v) = line.strip_prefix("IsRelative=") {
            relative = v != "0";
        }
    }
    let mut out = Vec::new();
    for dir in profiles {
        let Some(raw) = bounded_file(&dir.join("extensions.json"), 8 * 1024 * 1024) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        for addon in v["addons"].as_array().into_iter().flatten() {
            let name = addon["defaultLocale"]["name"]
                .as_str()
                .or_else(|| addon["name"].as_str())
                .unwrap_or("");
            let id = addon["id"].as_str().unwrap_or("");
            if security_addin(&format!("{name} {id}")) {
                out.push(json!({"host":"Thunderbird","name":if name.is_empty(){id}else{name},"state":if addon["active"]==true{"Im Thunderbird-Profil aktiviert"}else{"Im Thunderbird-Profil registriert"}}));
            }
        }
    }
    out
}
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Scan {
    Unavailable,
    Checked,
    Blocked,
}
static LAST_SCAN: std::sync::Mutex<Option<(Scan, i64)>> = std::sync::Mutex::new(None);
pub fn amsi_status() -> Value {
    let last = *LAST_SCAN.lock().unwrap_or_else(|e| e.into_inner());
    let status=last.map(|(result,at)|json!({"result":match result {Scan::Checked=>"checked",Scan::Blocked=>"blocked",Scan::Unavailable=>"unavailable"},"at":at}));
    json!({"supported":cfg!(windows),"last":status})
}
pub fn scan_text(bytes: &[u8], html: bool) -> Scan {
    let now = chrono::Utc::now().timestamp();
    if LAST_SCAN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|(r, t)| r == Scan::Unavailable && t + 180 > now)
    {
        return Scan::Unavailable;
    }
    #[cfg(windows)]
    let result = native::scan(bytes, if html { "Nachricht.html" } else { "Nachricht.txt" }).unwrap_or(Scan::Unavailable);
    #[cfg(not(windows))]
    let result = {
        let _ = (bytes, html);
        Scan::Unavailable
    };
    *LAST_SCAN.lock().unwrap_or_else(|e| e.into_inner()) = Some((result, now));
    result
}
pub(crate) fn scan_attachment(bytes: &[u8], filename: &str) -> Scan {
    #[cfg(windows)] { native::scan(bytes, filename).unwrap_or(Scan::Unavailable) }
    #[cfg(not(windows))] { let _ = (bytes, filename); Scan::Unavailable }
}
pub fn active_bitdefender() -> bool {
    #[cfg(windows)]
    { native::products().is_ok_and(|products| products.iter().any(|p|
        p["state"] == "Aktiv" && p["name"].as_str().unwrap_or("").to_ascii_lowercase().contains("bitdefender"))) }
    #[cfg(not(windows))]
    { false }
}
pub fn inventory() -> Value {
    #[cfg(windows)]
    {
        let mut list = native::outlook();
        if let Some(base) = dirs::data_dir() {
            list.extend(thunderbird(&base.join("Thunderbird")));
        }
        list.sort_by_key(|x| x.to_string());
        list.dedup();
        return match native::products() {
            Ok(p) => json!({"supported":true,"reported":true,"products":p,"addons":list}),
            Err(_) => json!({"supported":true,"reported":false,"products":[],"addons":list}),
        };
    }
    #[cfg(not(windows))]
    json!({"supported":false,"reported":false,"products":[],"addons":[]})
}
pub fn save_attachment(path: &Path, original: &str, source: impl Read) -> Result<()> {
    let parent = path.parent().context("Zielordner fehlt.")?;
    let target = path
        .file_name()
        .and_then(|v| v.to_str())
        .context("Zieldatei fehlt.")?;
    let check_name = if crate::protection::file_flags(target) != 0 {
        target
    } else {
        original
    };
    stage_attachment(parent, check_name, source)?.persist(path).map_err(|e| e.error)?;
    Ok(())
}

pub fn save_attachment_copy(folder: &Path, original: &str, source: impl Read) -> Result<String> {
    let name = crate::mime::clean_name(original);
    let staged = stage_attachment(folder, &name, source)?;
    persist_copy(staged, folder, &name)
}

fn persist_copy(mut staged: tempfile::TempPath, folder: &Path, name: &str) -> Result<String> {
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let suffix = &name[stem.len()..];
    for counter in 1..=100_000 {
        let candidate = if counter == 1 {name.to_owned()} else {format!("{stem} ({counter}){suffix}")};
        let target = folder.join(&candidate);
        // Check directories too. On Windows creating a file over a directory can report AccessDenied.
        if target.try_exists()? {continue;}
        match staged.persist_noclobber(&target) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => staged = e.path,
            Err(e) => return Err(e.error.into()),
        }
    }
    anyhow::bail!("Zu viele gleichnamige Dateien im Zielordner.")
}

pub(crate) fn stage_attachment(parent: &Path, check_name: &str, mut source: impl Read) -> Result<tempfile::TempPath> {
    let ext = Path::new(check_name)
        .extension()
        .and_then(|v| v.to_str())
        .filter(|v| v.len() <= 16 && v.bytes().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    let mut temp = tempfile::Builder::new()
        .prefix("Sioni-Anhang-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(parent)?;
    std::io::copy(&mut source, temp.as_file_mut())?;
    temp.flush()?;
    // Give Windows a closed file with its real type. Only publish it after policy checks succeeded.
    let staged = temp.into_temp_path();
    #[cfg(windows)]
    native::attachment(&staged, check_name)?;
    Ok(staged)
}
#[cfg(windows)]
pub(crate) use native::show_saved_file;

#[cfg(windows)]
mod native {
    use super::*;
    use windows::{
        core::{GUID, HSTRING, PCWSTR, PWSTR},
        Win32::{
            Foundation::*,
            System::{Com::*, Registry::*, SecurityCenter::*},
            UI::Shell::{AttachmentServices, IAttachmentExecute},
        },
    };
    struct Apartment(bool);
    impl Apartment {
        fn enter() -> Result<Self> {
            unsafe {
                let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
                if hr == RPC_E_CHANGED_MODE {
                    return Ok(Self(false));
                }
                hr.ok()?;
                Ok(Self(true))
            }
        }
    }
    impl Drop for Apartment {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() }
            }
        }
    }
    pub fn products() -> Result<Vec<Value>> {
        let _apt = Apartment::enter()?;
        unsafe {
            let list: IWSCProductList =
                CoCreateInstance(&WSCProductList, None, CLSCTX_INPROC_SERVER)?;
            list.Initialize(WSC_SECURITY_PROVIDER_ANTIVIRUS)?;
            let mut rows = Vec::new();
            for i in 0..list.Count()?.clamp(0, 64) {
                let item = list.get_Item(i as u32)?;
                let state = match item.ProductState() {
                    Ok(WSC_SECURITY_PRODUCT_STATE_ON) => "Aktiv",
                    Ok(WSC_SECURITY_PRODUCT_STATE_OFF) => "Ausgeschaltet",
                    Ok(WSC_SECURITY_PRODUCT_STATE_SNOOZED) => "Pausiert",
                    Ok(WSC_SECURITY_PRODUCT_STATE_EXPIRED) => "Abgelaufen",
                    _ => "Status unbekannt",
                };
                rows.push(json!({"name":item.ProductName()?.to_string(),"state":state}));
            }
            Ok(rows)
        }
    }
    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
    fn open(parent: HKEY, path: &str, view: REG_SAM_FLAGS) -> Option<Key> {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(
                parent,
                &HSTRING::from(path),
                None,
                KEY_READ | view,
                &mut key,
            )
            .ok()
            .ok()?;
        }
        Some(Key(key))
    }
    fn value(key: HKEY, field: &str) -> String {
        let mut chars = [0u16; 1024];
        let mut bytes = (chars.len() * 2) as u32;
        let ok = unsafe {
            RegGetValueW(
                key,
                PCWSTR::null(),
                &HSTRING::from(field),
                RRF_RT_REG_SZ,
                None,
                Some(chars.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
        };
        if ok.is_err() {
            return String::new();
        }
        String::from_utf16_lossy(
            &chars[..chars.iter().position(|c| *c == 0).unwrap_or(chars.len())],
        )
    }
    pub fn outlook() -> Vec<Value> {
        let mut list = Vec::new();
        for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
            for view in [KEY_WOW64_32KEY, KEY_WOW64_64KEY] {
                let Some(root) = open(hive, r"Software\Microsoft\Office\Outlook\Addins", view)
                else {
                    continue;
                };
                for i in 0..512 {
                    let mut buf = [0u16; 260];
                    let mut len = buf.len() as u32;
                    let status = unsafe {
                        RegEnumKeyExW(
                            root.0,
                            i,
                            Some(PWSTR(buf.as_mut_ptr())),
                            &mut len,
                            None,
                            None,
                            None,
                            None,
                        )
                    };
                    if status == ERROR_NO_MORE_ITEMS {
                        break;
                    }
                    if status.is_err() {
                        continue;
                    }
                    let id = String::from_utf16_lossy(&buf[..len as usize]);
                    let Some(key) = open(root.0, &id, view) else {
                        continue;
                    };
                    let name = value(key.0, "FriendlyName");
                    let description = value(key.0, "Description");
                    if security_addin(&format!("{id} {name} {description}")) {
                        list.push(json!({"host":"Outlook","name":if name.is_empty(){id}else{name},"state":"Für klassisches Outlook registriert"}));
                    }
                }
            }
        }
        list
    }
    use windows::Win32::System::Antimalware::*;
    struct ScanContext { handle:HAMSICONTEXT, _apartment:Apartment }
    impl Drop for ScanContext {
        fn drop(&mut self){unsafe{AmsiUninitialize(self.handle);}}
    }
    thread_local! {
        static SCANNER: std::cell::RefCell<Option<ScanContext>> = const { std::cell::RefCell::new(None) };
    }
    pub fn scan(bytes:&[u8],filename:&str)->Result<super::Scan>{
        SCANNER.with(|cell| {
            let mut slot=cell.borrow_mut();
            if slot.is_none(){
                let apartment=Apartment::enter()?;
                let handle=unsafe { AmsiInitialize(windows::core::w!("Sioni Mail Studio"))? };
                *slot=Some(ScanContext{handle,_apartment:apartment});
            }
            let label=windows::core::HSTRING::from(filename);
            let result=unsafe{AmsiScanBuffer(slot.as_ref().unwrap().handle,bytes.as_ptr().cast(),bytes.len().try_into()?,&label,None)};
            let value=match result {Ok(v)=>v.0,Err(error)=>{slot.take();return Err(error.into());}};
            Ok(if value>=AMSI_RESULT_DETECTED.0 || (AMSI_RESULT_BLOCKED_BY_ADMIN_START.0..=AMSI_RESULT_BLOCKED_BY_ADMIN_END.0).contains(&value)
                {super::Scan::Blocked}else{super::Scan::Checked})
        })
    }
    pub(crate) fn show_saved_file(path: &Path) -> Result<()> {
        use windows::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
        let _apt = Apartment::enter()?;
        // A single absolute item opens its parent and selects the file without executing it.
        unsafe {
            let item = ILCreateFromPathW(&HSTRING::from(path.as_os_str()));
            anyhow::ensure!(!item.is_null(), "Die gerade gespeicherte Maildatei ist nicht mehr verfügbar.");
            let result = SHOpenFolderAndSelectItems(item, None, 0);
            ILFree(Some(item));
            result.context("Der Ordner konnte nicht geöffnet werden.")
        }
    }

    pub fn attachment(path: &Path, name: &str) -> Result<()> {
        let _apt = Apartment::enter()?;
        let result = (|| -> windows::core::Result<()> {
            unsafe {
                let aes: IAttachmentExecute =
                    CoCreateInstance(&AttachmentServices, None, CLSCTX_INPROC_SERVER)?;
                aes.SetClientGuid(&GUID::from_u128(0x5b90d0dc_2dba_4b86_944c_fd1486b731d8))?;
                aes.SetLocalPath(&HSTRING::from(path.as_os_str()))?;
                aes.SetFileName(&HSTRING::from(name))?;
                aes.SetSource(&HSTRING::from("https://mail-attachment.invalid/"))?;
                aes.Save()
            }
        })();
        result.context("Windows hat die Freigabe für diesen Anhang nicht erteilt. Prüfe bei Bedarf den Schutzverlauf.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simultaneous_copies_keep_existing_files_and_choose_distinct_names() -> Result<()> {
        let directory=tempfile::tempdir()?;
        let root=directory.path();
        std::fs::write(root.join("Schulbrief.txt"),b"vorhanden")?;
        std::fs::create_dir(root.join("Schulbrief (2).txt"))?;
        let mut workers=Vec::new();
        for i in 0..6u8 {
            let parent=root.to_owned();
            workers.push(std::thread::spawn(move || -> Result<(String,u8)> {
                let mut tmp=tempfile::NamedTempFile::new_in(&parent)?;
                tmp.write_all(&[i])?;
                Ok((persist_copy(tmp.into_temp_path(),&parent,"Schulbrief.txt")?,i))
            }));
        }
        let mut names=std::collections::HashSet::new();
        for worker in workers {
            let (name,value)=worker.join().unwrap()?;
            assert_eq!(std::fs::read(root.join(&name))?,[value]);
            assert!(names.insert(name));
        }
        assert_eq!(std::fs::read(root.join("Schulbrief.txt"))?,b"vorhanden");
        assert!(names.contains("Schulbrief (3).txt") && names.contains("Schulbrief (8).txt"));
        Ok(())
    }
    #[test]
    fn identifies_host_and_profile_without_loading_extensions() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path();
        let dir = base.join("Profiles/test");
        std::fs::create_dir_all(&dir)?;
        std::fs::write(
            base.join("profiles.ini"),
            "[Profile0]\nIsRelative=1\nPath=Profiles/test\n",
        )?;
        std::fs::write(
            dir.join("extensions.json"),
            r#"{"addons":[{"id":"antispam@example.test","active":true,"defaultLocale":{"name":"Bitdefender Antispam (Test)"}},{"id":"calendar@example.test","active":true}]}"#,
        )?;
        let items = thunderbird(base);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["host"], "Thunderbird");
        assert_eq!(items[0]["state"], "Im Thunderbird-Profil aktiviert");
        Ok(())
    }
}

#[cfg(all(windows, test))]
#[test]
#[ignore = "Windows-Integrationsprüfung mit einem eigens registrierten Testeintrag"]
fn windows_host_registration_and_content_api() {
    let found = inventory();
    assert!(found["supported"].as_bool().unwrap());
    assert!(found["addons"]
        .as_array()
        .unwrap()
        .iter()
        .any(|a| a["host"] == "Outlook" && a["name"] == "Sioni QA Antispam"));
    let _ = scan_text(b"Harmloser lokaler Kalendereintrag", false);
    assert!(amsi_status()["last"]["result"].is_string());
}
