use crate::language::Language;
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::core::HSTRING;
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::Shell::{CLSID_ProgressDialog, IProgressDialog, PROGDLG_AUTOTIME};

const BOOTSTRAPPER: &str = "tools/MicrosoftEdgeWebview2Setup.exe";
const BOOTSTRAPPER_SHA256: &str = "fc2972da71d43e0c57b8d85a5cb9b200ed221f723cf43052d08ca722eb0bb22e";
const STANDALONE: &str = "MicrosoftEdgeWebView2RuntimeInstallerX64.exe";
const FULL_SHA256: &str = env!("SIONI_WEBVIEW_FULL_SHA256");
const FULL_URL: &str = env!("SIONI_WEBVIEW_FULL_URL");
const DOWNLOAD_TEXT: &str = "Vollständige WebView2-Laufzeit von Microsoft herunterladen";
const INVALID_TEXT: &str = "Die WebView2-Installationsdatei ist unvollständig oder hat eine unerwartete Prüfsumme.";
const RECOVERY_TEXT: &str = "WebView2 konnte nicht eingerichtet werden. Installiere die Evergreen Standalone Runtime (x64) von Microsoft und öffne Sioni erneut.";

fn runtime_present() -> bool {
    use webview2_com::{Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString, take_pwstr};
    use windows::core::{PCWSTR, PWSTR};

    let mut raw = PWSTR::null();
    let result = unsafe { GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut raw) };
    if raw.is_null() { return false; }
    let version = take_pwstr(raw);
    result.is_ok() && !version.is_empty() && version != "0.0.0.0"
}

// Deny write/delete sharing while checking and running the same file.
fn verified(path: &Path, size: u64, digest: &str, language: Language) -> Result<File> {
    let invalid = language.label(INVALID_TEXT);
    let mut file = OpenOptions::new().read(true).share_mode(1).open(path)?;
    ensure!(file.metadata()?.len() == size, "{invalid}");
    let mut hash = Sha256::new();
    std::io::copy(&mut file, &mut hash)?;
    ensure!(format!("{:x}", hash.finalize()) == digest, "{invalid}");
    Ok(file)
}

enum Outcome { Available, Cancelled, Failed(String) }

fn install(path: &Path, _verified_file: File) -> Outcome {
    let exit = match Command::new(path).arg("/install").status() {
        Ok(exit) => exit,
        Err(error) => return Outcome::Failed(error.to_string()),
    };
    for _ in 0..10 {
        if runtime_present() { return Outcome::Available; }
        if !exit.success() { break; }
        std::thread::sleep(Duration::from_millis(500));
    }
    if matches!(exit.code().map(|n| n as u32), Some(1602 | 1223 | 0x800704c7)) {
        Outcome::Cancelled
    } else {
        Outcome::Failed(exit.to_string())
    }
}

struct Progress {
    dialog: Option<IProgressDialog>,
    com_initialized: bool,
}
impl Progress {
    fn new(language: Language, total: u64) -> Self {
        unsafe {
            let com_initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
            let dialog: Option<IProgressDialog> = CoCreateInstance(&CLSID_ProgressDialog, None, CLSCTX_INPROC_SERVER).ok();
            if let Some(d) = &dialog {
                let _ = d.SetTitle(&HSTRING::from("Sioni Mail Studio"));
                let _ = d.SetLine(1, &HSTRING::from(language.label(DOWNLOAD_TEXT)), false, None);
                let _ = d.SetProgress64(0, total);
                let _ = d.StartProgressDialog(None, None, PROGDLG_AUTOTIME, None);
            }
            Self { dialog, com_initialized }
        }
    }
    fn update(&self, bytes: u64, total: u64) -> bool {
        if let Some(dialog) = &self.dialog {
            unsafe {
                let _ = dialog.SetProgress64(bytes, total);
                return !dialog.HasUserCancelled().as_bool();
            }
        }
        true
    }
}
impl Drop for Progress {
    fn drop(&mut self) {
        unsafe {
            if let Some(dialog) = self.dialog.take() { let _ = dialog.StopProgressDialog(); }
            if self.com_initialized { CoUninitialize(); }
        }
    }
}

fn download(path: &Path, size: u64, language: Language) -> Result<bool> {
    let progress = Progress::new(language, size);
    let tls = native_tls::TlsConnector::new()?;
    let agent = ureq::AgentBuilder::new().https_only(true).try_proxy_from_env(true)
        .timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(45))
        .tls_connector(Arc::new(tls)).build();
    let mut reader = agent.get(FULL_URL).set("Accept-Encoding", "identity").call()?.into_reader();
    let mut out = File::create(path)?;
    let mut buffer = vec![0u8; 128 * 1024];
    let mut bytes = 0u64;
    let mut updated = Instant::now();
    loop {
        let n = reader.read(&mut buffer)?;
        if n == 0 { break; }
        bytes += n as u64;
        ensure!(bytes <= size, "{}", language.label(INVALID_TEXT));
        out.write_all(&buffer[..n])?;
        if updated.elapsed() >= Duration::from_millis(100) {
            if !progress.update(bytes, size) { return Ok(false); }
            updated = Instant::now();
        }
    }
    ensure!(bytes == size, "{}", language.label(INVALID_TEXT));
    Ok(progress.update(bytes, size))
}

fn repair(directory: &Path, language: Language) -> Result<bool> {
    let small = directory.join(BOOTSTRAPPER);
    if let Ok(file) = verified(&small, 1_826_528, BOOTSTRAPPER_SHA256, language) {
        match install(&small, file) {
            Outcome::Available => return Ok(true),
            Outcome::Cancelled => return Ok(false),
            Outcome::Failed(_) => {}
        }
    }
    let size = env!("SIONI_WEBVIEW_FULL_SIZE").parse::<u64>()?;
    let temp = tempfile::tempdir()?;
    let path = temp.path().join(STANDALONE);
    for candidate in [directory.join(STANDALONE), directory.join("tools").join(STANDALONE)] {
        if let Ok(file) = verified(&candidate, size, FULL_SHA256, language) {
            // Run from the private temp folder, even with an offline sidecar on removable media.
            fs::copy(&candidate, &path)?;
            drop(file);
            break;
        }
    }
    if !path.exists() && !download(&path, size, language)? { return Ok(false); }
    let file = verified(&path, size, FULL_SHA256, language)?;
    match install(&path, file) {
        Outcome::Available => Ok(true),
        Outcome::Cancelled => Ok(false),
        Outcome::Failed(code) => bail!("{code}"),
    }
}

pub fn ensure_available(profile: &Path) -> Result<bool> {
    if runtime_present() { return Ok(true); }
    let language = rusqlite::Connection::open_with_flags(
        profile.join("mail.sqlite3"), rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    ).ok().and_then(|db| crate::vault20::unlock(&db,&profile).ok().and_then(|_|Language::saved(&db).ok())).unwrap_or_default();
    let consent = rfd::MessageDialog::new().set_title("Sioni Mail Studio")
        .set_description(language.label("Für die Oberfläche fehlt Microsoft Edge WebView2. Jetzt mit dem Microsoft-Installer herunterladen und installieren?"))
        .set_buttons(rfd::MessageButtons::YesNo).show();
    if consent != rfd::MessageDialogResult::Yes { return Ok(false); }
    let exe = std::env::current_exe()?;
    let parent = exe.parent().context("Sioni Mail Studio")?;
    repair(parent, language).with_context(|| format!("{}\nhttps://developer.microsoft.com/microsoft-edge/webview2/", language.label(RECOVERY_TEXT)))
}
