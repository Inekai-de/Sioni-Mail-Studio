//! Portable Sioni rule sets. Never import profile-local IDs, SQL or a new mailbox.
//! Rebuild the preview under the write lock so the approved targets cannot drift.
use crate::{mailboxes,mime,organizer,profile,rules,store::{n,on,rows,s}};
use anyhow::{bail,ensure,Context,Result};
use rusqlite::{Connection,TransactionBehavior};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::HashSet,fs::File,io::Read,path::Path};

const FORMAT:&str="SioniMailStudio.rules";
const INVALID:&str="Ungültige Sioni-Regeldatei.";
const STALE:&str="Die Datei oder die Regeln haben sich geändert. Bitte öffne die Vorschau erneut.";
const LIMIT:u64=16*1024*1024;

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleSet {
    format:String, version:u32, rules:Vec<Rule>,
}

#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Rule {
    name:String, mailbox:String, enabled:bool, match_all:bool, stop:bool,
    conditions:Vec<Condition>, exceptions:Vec<Condition>, actions:Vec<Action>,
}
#[derive(Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
struct Condition {
    field:String, #[serde(default)] operator:String, value:Value,
}
#[derive(Serialize,Deserialize)]
#[serde(tag="type",rename_all="snake_case",deny_unknown_fields)]
enum Action {
    Move{folder:String,kind:String}, Forward{value:String}, Category{value:String},
    Archive,Trash,Star,Unstar,MarkRead,MarkUnread,
}

struct Targets {
    accounts:Vec<(i64,String)>,
    folders:Vec<(i64,i64,String,String)>,
}
impl Targets {
    fn load(db:&Connection)->Result<Self> {
        let mut accounts=vec![(-1,"*".to_string()),(0,"local".to_string())];
        for a in rows(db,"SELECT id,email FROM accounts ORDER BY id",[])? {
            accounts.push((n(&a,"id"),s(&a,"email").trim().to_lowercase()));
        }
        let folders=rows(db,"SELECT id,account_id,name,remote_name,kind FROM folders
            WHERE trash_root IS NULL AND id NOT IN (SELECT source FROM import_folder_merges)
              AND id NOT IN (SELECT folder FROM hidden_outlook_folders) ORDER BY id",[])?
            .into_iter().map(|f|(n(&f,"id"),n(&f,"account_id"),mailboxes::path(&f),s(&f,"kind").to_owned())).collect();
        Ok(Self{accounts,folders})
    }
}

fn one(mut ids:impl Iterator<Item=i64>)->Option<i64> {
    let first=ids.next()?;
    ids.next().is_none().then_some(first)
}

impl Rule {
    fn check(&self)->Result<()> {
        ensure!(!self.name.trim().is_empty() && !self.name.chars().any(char::is_control)
            && !self.mailbox.is_empty() && !self.mailbox.chars().any(char::is_control)
            && (1..=50).contains(&self.conditions.len()) && self.exceptions.len()<=50
            && (1..=30).contains(&self.actions.len()),INVALID);
        for c in self.conditions.iter().chain(&self.exceptions) {
            ensure!(matches!(c.field.as_str(),"sender"|"from"|"sender_key"|"sender_name"|"to"|"recipient"|"cc"|
                "subject"|"body"|"body_text"|"category"|"has_attachments"|"unread"|"starred"|"favorite14"|"date"|"size"|"all")
                && matches!(c.operator.as_str(),""|"contains"|"not_contains"|"is"|"is_not"|"equals"|"not_equals"|
                    "starts_with"|"ends_with"|"before"|"after"|"greater_than"|"less_than")
                && (c.value.is_string() || c.value.is_boolean() || c.value.is_number()),INVALID);
        }
        for action in &self.actions {
            match action {
                Action::Forward{value}=>ensure!(value.parse::<lettre::Address>().is_ok() && !value.chars().any(char::is_control),INVALID),
                Action::Move{folder,kind}=>ensure!(!folder.is_empty() && !kind.is_empty(),INVALID),
                _=>(),
            }
        }
        Ok(())
    }

