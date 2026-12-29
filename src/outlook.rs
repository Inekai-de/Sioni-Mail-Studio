use crate::{
    mime,
    store::{self, n, Store},
    transfer::Progress,
};
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
#[cfg(any(test,windows))]
fn outlook_progress(text:&str)->Option<Value>{
    let mut value:Value=serde_json::from_str(text).ok()?;
    let label=match value["phase"].as_str()? {
        "outlook-scan"=>"Outlook-Ordner zählen",
        "outlook-read"=>"Nachrichten aus Outlook lesen",
        "pst-write"=>"Postfachdatei schreiben",
        "pst-verify"=>"Gespeicherte Kopie vergleichen",
        _=>return None,
    };
    value["label"]=label.into();
    Some(value)
}
pub(crate) fn mail_with_subject(mut raw:Vec<u8>,value:&str)->Result<Vec<u8>>{
    use lettre::message::header::{Headers,Subject};
    let end=mime::header_end(&raw).context("Outlook konnte die Quelle nicht öffnen.")?;
    let subject=value.replace(|c:char|c.is_control() || matches!(c,'\u{2028}'|'\u{2029}')," ");
    let mut headers=Headers::new();
    headers.set(Subject::from(subject.split_whitespace().collect::<Vec<_>>().join(" ")));
    let mut bytes=headers.to_string().into_bytes();
    let mut skip=false;
    for line in raw[..end].split_inclusive(|&b|b==b'\n') {
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            skip=line.get(..8).is_some_and(|key|key.eq_ignore_ascii_case(b"Subject:"));
        }
        if !skip {bytes.extend_from_slice(line);}
    }
    raw.splice(..end,bytes);
    Ok(raw)
}
pub(crate) mod pst_mailboxes;

