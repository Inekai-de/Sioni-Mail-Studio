mod trust;
#[cfg(windows)]
mod handoff;
#[cfg(windows)]
pub fn verify_embedded_root() -> anyhow::Result<()> { trust::verify_embedded_root() }
use crate::{profile,store::Store};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime,Utc};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};
use std::{fs, io::{Read,Write}, path::{Path,PathBuf},sync::Arc,time::{Duration,Instant}};

const VERSION:&str=env!("CARGO_PKG_VERSION");
const BUILD:u64=1;
const APP:&str="sioni-mail-studio";
const SERVER:&str="https://updates.sioni.de/repo.php?path=";
const MAX_PACKAGE:u64=2*1024*1024*1024;
#[derive(Default,Serialize,Deserialize)]
#[serde(default)]
struct History { trust:Value, #[serde(flatten)] editions:std::collections::BTreeMap<String,Preferences> }
#[derive(Serialize,Deserialize)]
#[serde(default)]
struct Preferences {
    auto:bool,popup:bool,test:bool,last_attempt:Option<DateTime<Utc>>,last_ok:Option<DateTime<Utc>>,
    skipped:Option<String>,release:Option<Release>,error:bool,last_error:Option<String>,
    invalid_package:Option<String>,
}
impl Default for Preferences {
    fn default()->Self{Self{auto:false,popup:true,test:false,last_attempt:None,last_ok:None,skipped:None,release:None,error:false,last_error:None,invalid_package:None}}
}
const CACHE_ERROR: &str = "Das gespeicherte Update ist beschädigt. Lade es erneut herunter.";

impl History {
    fn save(&self, root: &Path) -> Result<()> {
        profile::write_json(&root.join("updates/client.json"), &serde_json::to_value(self)?)
    }

    fn set_invalid_package(&mut self, root: &Path, kind: &str, key: Option<String>) -> Result<()> {
        let prefs = self.editions.entry(kind.into()).or_default();
        if prefs.invalid_package != key {
            prefs.invalid_package = key;
            self.save(root)?;
        }
        Ok(())
    }
}
impl Preferences {
    fn automatic_due(&self, now: DateTime<Utc>) -> bool {
        let legacy_failure = self.error && self.last_error.is_none();
        self.auto && (legacy_failure || !self.last_attempt.is_some_and(|last| last <= now && now - last < chrono::Duration::days(1)))
    }
}
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
struct Release{version:String,build:u64,notes:String,sha256:String,length:u64}
impl Release{
    fn key(&self)->String{format!("{}+{}:{}",self.version,self.build,self.sha256)}
}
type Version=([u32;4],u8,u32);
fn version(s:&str)->Option<Version>{
    let split=s.find(|c:char|c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (number,pre)=s.split_at(split);
    let parts=number.split('.').collect::<Vec<_>>();
    if !(2..=4).contains(&parts.len()){return None}
    let mut core=[0;4];
    for (index,part) in parts.into_iter().enumerate(){if part.is_empty()||!part.bytes().all(|v|v.is_ascii_digit()){return None} core[index]=part.parse().ok()?;}
    let(stage,serial)=if pre.is_empty(){(3,0)}else{
        let (rank,suffix)=if let Some(v)=pre.strip_prefix("rc"){(2,v)}else if let Some(v)=pre.strip_prefix('b'){(1,v)}else{(0,pre.strip_prefix('a')?)};
        (rank,suffix.parse().ok()?)
    };Some((core,stage,serial))
}
fn windows_version()->Result<[u32;4]>{
    #[cfg(windows)] {
        #[repr(C)] struct OsInfo{size:u32,major:u32,minor:u32,build:u32,platform:u32,service:[u16;128]}
        #[link(name="ntdll")] extern "system" { fn RtlGetVersion(info:*mut OsInfo)->i32; }
        let mut info=OsInfo{size:std::mem::size_of::<OsInfo>() as u32,major:0,minor:0,build:0,platform:0,service:[0;128]};
        ensure!(unsafe{RtlGetVersion(&mut info)}==0,"Die Windows-Version konnte nicht ermittelt werden.");
        Ok([info.major,info.minor,info.build,0])
    }
    #[cfg(not(windows))] {Ok([10,0,22621,0])}
}
fn edition()->Result<&'static str>{
    Ok(if std::env::current_exe()?.parent().context("Programmordner fehlt.")?.join("portable.flag").is_file(){"portable"}else{"installer"})
}
fn bypass_https_proxy(list: &str, host: &str) -> bool {
    list.split(',').map(str::trim).any(|item| {
        let domain = item.strip_suffix(":443").unwrap_or(item).trim_start_matches("*.").trim_start_matches('.');
        item == "*" || (!domain.is_empty() && (host.eq_ignore_ascii_case(domain)
            || host.to_ascii_lowercase().ends_with(&format!(".{}", domain.to_ascii_lowercase()))))
    })
}

