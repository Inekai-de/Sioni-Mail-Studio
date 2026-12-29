use super::*;
mod mailboxes {include!("mailboxes.rs");}
mod mail_tree {include!("mail_tree.rs");}
mod routing {include!("routing.rs");}
mod outlook_stream {include!("outlook_stream.rs");}
mod outlook_folders {include!("outlook_folders.rs");}
mod merge {include!("merge.rs");}
pub(crate) use merge::combine as combine_duplicate;
pub use merge::{account_preview,review_accounts,review,unhide,merge_account};
mod reassign {include!("reassign.rs");}
pub use reassign::{archives,preview as assignment_preview,assign};
pub use routing::suggestions;
pub(crate) use routing::component_for_server;
pub use mailboxes::{import_sources_request,export_boxes,mailbox_list,outlook_choices,multiple_files,interchange,mapped_folders,pst_export_info};
use anyhow::bail;
use std::path::PathBuf;

#[derive(Clone,Copy,PartialEq)]
enum Layout { Files, Thunderbird, Maildir, Outlook }

struct Import<'a> {
    store: &'a Store,
    db: Connection,
    cancel: &'a AtomicBool,
    show: Progress<'a>,
    archive: String,
    profile_path: PathBuf,
    folders: HashMap<String,i64>,
    local_inboxes: std::collections::HashSet<String>,
    local_roles: HashMap<String,String>,
    count: usize,
    duplicates: usize,
    read_status_restored: usize,
    replaced: usize,
    policy: mime::DuplicatePolicy,
    issue_count: usize,
    issues: Vec<String>,
    visited: usize,
    journal_complete: bool,
    blocked: usize,
    read_errors: usize,
    report_id: String,
    undelivered:Vec<Value>,
    filing: Option<(usize,Option<usize>,std::time::Instant)>,
    targets: Option<routing::Targets>,
    uploads: HashMap<i64,i64>,
    outer_archive: bool,
    include_outlook_folders: bool,
    retry_sources: std::collections::BTreeSet<String>,
    owner: Option<i64>,
    source_root: String,
    tree: mail_tree::MailTree,
    destinations: std::collections::BTreeMap<i64,i64>,
}

fn inbox_name(name: &str) -> bool {
    matches!(name.trim().to_lowercase().as_str(), "inbox" | "posteingang" | "boîte de réception" |
        "bandeja de entrada" | "posta in arrivo" | "caixa de entrada")
}

// Earlier local archives retained the Outlook entry key and the complete folder path, but no role.
// Only use a direct inbox, or one under a recognisable mailbox wrapper. Project subfolders stay ordinary folders.
pub(crate) fn restore_archive_inboxes(db: &Connection) -> Result<()> {
    let folders=rows(db,"SELECT id,name FROM folders WHERE account_id IS NULL AND kind='custom' AND trash_root IS NULL",[])?;
    let mut update=db.prepare_cached("UPDATE folders SET imported_inbox=(?2='inbox'),imported_role=?2 WHERE id=?1 AND EXISTS(
        SELECT 1 FROM folders child JOIN messages m ON m.folder_id=child.id WHERE child.account_id IS NULL
        AND (child.id=?1 OR substr(child.name,1,length(?3)+1)=?3||'/')
        AND m.source_key GLOB ('archive:' || child.id || ':*'))")?;
    for folder in folders {
        let path=s(&folder,"name");
        let Some((parent,leaf))=path.rsplit_once('/') else {continue};
        let role=if inbox_name(leaf) {"inbox"} else {routing::folder_role(leaf,None)};
        if !matches!(role,"inbox"|"junk"|"trash"|"sent"|"drafts"|"outbox") {continue;}
        let wrappers:Vec<_>=parent.split('/').skip(1).collect();
        let mailbox=wrappers.iter().all(|name| {
            let lower=name.to_lowercase();
            lower.ends_with(".pst") || lower.contains('@') || matches!(lower.as_str(),
                "outlook" | "outlook-datendatei" | "outlook data file" | "persönliche ordner" |
                "personal folders" | "top of information store" | "ipm_subtree")
        });
        if mailbox {update.execute(params![n(&folder,"id"),role,path])?;}
    }
    Ok(())
}

fn component(s:&str)->String {
    s.chars().map(|c|match c {'/'=>'／','\\'=>'＼',c if c.is_control()=>' ',c=>c}).collect()
}
fn below(parent:&str, name:&str)->String { format!("{parent}/{}",component(name)) }
fn file_name(path:&Path)->String {path.file_name().unwrap_or_default().to_string_lossy().into_owned()}
fn extension(path:&Path)->String {path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase()}
fn directory(path:&Path)->bool {fs::symlink_metadata(path).is_ok_and(|s|s.is_dir() && !linked(&s))}
fn linked(meta:&fs::Metadata)->bool {
    #[cfg(windows)] {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {return true;}
    }
    meta.file_type().is_symlink()
}
fn emlx(path:&Path)->Result<(Vec<u8>,Option<(bool,bool)>)>{
    const INVALID:&str="Die Apple-Mail-Datei enthält keine vollständige Nachricht.";
    let mut reader=BufReader::new(File::open(path)?);
    let mut first=Vec::new();
    Read::by_ref(&mut reader).take(32).read_until(b'\n',&mut first)?;
    ensure!(first.last()==Some(&b'\n'),"{INVALID}");
    let count=std::str::from_utf8(&first).ok().and_then(|line|line.trim().parse::<usize>().ok()).context(INVALID)?;
    ensure!(count>0 && count<=mime::MAX_MAIL && count as u64<=reader.get_ref().metadata()?.len().saturating_sub(first.len() as u64),"{INVALID}");
    let mut raw=vec![0;count];
    reader.read_exact(&mut raw).context(INVALID)?;
    let mut metadata=Vec::new();
    reader.take(1024*1024).read_to_end(&mut metadata)?;
    let mut xml=quick_xml::Reader::from_reader(metadata.as_slice());
    let mut flags=None;
    while let Ok(event)=xml.read_event() {
        use quick_xml::events::Event;
        match event {
            Event::Start(key) if key.name().as_ref()==b"key" => {
                if !xml.read_text(key.name()).is_ok_and(|v|v.trim()=="flags"){continue;}
                xml.config_mut().trim_text(true);
                if let Ok(Event::Start(integer))=xml.read_event() {
                    if integer.name().as_ref()==b"integer" {
                        flags=xml.read_text(integer.name()).ok().and_then(|text|text.trim().parse::<u64>().ok()).map(|bits|(bits&1==0,bits&16!=0));
                    }
                }
                break;
            }
            Event::Eof=>break,
            _=>{}
        }
    }
    Ok((raw,flags))
}

