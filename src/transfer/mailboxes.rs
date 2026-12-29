use super::*;
mod package_favorites { include!("package_favorites.rs"); }
use package_favorites::Palette;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

mod identities {include!("thunderbird_identity.rs");}

const INDEX: &str = "sioni-postfaecher.json";
const INDEX_LIMIT: usize = 96 * 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Entry {
    id: i64,
    key: String,
    sha256: String,
    date: String,
    unread: bool,
    #[serde(default,skip_serializing_if="std::ops::Not::not")]
    read_by_selection: bool,
    #[serde(default,skip_serializing_if="Option::is_none")]
    opened_at: Option<i64>,
    starred: bool,
    #[serde(default,skip_serializing_if="Option::is_none")]
    favorite_label: Option<i64>,
}
#[derive(Serialize, Deserialize)]
struct Folder { id: i64, path: Vec<String>, #[serde(default,skip_serializing_if="Option::is_none")] kind: Option<String>, messages: Vec<Entry> }
#[derive(Serialize, Deserialize)]
struct Mailbox {
    id: i64, name: String, folders: Vec<Folder>,
    #[serde(default,skip_serializing_if="BTreeMap::is_empty")]
    favorite_senders: BTreeMap<String, Option<i64>>,
}
#[derive(Serialize, Deserialize)]
struct Package {
    format: String, version: u32, mailboxes: Vec<Mailbox>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    favorites: Option<Palette>,
}

#[derive(Clone, Serialize)]
pub(super) struct Source { pub(super) key: String, pub(super) name: String, #[serde(skip_serializing_if="Vec::is_empty")] pub(super) addresses: Vec<String> }

fn selected<'a>(sources: &'a [Source], keys: &Value) -> Result<Vec<&'a Source>> {
    if keys.is_null() {return Ok(sources.iter().collect());}
    let values=keys.as_array().context("Postfachauswahl ungültig.")?;
    ensure!(!values.is_empty(),"Wähle mindestens ein Postfach.");
    let mut wanted=HashSet::new();
    for value in values {
        ensure!(wanted.insert(value.as_str().context("Ungültiger Postfachschlüssel.")?),"Postfach doppelt ausgewählt.");
    }
    let matches: Vec<_>=sources.iter().filter(|s|wanted.contains(s.key.as_str())).collect();
    ensure!(matches.len()==wanted.len(),"Die verfügbaren Postfächer haben sich geändert. Öffne die Auswahl erneut.");
    Ok(matches)
}

