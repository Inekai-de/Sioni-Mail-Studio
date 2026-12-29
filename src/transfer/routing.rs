use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Targets=BTreeMap<String,i64>;

pub(super) fn read_targets(db:&Connection,args:&Value,expected:&[String])->Result<Option<Targets>> {
    if let Some(target) = args.get("targetAccount") {
        let id = target.as_i64().filter(|id| *id > 0).context("Bitte ein Zielpostfach wählen.")?;
        ensure!(args.get("targets").is_none(), "Ungültige Zielpostfachauswahl.");
        ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?)",[id],|row|row.get::<_,bool>(0))?,
            "Ein Zielpostfach wurde entfernt. Bitte die Zuordnung neu öffnen.");
        return Ok(Some(expected.iter().cloned().map(|key| (key, id)).collect()));
    }
    let Some(input)=args.get("targets") else{return Ok(None)};
    let object=input.as_object().context("Ungültige Zielpostfachauswahl.")?;
    ensure!(object.len()==expected.len() && expected.iter().all(|k|object.contains_key(k)),"Für jede gewählte Quelle muss ein Ziel angegeben sein.");
    let mut map=Targets::new();
    for (key,value) in object{
        let id=value.as_i64().filter(|v|*v>=0).context("Bitte ein Zielpostfach wählen.")?;
        ensure!(id==0 || db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?)",[id],|r|r.get::<_,bool>(0))?,"Ein Zielpostfach wurde entfernt. Bitte die Zuordnung neu öffnen.");
        map.insert(key.clone(),id);
    }
    Ok(Some(map))
}

pub fn suggestions(db:&Connection,sources:&Value)->Result<Value>{
    let choices=sources.as_array().context("Quellenliste fehlt.")?;
    let accounts=rows(db,"SELECT id,email FROM accounts ORDER BY id",[])?;
    let mut result=serde_json::Map::new();
    for source in choices {
        let addresses:Vec<&str>=source["addresses"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s|!s.trim().is_empty()).collect();
        let label=s(source,"name");
        // Two delivery identities can point at the same Outlook store. Require a user choice then.
        let labels=label.split(|c:char|c.is_whitespace() || matches!(c,'<'|'>'|'('|')'|'['|']'|','|';'|'›')).map(str::trim).collect::<Vec<_>>();
        let computer=std::env::var("COMPUTERNAME").ok().filter(|n|!n.is_empty());
        let mut ids=BTreeSet::new();
        if addresses.len()<=1{
            for a in &accounts{
                let email=s(a,"email");if email.is_empty(){continue;}
                let found=if let Some(address)=addresses.first(){address.trim().eq_ignore_ascii_case(email)}
                    else {labels.iter().any(|v|v.eq_ignore_ascii_case(email) || computer.as_ref().is_some_and(|pc|v.eq_ignore_ascii_case(&format!("{email}-{pc}"))))};
                if found {ids.insert(n(a,"id"));}
            }
        }
        let target=if ids.len()==1{json!(ids.first())}else{Value::Null};
        result.insert(s(source,"key").to_owned(),target);
    }
    Ok(Value::Object(result))
}

pub(super) fn folder_role(relative:&str,explicit:Option<&str>)->&'static str{
    if explicit==Some("outbox") || outlook_folders::is_outbox(relative) && explicit.is_none(){return "outbox";}
    if let Some(kind)=explicit{
        if let Some((_,stored))=store::FOLDERS.iter().find(|(_,k)|*k==kind){return stored;}
        if kind=="custom"{return "custom";}
    }
    let kind=crate::network::kind(relative,&[],Some("/"));
    if kind!="custom"{return kind;}
    match relative.to_lowercase().as_str(){
        "sent messages"|"gesendete elemente"=>"sent",
        "deleted messages"|"deleted"|"gelöschte elemente"|"trash can"=>"trash",
        "junk-e-mail"|"junk mail"|"junk e-mails"|"bulk mail"=>"junk",
        "draft"=>"drafts",_=>"custom"
    }
}