impl<'a> Import<'a> {
    fn new(store:&'a Store,c:&'a AtomicBool,show:Progress<'a>,archive:&str)->Result<Self>{
        let archive=archive.trim();
        ensure!(!archive.is_empty() && archive.chars().count()<=180 && !archive.contains(['/', '\\']) && !archive.chars().any(char::is_control),
            "Gib einen Archivnamen ohne Schrägstriche oder Steuerzeichen ein (maximal 180 Zeichen).");
        let db=store.db()?;
        db.execute("DELETE FROM import_findings WHERE created<unixepoch()-7*86400",[])?;

        Ok(Self{store,db,cancel:c,show,profile_path:store.root.canonicalize()?,archive:archive.into(),folders:HashMap::new(),local_inboxes:Default::default(),local_roles:HashMap::new(),count:0,duplicates:0,read_status_restored:0,replaced:0,policy:mime::DuplicatePolicy::Skip,issue_count:0,issues:Vec::new(),visited:0,journal_complete:false,blocked:0,read_errors:0,undelivered:Vec::new(),report_id:uuid::Uuid::new_v4().to_string(),filing:None,targets:None,outer_archive:false,include_outlook_folders:false,retry_sources:Default::default(),uploads:HashMap::new(),owner:None,source_root:archive.into(),tree:mail_tree::MailTree::new(archive,"",false),destinations:Default::default()})
    }
    fn begin(&mut self,key:&str,root:&str)->Result<()>{
        self.owner=match &self.targets{
            Some(v)=>Some(*v.get(key).context("Zielpostfach fehlt.")?).filter(|id|*id>0),
            None=>None,
        };
        self.source_root=root.into();
        let account=self.owner.map(|id|store::account(&self.db,id)).transpose()?.unwrap_or_default();
        self.tree=mail_tree::MailTree::new(root.rsplit('/').next().unwrap_or(root),s(&account,"email"),self.outer_archive);
        Ok(())
    }
    fn relative<'p>(&self,path:&'p str)->Result<&'p str>{
        if path==self.source_root{return Ok("");}
        path.strip_prefix(&self.source_root).and_then(|tail|tail.strip_prefix('/')).context("Ordner gehört nicht zur aktiven Quelle.")
    }
    fn observe(&mut self,path:&str,role:Option<&str>)->Result<()>{
        let relative=self.relative(path)?;
        self.tree.observe(relative,role);
        if self.owner.is_none() {
            if let Some(role @ ("junk"|"trash"|"drafts"|"sent"|"outbox"))=role {
                self.local_roles.insert(path.into(),role.into());
                if let Some(id)=self.folders.get(path) {
                    self.db.execute("UPDATE folders SET imported_role=? WHERE id=?",params![role,id])?;
                }
            }
        }
        if self.owner.is_none() && (role==Some("inbox") || role.is_none() && !relative.contains('/') && inbox_name(relative)) {
            self.local_inboxes.insert(path.to_owned());
            if let Some(id)=self.folders.get(path) {
                self.db.execute("UPDATE folders SET imported_inbox=1 WHERE id=? AND imported_inbox=0",[id])?;
            }
        }
        Ok(())
    }
    fn folder(&mut self,path:&str)->Result<i64>{
        if let Some(id)=self.folders.get(path){return Ok(*id);}
        let id=if let Some(owner)=self.owner{
            let rel=self.relative(path)?;
            let tx=rusqlite::Transaction::new_unchecked(&self.db,rusqlite::TransactionBehavior::Immediate)?;
            let id=self.tree.destination(&tx,owner,rel,self.uploads.get(&owner).copied())?;
            tx.commit()?;id
        }else{
            if let Some((parent,_))=path.rsplit_once('/') {self.folder(parent)?;}
            else{ensure!(!self.db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE account_id IS NULL AND name=? AND (kind<>'custom' OR trash_root IS NOT NULL))",[path],|r|r.get::<_,bool>(0))?,"Dieser Archivname gehört zu einem Systemordner.");}
            let id=store::folder(&self.db,None,path,"custom",None)?;
            if !path.contains('/') {crate::archive_tools::imported(&self.db,id)?;}
            if let Some(role)=self.local_roles.get(path) {
                self.db.execute("UPDATE folders SET imported_role=? WHERE id=? AND imported_role IS NOT ?",params![role,id,role])?;
            }
            if self.local_inboxes.contains(path) {
                self.db.execute("UPDATE folders SET imported_inbox=1 WHERE id=? AND imported_inbox=0",[id])?;
            }
            id
        };
        self.folders.insert(path.into(),id);
        self.destinations.entry(self.owner.unwrap_or(0)).or_insert(id);
        Ok(id)
    }
    fn issue(&mut self,path:&str,error:impl std::fmt::Display) {
        self.issue_count+=1;
        if self.issues.len()<40 {self.issues.push(format!("{path} · {error}"));}
    }
    fn finding(&mut self,folder:&str,subject:&str,reason:&str,blocked:bool) {
        if blocked {self.blocked+=1;}else{self.read_errors+=1;}
        self.issue_count+=1;
        let kind=if blocked {"blocked"}else{"read"};
        let folder=folder.chars().take(2048).collect::<String>();
        let subject=subject.chars().take(400).collect::<String>();
        let reason=reason.chars().take(1024).collect::<String>();
        if self.db.execute("INSERT INTO import_findings(run,seq,kind,folder,subject,reason) VALUES(?,?,?,?,?,?)",
            params![self.report_id,self.blocked+self.read_errors,kind,folder,subject,reason]).is_err() {
            self.undelivered.push(json!({"kind":kind,"folder":folder,"subject":subject,"reason":reason}));
        }
    }
    fn error(&mut self,folder:&str,subject:&str,error:&anyhow::Error){
        let blocked=error.downcast_ref::<crate::attachment_guard::Blocked>().is_some() ||
            crate::switch_file::os_error(error).is_some_and(crate::switch_file::virus);
        self.finding(folder,subject,&format!("{error:#}"),blocked);
    }
    fn file_error(&mut self,folder:&str,path:&Path,error:&anyhow::Error){
        let name=file_name(path);
        let mut subject=None;
        if extension(path)=="eml" {
            if let Ok(file)=File::open(path.with_extension("json")) {
                if let Ok(meta)=serde_json::from_reader::<_,Value>(file.take(256*1024)){
                    subject=meta["outlookSubject"].as_str().map(str::to_owned);
                }
            }
            if subject.is_none() {
                if let Ok(file)=File::open(path){
                    let mut head=Vec::new();let _=file.take(32*1024).read_to_end(&mut head);
                    subject=mime::headers(&head).ok().and_then(|h|h["subject"].as_str().map(str::to_owned));
                }
            }
        }
        self.error(folder,subject.as_deref().filter(|s|!s.is_empty()).unwrap_or(&name),error);
    }
    fn result(&self)->Value {json!({"count":self.count,"folders":self.folders.len(),"root":self.folders.get(&self.archive),"archive":self.archive,
        "destinations":self.destinations.iter().map(|(account,folder)|json!({"account":account,"folder":folder})).collect::<Vec<_>>(),"duplicates":self.duplicates,"readStatusRestored":self.read_status_restored,"replaced":self.replaced,"issues":self.issues,"issueCount":self.issue_count,"blocked":self.blocked,"readErrors":self.read_errors,"reportId":self.report_id,"unlogged":self.undelivered,"retrySources":self.retry_sources})}
    fn add(&mut self,raw:&[u8],folder:i64,meta:&Value,flags:Option<(bool,bool)>)->Result<()>{
        let (original, header) = if meta["sioniRawOriginal"] == true {(raw,None)} else {crate::favorite_transfer::read_header(raw)};
        let property = meta.get("sioniFavorite").filter(|v| !v.is_null()).and_then(|v| {
            let parsed = serde_json::from_value::<crate::favorite_transfer::Mark>(v.clone()).ok()
                .filter(|m| m.label.as_ref().is_none_or(|l| l.validate().is_ok()));
            if parsed.is_none() { self.issue("Outlook", "Eine ungültige Favoritenangabe wurde übersprungen."); }
            parsed
        });
        self.add_with_opened_at(original,folder,meta,flags,None,false,property.as_ref().or(header.as_ref()))
    }
    fn add_with_opened_at(&mut self,raw:&[u8],folder:i64,meta:&Value,flags:Option<(bool,bool)>,opened_at:Option<i64>,read_by_selection:bool,favorite:Option<&crate::favorite_transfer::Mark>)->Result<()>{
        check(self.cancel)?;
        ensure!(!raw.is_empty(),"Die EML-Datei ist leer.");
        let identity=meta["key"].as_str().filter(|key|!key.is_empty()).map(|k|format!("archive:{folder}:{}",mime::digest(k.as_bytes())));
        let flags=flags.or_else(||{
            use mailparse::MailHeaderMap;
            let (headers,_)=mailparse::parse_headers(raw).ok()?;
            let status=headers.get_first_value("X-Mozilla-Status")?;
            let bits=u32::from_str_radix(status.trim(),16).ok()?;
            Some((bits & 1 == 0,bits & 4 != 0))
        });
        let unread=meta["unread"].as_bool().or(flags.map(|v|v.0));
        let starred=meta["starred"].as_bool().or(flags.map(|v|v.1));
        let options=mime::ImportMetadata{publish:self.owner.and_then(|id|self.uploads.get(&id).copied()),policy:self.policy,flags:(unread,starred),date:meta["date"].as_str(),category:meta["category"].as_str().filter(|s|s.len()<=4096 && !s.chars().any(char::is_control)),read_by_selection:read_by_selection && unread==Some(false),opened_at:opened_at.filter(|t|*t>0 && *t<=253402300799),favorite};
        let written=mime::import_raw(self.store,&self.db,raw,folder,identity.as_deref(),&options);
        let written=match written{
            Ok(v)=>v,
            Err(error)=>{
                let path:String=self.db.query_row("SELECT name FROM folders WHERE id=?",[folder],|r|r.get(0))?;
                let h=mime::headers(raw).unwrap_or_default();
                self.error(&path,s(&h,"subject"),&error);
                return Ok(());
            }
        };
        match written {
            mime::MailWrite::Added=>self.count+=1,
            mime::MailWrite::Replaced=>self.replaced+=1,
            mime::MailWrite::Skipped=>self.duplicates+=1,
            mime::MailWrite::ReadStatusRestored=>{self.duplicates+=1;self.read_status_restored+=1;},
        }
        Ok(())
    }
    fn filing_start(&mut self,total:Option<usize>,folder:&str){
        self.filing=Some((0,total,std::time::Instant::now()));
        self.filing_progress(folder,false,true);
    }
    fn filing_progress(&mut self,folder:&str,advance:bool,force:bool){
        let Some((done,total,last))=self.filing.as_mut() else{return};
        if advance{*done+=1;}
        if force || total.is_some_and(|n|n==*done) || last.elapsed().as_millis()>=250 {
            *last=std::time::Instant::now();
            (self.show)(json!({"phase":"filing","label":"In Sioni speichern","folder":folder,"current":*done,
                "total":total.filter(|n|*n>=*done),"added":self.count,"duplicates":self.duplicates,"replaced":self.replaced,"issues":self.issue_count,"blocked":self.blocked,"readErrors":self.read_errors}));
        }
    }
    fn note(&mut self,path:&str){
        if self.filing.is_some(){return;}
        (self.show)(json!({"label":format!("{path} · {} übernommen",self.count),"importFolder":path,"importedCount":self.count,"added":self.count,"duplicates":self.duplicates,"replaced":self.replaced,"blocked":self.blocked,"readErrors":self.read_errors}));
    }
    fn read_dir(&mut self,path:&Path,dest:&str,layout:Layout,depth:usize)->Result<()> {
        check(self.cancel)?;
        ensure!(depth<180,"Der Ordnerbaum ist zu tief.");
        if directory(&path.join("Mail")) || directory(&path.join("ImapMail")) {
            if layout==Layout::Files && (path.join("prefs.js").is_file() || directory(&path.join("Mail/Local Folders"))) {
                self.folder(dest)?;
                for e in fs::read_dir(path)?{
                    let e=e?;let child=e.path();if linked(&fs::symlink_metadata(&child)?){continue;}
                    let name=file_name(&child);
                    if matches!(name.as_str(),"Mail"|"ImapMail") && child.is_dir(){
                        for a in fs::read_dir(child)? {
                            let account=a?.path();if !directory(&account){continue;}
                            let key=file_name(&account);
                            let display=if name=="ImapMail" && directory(&path.join("Mail").join(&key)){format!("{key} (IMAP)")}else{key};
                            let full=below(dest,&display);
                            let result=self.read_dir(&account,&full,Layout::Thunderbird,depth+1);
                            if let Err(e)=result {check(self.cancel)?;self.error(&full,"",&e);}
                        }
                    } else if !child.is_dir() && (name.starts_with("abook") || name=="history.sqlite" || matches!(extension(&child).as_str(),"vcf"|"ics")) {
                        if let Err(e)=self.file(&child,dest,layout,false,depth){self.file_error(dest,&child,&e);}
                    }
                }
                return Ok(());
            }
        }
        let maildir=layout!=Layout::Outlook && (directory(&path.join("cur")) || directory(&path.join("new")) && directory(&path.join("tmp")));
        let mut entries=fs::read_dir(path)?.collect::<std::io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e|e.file_name());
        if self.owner.is_some() || matches!(layout,Layout::Outlook | Layout::Thunderbird){
            for entry in &entries{
                let child=entry.path();
                let name=file_name(&child);
                if layout==Layout::Outlook && directory(&child){
                    if let Ok(data)=fs::read(child.join(".sioni-folder.json")){
                        if let Ok(meta)=serde_json::from_slice::<Value>(&data){
                            if let Some(label)=meta["name"].as_str(){self.observe(&below(dest,label),meta["kind"].as_str())?;}
                        }
                    }
                }else{
                    let leaf=if matches!(extension(&child).as_str(),"mbox"|"mbx"|"sbd"){child.file_stem().and_then(|v|v.to_str()).unwrap_or(&name)}else{&name};
                    self.observe(&below(dest,leaf),None)?;
                }
            }
        }
        let outlook_meta=if layout==Layout::Outlook && path.join(".sioni-folder.json").is_file(){
            serde_json::from_slice(&fs::read(path.join(".sioni-folder.json"))?)?
        }else{Value::Null};
        // Keep the folder independently of its contents. With Outlook system folders
        // disabled, real mail and descendants still create their destinations on demand.
        if self.include_outlook_folders || !outlook_folders::organizer(&outlook_meta){
            let fid=self.folder(dest)?;
            if self.owner.is_some() && (self.include_outlook_folders || outlook_meta["itemType"]==0) && outlook_folders::legacy_name(s(&outlook_meta,"name")).is_some(){
                self.db.execute("INSERT INTO outlook_folder_visibility(folder,hidden) VALUES(?,0)
                    ON CONFLICT(folder) DO UPDATE SET hidden=0 WHERE hidden=1 AND ?",params![fid,self.include_outlook_folders])?;
            }
        }
        for e in entries {
            check(self.cancel)?;self.visited+=1;
            let child=e.path();let name=file_name(&child);
            if layout==Layout::Outlook && self.journal_complete && matches!(extension(&child).as_str(),"eml"|"vcf"|"ics") {continue;}
            let result=(|| -> Result<()> {
                let meta=fs::symlink_metadata(&child)?;
                if linked(&meta) {return Ok(());}
                if meta.is_dir() {
                    if child.canonicalize()?==self.profile_path {
                        self.issue(&name,"Das aktive Sioni-Profil wurde im Quellordner übersprungen.");
                        return Ok(());
                    }
                    if name==".git" && child.join("HEAD").is_file() && directory(&child.join("objects")) {return Ok(());}
                    if maildir && name=="tmp"{return Ok(());}
                    if maildir && matches!(name.as_str(),"cur"|"new"){return self.read_dir(&child,dest,Layout::Maildir,depth+1);}
                    let full=if layout==Layout::Outlook {
                        let v:Value=serde_json::from_slice(&fs::read(child.join(".sioni-folder.json"))?)?;
                        let path=below(dest,v["name"].as_str().context("Outlook-Ordnername fehlt.")?);
                        self.observe(&path,v["kind"].as_str())?;path
                    } else if maildir && name.starts_with('.') && name.len()>1{
                        name[1..].split('.').filter(|v|!v.is_empty()).fold(dest.to_owned(),|p,n|below(&p,n))
                    } else {below(dest,name.strip_suffix(".sbd").unwrap_or(&name))};
                    let next=if layout==Layout::Files && name.ends_with(".sbd"){Layout::Thunderbird}else{layout};
                    self.read_dir(&child,&full,next,depth+1)
                } else if meta.is_file() { self.file(&child,dest,layout,false,depth) } else {Ok(())}
            })();
            if let Err(error)=result {check(self.cancel)?;self.file_error(dest,&child,&error);}
            if layout==Layout::Outlook && matches!(extension(&child).as_str(),"eml"|"vcf"|"ics") && child.is_file() {
                self.filing_progress(dest,true,false);
            } else if self.visited%32==0{self.note(dest);}
        }
        Ok(())
    }
    fn selected_file(&mut self, path: &Path, root: &str) -> Result<()> {
        let ext = extension(path);
        if !matches!(ext.as_str(), "mbox" | "mbx" | "") {
            return self.file(path, root, Layout::Files, true, 0);
        }
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        let dest = if self.owner.is_some() { below(root, &name) } else { root.to_owned() };
        self.file(path, &dest, Layout::Files, true, 0)?;
        // Thunderbird keeps child mailboxes separately from the messages of their parent.
        let companion = path.with_extension("sbd");
        let full_companion = path.with_file_name(format!("{}.sbd", file_name(path)));
        for (index, folder) in [&companion, &full_companion].into_iter().enumerate() {
            if index == 1 && folder == &companion { continue; }
            if directory(folder) { self.read_dir(folder, &dest, Layout::Thunderbird, 1)?; }
        }
        Ok(())
    }
    fn file(&mut self,path:&Path,parent:&str,layout:Layout,single:bool,depth:usize)->Result<()> {
        check(self.cancel)?;
        let name=file_name(path);let ext=extension(path);
        if self.owner.is_some() && single && matches!(ext.as_str(),"mbox"|"mbx"){
            let kind=routing::folder_role(path.file_stem().and_then(|v|v.to_str()).unwrap_or(""),None);
            if kind!="custom"{self.observe(parent,Some(kind))?;}
        }
        if layout==Layout::Outlook && name==".sioni-issues.jsonl" {
            for line in BufReader::new(File::open(path)?).lines(){
                let line=line?;let issue:Value=serde_json::from_str(line.trim_start_matches('\u{feff}'))?;
                if let Some(message)=issue.as_str(){self.finding(parent,"",message,false);}
                else {self.finding(parent,s(&issue,"subject"),s(&issue,"reason"),issue["kind"]=="blocked");}
            }
            return Ok(());
        }
        if layout==Layout::Outlook && (ext=="json" || name.starts_with(".sioni-")) {return Ok(());}
        if layout!=Layout::Maildir {
            match ext.as_str(){
                "csv"=>{self.count+=csv_contacts(&self.db,path)?;return Ok(());}
                "vcf"|"ics"=>{
                    ensure!(path.metadata()?.len()<100*1024*1024,"Kalender oder Adressbuch zu groß.");
                    self.count+=import_cards(&self.db,&decode(&fs::read(path)?))?;return Ok(());
                }
                "sqlite" if name.starts_with("abook") || name=="history.sqlite"=>{
                    self.count+=tb_contacts(&self.db,path)?;return Ok(());
                }
                "msg" if single || layout==Layout::Files=>{
                    let temporary=tempfile::tempdir()?;
                    crate::outlook::extract_msg(path,temporary.path(),self.cancel,self.show)?;
                    return self.read_dir(temporary.path(),parent,Layout::Outlook,depth+1);
                }
                "emlx"=>{
                    ensure!(!name.to_ascii_lowercase().ends_with(".partial.emlx"), "Diese Apple-Mail-Datei ist unvollständig. Exportiere das Postfach in Apple Mail als MBOX.");
                    let (raw,flags)=emlx(path)?;
                    let folder=self.folder(parent)?;
                    return self.add(&raw,folder,&Value::Null,flags);
                }
                "zip"|"pst" if single || layout==Layout::Files=>{
                    let temporary=tempfile::tempdir()?;
                    let destination=if single {parent.to_owned()}else {
                        below(parent,&path.file_stem().unwrap_or_default().to_string_lossy())
                    };
                    if ext=="pst" {
                        return outlook_stream::transfer(self,Some(path),None,temporary.path(),&destination,depth+1);
                    }
                    extract(path,temporary.path(),self.cancel,self.show)?;
                    return self.read_dir(temporary.path(),&destination,Layout::Files,depth+1);
                }
                "msf"=>{
                    let base=path.with_extension("");
                    if !base.exists() && !directory(&base.with_file_name(format!("{}.sbd",file_name(&base)))) {
                        self.folder(&below(parent,&file_name(&base)))?;
                        self.issue(&name,"Nur Thunderbird-Index vorhanden. Nachrichtentexte fehlen in der Quelle.");
                    }
                    return Ok(());
                }
                _=>()
            }
        }
        if ext=="eml" || layout==Layout::Maildir {
            ensure!(path.metadata()?.len()<=(mime::MAX_MAIL+998) as u64,"Nachricht ist größer als 64 MiB.");
            let meta=if layout==Layout::Outlook {
                serde_json::from_slice(&fs::read(path.with_extension("json"))?)?
            }else{Value::Null};
            let flags=if layout==Layout::Maildir {
                [":2,","!2,",";2,"].iter().find_map(|sep|name.rsplit_once(sep)).map(|(_,f)|(!f.contains('S'),f.contains('F')))
            }else{None};
            let raw=fs::read(path)?;
            let raw=if let Some(subject)=meta["outlookSubject"].as_str(){crate::outlook::mail_with_subject(raw,subject)?}else{raw};
            ensure!(!raw.is_empty(),"Die EML-Datei ist leer.");
            let id=self.folder(parent)?;
            return self.add(&raw,id,&meta,flags);
        }
        if layout==Layout::Thunderbird && (name.starts_with('.') || matches!(name.as_str(),"msgFilterRules.dat"|"popstate.dat"|"filterlog.html"|"junklog.html"|"folderTree.json") || matches!(ext.as_str(),"dat"|"sqlite"|"json"|"msf"|"toc")){return Ok(());}
        let known=matches!(ext.as_str(),"mbox"|"mbx");
        if !known && !ext.is_empty() && layout!=Layout::Thunderbird {
            if single{bail!("Das Dateiformat wird für den Mailimport nicht unterstützt.");}
            return Ok(());
        }
        let mut reader=BufReader::new(File::open(path)?);
        let start=reader.fill_buf()?;
        let folder_name=if known{path.file_stem().unwrap_or_default().to_string_lossy().into_owned()}else{name};
        let dest=if single {parent.to_owned()}else{below(parent,&folder_name)};
        if start.is_empty() && (known || layout==Layout::Thunderbird || single || (ext.is_empty() && !folder_name.starts_with('.')) || path.with_extension("msf").is_file()){
            self.folder(&dest)?;return Ok(());
        }
        if !start.starts_with(b"From ") {
            if known || single{bail!("Keine lesbare MBOX-Datei.");}return Ok(());
        }
        let id=self.folder(&dest)?;
        let mut line=Vec::new();let mut message=Vec::new();let mut oversized=false;let mut line_start=true;
        loop {
            check(self.cancel)?;
            line.clear();
            let end=Read::by_ref(&mut reader).take((mime::MAX_MAIL+999) as u64).read_until(b'\n',&mut line)?==0;
            let boundary=line_start && line.starts_with(b"From ");
            line_start=line.last()==Some(&b'\n');
            if end || boundary {
                if !message.is_empty() && !oversized {
                    if let Err(e)=self.add(&message,id,&Value::Null,None){check(self.cancel)?;self.error(&dest,"",&e);}
                    if (self.count+self.duplicates)%50==0{self.note(&dest);}
                }
                message.clear();oversized=false;if end{break;}
            } else if !oversized {
                let escaped=line.first()==Some(&b'>') && line.iter().skip_while(|x|**x==b'>').copied().take(5).eq(b"From ".iter().copied());
                if message.len()+line.len()>mime::MAX_MAIL+998 {
                    self.finding(&dest,"","Eine Nachricht ist größer als 64 MiB.",false);message.clear();oversized=true;
                }else{message.extend_from_slice(&line[usize::from(escaped)..]);}
            }
        }
        Ok(())
    }
}
#[cfg(test)]
pub fn load_archive(store:&Store,path:&Path,name:&str,outlook_id:Option<&str>,c:&AtomicBool,progress:Progress)->Result<Value>{
    import_request(store,&json!({"path":path,"archive":name,"outlookId":outlook_id}),c,progress)
}
pub fn import_request(store:&Store,args:&Value,c:&AtomicBool,progress:Progress)->Result<Value>{
    let path=Path::new(s(args,"path"));let name=s(args,"archive");let outlook_id=args["outlookId"].as_str();
    let default_name=if path.is_dir(){file_name(path)}else{path.file_stem().unwrap_or_default().to_string_lossy().into_owned()};
    let root=if name.is_empty(){if default_name.is_empty(){"Mailarchiv"}else{&default_name}}else{name};
    let mut import=Import::new(store,c,progress,root)?;
    let root=import.archive.clone();
    import.policy=mime::DuplicatePolicy::parse(&args["duplicatePolicy"])?;
    check(c)?;
    let keys=args["mailboxes"].as_array().map(|v|v.iter().map(|s|s.as_str().unwrap_or("").to_owned()).collect::<Vec<_>>()).unwrap_or_else(||vec!["single".into()]);
    import.outer_archive=on(&args["outerArchive"]);
    import.include_outlook_folders=args["includeOutlookFolders"].as_bool().unwrap_or(true);
    import.targets=routing::read_targets(&import.db,args,&keys)?;
    if on(&args["publishImap"]){
        for &id in import.targets.iter().flat_map(|t|t.values()).filter(|id|**id>0){
            import.uploads.insert(id,crate::import_sync::generation(&import.db,id)?);
        }
    }
    if args["mailboxes"].is_null(){import.begin("single",&root)?;}
    let result=(|| -> Result<()> {
    if args["source"]=="files" {mailboxes::load_files(&mut import,args)?;} else if args["source"]=="outlook" {
        ensure!(args["mailboxes"].is_array(),"Wähle mindestens ein Outlook-Postfach.");
        mailboxes::import_outlook(&mut import,&args["mailboxes"])?;
    } else if let Some(id)=outlook_id {
        let temporary=tempfile::tempdir()?;
        outlook_stream::transfer(&mut import,None,Some(id),temporary.path(),&root,0)?;
    } else if mailboxes::import_file_set(&mut import,path,args)? {
        return Ok(());
    } else if directory(path) {
        ensure!(path.canonicalize()?!=import.profile_path,"Für eine Kopie des aktiven Sioni-Profils nutze Daten → Einrichtung sichern oder POP3-Postfach lokal kopieren.");
        let layout=if !path.join("prefs.js").is_file() && (path.join("Inbox.msf").exists() || fs::read_dir(path)?.filter_map(Result::ok).any(|e|e.file_name().to_string_lossy().ends_with(".sbd"))) {Layout::Thunderbird}else{Layout::Files};
        import.read_dir(path,&root,layout,0)?;
    } else {
        ensure!(path.is_file(),"Quelldatei oder Profilordner fehlt.");
        if let Err(error)=import.selected_file(path,&root){
            check(c)?;
            if extension(path)!="eml"{return Err(error);}
            import.file_error(&root,path,&error);
        }
    }
    Ok(())
    })();
    if c.load(Ordering::Relaxed) {
        let mut result=import.result();
        result["cancelled"]=true.into();
        return Ok(result);
    }
    if let Err(error)=result {
        if import.folders.is_empty() && import.count+import.duplicates+import.replaced==0 {return Err(error);}
        import.file_error(&root,path,&error);
    }
    Ok(import.result())
}


