// Only names, locations and launch preferences live outside the individual profiles.
// Never copy a database, a credential file or a live WebView into a different profile.
use super::{read_json, write_json, ProfileLock};
use crate::{language::Language, store::{self, s, Store}};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, path::{Path, PathBuf}};

const PRIMARY: &str = "main";
const GONE: &str = "Dieses Profil ist nicht mehr verfügbar.";
const DIRECTORY: &str = "Bitte einen separaten Datenordner wählen.";
const INVALID: &str = "Bitte einen eindeutigen Profilnamen eingeben.";
const CURRENT: &str = env!("SIONI_DISPLAY_VERSION");

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    id: String,
    name: String,
    path: PathBuf,
}
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Catalog {
    primary_name: String,
    entries: Vec<Entry>,
    ask: bool,
    preferred: String,
    language: Language,
}
impl Default for Catalog {
    fn default() -> Self {
        Self { primary_name:String::new(), entries:Vec::new(), ask:true,
            preferred:PRIMARY.into(), language:Language::De }
    }
}
struct Registry {
    file: PathBuf,
    main: PathBuf,
}

fn same(a:&Path, b:&Path)->bool {
    a == b || a.canonicalize().ok().zip(b.canonicalize().ok()).is_some_and(|(x,y)|x==y)
}
impl Registry {
    #[cfg(not(test))]
    fn for_store(_: &Store) -> Result<Self> {Self::new(super::standard_directory()?)}
    #[cfg(test)]
    fn for_store(store:&Store) -> Result<Self> {
        // Keep the command bridge and all unit fixtures inside their disposable profile.
        let main=std::env::var_os("SIONI_QA_PROFILE_HOME").map(PathBuf::from).unwrap_or_else(||store.root.clone());
        Ok(Self{file:main.join("profiles.json"),main})
    }
    #[cfg(any(windows,not(test)))]
    fn new(main:PathBuf) -> Result<Self> {
        let file=match super::portable_directory()? {
            Some(dir)=>dir.join("profiles.json"),
            None=>super::preferences_path()?.with_file_name("profiles.json"),
        };
        Ok(Self{file,main})
    }
    fn read(&self)->Result<Catalog>{
        Ok(serde_json::from_value(read_json(&self.file)?)?)
    }
    fn entries(&self, catalog:&Catalog)->Vec<Entry> {
        let name=if catalog.primary_name.is_empty(){catalog.language.label("Hauptprofil").into()}else{catalog.primary_name.clone()};
        let mut entries=vec![Entry{id:PRIMARY.into(), name, path:self.main.clone()}];
        entries.extend(catalog.entries.iter().cloned());
        entries
    }
    fn location(&self,id:&str)->Result<PathBuf>{
        let entries=self.entries(&self.read()?);
        let target=entries.iter().find(|p|p.id==id).context(GONE)?;
        ensure!(target.path.is_absolute() && target.path.join("mail.sqlite3").is_file(),GONE);
        let root=target.path.canonicalize()?;
        for entry in entries.iter().filter(|e|e.id!=id) {
            if let Ok(other)=entry.path.canonicalize(){
                ensure!(!root.starts_with(&other)&&!other.starts_with(&root),DIRECTORY);
            }
        }
        Ok(root)
    }
    fn switching(&self,source:&Path,id:&str)->Result<(PathBuf,ProfileLock)> {
        let root=self.location(id)?;
        ensure!(!same(source,&root),"Dieses Profil ist bereits geöffnet.");
        let hold=ProfileLock::acquire(&root)?;
        check_existing(&root)?;
        Ok((root, hold))
    }
}
fn check_existing(path:&Path)->Result<()> {
    #[cfg(windows)] crate::vault20::startup(path)?;
    let check=|| -> Result<()> {
        let db=Connection::open_with_flags(path.join("mail.sqlite3"),OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        crate::vault20::unlock(&db,&path)?;
        db.prepare("SELECT key,value FROM settings LIMIT 0")?;
        db.prepare("SELECT id,email FROM accounts LIMIT 0")?;
        Ok(())
    };
    ensure!(check().is_ok(),"Dieser Ordner enthält kein lesbares Sioni-Profil.");
    Ok(())
}
pub fn ensure_main_move(store:&Store,destination:&Path)->Result<()> {
    let reg = Registry::for_store(store)?;
    ensure!(same(&store.root,&reg.main),
        "Nur der Datenordner des Hauptprofils kann hier verschoben werden.");
    let target=destination.canonicalize()?;
    for entry in reg.entries(&reg.read()?) {
        let other=entry.path.canonicalize().unwrap_or(entry.path);
        ensure!(!target.starts_with(&other) && !other.starts_with(&target), DIRECTORY);
    }
    Ok(())
}

pub fn mark_version(db:&Connection,existing:bool)->Result<()> {
    // A pre-1.2.3 database has no marker. Fresh profiles start at the current version.
    if store::setting(db,"release_news_seen",Value::Null)?.is_null() {
        store::set(db,"release_news_seen",&json!(if existing {""} else {CURRENT}))?;
    }
    Ok(())
}

pub fn control(store:&Store,db:&Connection,a:&Value)->Result<Value>{
    let op=s(a,"op");
    if op=="news" {
        store::set(db,"release_news_seen",&json!(CURRENT))?;
        return Ok(json!(CURRENT));
    }
    ensure!(!store::on(&store::setting(db,"demo_mode",json!(false))?),
        "Öffne die Profilverwaltung außerhalb des Demomodus.");
    let reg=Registry::for_store(store)?;
    let id=s(a,"id");
    if op=="check" {
        reg.switching(&store.root,id)?;
        return Ok(json!(true));
    }
    // A user may deliberately run different profiles at once. Serialize catalog edits
    // independently from each profile's long-lived exclusive data lock.
    let _guard=if op!="list" {
        fs::create_dir_all(reg.file.parent().context(DIRECTORY)?)?;
        let file=fs::OpenOptions::new().create(true).truncate(false).read(true).write(true)
            .open(reg.file.with_extension("lock"))?;
        file.try_lock().context("Die Profilverwaltung ist gerade in Benutzung.")?;
        Some(file)
    }else{None};
    let mut catalog=reg.read()?;
    catalog.language=Language::saved(db)?;
    let entries=reg.entries(&catalog);
    let known=||entries.iter().find(|p|p.id==id).context(GONE);
    let mut created=None;
    match op {
        "list"=>{},
        "add"|"rename"=>{
            let name=s(a,"name").trim();
            ensure!(!name.is_empty() && !name.chars().any(char::is_control) &&
                entries.iter().all(|e| (op=="rename" && e.id==id)||e.name.to_lowercase()!=name.to_lowercase()),INVALID);
            if op=="rename" {
                known()?;
                if id==PRIMARY {catalog.primary_name=name.into();}
                else {catalog.entries.iter_mut().find(|e|e.id==id).context(GONE)?.name=name.into();}
            } else {
                let folder=Path::new(s(a,"path"));
                ensure!(folder.is_absolute() && folder.is_dir(),DIRECTORY);
                let path=folder.canonicalize()?;
                for other in entries.iter().map(|e|e.path.as_path()).chain([store.root.as_path()]) {
                    let other=other.canonicalize().unwrap_or_else(|_|other.to_owned());
                    ensure!(!path.starts_with(&other) && !other.starts_with(&path),DIRECTORY);
                }
                #[cfg(not(test))]
                if super::portable_directory()?.is_none() {
                    let pref=read_json(&super::preferences_path()?)?;
                    if let Some(move_to)=pref["pending_move"]["destination"].as_str(){
                        let target=Path::new(move_to);
                        ensure!(!path.starts_with(target) && !target.starts_with(&path),DIRECTORY);
                    }
                }
                let attach=a["existing"]==true;
                if !attach {
                    ensure!(path.read_dir()?.next().is_none(),"Bitte einen leeren Ordner für das neue Profil wählen.");
                }
                let _hold=ProfileLock::acquire(&path)?;
                if attach {check_existing(&path)?;}
                else {
                    ensure!(!path.join("mail.sqlite3").exists(),DIRECTORY);
                    let fresh=Store::open(&path)?;
                    mark_version(&fresh.db()?,false)?;
                }
                let id=uuid::Uuid::new_v4().to_string();
                created=Some(id.clone());
                catalog.entries.push(Entry{id,name:name.into(),path});
            }
        }
        "remove"=>{
            let old=known()?;
            ensure!(id!=PRIMARY&&!same(&old.path,&store.root),"Das Hauptprofil und das geöffnete Profil bleiben in der Liste.");
            catalog.entries.retain(|p|p.id!=id);
            if catalog.preferred==id {catalog.preferred=PRIMARY.into();}
        }
        "startup"=>{
            known()?;
            if !same(&store.root,&reg.main) || id!=PRIMARY {reg.location(id)?;}
            catalog.preferred=id.to_owned();
            catalog.ask=a["ask"].as_bool().context(GONE)?;
        }
        _=>bail!("Unbekannte Profilaktion."),
    }
    if op!="list" {write_json(&reg.file,&serde_json::to_value(&catalog)?)?;}
    let entries=reg.entries(&catalog);
    let current=entries.iter().find(|p|same(&p.path,&store.root)).map(|p|p.id.clone());
    Ok(json!({"profiles":entries,"active":current,"ask":catalog.ask,
        "preferred":catalog.preferred,"created":created}))
}

#[cfg(windows)]
pub fn choose(standard:&Path)->Result<Option<PathBuf>> {
    let reg=Registry::new(standard.to_owned())?;
    let catalog=reg.read()?;
    let entries=reg.entries(&catalog);
    let preferred=entries.iter().position(|p|p.id==catalog.preferred).unwrap_or(0);
    let force=std::env::args_os().any(|a|a=="--choose-profile");
    let missing=preferred!=0 && !entries[preferred].path.join("mail.sqlite3").is_file();
    let choice=if force || ((catalog.ask||missing) && entries.len()>1) {
        let Some(k)=dialog::select(&entries,preferred,catalog.language)? else{return Ok(None);};
        k
    } else {preferred};
    if choice==0 {return Ok(Some(standard.to_owned()));}
    Ok(Some(reg.location(&entries[choice].id)?))
}

#[cfg(windows)]
pub fn restart(store:&Store,id:&str)->Result<()> {
    ensure!(!store.access.status().locked,"Die App ist gesperrt.");
    let (path,_hold)=Registry::for_store(store)?.switching(&store.root,id)?;
    // The successor starts only after draft saves and all accepted writes have drained.
    std::process::Command::new(std::env::current_exe()?)
        .arg("--resume-after-profile").arg(std::process::id().to_string())
        .arg("--data-dir").arg(path).spawn()?;
    Ok(())
}

#[cfg(windows)]
pub fn cache_directory(root:&Path)->Result<PathBuf> {
    use sha2::{Digest,Sha256};
    use std::os::windows::ffi::OsStrExt;
    if super::portable_directory()?.is_some() {return Ok(root.join("Cache/WebView2"));}
    let raw:Vec<u8>=root.canonicalize()?.as_os_str().encode_wide().flat_map(u16::to_le_bytes).collect();
    Ok(dirs::cache_dir().context("Benutzerprofil fehlt")?
        .join("Sioni/MailStudio/WebViews").join(format!("{:x}",Sha256::digest(&raw))))
}

#[cfg(windows)]
#[path="profile_dialog.rs"]
mod dialog;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switch_requires_registered_distinct_unlocked_store() -> Result<()> {
        let home = tempfile::tempdir()?;
        let root = home.path().join("primary");
        let other = home.path().join("other");
        fs::create_dir_all(&root)?;
        fs::create_dir_all(&other)?;
        let store = Store::open(&root)?;
        let db = store.db()?;
        let add = control(&store,&db,&json!({"op":"add","name":"Büro","path":other}))?;
        let id = add["created"].as_str().unwrap();
        let reg = Registry::for_store(&store)?;
        let safe=home.path().join("separate");
        fs::create_dir(&safe)?;
        ensure_main_move(&store,&safe)?;
        let nested=other.join("subdir");
        fs::create_dir(&nested)?;
        assert!(ensure_main_move(&store,&nested).is_err());
        assert!(ensure_main_move(&store,home.path()).is_err());
        let _current = ProfileLock::acquire(&root)?;
        assert!(reg.switching(&root,PRIMARY).is_err());
        assert!(reg.switching(&root,"../other").is_err());
        let (target,lock) = reg.switching(&root,id)?;
        assert!(same(&target,&other));
        assert!(reg.switching(&root,id).is_err());
        assert!(ProfileLock::acquire(&other).is_err());
        drop(lock);
        assert!(reg.switching(&root,id).is_ok());
        fs::rename(other.join("mail.sqlite3"),other.join("preserved.sqlite3"))?;
        assert!(reg.switching(&root,id).is_err());
        assert!(!other.join("mail.sqlite3").exists());
        fs::write(other.join("mail.sqlite3"),b"invalid")?;
        assert!(reg.switching(&root,id).is_err());
        Ok(())
    }
    #[test]
    fn news_marks_fresh_and_upgraded_profiles_independently() -> Result<()> {
        let fresh = tempfile::tempdir()?;
        let old = tempfile::tempdir()?;
        let first = Store::open(fresh.path())?;
        let first_db = first.db()?;
        let second = Store::open(old.path())?;
        let second_db = second.db()?;
        mark_version(&first_db,false)?;
        mark_version(&second_db,true)?;
        let seen = |db:&Connection|store::setting(db,"release_news_seen",Value::Null);
        assert_eq!(seen(&first_db)?,json!(CURRENT));
        assert_eq!(seen(&second_db)?,json!(""));
        assert_eq!(control(&second,&second_db,&json!({"op":"news"}))?,json!(CURRENT));
        mark_version(&second_db,true)?;
        assert_eq!(seen(&second_db)?,json!(CURRENT));
        Ok(())
    }
}