fn adapter(mode: &str, pst: &Path, exchange: &Path) -> Result<()> {
    controlled(mode,pst,exchange,None)
}
fn controlled(mode:&str,pst:&Path,exchange:&Path,control:Option<(&AtomicBool,Progress)>)->Result<()> {
    controlled_stream(mode,pst,exchange,control,None)
}
type Pump<'a> = &'a mut dyn FnMut(Option<&Value>)->Result<()>;
fn controlled_stream(mode:&str,pst:&Path,exchange:&Path,control:Option<(&AtomicBool,Progress)>,mut pump:Option<Pump>)->Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let file = std::env::current_exe()?
            .parent()
            .context("Programmordner fehlt")?
            .join("tools/outlook.ps1");
        ensure!(
            file.is_file(),
            "Der mitgelieferte Outlook-Konverter fehlt im Programmordner."
        );
        let ps = std::env::var_os("SystemRoot")
            .map(std::path::PathBuf::from)
            .context("Windows-Systemordner fehlt")?
            .join("System32/WindowsPowerShell/v1.0/powershell.exe");
        use std::{process::{Command,Stdio},time::Duration};
        let log=tempfile::NamedTempFile::new()?;
        let mut process=Command::new(ps).creation_flags(0x08000000)
            .args(["-NoProfile","-NonInteractive","-STA","-ExecutionPolicy","RemoteSigned","-File"]).arg(file).arg(mode).arg(pst_mailboxes::office_path(pst)).arg(pst_mailboxes::office_path(exchange))
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::from(log.reopen()?)).spawn()?;
        let mut cancelling=false;
        let mut problem=None;
        let mut last=String::new();
        let report=||fs::read_to_string(exchange.join(".sioni-progress")).ok();
        let status=loop {
            let started=std::time::Instant::now();
            if let Some(status)=process.try_wait()? {break status;}
            if let Some((cancel,show))=control {
                if !cancelling && cancel.load(Ordering::Relaxed) {
                    fs::write(exchange.join(".sioni-cancel"),b"")?;cancelling=true;
                }
                let event=report().filter(|v|v!=&last).and_then(|current|{
                    let event=outlook_progress(&current)?;last=current;Some(event)
                });
                if let Some(consume)=pump.as_mut(){
                    if !cancelling {if let Err(e)=consume(event.as_ref()){
                        problem=Some(e);
                        if fs::write(exchange.join(".sioni-cancel"),b"").is_err(){let _=process.kill();}
                        cancelling=true;
                    }}
                } else if let Some(event)=event {show(event);}
            }
            std::thread::sleep(Duration::from_millis(200).saturating_sub(started.elapsed()));
        };
        if let Some(error)=problem{return Err(error);}
        if let (Some((_,show)),Some(current))=(control,report()) {
            if current!=last {if let Some(event)=outlook_progress(&current){if let Some(consume)=pump.as_mut(){consume(Some(&event))?;}else{show(event);}}}
        }
        ensure!(!cancelling,"Abgebrochen.");
        if !status.success() {
            if let Ok(code) = fs::read_to_string(exchange.join(".sioni-outlook-error")) {
                anyhow::bail!("{}", match code.as_str() {
                    "application" if mode=="ImportMsg" => "Für PST und MSG wird klassisches Outlook für Windows benötigt.",
                    "msg-type" => "Diese Outlook-Datei enthält keine unterstützte Nachricht.",
                    "application" => NO_OUTLOOK,
                    "profile" => "Öffne klassisches Outlook mit einem eingerichteten Profil und versuche es erneut.",
                    "open-pst" => "Outlook konnte die PST-Arbeitskopie nicht öffnen. Prüfe die Datei in klassischem Outlook und versuche es erneut.",
                    _ => "Outlook konnte die Quelle nicht öffnen.",
                });
            }
            anyhow::bail!("Outlook: {}", String::from_utf8_lossy(&fs::read(log.path())?).trim());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (mode, pst, exchange, control, &mut pump);
        anyhow::bail!("PST benötigt klassisches Outlook unter Windows.")
    }
}
pub fn contact_folders(c:&AtomicBool,show:Progress)->Result<Value>{
    let temp=tempfile::tempdir()?;
    controlled("ContactFolders",Path::new("profile"),temp.path(),Some((c,show)))?;
    Ok(serde_json::from_slice(&fs::read(temp.path().join("contact-folders.json"))?)?)
}
pub fn extract_contacts(folders:&Value,output:&Path,c:&AtomicBool,show:Progress)->Result<()>{
    let items=folders.as_array().context("Ungültige Kontaktordnerauswahl.")?;
    ensure!(!items.is_empty(),"Bitte mindestens einen Kontaktordner wählen.");
    let mut keys=std::collections::BTreeSet::new();
    let mut selected=Vec::new();
    for item in items{
        let get=|field:&str|->Result<String>{
            let value=crate::store::s(item,field);
            ensure!(!value.is_empty() && value.len()<=32700 && value.bytes().all(|b|b.is_ascii_hexdigit()),"Ungültiger Outlook-Kontaktordner.");
            Ok(value.to_ascii_uppercase())
        };
        let store=get("storeId")?;let folder=get("id")?;
        if keys.insert((store.clone(),folder.clone())){selected.push(json!({"storeId":store,"id":folder}));}
    }
    fs::write(output.join("selection.json"),serde_json::to_vec(&selected)?)?;
    controlled("ImportContacts",Path::new("profile"),output,Some((c,show)))
}
pub fn stores()->Result<Value>{
    let temp=tempfile::tempdir()?;
    adapter("Stores",Path::new("profile"),temp.path())?;
    Ok(serde_json::from_slice(&fs::read(temp.path().join("stores.json"))?)?)
}
pub fn extract_store(id:&str,output:&Path,c:&AtomicBool,show:Progress,pump:Pump)->Result<()>{
    ensure!(!id.is_empty() && id.len()<=32700 && id.bytes().all(|b|b.is_ascii_hexdigit()),"Ungültige Outlook-Postfachauswahl.");
    controlled_stream("ImportStore",Path::new(id),output,Some((c,show)),Some(pump))
}
const INVALID_PST: &str = "Die Datei hat keinen vollständigen PST-Dateikopf. Wähle eine vollständig kopierte PST-Datei.";
const NO_OUTLOOK: &str = "Für PST-Dateien braucht Sioni klassisches Outlook für Windows. Öffne es einmal mit einem Profil oder wähle eine EML- oder MBOX-Quelle.";

fn open_pst(path: &Path) -> Result<(File, u64)> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)] {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ prevents concurrent writes to the source.
    }
    let mut source = options.open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => anyhow::anyhow!("Die PST-Datei wurde verschoben oder gelöscht. Wähle sie erneut aus."),
        _ => anyhow::anyhow!("Die PST-Datei lässt sich nicht lesen. Schließe sie in Outlook und prüfe den Lesezugriff."),
    })?;
    let length = source.metadata()?.len();
    let mut header = [0; 512];
    source.read_exact(&mut header).context(INVALID_PST)?;
    ensure!(&header[..4] == b"!BDN" && &header[8..10] == b"SM", "{INVALID_PST}");
    source.seek(SeekFrom::Start(0))?;
    Ok((source, length))
}

pub(crate) fn inspect_pst(path: &Path) -> Result<u64> {
    Ok(open_pst(path)?.1)
}

