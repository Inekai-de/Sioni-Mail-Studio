use super::*;
use std::collections::{BTreeMap,HashSet};

fn remap_key(key:&str,from:i64,to:i64)->String{
    for prefix in ["archive","import"]{
        if let Some(suffix)=key.strip_prefix(&format!("{prefix}:{from}:")){return format!("{prefix}:{to}:{suffix}");}
    }
    key.to_string()
}

pub(super) fn duplicate(db:&Connection,m:&Value,from:i64,to:i64,replace:bool)->Result<Option<i64>>{
    mime::archive_match(db,to,&remap_key(s(m,"source_key"),from,to),s(m,"raw_path"),s(m,"message_id"),replace)
}

pub(crate) fn combine(db:&Connection,from:i64,keep:i64,replace:bool,files:&mut Vec<String>)->Result<()>{
    let origin=store::one(db,"SELECT * FROM messages WHERE id=?",[from])?;
    let target=store::one(db,"SELECT * FROM messages WHERE id=?",[keep])?;
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=?) OR EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?)",params![from,from],|r|r.get::<_,bool>(0))?,"Eine Nachricht hat einen offenen Versand- oder Serverauftrag.");
    files.extend(mime::file_references(db,from)?);
    if s(&origin,"body_state")=="full" && s(&target,"body_state")!="blocked" && (replace || s(&target,"body_state")=="headers"){
        files.extend(mime::file_references(db,keep)?);
        db.execute("DELETE FROM attachments WHERE message_id=?",[keep])?;
        db.execute("UPDATE attachments SET message_id=? WHERE message_id=?",params![keep,from])?;
        db.execute("UPDATE messages SET (subject,sender,sender_name,recipient,cc,date,body_text,body_html,preview,raw_path,size,has_attachments,attachment_checked,protected_parts,body_state,body_note)=
            (SELECT subject,sender,sender_name,recipient,cc,date,body_text,body_html,preview,raw_path,size,has_attachments,attachment_checked,protected_parts,body_state,body_note FROM messages WHERE id=?)
            WHERE id=?",params![from,keep])?;
        db.execute("DELETE FROM original_message_headers WHERE message_id=?",[keep])?;
        db.execute("UPDATE original_message_headers SET message_id=? WHERE message_id=?",params![keep,from])?;
    }
    db.execute("INSERT OR IGNORE INTO pending_attachment_review(message_id) SELECT ? FROM pending_attachment_review WHERE message_id=?",params![keep,from])?;
    db.execute("INSERT INTO mail_screening(message,flags,complete,inbound,server_mark,reviewed,filed,engine,retry_at)
        SELECT ?,flags,complete,inbound,server_mark,reviewed,filed,engine,retry_at FROM mail_screening WHERE message=?
        ON CONFLICT(message) DO UPDATE SET flags=flags|excluded.flags,
        complete=CASE WHEN complete=excluded.complete THEN complete ELSE 1 END,inbound=max(inbound,excluded.inbound),server_mark=max(server_mark,excluded.server_mark),
        reviewed=min(reviewed,excluded.reviewed),engine=CASE WHEN excluded.engine='pending' THEN 'pending' ELSE engine END",params![keep,from])?;
    db.execute("UPDATE messages SET starred=max(starred,?),category=CASE WHEN category='' THEN ? ELSE category END WHERE id=?",params![n(&origin,"starred"),s(&origin,"category"),keep])?;
    db.execute("UPDATE pop_downloads SET message_id=?1 WHERE message_id=?2 AND NOT EXISTS(SELECT 1 FROM pop_downloads WHERE message_id=?1)",params![keep,from])?;
    if !origin["uid"].is_null(){
        let physical=origin["remote_folder_id"].as_i64().unwrap_or(n(&origin,"folder_id"));
        if target["uid"].is_null() && target["sync_state"]!="awaiting-uid"{
            db.execute("UPDATE messages SET remote_folder_id=?,uidvalidity=?,uid=?,sync_state='synced' WHERE id=?",params![physical,s(&origin,"uidvalidity"),s(&origin,"uid"),keep])?;
            db.execute("INSERT OR IGNORE INTO import_merged_markers(marker,folder) SELECT marker,attempt_folder FROM imported_imap_mail WHERE message=? AND attempt_folder IS NOT NULL",[keep])?;
            db.execute("DELETE FROM imported_imap_mail WHERE message=?",[keep])?;
        }else{
            db.execute("INSERT OR IGNORE INTO import_merged_uids(folder,validity,uid)VALUES(?,?,?)",params![physical,s(&origin,"uidvalidity"),s(&origin,"uid")])?;
        }
    }
    db.execute("INSERT OR IGNORE INTO import_merged_markers(marker,folder) SELECT marker,attempt_folder FROM imported_imap_mail WHERE message=? AND attempt_folder IS NOT NULL",[from])?;
    db.execute("DELETE FROM messages WHERE id=?",[from])?;
    Ok(())
}

enum Route { Automatic(String), Below(i64,Vec<String>), Hide }
struct Proposal { source:i64, original:String, target:String, count:i64, route:Route, recommended:bool }
impl Proposal {
    fn action(&self)->&'static str {if matches!(self.route,Route::Hide){"hide"}else{"move"}}
    fn data(&self)->Value {json!({"id":self.source,"from":self.original,"to":self.target,"count":self.count,"action":self.action(),"recommended":self.recommended})}
}
struct Layout { mapping:mail_tree::MailTree, proposals:Vec<Proposal> }

fn folders_for_review(db:&Connection,owner:i64)->Result<Vec<Value>> {
    rows(db,"SELECT f.*,v.hidden AS preference,(SELECT count(*) FROM messages m WHERE m.folder_id=f.id) AS amount
        FROM folders f LEFT JOIN outlook_folder_visibility v ON f.id=v.folder
        WHERE f.account_id=? AND f.trash_root IS NULL AND f.id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
        ORDER BY f.remote_name IS NULL,f.id",[owner])
}
fn standard_label(kind:&str)->Option<&'static str>{
    if kind=="outbox"{return Some("Postausgang");}
    store::FOLDERS.iter().find(|(_,k)|*k==kind).map(|(label,_)|*label)
}
fn layout(db:&Connection,owner:i64,outer_archive:bool)->Result<Layout>{
    let a=store::account(db,owner)?;
    let all=folders_for_review(db,owner)?;
    let mut standard=BTreeMap::new();
    let paths:Vec<_>=all.iter().map(mailboxes::folder_path).collect();
    let mut parents=HashSet::new();
    for (f,path) in all.iter().zip(&paths){
        for length in 1..path.len(){parents.insert(path[..length].to_vec());}
        if let Some(label)=standard_label(s(f,"kind")){
            let label=if s(f,"kind")=="inbox" && path.as_slice()==["INBOX"] {"INBOX"} else {label};
            standard.entry(s(f,"kind")).or_insert((path,label));
        }
    }
    let mut mapping=mail_tree::MailTree::new("",s(&a,"email"),outer_archive);
    let store_pattern=paths.iter().filter(|p|outlook_folders::eligible_path(p,s(&a,"email"))).filter_map(|p|p.last())
        .filter(|name|outlook_folders::legacy_name(name)==Some(true)).collect::<HashSet<_>>().len()>=2;
    let mut candidates=Vec::new();
    let mut proposals=Vec::new();
    for (f,parts) in all.iter().zip(&paths){
        if s(f,"kind")!="custom"{continue;}
        let canonical=standard.values().filter(|(prefix,_)|!prefix.is_empty() && parts.starts_with(prefix) && parts.len()>prefix.len()).max_by_key(|(p,_)|p.len());
        let names=if let Some((prefix,label))=canonical{
            std::iter::once((*label).to_string()).chain(parts[prefix.len()..].iter().cloned()).collect::<Vec<_>>()
        }else{parts.clone()};
        let id=n(f,"id");let count=n(f,"amount");
        if f["preference"].is_null() && count==0 && !parents.contains(parts) && outlook_folders::eligible_path(parts,s(&a,"email")){
            if let Some(recommended)=parts.last().and_then(|leaf|outlook_folders::legacy_name(leaf)){
                proposals.push(Proposal{source:id,original:parts.join(" › "),target:"In der Mailansicht ausblenden".into(),count,route:Route::Hide,recommended:recommended||store_pattern});
                continue;
            }
        }
        let mut relative=String::new();
        for leaf in names{
            if !relative.is_empty(){relative.push('/');}relative.push_str(&leaf);
            mapping.observe(&relative,None);
        }
        candidates.push((id,relative,parts.join(" › "),count));
    }
    for (source,relative,original,count) in candidates{
        let dest=mapping.destination(db,owner,&relative,None)?;
        if source==dest && !matches!(mapping.parts(&relative).as_slice(),[mail_tree::Part::Standard("outbox")]){continue;}
        let target=mapping.parts(&relative).into_iter().map(|p|match p{
            mail_tree::Part::Standard(k)=>standard_label(k).unwrap().to_owned(),
            mail_tree::Part::Named(n)=>n,
        }).collect::<Vec<_>>().join(" › ");
        proposals.push(Proposal{source,original,target,count,route:Route::Automatic(relative),recommended:true});
    }
    Ok(Layout{mapping,proposals})
}
fn below_folder(db:&Connection,owner:i64,mut parent:i64,parts:&[String])->Result<i64>{
    for part in parts{parent=routing::destination(db,owner,Some(parent),part,"custom",None)?;}
    Ok(parent)
}
fn manual_layout(db:&Connection,owner:i64,source:i64,dest:i64)->Result<Layout>{
    let all=folders_for_review(db,owner)?;
    let origin=all.iter().find(|f|n(f,"id")==source && s(f,"kind")=="custom").context("Bitte einen eigenen Quellordner in diesem Postfach wählen.")?;
    let target=all.iter().find(|f|n(f,"id")==dest).context("Der Zielordner gehört nicht zu diesem Postfach.")?;
    let root=mailboxes::folder_path(origin);let destination=mailboxes::folder_path(target);
    ensure!(!root.is_empty() && !destination.starts_with(&root),"Der Zielordner liegt im ausgewählten Quellordner.");
    let mut proposals=Vec::new();let mut targets=HashSet::new();
    for f in &all{
        let path=mailboxes::folder_path(f);if !path.starts_with(&root){continue;}
        ensure!(s(f,"kind")=="custom","Ein Standardordner innerhalb der Auswahl muss an seinem Platz bleiben.");
        let suffix=path[root.len()..].to_vec();
        let id=below_folder(db,owner,dest,&suffix)?;targets.insert(id);
        let mut label=standard_label(s(target,"kind")).map(|s|vec![s.to_owned()]).unwrap_or_else(||destination.clone());label.extend(suffix.iter().cloned());
        proposals.push(Proposal{source:n(f,"id"),original:path.join(" › "),target:label.join(" › "),count:n(f,"amount"),route:Route::Below(dest,suffix),recommended:true});
    }
    ensure!(!proposals.iter().any(|p|targets.contains(&p.source)),"Quell- und Zielordner überschneiden sich.");
    Ok(Layout{mapping:Default::default(),proposals})
}
fn plan(db:&Connection,owner:i64,args:&Value)->Result<Layout>{
    if args["manual"].is_object(){return manual_layout(db,owner,n(&args["manual"],"source"),n(&args["manual"],"target"));}
    layout(db,owner,on(&args["outerArchive"]))
}
fn entries(plan:&Layout)->Value{json!(plan.proposals.iter().map(Proposal::data).collect::<Vec<_>>())}
pub fn account_preview(db:&mut Connection,owner:i64,outer_archive:bool)->Result<Value>{
    let tx=db.transaction()?;
    let result=entries(&layout(&tx,owner,outer_archive)?);
    tx.rollback()?;Ok(result)
}
pub fn review_accounts(db:&mut Connection)->Result<Value>{
    let accounts=rows(db,"SELECT id,email FROM accounts ORDER BY id",[])?;
    let mut out=Vec::new();
    for a in accounts{
        let owner=n(&a,"id");let tx=db.transaction()?;
        let count=layout(&tx,owner,false)?.proposals.len();tx.rollback()?;
        out.push(json!({"account":owner,"count":count}));
    }
    Ok(out.into())
}
pub fn review(db:&mut Connection,args:&Value)->Result<Value>{
    let owner=n(args,"account");let tx=db.transaction()?;
    let hidden=rows(&tx,"SELECT f.* FROM folders f JOIN hidden_outlook_folders v ON v.folder=f.id WHERE f.account_id=? ORDER BY name",[owner])?;
    let hidden=hidden.iter().map(|f|json!({"id":n(f,"id"),"name":mailboxes::folder_path(f).join(" › ")})).collect::<Vec<_>>();
    let result=entries(&plan(&tx,owner,args)?);tx.rollback()?;
    Ok(json!({"entries":result,"hidden":hidden}))
}
pub fn unhide(db:&Connection,args:&Value)->Result<Value>{
    ensure!(db.execute("UPDATE outlook_folder_visibility SET hidden=0 WHERE folder=?1 AND hidden=1 AND EXISTS(SELECT 1 FROM folders WHERE id=?1 AND account_id=?2)",params![n(args,"folder"),n(args,"account")])?==1,"Dieser Ordner ist nicht mehr ausgeblendet.");
    Ok(json!(true))
}

pub fn merge_account(store:&Store,args:&Value,c:&AtomicBool,show:Progress)->Result<Value>{
    let owner=n(args,"account");let mut db=store.db()?;
    let policy=mime::DuplicatePolicy::parse(&args["duplicatePolicy"])?;
    let replace=policy==mime::DuplicatePolicy::Replace;
    let selected=args["folders"].as_array().context("Ordnerauswahl fehlt.")?;
    ensure!(!selected.is_empty(),"Bitte mindestens einen Importordner auswählen.");
    let mut tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let planned={let preview=tx.savepoint()?;plan(&preview,owner,args)?};
    let mut seen=HashSet::new();let mut cleanup=Vec::new();let mut moved=0;let mut duplicates=0;let mut hidden=0usize;
    if args["manual"].is_object(){ensure!(selected.len()==planned.proposals.len(),"Die Ordnerstruktur hat sich geändert. Bitte Vorschau neu laden.");}
    for (index,row) in selected.iter().enumerate(){
        check(c)?;
        let id=n(row,"id");ensure!(seen.insert(id),"Ordner doppelt ausgewählt.");
        let p=planned.proposals.iter().find(|p|p.source==id && p.original==s(row,"from") && p.target==s(row,"to") && row["action"].as_str().unwrap_or("move")==p.action()).context("Die Ordner haben sich geändert. Bitte die Vorschau erneut öffnen.")?;
        let dest=match &p.route{
            Route::Automatic(relative)=>planned.mapping.destination(&tx,owner,relative,None)?,
            Route::Below(parent,parts)=>below_folder(&tx,owner,*parent,parts)?,
            Route::Hide=>{
                tx.execute("INSERT INTO outlook_folder_visibility(folder,hidden) VALUES(?,1) ON CONFLICT(folder) DO UPDATE SET hidden=1",[id])?;
                tx.execute("DELETE FROM import_server_folders WHERE folder=?",[id])?;
                hidden+=1;continue;
            }
        };
        if dest==id{
            ensure!(tx.query_row("SELECT kind='outbox' FROM folders WHERE id=?",[id],|r|r.get::<_,bool>(0))?,"Quelle und Ziel stimmen bereits überein.");
            tx.execute("UPDATE imported_imap_mail SET publish=0 WHERE message IN(SELECT id FROM messages WHERE folder_id=?)",[id])?;
            tx.execute("DELETE FROM import_server_folders WHERE folder=?",[id])?;
            moved+=p.count;continue;
        }
        show(json!({"label":p.original,"literalLabel":true,"current":index+1,"total":selected.len()}));
        let mails=rows(&tx,"SELECT id,source_key,raw_path,message_id FROM messages WHERE folder_id=? ORDER BY id",[id])?;
        for mail in mails{
            check(c)?;
            let mid=n(&mail,"id");
            if let Some(other)=duplicate(&tx,&mail,id,dest,replace)?{
                combine(&tx,mid,other,replace,&mut cleanup)?;duplicates+=1;
            }else{
                let key=remap_key(s(&mail,"source_key"),id,dest);
                tx.execute("UPDATE messages SET remote_folder_id=CASE WHEN uid IS NULL THEN remote_folder_id ELSE coalesce(remote_folder_id,folder_id) END,
                    source_key=CASE WHEN NOT EXISTS(SELECT 1 FROM messages WHERE source_key=?1 AND id<>?2) THEN ?1 ELSE source_key END,folder_id=?3 WHERE id=?2",params![key,mid,dest])?;
                tx.execute("UPDATE imported_imap_mail SET publish=0 WHERE message=?",[mid])?;
                moved+=1;
            }
        }
        tx.execute("DELETE FROM import_server_folders WHERE folder=?",[id])?;
        tx.execute("UPDATE import_server_folders SET parent=? WHERE parent=?",params![dest,id])?;
        tx.execute("UPDATE import_folder_merges SET target=? WHERE target=?",params![dest,id])?;
        tx.execute("INSERT INTO import_folder_merges(source,target) VALUES(?,?)",params![id,dest])?;
        tx.execute("INSERT OR IGNORE INTO folder_favorites(folder_id,position) SELECT ?1,position FROM folder_favorites WHERE folder_id=?2",params![dest,id])?;
        tx.execute("DELETE FROM folder_favorites WHERE folder_id=?",[id])?;
    }
    check(c)?;tx.commit()?;
    cleanup.sort();cleanup.dedup();mime::remove_unreferenced(store,&db,&cleanup)?;
    Ok(json!({"count":moved,"duplicates":duplicates,"folders":selected.len()-hidden,"hidden":hidden,"merged":true,"issueCount":0}))
}