fn unique_names(sources: &mut [Source]) {
    let mut counts=BTreeMap::new();
    for s in sources.iter(){*counts.entry(component(s.name.trim()).to_lowercase()).or_insert(0)+=1;}
    let mut used=HashSet::new();
    for s in sources {
        let base=component(s.name.trim());
        let mut name=if base.is_empty() {"Postfach".to_string()} else {base.clone()};
        if counts[&base.to_lowercase()]>1 {
            name=format!("{name} ({})",&mime::digest(s.key.as_bytes())[..8]);
        }
        while !used.insert(name.to_lowercase()){name.push_str(" (2)");}
        s.name=name;
    }
}
fn accounts(db:&Connection,pop:bool)->Result<Vec<Source>> {
    let mut sources=Vec::new();
    if !pop {sources.push(Source{addresses:Vec::new(),key:"0".into(),name:"Lokale Ordner".into()});}
    let sql=if pop {"SELECT id,email FROM accounts WHERE protocol='pop3' ORDER BY id"} else {"SELECT id,email FROM accounts ORDER BY id"};
    for row in rows(db,sql,[])? {
        sources.push(Source{addresses:Vec::new(),key:n(&row,"id").to_string(),name:s(&row,"email").into()});
    }
    unique_names(&mut sources);
    Ok(sources)
}
pub fn mailbox_list(db:&Connection,pop:bool)->Result<Value>{Ok(serde_json::to_value(accounts(db,pop)?)?)}
fn file_in_zip(owner:i64,folder:i64,id:i64)->String {format!("Postfaecher/{owner}/{folder}/{id}.eml")}
fn valid_hash(text:&str)->bool{text.len()==64 && text.bytes().all(|v|v.is_ascii_hexdigit())}
fn segment(name:&str)->bool{!name.trim().is_empty() && name.len()<=4096 && !name.contains(['/', '\\']) && !name.chars().any(char::is_control)}
fn read_index(zip:&mut ZipArchive<File>)->Result<Package>{
    let mut f=zip.by_name(INDEX)?;
    ensure!(f.size()<=INDEX_LIMIT as u64,"Das Inhaltsverzeichnis ist zu groß.");
    let mut data=Vec::new();Read::by_ref(&mut f).take(INDEX_LIMIT as u64+1).read_to_end(&mut data)?;
    ensure!(data.len()<=INDEX_LIMIT,"Das Inhaltsverzeichnis ist zu groß.");
    let index:Package=serde_json::from_slice(&data).context("Ungültiges Postfachpaket.")?;
    ensure!(index.format=="sioni-mailboxes" && index.version==1 && !index.mailboxes.is_empty(),"Unbekanntes oder leeres Postfachpaket.");
    let mut owners=HashSet::new();let mut names=HashSet::new();
    for b in &index.mailboxes{
        ensure!(b.id>=0 && owners.insert(b.id) && segment(&b.name) && names.insert(b.name.to_lowercase()),"Ungültige oder doppelte Postfachbezeichnung im Paket.");
        let mut folders=HashSet::new();let mut paths=HashSet::new();let mut ids=HashSet::new();
        for f in &b.folders{
            ensure!(f.id>0 && folders.insert(f.id) && !f.path.is_empty() && f.path.len()<=175 && f.path.iter().all(|p|segment(p)) && paths.insert(&f.path),"Ungültiger oder doppelter Ordner im Paket.");
            ensure!(f.messages.iter().all(|m|m.id>0 && ids.insert(m.id) && valid_hash(&m.key) && valid_hash(&m.sha256)),"Ungültiger Nachrichteneintrag im Paket.");
        }
    }
    if let Some(palette) = &index.favorites {
        palette.validate(&index.mailboxes)?;
    } else {
        ensure!(index.mailboxes.iter().all(|b| b.favorite_senders.is_empty() &&
            b.folders.iter().flat_map(|f| &f.messages).all(|m| m.favorite_label.is_none())), "Favoritenverzeichnis fehlt.");
    }
    Ok(index)
}

pub(super) fn folder_path(f:&Value)->Vec<String>{
    let wire=s(f,"remote_name");
    if wire.is_empty(){
        let delimiter=f["delimiter"].as_str().unwrap_or("/");
        return if delimiter.is_empty(){vec![component(s(f,"name"))]}else{s(f,"name").split(delimiter).filter(|p|!p.is_empty()).map(component).collect()};
    }
    let delimiter=s(f,"delimiter");
    if delimiter.is_empty(){return vec![component(&crate::network::decode_folder(wire))];}
    wire.split(delimiter).filter(|p|!p.is_empty()).map(|p|component(&crate::network::decode_folder(p))).collect()
}

type MailJob = (usize,usize,i64,Option<i64>);