#[cfg(test)]
pub fn copy_pop3(store:&Store,owner:i64,name:&str,c:&AtomicBool,progress:Progress)->Result<Value>{
    copy_request(store,&json!({"account":owner,"archive":name}),c,progress)
}
pub fn copy_request(store:&Store,args:&Value,c:&AtomicBool,progress:Progress)->Result<Value>{
    let mut import=Import::new(store,c,progress,s(args,"archive"))?;
    import.policy=mime::DuplicatePolicy::parse(&args["duplicatePolicy"])?;
    check(c)?;
    if args["mailboxes"].is_null() {
        let owner=n(args,"account");let account=store::account(&import.db,owner)?;
        ensure!(s(&account,"protocol")=="pop3","Bitte ein POP3-Postfach wählen.");
        let root=import.archive.clone();copy_one(&mut import,owner,&root)?;
    } else {
        for (owner,label) in mailboxes::pop_choices(&import.db,&args["mailboxes"])?{
            let root=below(&import.archive,&label);copy_one(&mut import,owner,&root)?;
        }
    }
    Ok(import.result())
}
fn copy_one(import:&mut Import,owner:i64,root:&str)->Result<()>{
    let c=import.cancel;let store=import.store;let progress=import.show;
    import.folder(root)?;
    let folders=rows(&import.db,"SELECT id,name FROM folders WHERE account_id=? ORDER BY id",[owner])?;
    let mut targets=HashMap::new();
    for f in folders {
        let path=format!("{root}/{}",s(&f,"name"));
        targets.insert(n(&f,"id"),(import.folder(&path)?,path));
    }
    let limit:i64=import.db.query_row("SELECT coalesce(max(id),0) FROM messages WHERE account_id=?",[owner],|r|r.get(0))?;
    let mut last=0;
    let total:i64=import.db.query_row("SELECT count(*) FROM messages WHERE account_id=? AND id<=?",params![owner,limit],|r|r.get(0))?;
    let mut seen=0;
    loop {
        let batch=rows(&import.db,"SELECT m.id,m.folder_id,m.raw_path,m.body_state,m.source_key,m.date,m.unread,m.favorite_starred AS starred,m.opened_at,m.read_origin,
            m.favorite_sender,fl.name AS favorite_name,fl.color AS favorite_color FROM mail_with_favorites m
            LEFT JOIN favorite_labels fl ON fl.id=m.favorite_id WHERE m.account_id=? AND m.id>? AND m.id<=? ORDER BY m.id LIMIT 100",params![owner,last,limit])?;
        if batch.is_empty(){break;}
        for m in batch {
            check(c)?;
            last=n(&m,"id");seen+=1;
            let Some((target,path))=targets.get(&n(&m,"folder_id"))else{import.issue(root,"Ordner wurde während des Kopierens verändert.");continue;};
            let flags=Some((on(&m["unread"]),on(&m["starred"])));
            let meta=json!({"key":format!("pop:{owner}:{}:{last}",s(&m,"source_key")),"date":m["date"]});
            let favorite = crate::favorite_transfer::Mark::from_message(&m);
            match mime::bytes(store,&m).and_then(|raw|import.add_with_opened_at(&raw,*target,&meta,flags,m["opened_at"].as_i64(),m["read_origin"]=="selection",favorite.as_ref())) {
                Ok(())=>(),Err(e)=>{check(c)?;import.error(path,s(&m,"subject"),&e);}
            }
            if seen==1 || seen%25==0 || seen==total {progress(json!({"label":path,"literalLabel":true,"current":seen,"total":total}));}
        }
    }
    Ok(())
}


#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_status_outlook_import_has_no_sioni_open_receipt() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let source=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let cancel=AtomicBool::new(false);
        let mut import=Import::new(&store,&cancel,&|_|{},"Outlook")?;
        for (key,flag) in [("gelesen",Some(false)),("ungelesen",Some(true)),("unbekannt",None)] {
            let raw=format!("From: a@example.test\r\nMessage-ID: <{key}@example.test>\r\nSubject: {key}\r\n\r\nText");
            let path=source.path().join(format!("{key}.eml"));
            fs::write(&path, raw)?;
            let mut metadata=json!({"key":key});
            if let Some(value)=flag { metadata["unread"]=value.into(); }
            fs::write(path.with_extension("json"),metadata.to_string())?;
        }
        import.read_dir(source.path(),"Outlook",Layout::Outlook,0)?;
        assert_eq!(import.count,3);
        for subject in ["gelesen","ungelesen","unbekannt"] {
            let row = store::one(&import.db,"SELECT unread,read_origin,read_origin_at,opened_at FROM messages WHERE subject=?",[subject])?;
            assert_eq!(on(&row["unread"]),subject!="gelesen");
            assert!(row["opened_at"].is_null());
            assert_eq!(row["read_origin"],if subject=="unbekannt" {"import_default"} else {"import"});
            assert!(n(&row,"read_origin_at") > 0);
        }
        // Reconcile the 0.1.72 default only for an exact item, and only once.
        import.db.execute("UPDATE messages SET unread=1,read_origin='import_unopened' WHERE subject='gelesen'",[])?;
        import.read_dir(source.path(),"Outlook",Layout::Outlook,0)?;
        assert_eq!(import.read_status_restored,1);
        let id:i64=import.db.query_row("SELECT id FROM messages WHERE subject='gelesen' AND unread=0 AND opened_at IS NULL",[],|r|r.get(0))?;
        store::action(&import.db,id,"read",&json!(false))?;
        import.read_dir(source.path(),"Outlook",Layout::Outlook,0)?;
        assert_eq!(import.read_status_restored,1);
        assert_eq!(import.db.query_row("SELECT unread FROM messages WHERE id=? AND read_origin='manual'",[id],|r|r.get::<_,bool>(0))?,true);
        assert_eq!(import.db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,usize>(0))?,3);
        Ok(())
    }
    #[test]
    fn outlook_exchange_keeps_empty_folders_names_dates_and_stable_item_keys()->Result<()> {
        let dir=tempfile::tempdir()?;
        let source=tempfile::tempdir()?;
        let output=source.path();let store=Store::open(dir.path())?;let c=AtomicBool::new(false);
        for (part,name) in [("1","NASA"),("1/1","2026: Missionen"),("1/2","Leer?")] {
            fs::create_dir_all(output.join(part))?;
            fs::write(output.join(part).join(".sioni-folder.json"),json!({"name":name}).to_string())?;
        }
        let mail=output.join("1/1/a.eml");
        let raw="From: redaktion@example.test\r\nSubject: Mission aus Outlook\r\n\r\nArchivtext.";
        fs::write(&mail,raw)?;
        fs::write(mail.with_extension("json"),json!({"key":"Gleicher Outlook-Datensatz","category":"Forschung","sioniRawOriginal":true,"unread":false,"starred":true,"sioniFavorite":{"sender":true,"label":{"name":"NASA","color":"#418df5"}},"date":"2005-09-14T08:52:00Z"}).to_string())?;
        fs::write(output.join("1/2/.sioni-issues.jsonl"),"\"Ein Objekt fehlt im Quellprofil.\"\n")?;
        let mut first=Import::new(&store,&c,&|_|{},"PST-Sicherung")?;
        first.read_dir(output,"PST-Sicherung",Layout::Outlook,0)?;
        assert_eq!(first.result()["folders"],4);assert_eq!(first.count,1);assert_eq!(first.issue_count,1);
        fs::write(&mail,raw.replace("Archivtext.","Archivtext.\r\n"))?;
        let mut retry=Import::new(&store,&c,&|_|{},"PST-Sicherung")?;
        retry.read_dir(output,"PST-Sicherung",Layout::Outlook,0)?;
        assert_eq!(retry.duplicates,1);assert_eq!(retry.count,0);
        let restored: String = retry.db.query_row("SELECT l.color FROM sender_favorites f JOIN favorite_labels l ON l.id=f.label_id
            WHERE f.sender='redaktion@example.test' AND l.name='NASA'", [], |r| r.get(0))?;
        assert_eq!(restored,"#418df5");
        let count:i64=retry.db.query_row("SELECT count(*) FROM messages m JOIN folders f ON f.id=m.folder_id WHERE f.name=?
            AND date='2005-09-14T08:52:00Z' AND m.category='Forschung' AND m.unread=0 AND m.opened_at IS NULL AND m.starred=1",["PST-Sicherung/NASA/2026: Missionen"],|r|r.get(0))?;
        assert_eq!(count,1);
        assert_eq!(retry.db.query_row("SELECT count(*) FROM folders WHERE name='PST-Sicherung/NASA/Leer?'",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }
}


#[cfg(test)]
mod outlook_routing_test{
    use super::*;
    #[test]
    fn local_pst_inboxes_share_the_badge_and_selection_without_counting_other_archive_folders()->Result<()> {
        let profile=tempfile::tempdir()?;
        let exchange=tempfile::tempdir()?;
        let stop=AtomicBool::new(false);
        let store=Store::open(profile.path())?;
        for (physical,name,role) in [("1","Accueil","inbox"),("2","Projet","custom"),("2/1","Posteingang","custom")] {
            let dir=exchange.path().join(physical);
            fs::create_dir_all(&dir)?;
            fs::write(dir.join(".sioni-folder.json"),json!({"name":name,"kind":role}).to_string())?;
            fs::write(dir.join("a.eml"),format!("From: test@example.test\r\nSubject: {name}\r\n\r\nTest"))?;
            fs::write(dir.join("a.json"),json!({"key":physical,"unread":true}).to_string())?;
        }
        for pass in 0..2 {
            let mut import=Import::new(&store,&stop,&|_|{},"Ein Archiv")?;
            import.begin("single","Ein Archiv")?;
            import.read_dir(exchange.path(),"Ein Archiv",Layout::Outlook,0)?;
            assert_eq!((import.count,import.duplicates),if pass==0{(3,0)}else{(0,3)});
        }
        let db=store.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(1,'mail@example.test')",[])?;
        let remote=store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
        db.execute("INSERT INTO messages(account_id,folder_id,unread,source_key) VALUES(1,?,1,'remote')",[remote])?;
        let counts=|db:&Connection| -> Result<(i64,i64)> {
            let snapshot=store::summary(db)?;
            let folders=snapshot["folders"].as_array().unwrap();
            Ok((folders.iter().filter(|f|on(&f["is_inbox"])).map(|f|n(f,"available_unread")).sum(),
                folders.iter().map(|f|n(f,"unread")).sum()))
        };
        let args=json!({"kind":"inbox","unread":true});
        assert_eq!(counts(&db)?,(2,4));
        let mids=store::selection_ids(&db,&args)?;
        assert_eq!(mids.len(),2);
        let selected=json!({"ids":mids});
        assert_eq!(crate::service::run(&store,"markSelectionRead",&selected,&stop,&|_|{})?["count"],2);
        assert_eq!(counts(&db)?,(0,2));
        assert!(store::selection_ids(&db,&args)?.is_empty());
        let old=store::folder(&db,None,"Früher/outlook.pst/Posteingang","custom",None)?;
        let other=store::folder(&db,None,"Früher/Privates Projekt/Posteingang","custom",None)?;
        for fid in [old,other] {db.execute("INSERT INTO messages(folder_id,unread,source_key) VALUES(?,1,?)",params![fid,format!("archive:{fid}:legacy")])?;}
        db.execute("DELETE FROM settings WHERE key='import_folder_roles_migrated'",[])?;
        drop(db);
        let restored=Store::open(profile.path())?;
        let db=restored.db()?;
        assert_eq!(counts(&db)?,(1,4));
        db.execute("UPDATE folders SET trash_root=id WHERE id=?",[old])?;
        assert_eq!(counts(&db)?,(0,4));
        db.execute("UPDATE folders SET trash_root=NULL WHERE id=?",[old])?;
        assert_eq!(store::selection_ids(&db,&args)?.len(),1);
        Ok(())
    }

    #[test]
    fn localized_outlook_roles_route_two_stores_and_keep_nested_custom_names()->Result<()>{
        let profile=tempfile::tempdir()?;let store=Store::open(profile.path())?;let cancel=AtomicBool::new(false);
        let mut import=Import::new(&store,&cancel,&|_|{},"Mailimport")?;
        import.db.execute("INSERT INTO accounts(id,email) VALUES(1,'a@example.test'),(2,'b@example.test')",[])?;
        import.targets=Some([("A".into(),1),("B".into(),2)].into_iter().collect());
        for (key,owner) in [("A",1),("B",2)]{
            let root=tempfile::tempdir()?;let parent=root.path().join("000001");fs::create_dir_all(parent.join("000002"))?;
            fs::write(parent.join(".sioni-folder.json"),br#"{"name":"Envoyes","kind":"sent"}"#)?;
            fs::write(parent.join("000002/.sioni-folder.json"),br#"{"name":"Inbox"}"#)?;
            fs::write(parent.join("item.eml"),b"From: team@example.test\r\nMessage-ID: <shared@example.test>\r\nSubject: Outlook\r\n\r\nHello\r\n")?;
            fs::write(parent.join("item.json"),br#"{"key":"OutlookEntry1","unread":false,"starred":true}"#)?;
            let dest=format!("Mailimport/Store {key}");import.begin(key,&dest)?;import.read_dir(root.path(),&dest,Layout::Outlook,0)?;
            let row=store::one(&import.db,"SELECT m.account_id,m.unread,m.starred,f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id=?",[owner])?;
            assert_eq!(row["kind"],"sent");assert_eq!(row["starred"],1);assert_eq!(row["unread"],0);
            assert_eq!(import.db.query_row("SELECT count(*) FROM folders WHERE account_id=? AND name='Gesendet/Inbox' AND kind='custom'",[owner],|r|r.get::<_,i64>(0))?,1);
        }
        assert_eq!(import.result()["issueCount"],0);assert_eq!(import.count,2);
        assert_eq!(import.result()["destinations"].as_array().unwrap().len(),2);Ok(())
    }
}


#[cfg(test)]
mod outlook_folder_content_tests{
    use super::*;

    #[test]
    fn outlook_folder_types_keep_real_mail_and_route_organizer_items_and_unsent_outbox()->Result<()>{
        let profile=tempfile::tempdir()?;let source=tempfile::tempdir()?;let store=Store::open(profile.path())?;
        let cancel=AtomicBool::new(false);let mut importer=Import::new(&store,&cancel,&|_|{},"Outlook")?;
        importer.db.execute("INSERT INTO accounts(id,email)VALUES(12,'work@example.test')",[])?;
        importer.targets=Some([("x".into(),12)].into_iter().collect());importer.uploads.insert(12,0);
        importer.begin("x","Outlook")?;
        for (dir,meta) in [
            ("1",json!({"name":"Mein Adressbuch","itemType":2})),("2",json!({"name":"Kalender","itemType":1})),
            ("3",json!({"name":"Aufgaben","containerClass":"IPF.Task"})),("4",json!({"name":"Journal","itemType":4})),
            ("5",json!({"name":"Einstellungen für Ansichten","itemType":0,"containerClass":"IPF.Configuration"})),
            ("6",json!({"name":"RSS-Feeds","usage":"rss"})),("7",json!({"name":"Boîte d’envoi","kind":"outbox","itemType":0})),
            ("8",json!({"name":"Verein","itemType":0,"containerClass":"IPF.Note"})),("8/1",json!({"name":"Kontakte","itemType":0,"containerClass":"IPF.Note"})),
            ("9",json!({"name":"Notizen","itemType":5})),("10",json!({"name":"MUFON","itemType":0})),
        ]{
            let dir=source.path().join(dir);fs::create_dir_all(&dir)?;fs::write(dir.join(".sioni-folder.json"),meta.to_string())?;
        }
        fs::write(source.path().join("1/one.vcf"),"BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Testperson\r\nEMAIL:one@example.test\r\nEND:VCARD\r\n")?;
        fs::write(source.path().join("2/one.ics"),"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VEVENT\r\nUID:example@event.test\r\nSUMMARY:Testtermin\r\nDTSTART:20261119T100000\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n")?;
        fs::write(source.path().join("3/todo.ics"),"BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:example@task.test\r\nSUMMARY:Testaufgabe\r\nEND:VTODO\r\nEND:VCALENDAR\r\n")?;
        for (dir,title) in [("7","Unversendet"),("9","Echte Mail")]{let dir=source.path().join(dir);
            fs::write(dir.join("msg.eml"),format!("From: a@example.test\r\nSubject: {title}\r\n\r\nInhalt"))?;
            fs::write(dir.join("msg.json"),json!({"key":title}).to_string())?;
        }
        importer.read_dir(source.path(),"Outlook",Layout::Outlook,0)?;
        assert_eq!(importer.issue_count,0,"{:?}",importer.issues);
        let db=&importer.db;
        for (table,col,name) in [("contacts","name","Testperson"),("events","title","Testtermin"),("tasks","title","Testaufgabe")]{
            assert_eq!(db.query_row(&format!("SELECT count(*) FROM {table} WHERE {col}=?"),[name],|r|r.get::<_,i64>(0))?,1);
        }
        assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id=12 AND kind='custom' AND name IN ('Mein Adressbuch','Kalender','Aufgaben','Journal','Einstellungen für Ansichten','RSS-Feeds','Boîte d’envoi')",[],|r|r.get::<_,i64>(0))?,0);
        assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id=12 AND name IN('Notizen','Verein/Kontakte','MUFON')",[],|r|r.get::<_,i64>(0))?,3);
        assert_eq!(store::one(db,"SELECT f.kind FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.subject='Unversendet'",[])?["kind"],"outbox");
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
        let shown=store::list(db,&json!({"account":12,"kind":"outbox"}))?;
        assert_eq!(shown.len(),1);assert_eq!(shown[0]["send_state"],"imported");
        assert_eq!(db.query_row("SELECT count(*) FROM imported_imap_mail q JOIN messages m ON m.id=q.message WHERE m.subject='Unversendet' AND q.publish<>0",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }
}

#[cfg(test)]
mod complete_pst_tree_tests {
    use super::*;
    #[test]
    fn materialized_outlook_tree_keeps_empty_branches_and_reuses_only_the_matching_folder() -> Result<()> {
        let profile=tempfile::tempdir()?; let exchange=tempfile::tempdir()?;
        let store=Store::open(profile.path())?;let cancel=AtomicBool::new(false);
        let mut import=Import::new(&store,&cancel,&|_|{},"PST")?;
        import.db.execute("INSERT INTO accounts(id,email,protocol) VALUES(9,'tree@example.test','pop3')",[])?;
        import.targets=Some([("single".into(),9)].into_iter().collect());
        import.include_outlook_folders=true;
        for (physical,name,kind,item) in [("1","Archiv","archive",0),("1/1","Posteingang","custom",0),
            ("1/1/1","Leer","custom",0),("2","Privat","custom",0),("2/1","Leer","custom",0),
            ("3","Leerer Kalender","custom",1),("3/1","Briefe","custom",0)] {
            let dir=exchange.path().join(physical);fs::create_dir_all(&dir)?;
            fs::write(dir.join(".sioni-folder.json"),json!({"name":name,"kind":kind,"itemType":item}).to_string())?;
        }
        import.begin("single","PST")?;
        import.read_dir(exchange.path(),"PST",Layout::Outlook,0)?;
        for name in ["Archiv/Posteingang/Leer","Privat/Leer","Leerer Kalender","Leerer Kalender/Briefe"] {
            assert_eq!(import.db.query_row("SELECT count(*) FROM folders WHERE account_id=9 AND name=?",[name],|r|r.get::<_,i64>(0))?,1,"{name}");
        }
        Ok(())
    }
}
