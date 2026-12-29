use crate::{
    backup, profile,
    store::{n, on, s, Store},
    transfer::Progress,
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{atomic::AtomicBool, Mutex},
};
use zeroize::Zeroizing;

static BUSY: std::sync::LazyLock<Mutex<std::collections::HashSet<PathBuf>>> =
    std::sync::LazyLock::new(Mutex::default);
struct PlanGuard<'a>(&'a Path);
impl<'a> PlanGuard<'a> {
    fn enter(root: &'a Path) -> Result<Self> {
        ensure!(
            BUSY.lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(root.to_owned()),
            "Eine Sicherung läuft bereits."
        );
        Ok(Self(root))
    }
}
impl Drop for PlanGuard<'_> {
    fn drop(&mut self) {
        BUSY.lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(self.0);
    }
}
const CONFIG: &str = "automatic-backup.local.json";
fn public(v: &Value) -> Value {
    json!({"enabled":v["enabled"]==true,"folder":s(v,"folder"),"keep":v["keep"].as_i64().unwrap_or(5),
        "last":v["last"],"configured":!s(v,"folder").is_empty() && !s(v,"owner").is_empty(),"passwordProtected":!s(v,"password").is_empty(),"lastError":s(v,"last_error")})
}
pub fn status(store: &Store) -> Result<Value> {
    Ok(public(&profile::read_json(&store.root.join(CONFIG))?))
}
fn destination(root: &Path, selected: &str) -> Result<PathBuf> {
    let folder = Path::new(selected)
        .canonicalize()
        .context("Der Sicherungsordner ist nicht erreichbar.")?;
    ensure!(
        folder.is_dir() && !folder.starts_with(root.canonicalize()?),
        "Bitte einen Ordner außerhalb des Datenordners wählen."
    );
    Ok(folder)
}
fn set_password(config: &mut Value, a: &Value) -> Result<bool> {
    let pass = s(a, "password");
    let had_password = !s(config, "password").is_empty();
    let protect = a["passwordProtected"]
        .as_bool()
        .unwrap_or(had_password || !pass.is_empty());
    if !protect {
        config["password"] = Value::Null;
    } else if !pass.is_empty() {
        config["password"] = STANDARD
            .encode(profile::crypt(pass.as_bytes(), false)?)
            .into();
    } else {
        ensure!(
            had_password,
            "Bitte ein Kennwort eingeben oder den Kennwortschutz ausschalten."
        );
    }
    Ok(had_password != protect || !pass.is_empty())
}
pub fn configure(store: &Store, a: &Value) -> Result<Value> {
    let _lock = PlanGuard::enter(&store.root)?;
    let file = store.root.join(CONFIG);
    let mut v = profile::read_json(&file)?;
    if crate::vault20::enabled(&store.root) && !on(&a["disable"]) {ensure!(a["passwordProtected"]!=false && (!s(&v,"password").is_empty()||!s(a,"password").trim().is_empty()),"Bitte ein Sicherungskennwort festlegen.");}
    if on(&a["protectionOnly"]) {
        ensure!(a["passwordProtected"].is_boolean(), "Ungültige Auswahl.");
        set_password(&mut v, a)?;
    } else if on(&a["disable"]) {
        v["enabled"] = false.into();
    } else {
        let folder = destination(&store.root, s(a, "folder"))?;
        let keep = n(a, "keep");
        ensure!(
            matches!(keep, 3 | 5 | 10),
            "Bitte 3, 5 oder 10 Sicherungen wählen."
        );
        let password_changed = set_password(&mut v, a)?;
        if s(&v, "owner").is_empty() {
            v["owner"] = uuid::Uuid::new_v4().simple().to_string().into();
        }
        if Path::new(s(&v, "folder")) != folder.as_path() || password_changed {
            v["last"] = Value::Null;
        }
        v["folder"] = json!(folder);
        v["keep"] = keep.into();
        v["enabled"] = on(&a["enabled"]).into();
        v["last_error"] = "".into();
    }
    profile::write_json(&file, &v)?;
    Ok(public(&v))
}
fn rotate(folder: &Path, owner: &str, keep: usize, newest: &Path) -> Result<()> {
    uuid::Uuid::parse_str(owner)?;
    let prefix = format!("Sioni-Mail-{owner}-");
    let mut owned = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        let Some(tail) = name
            .strip_prefix(&prefix)
            .and_then(|t| t.strip_suffix(".sionimail"))
        else {
            continue;
        };
        let Some((time, unique)) = tail.split_once('-') else {
            continue;
        };
        if time.len() == 15
            && time.bytes().enumerate().all(|(i, c)| {
                if i == 8 {
                    c == b'T'
                } else {
                    c.is_ascii_digit()
                }
            })
            && unique.len() == 32
            && uuid::Uuid::parse_str(unique).is_ok()
            && entry.file_type()?.is_file()
            && entry.path() != newest
        {
            owned.push((name.into_owned(), entry.path()));
        }
    }
    owned.sort_unstable_by(|a, b| b.0.cmp(&a.0));
    for (_, p) in owned.into_iter().skip(keep.saturating_sub(1)) {
        fs::remove_file(p)?;
    }
    Ok(())
}
pub fn run(store: &Store, force: bool, c: &AtomicBool, progress: Progress) -> Result<Value> {
    let _lock = PlanGuard::enter(&store.root)?;
    let file = store.root.join(CONFIG);
    let mut v = profile::read_json(&file)?;
    let now = chrono::Utc::now();
    if !force && (!on(&v["enabled"]) || now.timestamp() - n(&v, "last") < 86_400) {
        return Ok(Value::Null);
    }
    let result = (|| -> Result<Value> {
        ensure!(
            !s(&v, "folder").is_empty(),
            "Bitte zuerst einen Sicherungsordner wählen."
        );
        let folder = destination(&store.root, s(&v, "folder"))?;
        let secret = Zeroizing::new(if s(&v, "password").is_empty() {
            String::new()
        } else {
            String::from_utf8(profile::crypt(&STANDARD.decode(s(&v, "password"))?, true)?)?
        });
        let owner = s(&v, "owner");
        uuid::Uuid::parse_str(owner)?;
        let name = format!(
            "Sioni-Mail-{owner}-{}-{}.sionimail",
            now.format("%Y%m%dT%H%M%S"),
            uuid::Uuid::new_v4().simple()
        );
        let path = folder.join(name);
        let mut report = backup::export_profile(store, &path, &secret, false, c, progress)?;
        if let Err(e) = rotate(&folder, owner, n(&v, "keep").clamp(3, 10) as usize, &path) {
            report["warning"] =
                format!("Ältere Sicherungen konnten nicht aufgeräumt werden: {e}").into();
        }
        Ok(report)
    })();
    match &result {
        Ok(_) => {
            v["last"] = chrono::Utc::now().timestamp().into();
            v["last_error"] = "".into();
        }
        Err(e) => {
            v["last_error"] = e.to_string().into();
        }
    }
    if let Err(e) = profile::write_json(&file, &v) {
        if let Ok(mut report) = result {
            report["warning"] =
                format!("Sicherungszeit konnte nicht gespeichert werden: {e}").into();
            return Ok(report);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn password_switch_preserves_schedule_with_unavailable_destination() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("profile");
        let store = Store::open(&root)?;
        let file = root.join(CONFIG);
        let mut expected = json!({
            "enabled": true, "folder": dir.path().join("unplugged"), "keep": 10,
            "owner": uuid::Uuid::new_v4().simple().to_string(), "last": 1795459000,
            "last_error": "test", "password": "stored-fixture"
        });
        profile::write_json(&file, &expected)?;
        let invalid = json!({"protectionOnly":true,"passwordProtected":"false"});
        assert!(configure(&store, &invalid).is_err());
        assert_eq!(profile::read_json(&file)?, expected);
        let state = configure(
            &store,
            &json!({"protectionOnly":true,"passwordProtected":false}),
        )?;
        assert_eq!(state["passwordProtected"], false);
        expected["password"] = Value::Null;
        assert_eq!(profile::read_json(&file)?, expected);
        assert_eq!(status(&store)?, public(&expected));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn single_character_password_can_be_set_before_scheduling() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(&dir.path().join("profile"))?;
        let path = store.root.join(CONFIG);
        let enabled = configure(
            &store,
            &json!({"protectionOnly":true,"passwordProtected":true,"password":"x"}),
        )?;
        assert_eq!(enabled["passwordProtected"], true);
        assert_eq!(enabled["enabled"], false);
        let stored = profile::read_json(&path)?;
        let protected = s(&stored, "password");
        assert_ne!(protected, "x");
        assert_eq!(profile::crypt(&STANDARD.decode(protected)?, true)?, b"x");
        let target = dir.path().join("backup");
        fs::create_dir(&target)?;
        configure(&store, &json!({"folder":target,"enabled":false,"keep":5}))?;
        let cancel = AtomicBool::new(false);
        let progress = |_: Value| {};
        let first = run(&store, true, &cancel, &progress)?;
        let old_archive = Path::new(s(&first, "path"));
        assert!(backup::encrypted(old_archive)?);
        configure(
            &store,
            &json!({"protectionOnly":true,"passwordProtected":false}),
        )?;
        let second = run(&store, true, &cancel, &progress)?;
        assert!(!backup::encrypted(Path::new(s(&second, "path")))?);
        backup::preview(&store, old_archive, "x", &cancel)?;
        Ok(())
    }

    #[test]
    fn rotation_keeps_current_manual_and_other_profiles() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let owner = uuid::Uuid::new_v4().simple().to_string();
        let other = format!(
            "Sioni-Mail-{}-20261101T101010-{}.sionimail",
            uuid::Uuid::new_v4().simple(),
            uuid::Uuid::new_v4().simple()
        );
        fs::write(dir.path().join(&other), b"other")?;
        fs::write(dir.path().join("manual.sionimail"), b"manual")?;
        let mut files = Vec::new();
        for day in 1..=6 {
            let name = format!(
                "Sioni-Mail-{owner}-202611{day:02}T101010-{}.sionimail",
                uuid::Uuid::new_v4().simple()
            );
            let path = dir.path().join(name);
            fs::write(&path, b"backup")?;
            files.push(path);
        }
        rotate(dir.path(), &owner, 3, &files[5])?;
        assert!(!files[2].exists() && files[3..].iter().all(|f| f.exists()));
        assert!(dir.path().join(other).exists() && dir.path().join("manual.sionimail").exists());
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn configured_backup_is_encrypted_restorable_and_runs_once() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("profile");
        let store = Store::open(&root)?;
        let output = dir.path().join("backups");
        fs::create_dir(&output)?;
        let pass = "Safe test fixture 42";
        configure(
            &store,
            &json!({"folder":output,"enabled":true,"keep":3,"password":pass}),
        )?;
        let c = AtomicBool::new(false);
        let progress = |_: Value| {};
        let report = run(&store, false, &c, &progress)?;
        let path = Path::new(s(&report, "path"));
        assert!(backup::encrypted(path)?);
        backup::preview(&store, path, pass, &c)?;
        assert!(run(&store, false, &c, &progress)?.is_null());
        assert!(!fs::read_to_string(root.join(CONFIG))?.contains(pass));
        assert!(public(&profile::read_json(&root.join(CONFIG))?)
            .get("password")
            .is_none());
        Ok(())
    }
}