fn snapshot_mailboxes(db: &Connection, selection: &[&Source], complete_palette: bool, c: &AtomicBool)
    -> Result<(Package,Vec<MailJob>)> {
    let mut backup=Package{format:"sioni-mailboxes".into(),version:1,mailboxes:Vec::new(),favorites:None};
    let mut jobs=Vec::new();
    let mut used_labels = HashSet::new();
    let snapshot=db.unchecked_transaction()?;
    for (bi,source) in selection.iter().enumerate(){
        check(c)?;
        let owner=source.key.parse::<i64>()?;
        let mut b=Mailbox{id:owner,name:source.name.clone(),folders:Vec::new(),favorite_senders:BTreeMap::new()};
        let mut used=HashSet::new();
        let mut folder_index=HashMap::new();
        for f in rows(&snapshot,"SELECT id,name,remote_name,delimiter,CASE WHEN account_id IS NULL AND imported_inbox=1 AND trash_root IS NULL THEN 'inbox' ELSE kind END AS kind FROM folders WHERE account_id IS ? AND id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders) ORDER BY id",[if owner==0 {None}else{Some(owner)}])? {
            let id=n(&f,"id");let mut logical=folder_path(&f);
            if logical.is_empty(){logical.push(format!("Ordner {id}"));}
            while !used.insert(logical.clone()){
                if let Some(last)=logical.last_mut(){last.push_str(&format!(" ({id})"));}
            }
            ensure!(logical.len()<=175 && logical.iter().all(|p|segment(p)),"Ungültiger Ordnerpfad in {}.",source.name);
            folder_index.insert(id,b.folders.len());
            b.folders.push(Folder{id,path:logical,kind:Some(s(&f,"kind").into()),messages:Vec::new()});
        }
        let mut stmt = snapshot.prepare_cached("SELECT m.id,m.folder_id,v.label_id,sf.sender,sf.label_id
            FROM mail_sender_keys m LEFT JOIN message_favorites v ON v.message_id=m.id
            LEFT JOIN sender_favorites sf ON sf.sender=m.sender_key WHERE m.account_id IS ? ORDER BY m.id")?;
        for row in stmt.query_map([(owner != 0).then_some(owner)], |r| Ok((
            r.get::<_,i64>(0)?, r.get::<_,i64>(1)?, r.get::<_,Option<i64>>(2)?,
            r.get::<_,Option<String>>(3)?, r.get::<_,Option<i64>>(4)?,
        )))? {
            let (id, folder, personal_color, sender, sender_color) = row?;
            let fi=*folder_index.get(&folder).context("Die Zuordnung von Nachricht und Postfach ist inkonsistent.")?;
            used_labels.extend(personal_color);
            if let Some(sender) = sender {
                used_labels.extend(sender_color);
                b.favorite_senders.insert(sender, sender_color);
            }
            jobs.push((bi,fi,id,personal_color));
        }
        backup.mailboxes.push(b);
    }
    backup.favorites = Some(Palette::capture(&snapshot, &backup.mailboxes, &used_labels, complete_palette)?);
    snapshot.commit()?;
    Ok((backup,jobs))
}
pub fn export_boxes(store:&Store,args:&Value,c:&AtomicBool,show:Progress)->Result<Value>{
    check(c)?;
    let db=store.db()?;
    let sources=accounts(&db,false)?;
    ensure!(args["mailboxes"].is_array(),"Eine ausdrückliche Postfachauswahl fehlt.");
    let selection=selected(&sources,&args["mailboxes"])?;
    let path=Path::new(s(args,"path"));
    let parent=path.parent().context("Zielordner fehlt.")?;
    ensure!(extension(path)=="zip","Wähle eine ZIP-Datei als Ziel für das Postfachpaket.");
    let (mut backup,jobs)=snapshot_mailboxes(&db,&selection,selection.len()==sources.len(),c)?;
    let mut temp=tempfile::NamedTempFile::new_in(parent)?;
    let mut zip=ZipWriter::new(temp.as_file_mut());
    let options=SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
    let mut count=0;let mut issue_count=0;let mut issues=Vec::new();
    for (i,(bi,fi,id,favorite_label)) in jobs.iter().copied().enumerate(){
        check(c)?;
        let b=&mut backup.mailboxes[bi];let f=&mut b.folders[fi];
        if i%16==0 || i+1==jobs.len(){show(json!({"label":format!("{} › {}",b.name,f.path.join(" › ")),"literalLabel":true,"current":i+1,"total":jobs.len()}));}
        let get=(||->Result<(Vec<u8>,Entry)>{
            let current=|| -> Result<Value>{rows(&db,"SELECT raw_path,body_state,date,unread,opened_at,starred,source_key,coalesce(read_origin='selection',0) AS read_by_selection FROM messages WHERE id=? AND folder_id=? AND coalesce(account_id,0)=?",params![id,f.id,b.id])?.pop().context("Nachricht wurde während des Exports verschoben oder entfernt.")};
            let mut m=current()?;
            if s(&m,"body_state")=="headers"{crate::network::body(store,id,c)?;m=current()?;}
            let bytes=mime::bytes(store,&m)?;
            let entry=Entry{id,key:mime::digest(format!("{}\n{}",b.name,s(&m,"source_key")).as_bytes()),sha256:mime::digest(&bytes),date:s(&m,"date").into(),unread:on(&m["unread"]),read_by_selection:on(&m["read_by_selection"]),opened_at:m["opened_at"].as_i64(),starred:on(&m["starred"]),favorite_label};
            Ok((bytes,entry))
        })();
        match get {
            Ok((bytes,entry))=>{zip.start_file(file_in_zip(b.id,f.id,id),options)?;zip.write_all(&bytes)?;f.messages.push(entry);count+=1;}
            Err(err)=>{check(c)?;issue_count+=1;if issues.len()<40{issues.push(format!("{} › {} · Nachricht {id} · {err}",b.name,f.path.join(" › ")));}}
        }
    }
    check(c)?;
    let data=serde_json::to_vec(&backup)?;
    ensure!(data.len()<=INDEX_LIMIT,"Das Inhaltsverzeichnis übersteigt die Paketgrenze. Exportiere die Postfächer getrennt.");
    zip.start_file(INDEX,options)?;zip.write_all(&data)?;zip.finish()?;
    check(c)?;temp.persist(path)?;
    Ok(json!({"count":count,"mailboxes":backup.mailboxes.len(),"issueCount":issue_count,"issues":issues,"path":path}))
}
fn package_sources(package:&Package)->Vec<Source>{
    package.mailboxes.iter().map(|b|Source{addresses:Vec::new(),key:b.id.to_string(),name:b.name.clone()}).collect()
}
fn prepare_destination(import: &mut Import, b: &Mailbox) -> Result<String> {
    check(import.cancel)?;
    let root=below(&import.archive,&b.name);
    import.begin(&b.id.to_string(),&root)?;
        for f in &b.folders{
            let mut path=root.clone();
            for (i,part) in f.path.iter().enumerate(){
                path=below(&path,part);
                import.observe(&path,if i+1==f.path.len(){f.kind.as_deref()}else{None})?;
            }
        }
        import.folder(&root)?;
    Ok(root)
}
fn add_native_message(import: &mut Import, fid: i64, raw: &[u8], message: &Entry, palette: Option<&Palette>) -> Result<()> {
    let meta=json!({"key":message.key,"date":message.date,"unread":message.unread,"starred":message.starred});
    let favorite = message.favorite_label.and_then(|id| palette?.groups.get(&id))
        .map(|label| crate::favorite_transfer::Mark { sender:false, label:Some(label.clone()) });
    import.add_with_opened_at(raw,fid,&meta,None,message.opened_at,message.read_by_selection,favorite.as_ref())
}
fn import_package(import:&mut Import,zip:&mut ZipArchive<File>,index:Package,keys:&Value)->Result<()> {
    let sources=package_sources(&index);let selection=selected(&sources,keys)?;
    let wanted:HashSet<_>=selection.iter().map(|s|s.key.as_str()).collect();
    check(import.cancel)?;
    package_favorites::restore(&import.db, &index, &wanted, import.policy, import.cancel)?;
    let palette = index.favorites;
    let total=index.mailboxes.iter().filter(|b|wanted.contains(b.id.to_string().as_str())).flat_map(|b|&b.folders).map(|f|f.messages.len()).sum();
    import.filing_start(Some(total),"");
    let boxes=index.mailboxes.into_iter().filter(|b|wanted.contains(b.id.to_string().as_str()));
    for b in boxes {
        let root=prepare_destination(import,&b)?;
        for folder in b.folders {
            check(import.cancel)?;let dest=folder.path.iter().fold(root.clone(),|p,s|below(&p,s));
            let fid=import.folder(&dest)?;
            for message in folder.messages {
                check(import.cancel)?;
                let accept=(||->Result<()>{
                    let mut entry=zip.by_name(&file_in_zip(b.id,folder.id,message.id))?;
                    ensure!(!entry.is_dir() && !entry.is_symlink() && entry.size()>0 && entry.size()<=mime::MAX_MAIL as u64,"Ungültige EML-Größe im Paket.");
                    let size=entry.size();let mut raw=Vec::new();
                    Read::by_ref(&mut entry).take(size+1).read_to_end(&mut raw)?;
                    ensure!(raw.len() as u64==size && mime::digest(&raw)==message.sha256,"Prüfsumme der E-Mail stimmt nicht.");
                    add_native_message(import,fid,&raw,&message,palette.as_ref())
                })();
                if let Err(e)=accept {check(import.cancel)?;import.error(&dest,&message.id.to_string(),&e);}
                import.visited+=1;import.filing_progress(&dest,true,false);
            }
        }
    }
    Ok(())
}

// Read messages directly from the verified private snapshot. Never connect to the accounts in it.
fn import_backup(import: &mut Import, path: &Path, keys: &Value, pass: &str) -> Result<()> {
    ensure!(keys.is_array(), "Wähle mindestens ein Postfach.");
    let work=tempfile::tempdir()?;
    (import.show)(json!({"label":"Sicherung prüfen"}));
    let (dir,manifest)=crate::backup::unpack(path,pass,work.path(),import.cancel,import.show)?;
    ensure!(manifest["details"]["mode"]!="configuration", "Diese Einrichtungssicherung enthält keine Mails. Wähle ein Postfachpaket oder eine vollständige Sicherung.");
    // Migrate older database schemas only inside the discarded snapshot.
    let source=Store::open(&dir)?;
    let db=source.db()?;
    let available=accounts(&db,false)?;
    let selection=selected(&available,keys)?;
    let (index,jobs)=snapshot_mailboxes(&db,&selection,false,import.cancel)?;
    let wanted=selection.iter().map(|choice|choice.key.as_str()).collect();
    package_favorites::restore(&import.db,&index,&wanted,import.policy,import.cancel)?;
    import.filing_start(Some(jobs.len()),"");
    let mut messages=jobs.into_iter().peekable();
    let mut query=db.prepare_cached("SELECT raw_path,body_state,date,unread,opened_at,starred,source_key,coalesce(read_origin='selection',0) AS read_by_selection FROM messages WHERE id=? AND folder_id=? AND coalesce(account_id,0)=?")?;
    for (bi,mailbox) in index.mailboxes.iter().enumerate() {
        let root=prepare_destination(import,mailbox)?;
        let mut destinations=Vec::with_capacity(mailbox.folders.len());
        for folder in &mailbox.folders {
            check(import.cancel)?;
            let path=folder.path.iter().fold(root.clone(),|parent,part|below(&parent,part));
            destinations.push((import.folder(&path)?,path));
        }
        while let Some((_,fi,id,label))=messages.next_if(|job|job.0==bi) {
            check(import.cancel)?;
            let (fid,destination)=&destinations[fi];
            let accept=(|| -> Result<()> {
                let meta=query.query_row(params![id,mailbox.folders[fi].id,mailbox.id],|r|Ok((
                    r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,
                    r.get::<_,Option<i64>>(4)?,r.get::<_,bool>(5)?,r.get::<_,String>(6)?,r.get::<_,bool>(7)?)))?;
                ensure!(meta.1!="headers", "Die Sicherung enthält nur die Kopfzeilen dieser Mail.");
                let raw=mime::bytes(&source,&json!({"raw_path":meta.0,"body_state":meta.1}))?;
                let entry=Entry{id,key:mime::digest(format!("{}\n{}",mailbox.name,meta.6).as_bytes()),sha256:String::new(),
                    date:meta.2,unread:meta.3,read_by_selection:meta.7,opened_at:meta.4,starred:meta.5,favorite_label:label};
                add_native_message(import,*fid,&raw,&entry,index.favorites.as_ref())
            })();
            if let Err(error)=accept {check(import.cancel)?;import.error(destination,&id.to_string(),&error);}
            import.visited+=1;import.filing_progress(destination,true,false);
        }
    }
    Ok(())
}

fn tb_dir(path:&Path)->Result<Vec<Source>>{
    let mut sources=Vec::new();
    if !path.join("prefs.js").is_file() && !directory(&path.join("Mail/Local Folders")){return Ok(sources);}
    for parent in ["Mail","ImapMail"] {
        if !directory(&path.join(parent)){continue;}
        for e in fs::read_dir(path.join(parent))?{
            let p=e?.path();if !directory(&p){continue;}
            let name=file_name(&p);
            let label=if parent=="ImapMail" && directory(&path.join("Mail").join(&name)){format!("{name} (IMAP)")}else{name.clone()};
            sources.push(Source{addresses:Vec::new(),key:format!("{parent}/{name}"),name:label});
        }
    }
    sources.sort_by(|a,b|a.key.cmp(&b.key));identities::directory_identities(path,&mut sources);unique_names(&mut sources);Ok(sources)
}

fn tb_zip(zip:&mut ZipArchive<File>)->Vec<Source>{
    let mut candidates=BTreeSet::new();let mut roots=HashSet::new();
    for entry in zip.file_names(){
        let parts:Vec<&str>=entry.trim_end_matches('/').split('/').collect();
        if parts.iter().any(|p|p.is_empty() || *p=="." || *p==".." || p.contains(['\\',':'])){continue;}
        if parts.last()==Some(&"prefs.js"){roots.insert(parts[..parts.len()-1].join("/"));}
        for i in 0..parts.len().saturating_sub(1){
            if matches!(parts[i],"Mail"|"ImapMail") && (parts.len()>i+2 || entry.ends_with('/')){
                let root=parts[..i].join("/");
                if parts[i]=="Mail" && parts[i+1]=="Local Folders"{roots.insert(root.clone());}
                candidates.insert((root,parts[i].to_owned(),parts[i+1].to_owned()));
                break;
            }
        }
    }
    let entries:Vec<_>=candidates.iter().filter(|(r,_,_)|roots.contains(r)).collect();
    let mut result=Vec::new();
    for (root,kind,name) in entries {
        let key=[root,kind,name].iter().map(|s|s.as_str()).filter(|s|!s.is_empty()).collect::<Vec<_>>().join("/");
        let label=if kind=="ImapMail" && candidates.contains(&(root.clone(),"Mail".into(),name.clone())){format!("{name} (IMAP)")}else{name.clone()};
        result.push(Source{addresses:Vec::new(),key,name:label});
    }
    identities::zip_identities(zip,&mut result);unique_names(&mut result);result
}

enum Catalogue { Single, Thunderbird(Vec<Source>), Sioni(Package), Backup }
fn catalogue(path:&Path)->Result<Catalogue>{
    if directory(path){
        let v=tb_dir(path)?;return Ok(if v.is_empty(){Catalogue::Single}else{Catalogue::Thunderbird(v)});
    }
    if extension(path)=="sionimail" || (extension(path)=="zip" && crate::backup::encrypted(path)?) {return Ok(Catalogue::Backup);}
    if extension(path)=="msg" {crate::outlook::inspect_msg(path)?;return Ok(Catalogue::Single);}
    if extension(path)=="pst" {crate::outlook::inspect_pst(path)?;return Ok(Catalogue::Single);}
    ensure!(path.is_file(),"Quelldatei oder Profilordner fehlt.");
    if extension(path)=="zip"{
        let mut zip=ZipArchive::new(File::open(path)?).context("Das ZIP-Paket ist nicht lesbar. Wähle eine vollständig kopierte Sicherung.")?;
        if zip.index_for_name("manifest.json").is_some() && zip.index_for_name("mail.sqlite3").is_some() {return Ok(Catalogue::Backup);}
        if zip.index_for_name(INDEX).is_some(){return Ok(Catalogue::Sioni(read_index(&mut zip)?));}
        ensure!(zip.len()<250001,"Zu viele ZIP-Einträge.");
        let v=tb_zip(&mut zip);if !v.is_empty(){return Ok(Catalogue::Thunderbird(v));}
    }
    Ok(Catalogue::Single)
}
pub fn import_sources_request(path:&Path,pass:&str,c:&AtomicBool)->Result<Value>{
    if path.is_file() {
        match extension(path).as_str() {
            "sqlite" if file_name(path).starts_with("abook") || file_name(path)=="history.sqlite" =>{},
            "ost" => bail!("Öffne das zugehörige Postfach in klassischem Outlook und wähle „Outlook-Postfächer wählen“ oder exportiere es als PST."),
            ""|"zip"|"sionimail"|"pst"|"eml"|"emlx"|"mbox"|"mbx"|"msg"|"csv"|"vcf"|"ics"=>{},
            _=>bail!("Das Dateiformat wird für den Mailimport nicht unterstützt."),
        }
    }
    let (kind,sources,has_favorites)=match catalogue(path)?{
        Catalogue::Backup=>{
            if crate::backup::encrypted(path)? && pass.is_empty(){
                return Ok(json!({"kind":"sioni","needsPassword":true,"mailboxes":[]}));
            }
            let work=tempfile::tempdir()?;
            let db=crate::backup::mail_index(path,pass,work.path(),c)?;
            ("sioni",accounts(&db,false)?,true)
        }
        Catalogue::Single=>("single",Vec::new(),false),
        Catalogue::Thunderbird(v)=>("thunderbird",v,false),
        Catalogue::Sioni(p)=>("sioni",package_sources(&p),p.favorites.is_some()),
    };
    Ok(json!({"kind":kind,"mailboxes":sources,"hasFavorites":has_favorites,"size":fs::metadata(path).ok().filter(|m|m.is_file()).map(|m|m.len())}))
}
pub(super) fn import_file_set(import:&mut Import,path:&Path,args:&Value)->Result<bool>{
    let keys=&args["mailboxes"];
    check(import.cancel)?;
    match catalogue(path)?{
        Catalogue::Backup=>{import_backup(import,path,keys,s(args,"backupPassword"))?;Ok(true)}
        Catalogue::Single=>{ensure!(keys.is_null(),"Diese Quelle enthält keine auswählbaren Postfächer.");Ok(false)}
        Catalogue::Sioni(p)=>{let mut z=ZipArchive::new(File::open(path)?)?;import_package(import,&mut z,p,keys)?;Ok(true)}
        Catalogue::Thunderbird(sources)=>{
            let selection=selected(&sources,keys)?;let all=selection.len()==sources.len();
            let temp;
            let base=if path.is_dir(){path}else{
                temp=tempfile::tempdir()?;
                let prefixes:Vec<_>=selection.iter().map(|s|format!("{}/",s.key)).collect();
                let keep=|name:&str|prefixes.iter().any(|p|name==p.trim_end_matches('/') || name.starts_with(p)) ||
                    (all && selection.iter().any(|s|is_profile_extra(name,tb_root(&s.key))));
                super::super::extract_matching(path,temp.path(),import.cancel,keep,import.show)?;
                temp.path()
            };
            for source in &selection{
                let dir=base.join(&source.key);let dest=below(&import.archive,&source.name);
                import.begin(&source.key,&dest)?;
                check(import.cancel)?;
                ensure!(directory(&dir) && dir.canonicalize()?.starts_with(base.canonicalize()?),"Postfachordner ist nicht mehr verfügbar.");
                import.read_dir(&dir,&dest,Layout::Thunderbird,0)?;
            }
            if all {
                let roots:BTreeSet<_>=selection.iter().map(|s|tb_root(&s.key)).collect();
                for root in roots{
                    let dir=base.join(root);
                    for e in fs::read_dir(&dir)? {
                        check(import.cancel)?;let e=e?;if !e.file_type()?.is_file(){continue;}
                        let name=file_name(&e.path());if !is_profile_extra(&name,""){continue;}
                        let dest=import.archive.clone();if let Err(err)=import.file(&e.path(),&dest,Layout::Files,false,0){check(import.cancel)?;import.file_error(&dest,&e.path(),&err);}
                    }
                }
            }
            Ok(true)
        }
    }
}
fn tb_root(key:&str)->&str{key.rsplit_once('/').and_then(|(p,_)|p.rsplit_once('/')).map(|(r,_)|r).unwrap_or("")}
fn is_profile_extra(entry:&str,root:&str)->bool{
    let name=if root.is_empty(){entry}else{match entry.strip_prefix(root).and_then(|p|p.strip_prefix('/')){Some(s)=>s,None=>return false}};
    !name.contains('/') && (name=="history.sqlite" || (name.starts_with("abook") && name.ends_with(".sqlite")) || name.ends_with(".vcf") || name.ends_with(".ics"))
}


pub fn outlook_choices()->Result<Value>{Ok(serde_json::to_value(outlook_sources()?)?)}
fn outlook_sources()->Result<Vec<Source>>{
    let records=crate::outlook::stores()?;let mut choices=Vec::new();
    for r in records.as_array().context("Outlook-Postfachliste ist ungültig.")?{
        choices.push(Source{addresses:r["addresses"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect(),key:s(r,"id").into(),name:s(r,"name").into()});
    }
    unique_names(&mut choices);Ok(choices)
}
pub(super) fn import_outlook(import:&mut Import,keys:&Value)->Result<()>{
    let sources=outlook_sources()?;let selection=selected(&sources,keys)?;
    let count=selection.len();
    for (i,source) in selection.into_iter().enumerate(){
        check(import.cancel)?;
        (import.show)(json!({"phase":"outlook-open","label":"Outlook-Quelle öffnen","sourceName":source.name,"sourceIndex":i+1,"sourceCount":count}));
        let tmp=tempfile::tempdir()?;
        let dest=below(&import.archive,&source.name);
        import.begin(&source.key,&dest)?;
        let read=outlook_stream::transfer(import,None,Some(&source.key),tmp.path(),&dest,0);
        if let Err(e)=read{check(import.cancel)?;import.error(&dest,"",&e);}
    }
    Ok(())
}
pub(super) fn pop_choices(db:&Connection,keys:&Value)->Result<Vec<(i64,String)>>{
    let sources=accounts(db,true)?;
    selected(&sources,keys)?.into_iter().map(|s|Ok((s.key.parse()?,s.name.clone()))).collect()
}

fn file_sources(paths:&Value)->Result<Vec<Source>>{
    let paths=paths.as_array().context("Liste der Postfachdateien fehlt.")?;
    ensure!(!paths.is_empty(),"Bitte Postfachdateien auswählen.");
    let mut unique=HashSet::new();let mut sources=Vec::new();
    for v in paths{
        let path=Path::new(v.as_str().context("Dateipfad fehlt.")?);
        ensure!(matches!(extension(path).as_str(),"pst"|"mbox"|"mbx"|"eml"|"emlx"|"msg"),"Das Dateiformat wird für den Mailimport nicht unterstützt.");
        ensure!(unique.insert(path.canonicalize().unwrap_or_else(|_|path.to_path_buf())),"Eine Postfachdatei ist doppelt ausgewählt.");
        sources.push(Source{addresses:Vec::new(),key:path.to_string_lossy().into(),name:path.file_stem().unwrap_or_default().to_string_lossy().into()});
    }unique_names(&mut sources);Ok(sources)
}
pub fn multiple_files(paths:&Value)->Result<Value>{Ok(serde_json::to_value(file_sources(paths)?)?)}
pub(super) fn load_files(import:&mut Import,args:&Value)->Result<()>{
    let sources=file_sources(&args["paths"])?;
    let chosen=selected(&sources,&args["mailboxes"])?;
    import.retry_sources=chosen.iter().map(|s|s.key.clone()).collect();
    let count=chosen.len();
    for (i,src) in chosen.into_iter().enumerate() {
        check(import.cancel)?;
        (import.show)(json!({"phase":"source","label":"Importquelle","sourceName":file_name(Path::new(&src.key)),"sourceIndex":i+1,"sourceCount":count}));
        let dest=below(&import.archive,&src.name);
        import.begin(&src.key,&dest)?;
        let issues_before=import.issue_count;
        if let Err(err)=import.selected_file(Path::new(&src.key),&dest) {
            check(import.cancel)?;
            import.error(&file_name(Path::new(&src.key)),"",&err);
        }
        if issues_before==import.issue_count {import.retry_sources.remove(&src.key);}
    }
    Ok(())
}
pub fn pst_export_info(db: &Connection) -> Result<Value> {
    let sources = accounts(db, false)?;
    let mut choices = Vec::with_capacity(sources.len());
    for source in sources {
        let owner = source.key.parse::<i64>()?;
        let mut info = crate::outlook::pst_mailboxes::inventory(db, owner)?;
        info["key"] = source.key.into();
        info["name"] = source.name.into();
        choices.push(info);
    }
    Ok(json!({"available":crate::outlook::pst_mailboxes::available(), "mailboxes":choices}))
}

pub fn interchange(store:&Store,args:&Value,c:&AtomicBool,show:Progress)->Result<Value>{
    let db=store.db()?;let sources=accounts(&db,false)?;
    ensure!(args["mailboxes"].is_array(),"Bitte mindestens ein Postfach auswählen.");
    let chosen = selected(&sources, &args["mailboxes"])?;
    if args["perMailbox"] == true && s(args, "format") == "pst" {
        let owners = chosen.into_iter().map(|source| Ok((source.key.parse::<i64>()?, source.name.clone())))
            .collect::<Result<Vec<_>>>()?;
        return crate::outlook::pst_mailboxes::export(store, &owners, Path::new(s(args,"path")), c, show);
    }
    let mut owners=HashMap::new();let mut ids=Vec::new();
    for src in chosen{
        let owner=src.key.parse::<i64>()?;
        owners.insert(owner,src.name.clone());
        let mut q=db.prepare_cached("SELECT id FROM messages WHERE account_id IS ? ORDER BY id")?;
        for row in q.query_map([if owner==0{None}else{Some(owner)}],|r|r.get::<_,i64>(0))?{ids.push(row?);}
    }
    let format=s(args,"format");ensure!(matches!(format,"eml"|"mbox"|"pst"),"Unbekanntes Nachrichtenformat.");
    super::super::export_with_scope(store,format,&ids,Path::new(s(args,"path")),c,show,Some(&owners))
}
pub fn mapped_folders(db:&Connection,owners:&HashMap<i64,String>)->Result<BTreeMap<i64,Vec<String>>>{
    let mut result=BTreeMap::new();
    for (id,name) in owners{
        for f in rows(db,"SELECT id,name,remote_name,delimiter FROM folders WHERE account_id IS ? AND id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders) ORDER BY id",[if *id==0{None}else{Some(*id)}])?{
            let mut path=vec![name.clone()];path.extend(folder_path(&f));result.insert(n(&f,"id"),path);
        }
    }Ok(result)
}