#[cfg(windows)]
fn classic_outlook_available() -> bool {
    use windows_sys::Win32::{Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{RegCloseKey, RegOpenKeyExW, HKEY_CLASSES_ROOT, KEY_QUERY_VALUE, KEY_WOW64_32KEY, KEY_WOW64_64KEY}};
    let key: Vec<u16> = "Outlook.Application\\CLSID".encode_utf16().chain(Some(0)).collect();
    for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
        let mut handle = std::ptr::null_mut();
        let result = unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, key.as_ptr(), 0, KEY_QUERY_VALUE | view, &mut handle) };
        if result == ERROR_SUCCESS {
            unsafe { RegCloseKey(handle); }
            return true;
        }
        if result != ERROR_FILE_NOT_FOUND && result != ERROR_PATH_NOT_FOUND { return true; }
    }
    false
}

fn copy_pst(source: &mut File, length: u64, copy: &Path, cancel: &AtomicBool, show: Progress) -> Result<()> {
    let mut target = fs::OpenOptions::new().create_new(true).write(true).open(copy)?;
    let mut buffer = vec![0; 1024 * 1024];
    let mut copied = 0u64;
    let mut last_report = std::time::Instant::now();
    let progress = |current| show(json!({"label":"Arbeitskopie der PST-Datei erstellen","phase":"pst-copy","current":current,"total":length}));
    progress(0u64);
    loop {
        ensure!(!cancel.load(Ordering::Relaxed), "Abgebrochen.");
        let n = source.read(&mut buffer)?;
        if n == 0 { break; }
        target.write_all(&buffer[..n]).context("Die PST-Arbeitskopie konnte nicht gespeichert werden. Prüfe den freien Speicherplatz im Windows-Temp-Ordner.")?;
        copied += n as u64;
        if last_report.elapsed().as_millis() >= 200 {
            progress(copied);
            last_report = std::time::Instant::now();
        }
    }
    ensure!(copied == length, "Die Quelldatei hat sich beim Kopieren geändert. Schließe sie und versuche es erneut.");
    target.flush()?;
    progress(copied);
    Ok(())
}

pub(crate) fn inspect_msg(path: &Path) -> Result<()> {
    let mut source = File::open(path)?;
    let mut signature = [0; 8];
    ensure!(source.metadata()?.len() <= mime::MAX_MAIL as u64, "Nachricht ist größer als 64 MiB.");
    ensure!(source.read_exact(&mut signature).is_ok() && signature == [0xd0,0xcf,0x11,0xe0,0xa1,0xb1,0x1a,0xe1],
        "Die Datei hat keinen gültigen MSG-Dateikopf.");
    Ok(())
}
pub fn extract_msg(path: &Path, output: &Path, c: &AtomicBool, show: Progress) -> Result<()> {
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    show(json!({"phase":"outlook-read","label":"Nachrichten aus Outlook lesen"}));
    let (oft,key,raw)=crate::outlook_files::load(path)?;
    ensure!(!oft,"Bitte eine MSG-Datei wählen.");
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    fs::write(output.join("msg.eml"),raw)?;
    fs::write(output.join("msg.json"),serde_json::to_vec(&json!({"key":key}))?)?;
    Ok(())
}

