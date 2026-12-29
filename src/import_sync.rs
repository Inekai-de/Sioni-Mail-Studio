use crate::{mime,network,store::{self,n,s,on,rows,Store}};
use anyhow::{ensure,Result};
use imap::{Session,types::Flag};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use std::{io::{Read,Write},sync::{Mutex,atomic::{AtomicBool,Ordering}}};

static PUBLISH:Mutex<()>=Mutex::new(());
pub(crate) fn generation(db:&Connection,owner:i64)->Result<i64>{
    Ok(db.query_row("SELECT coalesce((SELECT generation FROM import_upload_control WHERE account=?),0)",[owner],|r|r.get(0))?)
}
fn folder_pending(db:&Connection,id:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM import_server_folders WHERE folder=? AND paused=0)",[id],|r|r.get(0))?)
}
pub(crate) fn logical_folder(db:&Connection,id:i64)->Result<i64>{
    Ok(db.query_row("SELECT coalesce((SELECT target FROM import_folder_merges WHERE source=?1),?1)",[id],|r|r.get(0))?)
}
pub fn status(db:&Connection)->Result<Value>{
    Ok(rows(db,"SELECT a.id,a.email,coalesce(m.active,0) AS active,coalesce(m.held,0) AS held,
          coalesce(f.active,0) AS folders,coalesce(f.held,0) AS heldFolders FROM accounts a
          LEFT JOIN (SELECT m.account_id,sum(q.publish=1) active,sum(q.publish=2) held
                     FROM imported_imap_mail q JOIN messages m ON m.id=q.message WHERE q.publish IN (1,2) GROUP BY m.account_id) m ON m.account_id=a.id
          LEFT JOIN (SELECT f.account_id,sum(q.paused=0) active,sum(q.paused=1) held FROM import_server_folders q
                     JOIN folders f ON f.id=q.folder GROUP BY f.account_id) f ON f.account_id=a.id
          WHERE a.protocol='imap' AND (m.account_id IS NOT NULL OR f.account_id IS NOT NULL) ORDER BY a.email",[])?.into())
}
pub fn change(db:&mut Connection,args:&Value)->Result<Value>{
    let owner=args["account"].as_i64().filter(|id|*id>=0).ok_or_else(||anyhow::anyhow!("Zielpostfach fehlt."))?;
    let tx=db.transaction()?;
    if owner!=0{
        ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=? AND protocol='imap')",[owner],|r|r.get::<_,bool>(0))?,"Das IMAP-Postfach ist nicht mehr vorhanden.");
    }
    let mail="message IN(SELECT id FROM messages WHERE ?1=0 OR account_id=?1)";
    let folder="folder IN(SELECT id FROM folders WHERE ?1=0 OR account_id=?1)";
    let (mails,folders)=match s(args,"action"){
        "pause"=>{
            tx.execute("INSERT OR IGNORE INTO paused_import_accounts(account) SELECT id FROM accounts WHERE protocol='imap' AND (?1=0 OR id=?1)",[owner])?;
            let mails=tx.execute(&format!("UPDATE imported_imap_mail SET publish=2 WHERE publish=1 AND {mail}"),[owner])?;
            let folders=tx.execute(&format!("UPDATE import_server_folders SET paused=1 WHERE paused=0 AND {folder}"),[owner])?;
            (mails,folders)
        }
        "cancel"=>{
            tx.execute("DELETE FROM paused_import_accounts WHERE ?1=0 OR account=?1",[owner])?;
            tx.execute("INSERT INTO import_upload_control(account,generation) SELECT id,1 FROM accounts WHERE protocol='imap' AND (?1=0 OR id=?1)
                ON CONFLICT(account) DO UPDATE SET generation=generation+1",[owner])?;
            let mails=tx.execute(&format!("UPDATE imported_imap_mail SET publish=0 WHERE publish<>0 AND {mail}"),[owner])?;
            let folders=tx.execute(&format!("DELETE FROM import_server_folders WHERE {folder}"),[owner])?;
            (mails,folders)
        }
        "resume"=>{
            tx.execute("DELETE FROM paused_import_accounts WHERE ?1=0 OR account=?1",[owner])?;
            let mails=tx.execute(&format!("UPDATE imported_imap_mail SET publish=1 WHERE publish=2 AND {mail}"),[owner])?;
            let folders=tx.execute(&format!("UPDATE import_server_folders SET paused=0 WHERE paused=1 AND {folder}"),[owner])?;
            (mails,folders)
        }
        _=>anyhow::bail!("Unbekannte Auswahl für die IMAP-Übertragung."),
    };
    tx.execute("INSERT INTO import_upload_control(account,generation,last_action)
        SELECT id,0,?2 FROM accounts WHERE protocol='imap' AND (?1=0 OR id=?1)
        ON CONFLICT(account) DO UPDATE SET last_action=excluded.last_action",params![owner,s(args,"action")])?;
    tx.commit()?;Ok(json!({"messages":mails,"folders":folders}))
}
pub fn remember(db:&Connection,id:i64,ticket:Option<i64>)->Result<()>{
    db.execute("INSERT INTO imported_imap_mail(message,marker,publish)
        SELECT m.id,?,CASE WHEN ?=coalesce((SELECT generation FROM import_upload_control WHERE account=m.account_id),0) THEN CASE WHEN EXISTS(SELECT 1 FROM paused_import_accounts p WHERE p.account=m.account_id) THEN 2 ELSE 1 END ELSE 0 END FROM messages m JOIN accounts a ON a.id=m.account_id
        WHERE m.id=? AND a.protocol='imap' AND m.uid IS NULL AND m.body_state='full' AND m.folder_id NOT IN(SELECT id FROM local_outlook_outbox_tree)
        ON CONFLICT(message) DO UPDATE SET publish=CASE WHEN excluded.publish IN(1,2) THEN excluded.publish ELSE publish END",
        params![uuid::Uuid::new_v4().to_string(),ticket,id])?;
    if ticket.is_some(){
        db.execute("UPDATE import_upload_control SET last_action='' WHERE last_action='cancel' AND generation=? AND account=(SELECT m.account_id FROM messages m JOIN imported_imap_mail i ON i.message=m.id WHERE m.id=? AND i.publish<>0)",params![ticket,id])?;
    }
    Ok(())
}
pub fn request_folder(db:&Connection,id:i64,parent:Option<i64>,leaf:&str)->Result<()>{
    db.execute("INSERT INTO import_server_folders(folder,parent,leaf,paused)
        SELECT f.id,?,?,EXISTS(SELECT 1 FROM paused_import_accounts p WHERE p.account=f.account_id) FROM folders f JOIN accounts a ON a.id=f.account_id WHERE f.id=? AND a.protocol='imap' AND f.remote_name IS NULL AND f.id NOT IN(SELECT id FROM local_outlook_outbox_tree) ON CONFLICT(folder) DO UPDATE SET paused=excluded.paused",
        params![parent,leaf,id])?;
    db.execute("UPDATE import_upload_control SET last_action='' WHERE last_action='cancel' AND account=(SELECT f.account_id FROM folders f JOIN import_server_folders q ON q.folder=f.id WHERE f.id=?)",[id])?;
    Ok(())
}
pub fn folders<S:Read+Write>(db:&Connection,client:&mut Session<S>,owner:i64,cancel:&AtomicBool)->Result<()>{
    let mut jobs=rows(db,"SELECT f.id,f.kind,f.name,f.remote_name,q.parent,q.leaf FROM import_server_folders q JOIN folders f ON f.id=q.folder WHERE f.account_id=? AND q.paused=0 ORDER BY f.id",[owner])?;
    if jobs.is_empty(){return Ok(());}
    let listing=client.list(Some(""),Some("*"))?;
    let mut remote:Vec<(String,String,String)>=listing.iter().map(|f|(f.name().into(),network::kind(&network::decode_folder(f.name()),f.attributes(),f.delimiter()).into(),f.delimiter().unwrap_or("").into())).collect();
    let default_sep=remote.iter().find(|(_,k,_)|k=="inbox").map(|(_,_,s)|s.clone()).unwrap_or_else(||"/".into());
    while !jobs.is_empty(){
        let start=jobs.len();let mut later=Vec::new();
        for job in jobs{
            if cancel.load(Ordering::Relaxed){return Ok(());}
            let id=n(&job,"id");
            if !folder_pending(db,id)?{continue;}
            let kind=s(&job,"kind");
            let parent=job["parent"].as_i64().map(|pid|store::one(db,"SELECT remote_name,delimiter FROM folders WHERE id=?",[pid])).transpose()?;
            if parent.as_ref().is_some_and(|f|f["remote_name"].is_null()){later.push(job);continue;}
            let sep=parent.as_ref().and_then(|p|p["delimiter"].as_str()).unwrap_or(&default_sep);
            let wire=if let Some(name)=job["remote_name"].as_str(){name.into()}
                else if let Some((wire,_,_))=remote.iter().find(|(_,k,_)|kind!="custom"&&k==kind){wire.clone()}
                else{
                    let leaf=if kind=="custom"{s(&job,"leaf")}else{s(&job,"name")};
                    ensure!(!leaf.is_empty(),"Ordnername fehlt.");
                    let leaf=crate::transfer::component_for_server(leaf,sep);
                    let leaf=network::encode_folder(&leaf);
                    if let Some(p)=&parent{ensure!(!sep.is_empty(),"Der Anbieter unterstützt keine Unterordner.");format!("{}{sep}{leaf}",s(p,"remote_name"))}else{leaf}
                };
            let actual_sep=if let Some((_,_,d))=remote.iter().find(|(n,_,_)|*n==wire){d.clone()}else{
                if cancel.load(Ordering::Acquire) || !folder_pending(db,id)?{continue;}
                if let Err(e)=client.create(&wire){
                    let now=client.list(Some(""),Some("*"))?;ensure!(now.iter().any(|f|f.name()==wire),"Ordner konnte nicht beim Anbieter angelegt werden: {e}");
                }
                remote.push((wire.clone(),kind.into(),sep.into()));sep.into()
            };
            let tx=db.unchecked_transaction()?;
            tx.execute("UPDATE folders SET remote_name=?,delimiter=? WHERE account_id=? AND id=?",params![wire,actual_sep,owner,id])?;
            tx.execute("DELETE FROM import_server_folders WHERE folder=?",[id])?;tx.commit()?;
        }
        ensure!(later.len()<start,"Ein übergeordneter Importordner ist beim Anbieter noch nicht verfügbar.");
        jobs=later;
    }
    Ok(())
}
fn usable_mid(value:&str)->bool{
    mime::valid_message_id(value.trim()) && value.trim().bytes().all(|c|(33..=126).contains(&c))
}
fn bind(db:&Connection,id:i64,folder:i64,valid:&str,uid:u32)->Result<bool>{
    let other:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id<>? AND coalesce(remote_folder_id,folder_id)=? AND uidvalidity=? AND uid=?)",params![id,folder,valid,uid.to_string()],|r|r.get(0))?;
    if other{return Ok(false);}
    if db.execute("UPDATE messages SET remote_folder_id=?,uidvalidity=?,uid=?,sync_state='synced' WHERE id=? AND uid IS NULL",params![folder,valid,uid.to_string(),id])?==0{return Ok(false);}
    db.execute("DELETE FROM imported_imap_mail WHERE message=?",[id])?;
    let row=store::one(db,"SELECT id,folder_id,account_id,remote_folder_id,uidvalidity,uid FROM messages WHERE id=?",[id])?;
    if n(&row,"folder_id")!=logical_folder(db,folder)? {store::queue(db,&row,"move",json!({"folder_id":n(&row,"folder_id")}))?;}
    Ok(true)
}
pub(crate) fn reconcile_marker(db:&Connection,folder:i64,valid:&str,uid:u32,header:&Value)->Result<bool>{
    let marker=s(header,"import_marker");
    if uuid::Uuid::parse_str(marker).is_err(){return Ok(false);}
    let id=db.query_row("SELECT q.message FROM imported_imap_mail q JOIN messages m ON q.message=m.id WHERE q.marker=? AND q.attempt_folder=? AND m.uid IS NULL",params![marker,folder],|r|r.get(0)).optional()?;
    match id{Some(id)=>bind(db,id,folder,valid,uid),None=>Ok(false)}
}
pub fn reconcile(db:&Connection,folder:i64,valid:&str,uid:u32,header:&Value)->Result<bool>{
    if reconcile_marker(db,folder,valid,uid,header)?{return Ok(true);}
    let mut id=None;
    let mid=s(header,"message_id").trim();
    if id.is_none()&&usable_mid(mid){
        let candidates=rows(db,"SELECT m.id FROM messages m JOIN imported_imap_mail q ON q.message=m.id WHERE m.folder_id=? AND m.uid IS NULL AND m.message_id<>'' AND trim(m.message_id)=? ORDER BY m.id LIMIT 2",params![logical_folder(db,folder)?,mid])?;
        if candidates.len()==1{id=Some(n(&candidates[0],"id"));}
    }
    match id{Some(id)=>bind(db,id,folder,valid,uid),None=>Ok(false)}
}
fn quoted(s:&str)->String{format!("\"{}\"",s.replace('\\',"\\\\").replace('"',"\\\""))}
fn remote_id<S:Read+Write>(client:&mut Session<S>,mail:&Value,raw:&[u8],cancel:&AtomicBool)->Result<Option<u32>>{
    let mid=s(mail,"message_id").trim();
    let by_id=usable_mid(mid);
    let filter=if by_id{format!("HEADER Message-ID {}",quoted(mid))}
        else{format!("LARGER {} SMALLER {}",raw.len().saturating_sub(1),raw.len()+1)};
    let mut found=None;
    for uid in client.uid_search(filter)?{
        ensure!(!cancel.load(Ordering::Relaxed),"Abgebrochen.");
        let matches=if by_id{let h=network::fetch_header(client,uid,cancel)?;s(&mime::headers(&h)?,"message_id").trim()==mid}
            else{network::fetch_body(client,uid,raw.len(),cancel)?==raw};
        if matches{ensure!(found.is_none(),"Mehrere vorhandene Servermails entsprechen der Importmail. Keine weitere Kopie hochgeladen.");found=Some(uid);}
    }
    Ok(found)
}
pub fn publish<S:Read+Write>(store:&Store,db:&Connection,client:&mut Session<S>,folder:i64,wire:&str,valid:&str,cancel:&AtomicBool,show:&dyn Fn(Value))->Result<()>{
    let _guard=PUBLISH.lock().unwrap_or_else(|e|e.into_inner());
    let owner:i64=db.query_row("SELECT account_id FROM folders WHERE id=?",[folder],|r|r.get(0))?;
    let ticket=generation(db,owner)?;
    let local_read_status:bool=db.query_row("SELECT local_read_status FROM accounts WHERE id=?",[owner],|r|r.get(0))?;
    let jobs=rows(db,"SELECT q.message AS id FROM imported_imap_mail q JOIN messages m ON m.id=q.message WHERE q.publish=1 AND coalesce(q.attempt_folder,m.folder_id)=? ORDER BY q.message",[folder])?;
    for (idx,job) in jobs.iter().enumerate(){
        if cancel.load(Ordering::Relaxed) || generation(db,owner)?!=ticket{break;}
        let id=n(job,"id");
        let Some(mail)=rows(db,"SELECT m.id,m.message_id,m.raw_path,m.body_state,m.unread,m.starred,m.date,q.marker,q.attempt_folder FROM messages m JOIN imported_imap_mail q ON q.message=m.id WHERE m.id=? AND q.publish=1 AND coalesce(q.attempt_folder,m.folder_id)=? AND m.uid IS NULL",params![id,folder])?.pop()else{continue};
        show(json!({"label":"Importmails auf IMAP-Server übertragen","importUploadAccount":owner,"current":idx+1,"total":jobs.len()}));
        let marker=s(&mail,"marker");let search=format!("HEADER X-Sioni-Import-ID {}",quoted(marker));
        let prior=if mail["attempt_folder"].is_null(){None}else{let hits=client.uid_search(&search)?;ensure!(hits.len()<=1,"Der Importmarker ist auf dem Server mehrfach vorhanden.");hits.into_iter().next()};
        let uid=if let Some(uid)=prior{uid}else{
            ensure!(s(&mail,"body_state")=="full","Nachrichtentext für IMAP-Übertragung fehlt.");
            let raw=mime::bytes(store,&mail)?;
            if let Some(uid)=remote_id(client,&mail,&raw,cancel)?{uid}else{
                // A committed APPEND can lose its response. The persisted marker makes the retry identifiable.
                if cancel.load(Ordering::Acquire){break;}
                if db.execute("UPDATE imported_imap_mail SET attempt_folder=? WHERE message=? AND publish=1 AND EXISTS(SELECT 1 FROM messages m WHERE m.id=? AND m.uid IS NULL AND coalesce(imported_imap_mail.attempt_folder,m.folder_id)=?) AND coalesce((SELECT generation FROM import_upload_control WHERE account=?),0)=?",params![folder,id,id,folder,owner,ticket])?!=1 {continue;}
                let mut bytes=format!("X-Sioni-Import-ID: {marker}\r\n").into_bytes();bytes.extend(raw);
                let mut flags=Vec::new();if !local_read_status && !on(&mail["unread"]){flags.push(Flag::Seen);}if on(&mail["starred"]){flags.push(Flag::Flagged);}
                let date=chrono::DateTime::parse_from_rfc3339(s(&mail,"date")).ok();
                // This IMAP client wraps the APPEND mailbox in quotes without escaping it.
                let encoded=quoted(wire);
                client.append_with_flags_and_date(&encoded[1..encoded.len()-1],&bytes,&flags,date)?;
                let matches=client.uid_search(&search)?;ensure!(matches.len()==1,"Der Anbieter hat den Upload noch nicht eindeutig bestätigt.");
                *matches.iter().next().unwrap()
            }
        };
        let tx=db.unchecked_transaction()?;
        if !bind(&tx,id,folder,valid,uid)?{
            let already:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE coalesce(remote_folder_id,folder_id)=? AND uid=? AND uidvalidity=?)",params![folder,uid.to_string(),valid],|r|r.get(0))?;
            if already{tx.execute("UPDATE imported_imap_mail SET publish=0,attempt_folder=NULL WHERE message=?",[id])?;}
        }
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn merged_header(db:&Connection,folder:i64,target:i64,valid:&str,uid:u32,header:&Value)->Result<bool>{
    let marker=s(header,"import_marker");
    let from_duplicate=!marker.is_empty() && db.query_row("SELECT EXISTS(SELECT 1 FROM import_merged_markers WHERE marker=? AND folder=?)",
        params![marker,folder],|r|r.get::<_,bool>(0))?;
    if !from_duplicate{
        let mid=s(header,"message_id").trim();
        if !mime::valid_message_id(mid){return Ok(false);}
        // A single physical UID is the authoritative location for flag updates. Prefer the
        // real destination when both the old folder and the destination contain a copy.
        let matches=rows(db,"SELECT m.id,m.uid,m.uidvalidity,coalesce(m.remote_folder_id,m.folder_id) physical
            FROM messages m WHERE m.folder_id=? AND m.uid IS NOT NULL AND trim(m.message_id)=?
            AND NOT EXISTS(SELECT 1 FROM remote_operations o WHERE o.message_id=m.id) ORDER BY m.id LIMIT 2",params![target,mid])?;
        if matches.len()!=1{return Ok(false);}
        let m=&matches[0];let old=n(m,"physical");
        if folder==target{
            if old==target || logical_folder(db,old)?!=target{return Ok(false);}
            db.execute("INSERT OR IGNORE INTO import_merged_uids(folder,validity,uid) VALUES(?,?,?)",params![old,s(m,"uidvalidity"),s(m,"uid")])?;
            db.execute("UPDATE messages SET remote_folder_id=?,uidvalidity=?,uid=? WHERE id=?",params![folder,valid,uid.to_string(),n(m,"id")])?;
            return Ok(true);
        }
        if old==folder{return Ok(false);}
    }
    db.execute("INSERT OR IGNORE INTO import_merged_uids(folder,validity,uid) VALUES(?,?,?)",params![folder,valid,uid.to_string()])?;
    Ok(true)
}