struct Remote(ureq::Agent);
impl Remote {
    fn new() -> Result<Self> {
        let mut agent = ureq::AgentBuilder::new().redirects(0).https_only(true)
            .timeout_connect(Duration::from_secs(8)).timeout_read(Duration::from_secs(30))
            .tls_connector(Arc::new(native_tls::TlsConnector::new()?));
        let setting = |lower: &str, upper: &str| std::env::var(lower).ok().filter(|s| !s.is_empty())
            .or_else(|| std::env::var(upper).ok().filter(|s| !s.is_empty()));
        if let Some(proxy) = setting("https_proxy", "HTTPS_PROXY") {
            let server = url::Url::parse(SERVER)?;
            if !bypass_https_proxy(&setting("no_proxy", "NO_PROXY").unwrap_or_default(), server.host_str().unwrap_or_default()) {
                agent = agent.proxy(ureq::Proxy::new(proxy).map_err(|_| anyhow::anyhow!("Die HTTPS-Proxyadresse ist ungültig."))?);
            }
        }
        Ok(Self(agent.build()))
    }
    fn get(&self,path:&str)->Result<Option<ureq::Response>>{
        let url=format!("{SERVER}{path}");
        let deadline=if path.starts_with("targets/packages/"){Duration::from_secs(1800)}else{Duration::from_secs(18)};
        match self.0.get(&url).timeout(deadline).set("Accept-Encoding","identity").call(){
            Ok(r) if r.status()==200=>Ok(Some(r)),
            Err(ureq::Error::Status(404,_))=>Ok(None),
            Err(ureq::Error::Status(code,_)) => bail!("Der Update-Server meldet HTTP {code}."),
            Ok(response) => bail!("Der Update-Server meldet HTTP {}.", response.status()),
            Err(ureq::Error::Transport(_)) => bail!("Die Verbindung zum Update-Server ist fehlgeschlagen."),
        }
    }
    fn metadata(&self,path:&str)->Result<Option<Vec<u8>>>{
        let Some(response)=self.get(path)? else{return Ok(None)};
        let mut bytes=Vec::new();
        response.into_reader().take((trust::META_LIMIT+1) as u64).read_to_end(&mut bytes)?;
        ensure!(bytes.len()<=trust::META_LIMIT,"Die Update-Metadaten sind zu groß.");Ok(Some(bytes))
    }
}
fn candidate(verified:&trust::Verified,kind:&str,test:bool,os:[u32;4])->Result<Option<Release>>{
    let current=(version(VERSION).context("Ungültige Programmversion.")?,BUILD);
    let mut best=current;let mut result=None;
    for item in verified.catalog["releases"].as_array().context("Der Updatekatalog ist ungültig.")? {
        if item["app_id"]!=APP || item["arch"]!="x64" || item["kind"]!=kind
            || !(item["channel"]=="stable" || (test && item["channel"]=="test")) {continue}
        let Some(min)=item["min_windows"].as_str().and_then(version) else{continue};
        if min.0>os{continue}
        let release:Release=serde_json::from_value(item.clone())?;
        let v=(version(&release.version).context("Ungültige Version im Updatekatalog.")?,release.build);
        if v<=best{continue}
        let hash=&release.sha256;
        ensure!(hash.len()==64 && hash.bytes().all(|c|c.is_ascii_digit() || (b'a'..=b'f').contains(&c)), "Ungültiger Paketname.");
        let path=format!("packages/{hash}.exe");
        let pin=&verified.targets[&path];
        ensure!(item["target"]==path && pin["hashes"]["sha256"]==*hash && pin["length"].as_u64()==Some(release.length)
            && (1..=MAX_PACKAGE).contains(&release.length),"Das Updatepaket gehört nicht zu diesem Katalog.");
        best=v;result=Some(release);
    }
    Ok(result)
}
fn check(history:&mut History,kind:&str,remote:&Remote)->Result<()> {
    let verified=trust::refresh(&history.trust,|path|remote.metadata(path))?;
    let prefs=history.editions.entry(kind.into()).or_default();
    let found=candidate(&verified,kind,prefs.test,windows_version()?)?;
    history.trust=verified.history;prefs.release=found;prefs.last_ok=Some(Utc::now());Ok(())
}
fn file(root:&Path,release:&Release)->PathBuf{
    root.join("updates").join(format!("Sioni_Mail_Studio_{}_{}.exe",release.version,release.sha256))
}
fn copy_package(mut reader:impl Read,mut writer:impl Write,release:&Release,progress:&dyn Fn(Value))->std::io::Result<()>{
    let mut digest=Sha256::new();let mut bytes=0u64;let mut buf=[0u8;64*1024];let mut last=Instant::now();
    loop{
        let n=reader.read(&mut buf)?;if n==0 {break}
        bytes+=n as u64;
        if bytes > release.length {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Das Updatepaket ist größer als angekündigt."));
        }
        digest.update(&buf[..n]);writer.write_all(&buf[..n])?;
        if last.elapsed()>=Duration::from_millis(200) || bytes==release.length{
            progress(json!({"activity":"appUpdate","current":bytes,"total":release.length}));last=Instant::now();
        }
    }
    if bytes != release.length || format!("{:x}",digest.finalize()) != release.sha256 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Die Prüfsumme des Updatepakets stimmt nicht."));
    }
    Ok(())
}
fn save_download(root:&Path,kind:&str,history:&mut History,release:&Release,reader:impl Read,progress:&dyn Fn(Value))->Result<()>{
    let destination=file(root,release);let dir=destination.parent().context("Zielordner fehlt.")?;fs::create_dir_all(dir)?;
    let mut temp=tempfile::NamedTempFile::new_in(dir)?;copy_package(reader,&mut temp,release,progress)?;
    temp.as_file().sync_all()?;temp.persist(destination)?;
    history.set_invalid_package(root,kind,None)
}
fn verified_package(root: &Path, release: &Release, kind: &str, history: &mut History) -> Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Keep the verified package immutable until the installer has opened it.
        options.share_mode(1); // FILE_SHARE_READ
    }
    let mut package = match options.open(file(root, release)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => bail!("Die Updatedatei fehlt. Lade sie erneut herunter."),
        result => result?,
    };
    if let Err(error) = copy_package(&mut package, std::io::sink(), release, &|_| {}) {
        if error.kind() == std::io::ErrorKind::InvalidData {
            history.set_invalid_package(root, kind, Some(release.key()))?;
            bail!(CACHE_ERROR);
        }
        return Err(error.into());
    }
    Ok(package)
}
fn install_verified(release: &Release, store: &Store, kind: &str, history: &mut History) -> Result<()> {
    let _package = verified_package(&store.root, release, kind, history)?;
    #[cfg(windows)]
    {
        let language = crate::language::Language::saved(&store.db()?)?;
        handoff::launch(&file(&store.root, release), &store.root, language)
    }
    #[cfg(not(windows))]
    {
        bail!("Die Installation ist unter Windows verfügbar.")
    }
}
fn status(root:&Path,kind:&str,p:&Preferences)->Value{
    let release=p.release.as_ref().filter(|r|r.sha256.len()==64 && r.sha256.bytes().all(|c|c.is_ascii_hexdigit()) && version(&r.version).zip(version(VERSION)).is_some_and(|(v,installed)|(v,r.build)>(installed,BUILD)));
    let key=release.map(Release::key);
    let skipped=key.is_some() && key==p.skipped;
    let invalid = key.is_some() && key == p.invalid_package;
    let ready=!invalid && release.is_some_and(|r|fs::metadata(file(root,r)).is_ok_and(|m|m.is_file() && m.len()==r.length));
    json!({"enabled":true,"installed":env!("SIONI_DISPLAY_VERSION"),"build":BUILD,"kind":kind,"auto":p.auto,"popup":p.popup,"test":p.test,"last":p.last_ok,
        "error":p.error,"errorDetail":p.last_error,"release":release,"key":key,"skipped":skipped,"downloaded":ready,"invalidDownload":invalid})
}
pub fn command(store:&Store,cmd:&str,args:&Value,progress:&dyn Fn(Value))->Result<Value>{
    if matches!(cmd,"appUpdateDownload"|"appUpdateInstall") {
        ensure!(args["confirmed"] == true && args["automatic"] != true,
            "Bestätige die Aktion in den Update-Einstellungen.");
    }
    online_command(store, cmd, args, progress)
}
fn online_command(store:&Store,cmd:&str,args:&Value,progress:&dyn Fn(Value))->Result<Value>{
    let kind=edition()?;let path=store.root.join("updates/client.json");
    let mut history:History=serde_json::from_value(profile::read_json(&path)?)?;
    let prefs=history.editions.entry(kind.into()).or_default();
    match cmd{
        "appUpdateStatus"=>return Ok(status(&store.root,kind,prefs)),
        "appUpdateOptions"=>{
            for (key,target) in [("auto",&mut prefs.auto),("popup",&mut prefs.popup)] { if let Some(v)=args[key].as_bool(){*target=v;} }
            if let Some(test)=args["test"].as_bool(){if test!=prefs.test{prefs.test=test;prefs.last_ok=None;prefs.last_attempt=None;prefs.release=None;prefs.error=false;prefs.last_error=None;}}
        }
        "appUpdateSkip"=>{
            if args["restore"]==true{prefs.skipped=None;}else{
                let key=prefs.release.as_ref().map(Release::key).context("Es steht kein Update bereit.")?;
                ensure!(args["key"]==key,"Das angebotene Update hat sich geändert.");prefs.skipped=Some(key);
            }
        }
        "appUpdateCheck"|"appUpdateDownload"|"appUpdateInstall"=>{
            let now=Utc::now();
            if cmd=="appUpdateCheck" && args["automatic"]==true {
                if !prefs.automatic_due(now){
                    return Ok(status(&store.root,kind,prefs));
                }
                #[cfg(test)] {return Ok(status(&store.root,kind,prefs));}
            }
            prefs.last_attempt=Some(now);
            history.save(&store.root)?;
            let remote=Remote::new();
            let checked=remote.as_ref().map_err(|e|anyhow::anyhow!("{e}")).and_then(|r|check(&mut history,kind,r));
            let prefs=history.editions.get_mut(kind).unwrap();prefs.error=checked.is_err();
            if checked.is_err(){prefs.release=None;}
            prefs.last_error = checked.as_ref().err().map(|err| err.to_string().chars().take(384).collect());
            history.save(&store.root)?;checked?;
            if cmd!="appUpdateCheck"{
                let remote=remote?;
                let offer=history.editions[kind].release.clone().context("Es steht kein Update bereit.")?;
                ensure!(args["key"]==offer.key(),"Das angebotene Update hat sich geändert.");
                if cmd=="appUpdateDownload" {
                    let response=remote.get(&format!("targets/packages/{}.exe",offer.sha256))?.context("Das Updatepaket ist nicht verfügbar.")?;
                    save_download(&store.root,kind,&mut history,&offer,response.into_reader(),progress)?;
                } else {
                    ensure!(!store.access.status().locked,"Die App ist gesperrt.");
                    install_verified(&offer,store,kind,&mut history)?;
                }
            }
            return Ok(status(&store.root,kind,&history.editions[kind]));
        }
        _=>bail!("Unbekannte Updateaktion."),
    }
    history.save(&store.root)?;
    Ok(status(&store.root,kind,&history.editions[kind]))
}
#[cfg(test)] mod tests{
    use super::*;
    #[test]
    fn manual_by_default_and_no_automatic_install() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let progress = |_| panic!("Unexpected update activity");
        let status = command(&store, "appUpdateStatus", &Value::Null, &progress)?;
        assert_eq!(version(status["installed"].as_str().unwrap()),version(VERSION));
        assert_eq!(status["enabled"],true);
        assert_eq!(status["auto"],false);
        assert_eq!(status["test"],false);
        for cmd in ["appUpdateDownload","appUpdateInstall"] {
            assert!(command(&store,cmd,&json!({"automatic":true,"confirmed":true}),&progress).is_err());
            assert!(command(&store,cmd,&Value::Null,&progress).is_err());
        }
        let status=command(&store,"appUpdateCheck",&json!({"automatic":true}),&progress)?;
        assert!(status["last"].is_null());
        Ok(())
    }
    #[test]
    fn proxy_exceptions_match_the_update_host_and_https_port() {
        for list in ["*", "localhost, .Sioni.DE", "updates.sioni.de:443", "*.sioni.de"] {
            assert!(bypass_https_proxy(list, "updates.sioni.de"));
        }
        for list in ["", "tes.sioni.de", "updates.sioni.de:80", "not-sioni.de"] {
            assert!(!bypass_https_proxy(list, "updates.sioni.de"));
        }
    }
    #[test] fn versions_editions_and_verified_downloads(){
        assert!(version("1.4.0b9")<version("1.4.0rc1") && version("1.4rc2")<version("1.4"));
        let bytes=b"MZ release";let hash=trust::sha256(bytes);let name=format!("packages/{hash}.exe");
        let item=json!({"app_id":APP,"kind":"installer","arch":"x64","channel":"test","min_windows":"10.0.19041","version":"9.0","build":2,"sha256":hash,"notes":"neu","length":bytes.len(),"target":name});
        let mut data=trust::Verified{catalog:json!({"releases":[item]}),targets:json!({name:{"length":bytes.len(),"hashes":{"sha256":hash}}}),history:Value::Null};
        assert!(candidate(&data,"portable",true,[10,0,22621,0]).unwrap().is_none());
        assert!(candidate(&data,"installer",false,[10,0,22621,0]).unwrap().is_none());
        assert!(candidate(&data,"installer",true,[10,0,14393,0]).unwrap().is_none());
        let release=candidate(&data,"installer",true,[10,0,22621,0]).unwrap().unwrap();
        copy_package(&bytes[..],Vec::new(),&release,&|_|{}).unwrap();
        assert!(copy_package(&bytes[..3],Vec::new(),&release,&|_|{}).is_err());
        assert!(copy_package(&b"MZ altered"[..],Vec::new(),&release,&|_|{}).is_err());
        let windows = [10, 0, 22621, 0];
        let stable_version = env!("CARGO_PKG_VERSION");
        assert_eq!(VERSION, stable_version);
        data.catalog["releases"][0]["version"] = json!(VERSION);
        data.catalog["releases"][0]["build"] = json!(BUILD);
        assert!(candidate(&data, "installer", true, windows).unwrap().is_none());
        data.catalog["releases"][0]["build"] = json!(BUILD + 1);
        assert_eq!(candidate(&data, "installer", true, windows).unwrap().unwrap().build, BUILD + 1);
        assert!(candidate(&data, "installer", false, windows).unwrap().is_none());
        data.catalog["releases"][0]["version"] = json!(stable_version);
        data.catalog["releases"][0]["channel"] = json!("stable");
        data.catalog["releases"][0]["build"] = json!(1);
        assert!(candidate(&data, "installer", false, windows).unwrap().is_none());
        data.catalog["releases"][0]["build"] = json!(BUILD + 1);
        assert_eq!(candidate(&data, "installer", false, windows).unwrap().unwrap().version, stable_version);
        data.targets=Value::Null;assert!(candidate(&data,"installer",true,[10,0,22621,0]).is_err());
    }
}