    fn from_database(r:&Value,targets:&Targets)->Result<Self> {
        let owner=n(r,"owner");
        let unavailable="Ein Postfach oder ein Zielordner fehlt. Bitte prüfe die Regeln vor dem Export.";
        ensure!(!on(&r["unavailable"]),unavailable);
        let mailbox=targets.accounts.iter().find(|(id,_)|*id==owner).context(unavailable)?.1.clone();
        let mut actions=vec![];
        for a in r["actions"].as_array().context(INVALID)? {
            actions.push(match s(a,"type") {
                "move"|"move_to"=>{
                    let (_,_,folder,kind)=targets.folders.iter().find(|(id,account,_,_)|
                        *id==n(a,"value") && *account==owner).context(unavailable)?;
                    Action::Move{folder:folder.clone(),kind:kind.clone()}
                }
                "forward"=>Action::Forward{value:s(a,"value").to_string()},
                "category"|"set_category"=>Action::Category{value:s(a,"value").to_string()},
                "archive"=>Action::Archive,"delete"|"trash"=>Action::Trash,"star"=>Action::Star,
                "unstar"=>Action::Unstar,"mark_read"=>Action::MarkRead,"mark_unread"=>Action::MarkUnread,
                _=>bail!(INVALID),
            });
        }
        let rule=Self{name:s(r,"name").to_owned(),mailbox,enabled:on(&r["enabled"]),
            stop:on(&r["stop"]),match_all:on(&r["match_all"]),actions,
            conditions:serde_json::from_value(r["conditions"].clone()).context(INVALID)?,
            exceptions:serde_json::from_value(r["exceptions"].clone()).context(INVALID)?};
        rule.check()?;
        Ok(rule)
    }
}

// Preview uses the portable form only. The client never supplies the translated IDs.
fn plan(db:&Connection,set:&RuleSet,bytes:&[u8])->Result<(Value,Vec<Option<Value>>)> {
    let targets=Targets::load(db)?;
    let existing=rules::list(db)?;
    // Existing names are protected. Within a file, two separate rules can share
    // a name and still have different actions, order or stop semantics.
    let names:HashSet<_>=existing.iter().map(|r|(n(r,"owner"),s(r,"name").trim().to_lowercase())).collect();
    let mut preview=vec![];
    let mut ready=vec![];
    for r in &set.rules {
        r.check()?;
        let owner=one(targets.accounts.iter().filter(|(_,key)|key==&r.mailbox.to_lowercase()).map(|v|v.0));
        let mut issue=if owner.is_none() {"mailbox"} else {""};
        let mut actions=vec![];
        if let Some(owner)=owner {
            for action in &r.actions {
                match action {
                    Action::Move{folder,kind}=>{
                        let id=one(targets.folders.iter().filter(|(_,o,p,k)|*o==owner && p==folder && k==kind).map(|v|v.0));
                        if let Some(id)=id { actions.push(json!({"type":"move","value":id})); }
                        else {issue="folder";break;}
                    }
                    _=>actions.push(serde_json::to_value(action)?),
                }
            }
            if issue.is_empty() && names.contains(&(owner,r.name.trim().to_lowercase())) {issue="duplicate";}
        }
        let mut row=json!({"name":r.name,"owner":owner,"enabled":r.enabled,"match_all":r.match_all,
            "stop":r.stop,"conditions":r.conditions,"exceptions":r.exceptions,"actions":actions});
        if issue.is_empty() {
            rules::prepare(db,&mut row)?;
        }
        ready.push(issue.is_empty().then_some(row));
        preview.push(json!({"rule":r,"issue":issue}));
    }
    let stamp=mime::digest(&serde_json::to_vec(&(mime::digest(bytes),&existing,&ready))?);
    Ok((json!({"entries":preview,"stamp":stamp}),ready))
}

pub(crate) fn run(db:&mut Connection,cmd:&str,a:&Value)->Result<Value>{
    let path=Path::new(s(a,"path"));
    ensure!(path.is_absolute() && path.extension().is_some_and(|e|e.eq_ignore_ascii_case("sionirules")),
        "Bitte eine Datei mit der Endung .sionirules wählen.");
    if cmd=="ruleFileExport" {
        let tx=db.transaction()?;
        let targets=Targets::load(&tx)?;
        let data=rules::list(&tx)?.iter().map(|r|Rule::from_database(r,&targets)).collect::<Result<Vec<_>>>()?;
        ensure!(!data.is_empty(),"Es gibt keine Regeln zum Exportieren.");
        let count=data.len();
        let value=serde_json::to_value(RuleSet{format:FORMAT.to_owned(),version:1,rules:data})?;
        tx.commit()?;
        ensure!(serde_json::to_vec_pretty(&value)?.len()<=LIMIT as usize,INVALID);
        profile::write_json(path,&value)?;
        return Ok(json!({"count":count}));
    }
    ensure!(matches!(cmd,"ruleFilePreview"|"ruleFileImport"),INVALID);
    let mut bytes=Vec::new();
    let file=File::open(path)?;
    ensure!(file.metadata()?.is_file(),INVALID);
    file.take(LIMIT+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len()<=LIMIT as usize,INVALID);
    let set:RuleSet=serde_json::from_slice(&bytes).context(INVALID)?;
    ensure!(set.format==FORMAT && set.version==1 && !set.rules.is_empty(),INVALID);
    let apply=cmd=="ruleFileImport";
    let tx=db.transaction_with_behavior(if apply{TransactionBehavior::Immediate}else{TransactionBehavior::Deferred})?;
    let (review,mut ready)=plan(&tx,&set,&bytes)?;
    if !apply {return Ok(review);}
    ensure!(a["stamp"]==review["stamp"] && a["confirmed"]==true,STALE);
    let indices=a["selected"].as_array().context(INVALID)?;
    ensure!(!indices.is_empty(),INVALID);
    let mut selected=vec![false;ready.len()];
    for index in indices {
        let i=usize::try_from(index.as_u64().context(INVALID)?)?;
        ensure!(ready.get(i).is_some_and(Option::is_some) && !selected[i],INVALID);
        selected[i]=true;
    }
    let mut active=0;
    for (i,row) in ready.iter_mut().enumerate() {
        if !selected[i] {continue;}
        let row=row.as_mut().context(INVALID)?;
        let enabled=on(&row["enabled"]) && a["activate"]==true &&
            (!crate::rule_forward::has_action(row) || a["activateForwards"]==true);
        row["enabled"]=enabled.into();
        organizer::save(&tx,"rules",row)?;
        if enabled {active+=1;}
    }
    tx.commit()?;
    Ok(json!({"count":indices.len(),"active":active}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{folder,Store};

    #[test]
    fn rules_remap_targets_preserve_order_and_require_forwarding_consent()->Result<()> {
        let dir=tempfile::tempdir()?;
        let mut db=Store::open(dir.path())?.db()?;
        db.execute("INSERT INTO accounts(id,email,username) VALUES(11,'Test@demo.example','keep-private')",[])?;
        let dest=folder(&db,Some(11),"Familie","custom",None)?;
        organizer::save(&db,"rules",&json!({"name":"Ablage","enabled":true,"owner":11,
            "conditions":[{"field":"subject","operator":"contains","value":"Test"},{"field":"unread","operator":"is","value":true}],
            "exceptions":[{"field":"sender","operator":"equals","value":"no@demo.example"}],"match_all":false,"stop":true,
            "actions":[{"type":"move_to","value":dest},{"type":"star"},{"type":"category","value":"Familie"}]}))?;
        organizer::save(&db,"rules",&json!({"name":"Kopie","owner":11,"enabled":true,
            "conditions":[{"field":"all","value":"1"}],"actions":[{"type":"forward","value":"other@example.test"}]}))?;
        let path=dir.path().join("QA.sionirules");
        let mut args=json!({"path":path});
        assert_eq!(run(&mut db,"ruleFileExport",&args)?["count"],2);
        let text=std::fs::read_to_string(&path)?;
        assert!(!text.contains("keep-private") && !text.contains("\"owner\""));
        let duplicate=run(&mut db,"ruleFilePreview",&args)?;
        assert_eq!(duplicate["entries"][0]["issue"],"duplicate");
        db.execute("DELETE FROM rules",[])?;
        db.execute("DELETE FROM accounts WHERE id=11",[])?;
        assert_eq!(run(&mut db,"ruleFilePreview",&args)?["entries"][0]["issue"],"mailbox");
        db.execute("INSERT INTO accounts(id,email) VALUES(22,'test@demo.example')",[])?;
        assert_eq!(run(&mut db,"ruleFilePreview",&args)?["entries"][0]["issue"],"folder");
        let new_dest=folder(&db,Some(22),"Familie","custom",None)?;
        assert_ne!(dest,new_dest);
        let preview=run(&mut db,"ruleFilePreview",&args)?;
        args=json!({"path":path,"stamp":preview["stamp"],"activate":true,"selected":[1,0]});
        assert!(run(&mut db,"ruleFileImport",&args).is_err());
        assert!(rules::list(&db)?.is_empty());
        args["confirmed"]=true.into();
        let result=run(&mut db,"ruleFileImport",&args)?;
        assert_eq!(result,json!({"count":2,"active":1}));
        let saved=rules::list(&db)?;
        assert_eq!(saved[0]["name"],"Ablage");
        assert_eq!(saved[0]["owner"],22);
        assert_eq!(saved[0]["actions"][0]["value"],new_dest);
        assert_eq!(saved[0]["exceptions"][0]["value"],"no@demo.example");
        assert!(on(&saved[0]["stop"]) && !on(&saved[0]["match_all"]) && !on(&saved[1]["enabled"]));
        assert!(run(&mut db,"ruleFileImport",&args).is_err());
        db.execute("DELETE FROM rules",[])?;
        args["selected"]=json!([1]);
        args["activateForwards"]=true.into();
        args["stamp"]=run(&mut db,"ruleFilePreview",&args)?["stamp"].clone();
        assert_eq!(run(&mut db,"ruleFileImport",&args)?["active"],1);
        assert_eq!(rules::list(&db)?.len(),1);
        Ok(())
    }

    #[test]
    fn separate_rules_with_the_same_title_survive_an_empty_profile_roundtrip()->Result<()> {
        let dir=tempfile::tempdir()?;
        let mut db=Store::open(dir.path())?.db()?;
        for action in ["star","mark_unread"] {
            organizer::save(&db,"rules",&json!({"name":"Projekt","owner":0,"enabled":false,
                "conditions":[{"field":"subject","operator":"contains","value":"Info"}],
                "actions":[{"type":action}]}))?;
        }
        let mut args=json!({"path":dir.path().join("Projekt.sionirules")});
        run(&mut db,"ruleFileExport",&args)?;
        db.execute("DELETE FROM rules",[])?;
        args["stamp"]=run(&mut db,"ruleFilePreview",&args)?["stamp"].clone();
        args["selected"]=json!([0,1]);
        args["confirmed"]=true.into();
        args["activate"]=true.into();
        let result=run(&mut db,"ruleFileImport",&args)?;
        assert_eq!(result,json!({"count":2,"active":0}));
        let restored=rules::list(&db)?;
        assert_eq!(restored[0]["actions"][0]["type"],"star");
        assert_eq!(restored[1]["actions"][0]["type"],"mark_unread");
        Ok(())
    }

    #[test]
    fn malformed_changed_and_unconfirmed_rule_files_never_replace_local_rules()->Result<()> {
        let dir=tempfile::tempdir()?;
        let mut db=Store::open(dir.path())?.db()?;
        let path=dir.path().join("Import.sionirules");
        let mut args=json!({"path":path,"selected":[0],"confirmed":true});
        let mut data=json!({"format":FORMAT,"version":1,"rules":[{"name":"Kunden","mailbox":"*",
            "enabled":true,"match_all":true,"stop":false,"exceptions":[],
            "conditions":[{"field":"subject","operator":"contains","value":"Angebot"}],
            "actions":[{"type":"archive"}]}]});
        profile::write_json(&path,&data)?;
        args["stamp"]=run(&mut db,"ruleFilePreview",&args)?["stamp"].clone();
        data["rules"][0]["actions"][0]["type"]="trash".into();
        profile::write_json(&path,&data)?;
        assert!(run(&mut db,"ruleFileImport",&args).is_err());
        data["rules"][0]["actions"][0]["type"]="unrecognized".into();
        profile::write_json(&path,&data)?;
        assert!(run(&mut db,"ruleFilePreview",&args).is_err());
        data["rules"][0]["actions"][0]=json!({"type":"move","value":7});
        profile::write_json(&path,&data)?;
        assert!(run(&mut db,"ruleFilePreview",&args).is_err());
        data["rules"][0]["actions"][0]=json!({"type":"mark_unread"});
        data["rules"][0]["id"]=1.into();
        profile::write_json(&path,&data)?;
        assert!(run(&mut db,"ruleFilePreview",&args).is_err());
        assert!(rules::list(&db)?.is_empty());
        Ok(())
    }
}
