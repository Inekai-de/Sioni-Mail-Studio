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
const MAX_PACKAGE:u64=2*1024*1024*1024;
#[derive(Default,Serialize,Deserialize)]
#[serde(default)]
struct History { github_v1:bool, trust:Value, #[serde(flatten)] editions:std::collections::BTreeMap<String,Preferences> }
#[derive(Serialize,Deserialize)]
#[serde(default)]
struct Preferences {
    download25:bool,install25:bool,auto:bool,popup:bool,test:bool,last_attempt:Option<DateTime<Utc>>,last_ok:Option<DateTime<Utc>>,
    skipped:Option<String>,release:Option<Release>,error:bool,last_error:Option<String>,
    invalid_package:Option<String>,
}
impl Default for Preferences {
    fn default()->Self{Self{download25:false,install25:false,auto:true,popup:true,test:false,last_attempt:None,last_ok:None,skipped:None,release:None,error:false,last_error:None,invalid_package:None}}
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
#[derive(Clone,Debug,Serialize,Deserialize,PartialEq,Eq)]
struct Release{#[serde(default)] channel:String,version:String,build:u64,notes:String,sha256:String,length:u64}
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

const CATALOG: &str = "https://raw.githubusercontent.com/Inekai-de/Sioni-Mail-Studio/main/updates/catalog-v1.json";
const RELEASES: &str = "https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download";
const CDN: &str = "release-assets.githubusercontent.com";

fn package_url(kind:&str, v:&str) -> Result<String> {
    ensure!(v.len()<=48 && version(v).is_some() && v.bytes().all(|b| b.is_ascii_alphanumeric() || b==b'.'), "Ungültige GitHub-Version.");
    let suffix=match kind {
        "installer"=>"Setup_Windows_x64",
        "portable"=>"Portable_Update_x64",
        _=>bail!("Unbekannte Programmausgabe."),
    };
    Ok(format!("{RELEASES}/v{v}/Sioni_Mail_Studio_{v}_{suffix}.exe"))
}

fn asset_location(raw:&str)->Result<url::Url>{
    let u=url::Url::parse(raw).context("Ungültige GitHub-Weiterleitung.")?;
    ensure!(u.scheme()=="https" && u.host_str()==Some(CDN) && u.port().is_none()
        && u.username().is_empty() && u.password().is_none() && u.fragment().is_none()
        && u.path().starts_with("/github-production-release-asset/1516535718/"),
        "Unerwartetes Downloadziel. Das Update wurde gestoppt.");
    Ok(u)
}

struct Remote {
    tls:Arc<native_tls::TlsConnector>,
    proxy:Option<String>,
    no_proxy:String,
}
impl Remote {
    fn new() -> Result<Self> {
        let setting = |lower: &str, upper: &str| std::env::var(lower).ok().filter(|s| !s.is_empty())
            .or_else(|| std::env::var(upper).ok().filter(|s| !s.is_empty()));
        Ok(Self{tls:Arc::new(native_tls::TlsConnector::new()?),proxy:setting("https_proxy","HTTPS_PROXY"),
            no_proxy:setting("no_proxy","NO_PROXY").unwrap_or_default()})
    }
    fn request(&self,u:&url::Url,package:bool,offset:u64)->Result<ureq::Response>{
        let mut agent=ureq::AgentBuilder::new().redirects(0).https_only(true)
            .timeout_connect(Duration::from_secs(12)).timeout_read(Duration::from_secs(30))
            .tls_connector(self.tls.clone());
        if let Some(proxy)=&self.proxy {
            if !bypass_https_proxy(&self.no_proxy,u.host_str().unwrap_or_default()){
                agent=agent.proxy(ureq::Proxy::new(proxy.as_str()).map_err(|_|anyhow::anyhow!("Die HTTPS-Proxyadresse ist ungültig."))?);
            }
        }
        let deadline=Duration::from_secs(if package {1800}else{30});
        let request=agent.build().get(u.as_str()).timeout(deadline).set("Accept-Encoding","identity");
        let request=if offset>0{request.set("Range",&format!("bytes={offset}-"))}else{request};
        match request.call(){
            Ok(r)=>Ok(r),
            Err(ureq::Error::Status(code,_))=>bail!("GitHub meldet HTTP {code}."),
            Err(ureq::Error::Transport(_))=>bail!("Die Verbindung zu GitHub ist fehlgeschlagen."),
        }
    }
    fn package(&self,kind:&str,v:&str)->Result<ureq::Response>{
        self.range25(kind,v,0)
    }
    fn range25(&self,kind:&str,v:&str,offset:u64)->Result<ureq::Response>{
        let first=self.request(&url::Url::parse(&package_url(kind,v)?)?,true,offset)?;
        let final_response=match first.status() {
            301|302|303|307|308=>{
                let u=asset_location(first.header("Location").context("GitHub-Downloadziel fehlt.")?)?;
                self.request(&u,true,offset)?
            }
            _=>first,
        };
        ensure!(final_response.status()==200 || (offset>0 && final_response.status()==206),"Der Download von GitHub wurde abgebrochen.");
        Ok(final_response)
    }
    fn catalog(&self,previous:&Value)->Result<trust::Verified>{
        let response=self.request(&url::Url::parse(CATALOG)?,false,0)?;
        ensure!(response.status()==200,"Der GitHub-Katalog ist nicht verfügbar.");
        let mut bytes=Vec::new();
        response.into_reader().take((trust::META_LIMIT+1) as u64).read_to_end(&mut bytes)?;
        verify_bundle(&bytes,previous)
    }
}
fn verify_bundle(bytes:&[u8],previous:&Value)->Result<trust::Verified>{
    ensure!(bytes.len()<=trust::META_LIMIT,"Der GitHub-Katalog ist zu groß.");
    let files:std::collections::BTreeMap<String,String>=serde_json::from_slice(bytes)
        .context("Der GitHub-Katalog ist ungültig.")?;
    trust::refresh(previous,|p|Ok(files.get(p).map(|s|s.as_bytes().to_vec())))
}

#[cfg(test)]
mod github_tests {
    use super::*;
    #[test] fn fixed_release_paths(){
        assert_eq!(package_url("installer","2.3.2").unwrap(),format!("{RELEASES}/v2.3.2/Sioni_Mail_Studio_2.3.2_Setup_Windows_x64.exe"));
        assert!(package_url("portable","2.3.3rc1").unwrap().ends_with("_Portable_Update_x64.exe"));
        assert!(package_url("other","2.3.3").is_err());
        for v in ["../main","2.3.2?x","2.3.2#abc","2.3.2/","2.3.2%00","2.3.2rc+1"]{assert!(package_url("portable",v).is_err());}
    }
    #[test] fn only_github_cdn_for_this_repository(){
        let good=format!("https://{CDN}/github-production-release-asset/1516535718/asset?sig=example");
        assert!(asset_location(&good).is_ok());
        for bad in [good.replace("https","http"),good.replace(CDN,"localhost"),good.replace(CDN,&format!("{CDN}.example")),good.replace(CDN,&format!("user@{CDN}")),good.replace("1516535718","456"),good.replace(CDN,&format!("{CDN}:8080")),format!("{good}#x")]{
            assert!(asset_location(&bad).is_err());
        }
    }
    #[test] fn reject_bad_bundle(){
        for content in [b"{}".as_slice(),b"[]",b"not-json",b"{\"metadata/timestamp.json\":\"{}\"}"]{assert!(verify_bundle(content,&Value::Null).is_err());}
        assert!(verify_bundle(&vec![0;trust::META_LIMIT+1],&Value::Null).is_err());
    }
    #[test]
    #[ignore="Network integration with the signed GitHub release"]
    fn github_release_roundtrip()->Result<()> {
        let remote=Remote::new()?;
        let verified=remote.catalog(&Value::Null)?;
        for kind in ["installer","portable"]{
            let release=candidate_from(&verified,kind,false,[10,0,22621,0],(version("2.3.1").unwrap(),1))?.context("Release fehlt")?;
            ensure!(version(&release.version)==version(VERSION),"Andere Version");
            ensure!(candidate(&verified,kind,false,[10,0,22621,0])?.is_none(),"Eigenes Update");
            let r=remote.package(kind,&release.version)?;
            copy_package(r.into_reader(),std::io::sink(),&release,&|_|{})?;
            println!("{kind} {} {}",release.length,release.sha256);
        }
        Ok(())
    }
}
fn candidate(verified:&trust::Verified,kind:&str,test:bool,os:[u32;4])->Result<Option<Release>>{
    let current=(version(VERSION).context("Ungültige Programmversion.")?,BUILD);
    candidate_from(verified,kind,test,os,current)
}
fn candidate_from(verified:&trust::Verified,kind:&str,test:bool,os:[u32;4],current:(Version,u64))->Result<Option<Release>>{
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
    let verified=remote.catalog(&history.trust)?;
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
    if bytes==release.length{progress(json!({"activity":"appUpdate","checking":true,"total":bytes,"current":bytes}));}
    if bytes != release.length || format!("{:x}",digest.finalize()) != release.sha256 {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "Die Prüfsumme des Updatepakets stimmt nicht."));
    }
    Ok(())
}
#[cfg(test)]
#[test]
fn interrupted25()->Result<()>{
 let tmp=tempfile::tempdir()?;let root=tmp.path();
 let data=b"abcdef";
 let release=Release{channel:"stable".into(),version:"2.6".into(),build:1,notes:String::new(),length:6,sha256:format!("{:x}",Sha256::digest(data))};
 let mut history=History::default();history.editions.insert("installer".into(),Preferences::default());
 let part=partial25(root,&release);
 assert!(save_download(root,"installer",&mut history,&release,&data[..3],&|_|{}).is_err());
 assert_eq!(fs::read(&part)?,b"abc");assert!(!file(root,&release).exists());
 assert!(save_download(root,"installer",&mut history,&release,fs::File::open(&part)?.chain(&b"bad"[..]),&|_|{}).is_err());
 assert!(!part.exists()&&!file(root,&release).exists());
 save_download(root,"installer",&mut history,&release,(&data[..3]).chain(&data[3..]),&|_|{})?;
 assert_eq!(fs::read(file(root,&release))?,data);Ok(())
}
static PAUSE25:std::sync::atomic::AtomicBool=std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
pub fn pause25(){PAUSE25.store(true,std::sync::atomic::Ordering::Release)}
struct Reader25<R>(R);
impl<R:Read> Read for Reader25<R>{
    fn read(&mut self,buf:&mut [u8])->std::io::Result<usize>{
        if PAUSE25.load(std::sync::atomic::Ordering::Acquire){return Err(std::io::Error::other("Download pausiert."))}
        self.0.read(buf)
    }
}
fn partial25(root:&Path,r:&Release)->PathBuf{file(root,r).with_extension("part")}
fn download25(root:&Path,kind:&str,history:&mut History,r:&Release,remote:&Remote,progress:&dyn Fn(Value))->Result<()>{
    PAUSE25.store(false,std::sync::atomic::Ordering::Release);
    let part=partial25(root,r);
    fs::create_dir_all(part.parent().context("Updateordner fehlt")?)?;
    let offset=fs::symlink_metadata(&part).ok().filter(|m|m.is_file()&&m.len()<r.length).map(|m|m.len()).unwrap_or(0);
    let response=if offset>0{remote.range25(kind,&r.version,offset).or_else(|_|remote.package(kind,&r.version))?}else{remote.package(kind,&r.version)?};
    let prefix=if response.status()==206{
        let expected=format!("bytes {}-{}/{}",offset,r.length-1,r.length);
        if response.header("Content-Range")!=Some(expected.as_str()){
            return save_download(root,kind,history,r,remote.package(kind,&r.version)?.into_reader(),progress)
        }
        let f=fs::File::open(&part)?;
        ensure!(f.metadata()?.len()==offset,"Teilstand verändert. Bitte erneut laden.");
        Some(f.take(offset))
    }else{None};
    match prefix{
        Some(f)=>save_download(root,kind,history,r,f.chain(Reader25(response.into_reader())),progress),
        None=>save_download(root,kind,history,r,Reader25(response.into_reader()),progress)
    }
}
fn save_download(root:&Path,kind:&str,history:&mut History,release:&Release,reader:impl Read,progress:&dyn Fn(Value))->Result<()>{
    let destination=file(root,release);let dir=destination.parent().context("Zielordner fehlt.")?;fs::create_dir_all(dir)?;
    let mut temp=tempfile::NamedTempFile::new_in(dir)?;let part=partial25(root,release);
    if let Err(e)=copy_package(reader,&mut temp,release,progress){
        let size=temp.as_file().metadata()?.len();
        if size>0 && size<release.length {
            temp.as_file().sync_all()?;temp.persist(part)?;
        }else if size>=release.length{let _=fs::remove_file(part);}
        return Err(e.into())
    }
    let _=fs::remove_file(part);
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
    ensure!(!store.access.status().locked && !store.db()?.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE state='sending')",[],|row|row.get::<_,bool>(0))?,"Ein Versand läuft oder Sioni wurde gesperrt. Bitte später erneut versuchen.");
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
    json!({"enabled":true,"installed":env!("SIONI_DISPLAY_VERSION"),"build":BUILD,"kind":kind,"auto":p.auto,"popup":p.popup,"download25":p.download25,"install25":p.install25,"partial25":release.and_then(|r|fs::symlink_metadata(partial25(root,r)).ok().filter(|m|m.is_file()&&m.len()<r.length).map(|m|m.len())).unwrap_or(0),"test":p.test,"last":p.last_ok,
        "error":p.error,"errorDetail":p.last_error,"release":release,"key":key,"skipped":skipped,"downloaded":ready,"invalidDownload":invalid})
}
pub fn command(store:&Store,cmd:&str,args:&Value,progress:&dyn Fn(Value))->Result<Value>{
    if matches!(cmd,"appUpdateDownload"|"appUpdateInstall") {
        ensure!((args["confirmed"] == true && args["automatic"]!=true) || (args["automatic"] == true && args["key"].is_string()),
            "Bestätige die Aktion in den Update-Einstellungen.");
    }
    online_command(store, cmd, args, progress)
}
fn online_command(store:&Store,cmd:&str,args:&Value,progress:&dyn Fn(Value))->Result<Value>{
    let kind=edition()?;let path=store.root.join("updates/client.json");
    let mut history:History=serde_json::from_value(profile::read_json(&path)?)?;
    if !history.github_v1 {
        history.trust=Value::Null;
        history.github_v1=true;
        for old in history.editions.values_mut(){
            *old=Preferences{auto:old.auto,popup:old.popup,test:old.test,..Default::default()};
        }
    }
    let prefs=history.editions.entry(kind.into()).or_default();
    match cmd{
        "appUpdateStatus"=>return Ok(status(&store.root,kind,prefs)),
        "appUpdateOptions"=>{
            for (key,target) in [("auto",&mut prefs.auto),("popup",&mut prefs.popup),("download25",&mut prefs.download25),("install25",&mut prefs.install25)] { if let Some(v)=args[key].as_bool(){*target=v;} }
            if let Some(test)=args["test"].as_bool(){if test!=prefs.test{prefs.test=test;prefs.last_ok=None;prefs.last_attempt=None;prefs.release=None;prefs.error=false;prefs.last_error=None;}}
        }
        "appUpdateSkip"=>{
            if args["restore"]==true{prefs.skipped=None;}else{
                let key=prefs.release.as_ref().map(Release::key).context("Es steht kein Update bereit.")?;
                ensure!(args["key"]==key,"Das angebotene Update hat sich geändert.");prefs.skipped=Some(key);
            }
        }
        "appUpdateCheck"|"appUpdateDownload"|"appUpdateInstall"=>{
            if cmd!="appUpdateCheck" && args["automatic"]==true{
                ensure!((if cmd=="appUpdateInstall"{prefs.install25}else{prefs.download25}) && prefs.skipped.as_deref()!=args["key"].as_str() && !store.access.status().locked,"Automatischer Vorgang nicht freigegeben.");
            }
            let now=Utc::now();
            if cmd=="appUpdateCheck" && args["automatic"]==true {
                if !prefs.auto {
                    return Ok(status(&store.root,kind,prefs));
                }
                #[cfg(test)] {return Ok(status(&store.root,kind,prefs));}
            }
            let previous25=prefs.release.clone();
            prefs.last_attempt=Some(now);
            history.save(&store.root)?;
            let remote=Remote::new();
            let checked=remote.as_ref().map_err(|e|anyhow::anyhow!("{e}")).and_then(|r|check(&mut history,kind,r));
            let prefs=history.editions.get_mut(kind).unwrap();prefs.error=checked.is_err();
            if checked.is_err(){prefs.release=None;}
            else if let Some(old)=previous25 {
                if prefs.release.as_ref().map(Release::key)!=Some(old.key()) && version(&old.version).is_some()
                    && old.version.bytes().all(|v|v.is_ascii_digit()||v==b'.') && old.sha256.len()==64 && old.sha256.bytes().all(|v|v.is_ascii_hexdigit()) {
                    let _=fs::remove_file(partial25(&store.root,&old));
                }
            }
            prefs.last_error = checked.as_ref().err().map(|err| err.to_string().chars().take(384).collect());
            history.save(&store.root)?;checked?;
            if cmd!="appUpdateCheck"{
                let remote=remote?;
                let offer=history.editions[kind].release.clone().context("Es steht kein Update bereit.")?;
                if args["automatic"]==true {
                    ensure!(offer.channel=="stable","Testversionen benötigen eine manuelle Freigabe.");
                }
                ensure!(args["key"]==offer.key(),"Das angebotene Update hat sich geändert.");
                if cmd=="appUpdateDownload" {
                    download25(&store.root,kind,&mut history,&offer,&remote,progress)?;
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
    fn check_at_start_but_no_automatic_download_or_install_by_default() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let progress = |_| panic!("Unexpected update activity");
        let status = command(&store, "appUpdateStatus", &Value::Null, &progress)?;
        assert_eq!(version(status["installed"].as_str().unwrap()),version(VERSION));
        assert_eq!(status["enabled"],true);
        assert_eq!(status["auto"],true);
        assert_eq!(status["popup"],true);
        assert_eq!(status["download25"],false);
        assert_eq!(status["install25"],false);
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
        for list in ["*", "localhost, .GitHubUserContent.com", "raw.githubusercontent.com:443", "*.githubusercontent.com"] {
            assert!(bypass_https_proxy(list, "raw.githubusercontent.com"));
        }
        for list in ["", "tes.githubusercontent.com", "raw.githubusercontent.com:80", "not-githubusercontent.com"] {
            assert!(!bypass_https_proxy(list, "raw.githubusercontent.com"));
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
        let release = Release {channel:"test".into(),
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
    fn startup_ignores_previous_attempt_and_preserves_diagnostics() -> Result<()> {
        let now = Utc::now();
        let mut prefs: Preferences = serde_json::from_value(json!({"auto":true,"test":true,"error":true, "last_attempt":now}))?;
        prefs.last_error = Some("Der Update-Server meldet HTTP 503.".to_owned());
        let directory = tempfile::tempdir()?;
        let store = Store::open(directory.path())?;
        let kind = edition()?;
        let path = store.root.join("updates/client.json");
        profile::write_json(&path, &json!({"github_v1":true,kind: prefs}))?;
        let reopened = Store::open(directory.path())?;
        let status = online_command(&reopened, "appUpdateStatus", &Value::Null, &|_|{})?;
        assert_eq!(status["errorDetail"], "Der Update-Server meldet HTTP 503.");
        assert_eq!(status["auto"], true);
        assert!(status["error"].as_bool().unwrap());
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
        let item=Release{channel:"stable".into(),version:"9.1".into(),build:1,sha256:"0".repeat(64),length:12,notes:String::new()};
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

#[test]
#[ignore = "Requires the signed 2.9 catalog and both GitHub download files in SIONI_FIXTURE_29"]
fn signed_29_packages_291() -> Result<()> {
    let dir = std::path::PathBuf::from(std::env::var_os("SIONI_FIXTURE_29").context("SIONI_FIXTURE_29")?);
    let bytes = fs::read(dir.join("catalog.json"))?;
    let verified = verify_bundle(&bytes, &Value::Null)?;
    for kind in ["installer", "portable"] {
        let os = [10,0,22621,0];
        let last = (version("2.8").unwrap(),1);
        let release = candidate_from(&verified,kind,false,os,last)?.context("missing update")?;
        assert_eq!(release.channel,"stable");
        assert_eq!(release.version,"2.9");
        assert_eq!(candidate_from(&verified,kind,true,os,last)?.unwrap().key(),release.key());
        assert!(candidate(&verified,kind,true,os)?.is_none());
        let url = package_url(kind,&release.version)?;
        let mut package = fs::File::open(dir.join(url.rsplit('/').next().unwrap()))?;
        copy_package(&mut package,std::io::sink(),&release,&|_|{})?;
    }
    Ok(())
}
