use super::*;
use std::collections::BTreeMap;

fn local_folders(db:&Connection)->Result<Vec<Value>>{
    rows(db,"SELECT f.id,f.name,(SELECT count(*) FROM messages m WHERE m.folder_id=f.id) AS amount FROM folders f
        WHERE f.account_id IS NULL AND f.kind='custom' AND f.trash_root IS NULL ORDER BY f.name",[])
}
fn below_root(path:&str,root:&str)->bool{path==root || path.strip_prefix(root).is_some_and(|s|s.starts_with('/'))}
pub fn archives(db:&Connection)->Result<Vec<Value>>{
    let folders=local_folders(db)?;
    let mut totals=BTreeMap::new();
    for f in &folders{*totals.entry(s(f,"name").split('/').next().unwrap_or("")).or_insert(0i64)+=n(f,"amount");}
    Ok(folders.iter().filter(|f|!s(f,"name").contains('/') && totals.get(s(f,"name")).is_some_and(|n|*n>0))
       .map(|f|json!({"id":f["id"],"name":f["name"],"count":totals[s(f,"name")]})).collect())
}
fn plan(db:&Connection,id:i64,split:bool)->Result<(String,Vec<Value>,Vec<Value>)>{
    let folders=local_folders(db)?;
    let root=folders.iter().find(|f|n(f,"id")==id && !s(f,"name").contains('/')).context("Das gewählte lokale Archiv ist nicht mehr vorhanden.")?;
    let name=s(root,"name").to_owned();
    let tree:Vec<_>=folders.into_iter().filter(|f|below_root(s(f,"name"),&name)).collect();
    let mut sources=Vec::new();
    for f in &tree{
        let path=s(f,"name");let is_root=path==name;
        let direct=path.strip_prefix(&name).and_then(|v|v.strip_prefix('/')).is_some_and(|v|!v.contains('/'));
        if (split && !(direct || is_root && n(f,"amount")>0)) || (!split && !is_root){continue;}
        let direct_only=split&&is_root;
        let count=if direct_only{n(f,"amount")}else{tree.iter().filter(|c|below_root(s(c,"name"),path)).map(|c|n(c,"amount")).sum()};
        let display=if direct_only{format!("{name} (direkt abgelegte Mails)")}else{path.rsplit('/').next().unwrap_or(path).into()};
        sources.push(json!({"key":n(f,"id").to_string(),"name":display,"path":path,"direct":direct_only,"count":count}));
    }
    Ok((name,tree,sources))
}
pub fn preview(db:&Connection,id:i64)->Result<Value>{
    let (_,_,whole)=plan(db,id,false)?;
    let (root,tree,parts)=plan(db,id,true)?;
    let guesses=routing::suggestions(db,&json!(parts))?;
    let nested_stores=parts.iter().filter(|part|{
        if on(&part["direct"]){return false;}
        let prefix=format!("{}/",s(part,"path"));
        tree.iter().any(|f|s(f,"name").strip_prefix(&prefix).is_some_and(|name|!name.contains('/') && routing::folder_role(name,None)!="custom"))
    }).count();
    let prefer=parts.iter().any(|p|!guesses[s(p,"key")].is_null()) || nested_stores>=2
        || (nested_stores==1 && root.to_lowercase().starts_with("outlook"));
    Ok(json!({"whole":whole,"parts":parts,"split":prefer}))
}
fn original_header(store:&Store,v:&Value)->Result<Value>{
    let file=File::open(store.local_file(s(v,"raw_path"),"raw")?)?;
    let mut reader=BufReader::new(file.take((mime::MAX_MAIL+1) as u64));let mut header=Vec::new();
    loop{
        let pos=header.len();let got=reader.read_until(b'\n',&mut header)?;
        if got==0 || matches!(&header[pos..],b"\n"|b"\r\n"){break;}
        ensure!(header.len()<=mime::MAX_MAIL,"Nachrichtenkopf ist zu groß.");
    }
    mime::headers(&header)
}
fn move_one(store:&Store,db:&Connection,mail:&Value,from:i64,to:i64,account:i64)->Result<bool>{
    let existing=s(mail,"source_key");
    let mut key=existing.to_owned();
    for prefix in ["archive","import"]{
        if let Some(suffix)=existing.strip_prefix(&format!("{prefix}:{from}:")){key=format!("{prefix}:{to}:{suffix}");break;}
    }
    if mime::archive_match(db,to,&key,s(mail,"raw_path"),s(mail,"message_id"),false)?.is_some(){return Ok(false);}
    let header=original_header(store,mail)?;
    let id=n(mail,"id");
    ensure!(db.execute("UPDATE messages SET account_id=?,folder_id=?,source_key=? WHERE id=? AND folder_id=? AND account_id IS NULL AND uid IS NULL",params![account,to,key,id,from])?==1,"Die Quelle wurde inzwischen geändert.");
    db.execute("DELETE FROM reply_links WHERE message_id=?",[id])?;
    crate::conversations::index(db,id,account,&header,true)?;
    Ok(true)
}
pub fn assign(store:&Store,args:&Value,c:&AtomicBool,show:Progress)->Result<Value>{
    let mut db=store.db()?;
    let mut tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (_name,tree,choices)=plan(&tx,n(args,"root"),on(&args["split"]))?;
    crate::archive_tools::ensure_writable(&tx,n(args,"root"))?;
    let selection=args["mailboxes"].as_array().context("Quellenauswahl fehlt.")?;
    let keys:Vec<_>=selection.iter().map(|v|v.as_str().unwrap_or("").to_owned()).collect();
    ensure!(!keys.is_empty() && keys.iter().all(|k|choices.iter().any(|s|&s["key"]==k)),"Die Quellauswahl hat sich geändert.");
    let routes=routing::read_targets(&tx,args,&keys)?.context("Zielauswahl fehlt.")?;
    ensure!(routes.values().all(|v|*v>0),"Bitte für jeden gewählten Ordner ein Postfach auswählen.");
    let publish=on(&args["publishImap"]);
    let clean=on(&args["mergeSource"]);
    let replace=mime::DuplicatePolicy::parse(&args["duplicatePolicy"])?==mime::DuplicatePolicy::Replace;
    let mut cleanup=Vec::new();let mut consumed=std::collections::BTreeSet::new();
    let mut moved=0;let mut duplicates=0;let mut issues=Vec::new();let mut issue_count=0;let mut visited=0;
    let mut destinations=BTreeMap::new();let mut used=std::collections::BTreeSet::new();
    let total:i64=choices.iter().filter(|v|routes.contains_key(s(v,"key"))).map(|v|n(v,"count")).sum();
    for source in &choices{
        let Some(&owner)=routes.get(s(source,"key"))else{continue};
        let prefix=s(source,"path");
        let ticket=if publish{Some(crate::import_sync::generation(&tx,owner)?)}else{None};
        let account=store::account(&tx,owner)?;
        let mut mapping=mail_tree::MailTree::new(s(source,"name"),s(&account,"email"),on(&args["outerArchive"]));
        for f in &tree{
            if let Some(rel)=s(f,"name").strip_prefix(prefix).and_then(|v|v.strip_prefix('/')){mapping.observe(rel,None);}
        }
        for f in tree.iter().filter(|f|if on(&source["direct"]){s(f,"name")==prefix}else{below_root(s(f,"name"),prefix)}){
            check(c)?;
            let path=s(f,"name");let rel=path.strip_prefix(prefix).unwrap().trim_start_matches('/');
            let dest=mapping.destination(&tx,owner,rel,ticket)?;
            used.insert(dest);destinations.entry(owner).or_insert(dest);
            let fid=n(f,"id");consumed.insert(fid);
            let mails=rows(&tx,"SELECT id,source_key,message_id,raw_path FROM messages WHERE folder_id=? AND account_id IS NULL ORDER BY id",[fid])?;
            for mail in mails{
                check(c)?;
                if visited%25==0{show(json!({"label":path,"literalLabel":true,"current":visited,"total":total}));}
                visited+=1;let save=tx.savepoint()?;
                if clean{
                    if let Some(existing)=merge::duplicate(&save,&mail,fid,dest,replace)?{
                        merge::combine(&save,n(&mail,"id"),existing,replace,&mut cleanup)?;
                        crate::import_sync::remember(&save,existing,ticket)?;
                        save.commit()?;duplicates+=1;continue;
                    }
                }
                match move_one(store,&save,&mail,fid,dest,owner){
                    Ok(true)=>{crate::import_sync::remember(&save,n(&mail,"id"),ticket)?;save.commit()?;moved+=1;},Ok(false)=>{duplicates+=1;},
                    Err(err)=>{issue_count+=1;if issues.len()<40{issues.push(format!("{path} · Nachricht {} · {err}",n(&mail,"id")));}}
                }
            }
        }
    }
    if clean{
        consumed.insert(n(args,"root"));
        for f in tree.iter().rev().filter(|f|consumed.contains(&n(f,"id"))){
            tx.execute("DELETE FROM folders WHERE id=?1 AND account_id IS NULL AND kind='custom'
                AND NOT EXISTS(SELECT 1 FROM messages WHERE folder_id=?1)
                AND NOT EXISTS(SELECT 1 FROM folders child WHERE child.account_id IS NULL AND substr(child.name,1,length(?2)+1)=?2||'/')",params![n(f,"id"),s(f,"name")])?;
        }
    }
    check(c)?;tx.commit()?;
    cleanup.sort();cleanup.dedup();mime::remove_unreferenced(store,&db,&cleanup)?;
    Ok(json!({"count":moved,"duplicates":duplicates,"folders":used.len(),"issueCount":issue_count,"issues":issues,"assigned":true,"cleaned":clean,
        "destinations":destinations.into_iter().map(|(account,folder)|json!({"account":account,"folder":folder})).collect::<Vec<_>>()}))
}