pub fn extract(pst: &Path, output: &Path, c: &AtomicBool, show: Progress,pump:Pump) -> Result<()> {
    let (mut source, length) = open_pst(pst)?;
    #[cfg(windows)] let available = classic_outlook_available();
    #[cfg(not(windows))] let available = false;
    ensure!(available, "{NO_OUTLOOK}");
    let temp = tempfile::tempdir()?;
    let copy = temp.path().join("Quelle.pst");
    copy_pst(&mut source, length, &copy, c, show)?;
    drop(source);
    ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
    show(json!({"phase":"outlook-open","label":"Outlook-Quelle öffnen"}));
    controlled_stream("Import", &copy, output, Some((c,show)),Some(pump))
}
pub fn export(
    store: &Store,
    db: &Connection,
    ids: &[i64],
    dest: &Path,
    c: &AtomicBool,
    progress: Progress,
    scope:Option<&std::collections::HashMap<i64,String>>,
) -> Result<Value> {
    ensure!(
        !dest.exists(),
        "Bitte einen neuen Namen für die PST wählen."
    );
    let tmp = tempfile::tempdir_in(dest.parent().context("Zielordner fehlt")?)?;
    let temp_pst = tmp.path().join("Ausgabe.pst");
    let mut file = File::create_new(tmp.path().join("items.jsonl"))?;
    let mut mapped=std::collections::BTreeMap::new();
    if let Some(owners)=scope{
        mapped=crate::transfer::mapped_folders(db,owners)?;
        for path in owners.values(){serde_json::to_writer(&mut file,&json!({"type":"folder","path":[path]}))?;writeln!(file)?;}
        for path in mapped.values(){serde_json::to_writer(&mut file,&json!({"type":"folder","path":path}))?;writeln!(file)?;}
    }
    for (i, id) in ids.iter().enumerate() {
        ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
        crate::network::body(store, *id, c)?;
        let mut m = store::message(db, *id)?;
        for a in m["attachments"].as_array_mut().into_iter().flatten() {
            let (_, path) = mime::attach_path(store, db, n(a, "id"))?;
            a["path"] = path.to_string_lossy().as_ref().into();
        }
        if let Some(owners)=scope{
            ensure!(owners.contains_key(&n(&m,"account_id")),"Postfachzuordnung hat sich geändert.");
            m["path"]=json!(mapped.get(&n(&m,"folder_id")).context("Zielordner wurde verändert.")?);
        }
        m["sioniFavorite"] = serde_json::to_value(crate::favorite_transfer::Mark::from_message(&m))?;
        m["type"] = "mail".into();
        m["folder"] = db
            .query_row(
                "SELECT name FROM folders WHERE id=?",
                [n(&m, "folder_id")],
                |r| r.get::<_, String>(0),
            )?
            .into();
        serde_json::to_writer(&mut file, &m)?;
        writeln!(file)?;
        if i % 20 == 0 {
            progress(json!({"label":"PST-Export","current":i+1,"total":ids.len()}));
        }
    }
    if scope.is_none(){for kind in ["contacts", "events", "tasks"] {
        for mut v in crate::organizer::list(db, kind)? {
            v["type"] = kind.into();
            serde_json::to_writer(&mut file, &v)?;
            writeln!(file)?;
        }
    }
    }
    drop(file);
    adapter("Export", &temp_pst, tmp.path())?;
    tempfile::TempPath::try_from_path(temp_pst)?.persist_noclobber(dest)?;
    Ok(json!({"count":ids.len(),"path":dest}))
}

#[cfg(test)]
mod pst_copy_tests {
    use super::*;
    #[test]
    fn checks_the_header_and_copies_without_modifying_the_original() -> Result<()> {
        let temp=tempfile::tempdir()?; let path=temp.path().join("Archiv.pst");
        fs::write(&path,b"not an Outlook file")?;
        assert_eq!(inspect_pst(&path).unwrap_err().to_string(),INVALID_PST);
        let mut bytes=vec![0x7f;1024*1024+500];
        bytes[..4].copy_from_slice(b"!BDN");
        bytes[8..10].copy_from_slice(b"SM");
        fs::write(&path,&bytes)?;
        let (mut f,len)=open_pst(&path)?;
        let cancel=AtomicBool::new(false);
        let copy=temp.path().join("copy.pst");
        copy_pst(&mut f,len,&copy,&cancel,&|_|{})?;
        assert_eq!(fs::read(copy)?,bytes);
        f.seek(SeekFrom::Start(0))?;
        let cancelled=copy_pst(&mut f,len,&temp.path().join("cancelled.pst"),&cancel,&|_|cancel.store(true,Ordering::Relaxed));
        assert_eq!(cancelled.unwrap_err().to_string(),"Abgebrochen.");
        assert_eq!(fs::read(path)?,bytes);
        Ok(())
    }
}


#[cfg(test)]
mod import_render_tests {
    use super::*;
    use mailparse::MailHeaderMap;

    #[test]
    fn subject_normalisation_keeps_mime_body_and_does_not_create_additional_headers() -> Result<()> {
        let input=b"From: reader@example.test\r\nSubject: old\r\n folded line\r\nX-Original: abc\r\n\r\n\0\xffbody\nSubject: Body text";
        let subject="Schulbrief für Mittwoch\r\n mit Rückmeldung \u{2028}\tBcc: probe@example.test";
        let output=mail_with_subject(input.to_vec(),subject)?;
        let (headers,_)=mailparse::parse_headers(&output)?;
        assert_eq!(headers.get_all_values("Subject"),["Schulbrief für Mittwoch mit Rückmeldung Bcc: probe@example.test"]);
        assert_eq!(headers.get_all_values("Bcc").len(),0);
        assert_eq!(headers.get_first_value("X-Original").as_deref(),Some("abc"));
        assert_eq!(&output[mime::header_end(&output).unwrap()..],&input[mime::header_end(input).unwrap()..]);
        Ok(())
    }

    #[test]
    fn incomplete_progress_is_ignored_until_the_complete_snapshot_is_available() {
        assert!(outlook_progress("{").is_none());
        let p=outlook_progress(r#"{"phase":"outlook-read","folder":"Schule","current":75,"total":120}"#).unwrap();
        assert_eq!((p["current"].as_i64(),p["total"].as_i64()),(Some(75),Some(120)));
        assert_eq!(p["label"],"Nachrichten aus Outlook lesen");
    }
}
