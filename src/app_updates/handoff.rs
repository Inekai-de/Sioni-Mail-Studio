use crate::language::Language;
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::{OsStr, OsString},
    os::windows::{ffi::OsStrExt, io::{AsRawHandle, FromRawHandle, OwnedHandle}},
    path::Path,
    ptr,
};
use windows_sys::Win32::{
    Foundation::{ERROR_CANCELLED, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{CreateEventW, WaitForMultipleObjects},
    UI::{
        Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW},
        WindowsAndMessaging::SW_SHOWNORMAL,
    },
};

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

// Inno consumes /DIR and profile paths as single command-line arguments. Using a
// trailing dot for roots also avoids a terminal backslash escaping the closing quote.
fn path_argument(args: &mut OsString, option: &str, path: &Path) {
    use std::path::{Component, Prefix};
    let mut pieces = path.components();
    let mut ordinary = match pieces.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(letter) => OsString::from(format!("{}:", char::from(letter))),
            Prefix::VerbatimUNC(host, share) => {
                let mut unc = OsString::from(r"\\");
                unc.push(host);
                unc.push(r"\");
                unc.push(share);
                unc
            }
            _ => path.as_os_str().to_owned(),
        },
        _ => path.as_os_str().to_owned(),
    };
    if path.components().next().is_some_and(|c| matches!(c, Component::Prefix(p) if matches!(p.kind(), Prefix::VerbatimDisk(_) | Prefix::VerbatimUNC(_, _)))) {
        let rest = pieces.as_path().as_os_str();
        if !rest.is_empty() {
            if !rest.encode_wide().next().is_some_and(|u| u == 92) { ordinary.push(r"\"); }
            ordinary.push(rest);
        }
    }
    args.push(option);
    args.push("\"");
    args.push(&ordinary);
    if ordinary.encode_wide().last() == Some(92) { args.push("."); }
    args.push("\"");
}

fn language_name(language: Language) -> &'static str {
    match language {
        Language::De => "german",
        Language::En => "english",
        Language::Es => "spanish",
        Language::Fr => "french",
        Language::It => "italian",
        Language::Pt => "portuguese",
    }
}

pub(super) fn launch(package: &Path, profile: &Path, language: Language) -> Result<()> {
    let exe = std::env::current_exe()?;
    let program_dir = exe.parent().context("Programmordner fehlt.")?;
    let token = uuid::Uuid::new_v4();
    let name = wide(OsStr::new(&format!(r"Local\SioniMailStudio.Update.{token}")));
    let handle = unsafe { CreateEventW(ptr::null(), 1, 0, name.as_ptr()) };
    ensure!(!handle.is_null(), "Die Übergabe an das Update konnte nicht vorbereitet werden.");
    let ready = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut args = OsString::from(format!(
        "/SP- /SILENT /LOG /NORESTART /NOCLOSEAPPLICATIONS /NORESTARTAPPLICATIONS /LANG={} /SIONIUPDATE={token} /SIONIPID={}",
        language_name(language), std::process::id()
    ));
    path_argument(&mut args, " /DIR=", program_dir);
    let mut original = std::env::args_os().skip(1);
    while let Some(arg) = original.next() {
        if arg == "--data-dir" {
            original.next();
            path_argument(&mut args, " /SIONIPROFILE=", profile);
        } else if arg == "--demo" { args.push(" /SIONIDEMO=1"); }
    }
    let file = wide(package.as_os_str());
    let parameters = wide(&args);
    let verb = wide(OsStr::new("open"));
    let mut shell = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: verb.as_ptr(), lpFile: file.as_ptr(), lpParameters: parameters.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut shell) } == 0 {
        if std::io::Error::last_os_error().raw_os_error() == Some(ERROR_CANCELLED as i32) {
            bail!("Die Installation wurde abgebrochen.");
        }
        bail!("Windows hat die Installation nicht gestartet.");
    }
    ensure!(!shell.hProcess.is_null(), "Windows hat die Installation nicht gestartet.");
    let process = unsafe { OwnedHandle::from_raw_handle(shell.hProcess) };
    let handles = [ready.as_raw_handle(), process.as_raw_handle()];
    // UAC or an installer failure before handoff leaves the current app running.
    // The installer holds our exact process handle before it sets the first event.
    match unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, 180_000) } {
        WAIT_OBJECT_0 => Ok(()),
        n if n == WAIT_OBJECT_0 + 1 => bail!("Die Installation wurde vor der Übergabe beendet."),
        WAIT_TIMEOUT => bail!("Der Installer hat nicht rechtzeitig geantwortet."),
        _ => bail!("Die Übergabe an das Update konnte nicht vorbereitet werden."),
    }
}