pub(crate) fn component_for_server(leaf:&str,sep:&str)->String{
    if sep.is_empty(){return leaf.to_owned();}
    let substitute:String=sep.chars().map(|c|match c {'.'=>'．','/'=>'／','\\'=>'＼',_=>'‧'}).collect();
    leaf.replace(sep,&substitute)
}

pub(super) fn account_folder(db:&Connection,owner:i64,parent:Option<i64>,leaf:&str,role:&str)->Result<i64>{
    if role=="outbox"{return outlook_folders::outbox(db,owner);}
    if let Some((name,kind))=store::FOLDERS.iter().find(|(_,kind)|*kind==role){
        let id:Option<i64>=db.query_row("SELECT id FROM folders WHERE account_id=? AND kind=? AND trash_root IS NULL ORDER BY remote_name IS NULL,id LIMIT 1",params![owner,kind],|r|r.get(0)).optional()?;
        return match id{Some(id)=>Ok(id),None=>store::folder(db,Some(owner),name,kind,None)};
    }
    let parent=parent.map(|id|store::one(db,"SELECT name,remote_name,delimiter FROM folders WHERE id=?",[id])).transpose()?;
    let sep:Option<String>=db.query_row("SELECT delimiter FROM folders WHERE account_id=? AND delimiter IS NOT NULL ORDER BY kind!='inbox',id LIMIT 1",[owner],|r|r.get(0)).optional()?;
    let account_sep = sep.as_deref().unwrap_or("/");
    let mut sep = parent.as_ref().and_then(|f| f["delimiter"].as_str()).unwrap_or(account_sep).to_owned();
    let full = if let Some(f) = &parent {
        let base = f["remote_name"].as_str().map(crate::network::decode_folder).unwrap_or_else(|| s(f,"name").to_owned());
        // A flat IMAP namespace can still contain a literal slash in a top-level name.
        // Give local children their own path instead of merging into that remote folder.
        let flat = sep.is_empty() || (f["remote_name"].is_null() && account_sep.is_empty());
        if sep.is_empty() { sep.push('/'); }
        loop {
            let candidate = format!("{base}{sep}{}", component_for_server(leaf, &sep));
            if flat && db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE account_id=? AND remote_name IS NOT NULL AND trash_root IS NULL AND (remote_name=? COLLATE NOCASE OR name=? COLLATE NOCASE))",
                params![owner, crate::network::encode_folder(&candidate), candidate], |r| r.get::<_,bool>(0))? {
                sep.push('/');
                continue;
            }
            break candidate;
        }
    } else { component_for_server(leaf, &sep) };
    let wire=crate::network::encode_folder(&full);
    if let Some(id)=db.query_row("SELECT id FROM folders WHERE account_id=? AND trash_root IS NULL AND (remote_name=? OR (remote_name IS NULL AND name=?)) ORDER BY remote_name IS NULL,id LIMIT 1",params![owner,wire,full],|r|r.get(0)).optional()?{return crate::import_sync::logical_folder(db,id);}
    let equivalent=rows(db,"SELECT id FROM folders WHERE account_id=? AND trash_root IS NULL AND id NOT IN(SELECT source FROM import_folder_merges)
        AND (remote_name=? COLLATE NOCASE OR (remote_name IS NULL AND name=? COLLATE NOCASE)) ORDER BY id LIMIT 2",params![owner,wire,full])?;
    if equivalent.len()==1{return Ok(n(&equivalent[0],"id"));}
    db.execute("INSERT INTO folders(account_id,name,kind,delimiter) VALUES(?,?,'custom',?)",params![owner,full,sep])?;
    Ok(db.last_insert_rowid())
}

pub(super) fn destination(db:&Connection,owner:i64,parent:Option<i64>,leaf:&str,role:&str,publish:Option<i64>)->Result<i64>{
    let id=account_folder(db,owner,parent,leaf,role)?;
    if publish.is_some() && publish==Some(crate::import_sync::generation(db,owner)?){
        // A standard folder may be nested on the source and top-level at the destination.
        crate::import_sync::request_folder(db,id,if role=="custom"{parent}else{None},leaf)?;
    }
    Ok(id)
}