#[cfg(test)]
mod saved_settings_tests {
    use super::*;
    #[test]
    fn damaged_download_can_be_replaced_after_restart_in_both_editions() -> Result<()> {
        let original = b"MZ example update";
        let altered = b"MZ changed update";
        assert_eq!(original.len(), altered.len());
        let release = Release {
            version: "9.0b1".into(), build: 1, notes: String::new(),
            length: original.len() as u64, sha256: trust::sha256(original),
        };
        for kind in ["installer", "portable"] {
            let directory = tempfile::tempdir()?;
            let root = directory.path();
            let history_path = root.join("updates/client.json");
            let mut history = History::default();
            history.editions.entry(kind.into()).or_default().release = Some(release.clone());
            history.save(root)?;
            save_download(root,kind,&mut history,&release,&original[..],&|_| {})?;
            let path = file(root,&release);
            fs::write(&path,altered)?;
            assert_eq!(verified_package(root,&release,kind,&mut history).unwrap_err().to_string(), CACHE_ERROR);
            let mut reopened: History = serde_json::from_value(profile::read_json(&history_path)?)?;
            let state = status(root,kind,&reopened.editions[kind]);
            assert_eq!(state["downloaded"], false);
            assert_eq!(state["invalidDownload"], true);
            assert!(save_download(root,kind,&mut reopened,&release,&original[..3],&|_| {}).is_err());
            assert_eq!(fs::read(&path)?, altered);
            assert_eq!(status(root,kind,&reopened.editions[kind])["invalidDownload"], true);
            save_download(root,kind,&mut reopened,&release,&original[..],&|_| {})?;
            let mut again: History = serde_json::from_value(profile::read_json(&history_path)?)?;
            let state = status(root,kind,&again.editions[kind]);
            assert_eq!(state["downloaded"], true);
            assert_eq!(state["invalidDownload"], false);
            drop(verified_package(root,&release,kind,&mut again)?);
            fs::remove_file(&path)?;
            assert_eq!(status(root,kind,&again.editions[kind])["downloaded"], false);
            assert!(verified_package(root,&release,kind,&mut again).unwrap_err().to_string().contains("fehlt"));
        }
        Ok(())
    }
    #[test]
    fn old_failures_retry_once_and_new_diagnostics_survive_restart() -> Result<()> {
        let now = Utc::now();
        let mut prefs: Preferences = serde_json::from_value(json!({"auto":true,"test":true,"error":true, "last_attempt":now}))?;
        assert!(prefs.automatic_due(now));
        prefs.auto = false;
        assert!(!prefs.automatic_due(now));
        prefs.auto = true;
        prefs.last_error = Some("Der Update-Server meldet HTTP 503.".to_owned());
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let kind = edition()?;
        let path = store.root.join("updates/client.json");
        profile::write_json(&path, &json!({kind: prefs}))?;
        let reopened = Store::open(directory.path())?;
        let status = online_command(&reopened, "appUpdateStatus", &Value::Null, &|_|{})?;
        assert_eq!(status["errorDetail"], "Der Update-Server meldet HTTP 503.");
        assert!(!prefs.automatic_due(now));
        assert!(prefs.automatic_due(now + chrono::Duration::days(1)));
        let changed = online_command(&reopened, "appUpdateOptions", &json!({"test":false}), &|_|{})?;
        assert!(changed["errorDetail"].is_null());
        assert_eq!(changed["error"], false);
        Ok(())
    }
    #[test]
    fn startup_choices_and_skipped_build_survive_reopening() -> Result<()> {
        let directory=tempfile::tempdir()?;
        let store=Store::open(directory.path())?;
        let kind=edition()?;
        let read=|cmd,args:Value|online_command(&store,cmd,&args,&|_|{});
        assert_eq!(read("appUpdateStatus",Value::Null)?["last"],Value::Null);
        read("appUpdateOptions",json!({"auto":false,"popup":false}))?;
        let mut data=profile::read_json(&store.root.join("updates/client.json"))?;
        let item=Release{version:"9.1".into(),build:1,sha256:"0".repeat(64),length:12,notes:String::new()};
        data[kind]["release"]=json!(item);
        profile::write_json(&store.root.join("updates/client.json"),&data)?;
        assert!(read("appUpdateSkip",json!({"key":"stale"})).is_err());
        read("appUpdateSkip",json!({"key":item.key()}))?;
        let again=Store::open(directory.path())?;
        let state=online_command(&again,"appUpdateCheck",&json!({"automatic":true}),&|_|{})?;
        assert_eq!((state["skipped"].as_bool(),state["auto"].as_bool(),state["popup"].as_bool()),(Some(true),Some(false),Some(false)));
        assert_eq!(read("appUpdateSkip",json!({"restore":true}))?["skipped"],false);
        Ok(())
    }
}
