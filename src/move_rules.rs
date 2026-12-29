use crate::{organizer, rules, store::{self,n,on,rows,s}};
use anyhow::{ensure,Context,Result};
use rusqlite::{params,Connection,TransactionBehavior};
use serde_json::{json,Value};
use std::collections::HashSet;

fn selected(db:&Connection, args:&Value)->Result<Vec<Value>> {
    let ids:Vec<i64>=serde_json::from_value(args["ids"].clone())?;
    let distinct:HashSet<_>=ids.iter().copied().collect();
    ensure!(!distinct.is_empty(),"Bitte mindestens eine Mail auswählen.");
    let mail=rows(db,"SELECT m.id,coalesce(m.account_id,0) owner,m.folder_id,m.sender_key,m.subject,m.uid
        FROM mail_sender_keys m WHERE m.id IN (SELECT value FROM json_each(?))
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) ORDER BY m.id",
        [json!(ids).to_string()])?;
    ensure!(distinct.len()==mail.len(),"Die Auswahl hat sich geändert. Bitte die Nachrichten erneut auswählen.");
    Ok(mail)
}
pub fn seed(db:&Connection,args:&Value)->Result<Value>{
    let mail=selected(db,args)?;
    let owner=n(&mail[0],"owner");
    let mut senders:Vec<_>=mail.iter().map(|m|s(m,"sender_key")).filter(|a|store::valid_email(a)).collect();
    senders.sort_unstable();senders.dedup();
    Ok(json!({"sameOwner":mail.iter().all(|m|n(m,"owner")==owner),"owner":owner,"senders":senders,
        "recent":rows(db,"SELECT r.folder FROM filing_recent r JOIN folders f ON f.id=r.folder WHERE coalesce(f.account_id,0)=? AND f.trash_root IS NULL ORDER BY r.used DESC LIMIT 5",[owner])?,
        "subject":s(&mail[0],"subject"),"source":n(&mail[0],"folder_id"),"sameFolder":mail.iter().all(|m|m["folder_id"]==mail[0]["folder_id"])}))
}
struct Plan {rule:Value, selected:Vec<Value>, other:Vec<i64>, folder:i64}
fn plan(db:&Connection,args:&Value,approved:Option<&HashSet<i64>>)->Result<Plan>{
    let selected=selected(db,args)?;
    let owner=n(&selected[0],"owner");
    ensure!(selected.iter().all(|m|n(m,"owner")==owner),"Bitte Mails aus demselben Postfach auswählen.");
    let folder=n(args,"folder");
    let target=store::one(db,"SELECT name FROM folders WHERE id=? AND coalesce(account_id,0)=?
        AND kind IN ('custom','inbox','archive') AND trash_root IS NULL",params![folder,owner])
        .context("Bitte einen Zielordner im selben Postfach wählen.")?;
    let value=s(args,"value").trim();
    ensure!(!value.is_empty(),"Bitte einen Suchtext für die Regel eingeben.");
    let (field,op,needle)=if s(args,"field")=="sender" {
        let addr=value.to_lowercase();
        ensure!(store::valid_email(&addr) && selected.iter().any(|m|s(m,"sender_key")==addr),"Wähle eine Absenderadresse aus der Auswahl.");
        ("sender_key","equals",addr)
    } else {
        ensure!(s(args,"field")=="subject","Unbekannte Regelbedingung.");
        ("subject","contains",value.to_owned())
    };
    let rule=json!({"name":format!("{} → {}",needle,s(&target,"name")),"enabled":true,"match_all":true,"owner":owner,
        "conditions":[{"field":field,"operator":op,"value":needle}],"actions":[{"type":"move","value":folder}],"exceptions":[]});
    let mut other=Vec::new();
    if !approved.is_some_and(HashSet::is_empty){
        let predicate=if field=="sender_key" {" AND m.sender_key=?4"}else{""};
        let scope=if on(&args["allFolders"]){""}else{" AND f.kind IN ('inbox','archive','custom') AND f.trash_root IS NULL"};
        let sql=format!("SELECT m.id,m.subject FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id
            WHERE coalesce(m.account_id,0)=?1 AND m.folder_id<>?2 AND m.id NOT IN (SELECT value FROM json_each(?3))
            {scope} AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id){predicate} ORDER BY m.id");
        let mut q=db.prepare(&sql)?;
        let ids=args["ids"].to_string();
        let mut r=if field=="sender_key"{q.query(params![owner,folder,ids,needle])?}else{q.query(params![owner,folder,ids])?};
        let term=needle.to_lowercase();
        while let Some(row)=r.next()? {
            let id=row.get::<_,i64>(0)?;
            if approved.is_some_and(|allowed|!allowed.contains(&id)){continue;}
            if field=="sender_key" || row.get::<_,String>(1)?.to_lowercase().contains(&term){other.push(id);}
        }
    }
    Ok(Plan{rule,selected,other,folder})
}
pub fn preview(db:&Connection,args:&Value)->Result<Value>{
    let tx=db.unchecked_transaction()?;
    let plan=plan(&tx,args,None)?;
    Ok(json!({"ids":plan.other}))
}
pub fn apply(db:&mut Connection,args:&Value)->Result<Value>{
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let approved:HashSet<i64>=serde_json::from_value(args["reviewed"].clone())?;
    let plan=plan(&tx,args,Some(&approved))?;
    let found=rules::list(&tx)?.into_iter().find(|r|on(&r["enabled"]) && !on(&r["unavailable"])
        && r["owner"]==plan.rule["owner"] && r["conditions"]==plan.rule["conditions"] && r["actions"]==plan.rule["actions"]
        && r["exceptions"].as_array().is_some_and(Vec::is_empty));
    let created=found.is_none();
    let rule_id=match found {Some(r)=>n(&r,"id"),None=>organizer::save(&tx,"rules",&plan.rule)?};
    let snapshot=if created {Some(store::one(&tx,"SELECT * FROM rules WHERE id=?",[rule_id])?)}else{None};
    let mut ids=plan.other;
    ids.extend(plan.selected.iter().map(|m|n(m,"id")));
    let mut result=record(&tx,&ids,plan.folder,snapshot.as_ref(),Some(rule_id))?;
    result["rule"]=rule_id.into();
    tx.commit()?;
    Ok(result)
}

#[derive(Clone, Copy)]
enum Destination { Folder(i64), Trash }

fn record(db:&Connection,ids:&[i64],folder:i64,rule:Option<&Value>,rule_id:Option<i64>)->Result<Value>{
    let target=crate::import_sync::logical_folder(db,folder)?;
    let available:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND trash_root IS NULL)",[target],|r|r.get(0))?;
    ensure!(available,"Dieser Zielordner ist nicht mehr verfügbar.");
    record_moves(db,ids.iter().map(|&id|(id,Destination::Folder(target))),Some(target),rule,rule_id)
}

pub(crate) fn trash(db:&Connection,ids:&[i64])->Result<Value>{
    record_moves(db,ids.iter().map(|&id|(id,Destination::Trash)),None,None,None)
}

pub(crate) fn restore_folders(db:&Connection,items:&[(i64,i64)])->Result<Value>{
    record_moves(db,items.iter().map(|&(id,folder)|(id,Destination::Folder(folder))),None,None,None)
}

fn record_moves(db:&Connection,items:impl Iterator<Item=(i64,Destination)>,recent:Option<i64>,
    rule:Option<&Value>,rule_id:Option<i64>)->Result<Value>{
    let token=uuid::Uuid::new_v4().to_string();
    db.execute("INSERT INTO filing_batches(token,created,rule_snapshot) VALUES(?,unixepoch(),?)",
        params![token,rule.map(Value::to_string)])?;
    let mut before=db.prepare_cached("SELECT folder_id,filing_revision,coalesce(a.wake,0)
        FROM messages m LEFT JOIN mail_attention a ON a.message_id=m.id WHERE m.id=?")?;
    let mut receipt=db.prepare_cached("INSERT INTO filing_entries(token,message,source,target,prior_revision,revision,wake,source_trash_root)
        SELECT ?1,id,?2,folder_id,?3,filing_revision,?4,(SELECT trash_root FROM folders WHERE id=?2) FROM messages WHERE id=?5 AND folder_id<>?2")?;
    let mut changed=Vec::new();
    for (id,dest) in items {
        let (source,revision,wake):(i64,i64,i64)=before.query_row([id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
        match dest {
            Destination::Folder(target) if target==source => continue,
            Destination::Folder(target) => store::action(db,id,"move",&json!(target))?,
            Destination::Trash => store::action(db,id,"trash",&Value::Null)?,
        }
        if receipt.execute(params![token,source,revision,wake,id])?!=0 {
            if let Some(rule)=rule_id {rules::record_move(db,id,source,rule)?;}
            changed.push(id);
        }
    }
    if changed.is_empty() && rule.is_none() {
        db.execute("DELETE FROM filing_batches WHERE token=?",[&token])?;
        return Ok(json!({"token":null,"ids":[],"queued":false}));
    }
    if let Some(target)=recent.filter(|_|!changed.is_empty()){
        db.execute("INSERT INTO filing_recent(folder,used) SELECT ?,coalesce(max(used),0)+1 FROM filing_recent WHERE true
            ON CONFLICT(folder) DO UPDATE SET used=excluded.used",[target])?;
    }
    db.execute("DELETE FROM filing_batches WHERE rowid NOT IN(SELECT rowid FROM filing_batches ORDER BY rowid DESC LIMIT 20)",[])?;
    let queued:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations o JOIN filing_entries e ON e.message=o.message_id
        WHERE e.token=? AND o.operation='move')",[&token],|r|r.get(0))?;
    Ok(json!({"token":token,"ids":changed,"queued":queued}))
}

pub fn file(db:&mut Connection,args:&Value)->Result<Value>{
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids=selected(&tx,args)?.iter().map(|m|n(m,"id")).collect::<Vec<_>>();
    let result=record(&tx,&ids,n(args,"folder"),None,None)?;
    tx.commit()?;
    Ok(result)
}

pub fn undo(db:&mut Connection,args:&Value)->Result<Value>{
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let token=s(args,"token");
    let batch=store::one(&tx,"SELECT rule_snapshot FROM filing_batches WHERE token=?",[token])
        .context("Diese Ablage kann nicht erneut zurückgenommen werden.")?;
    let entries=rows(&tx,"SELECT e.message,e.source,e.target,e.revision,coalesce(e.prior_revision,e.revision-1) prior,e.wake,m.folder_id,m.filing_revision,f.trash_root,e.source_trash_root,f.account_id IS m.account_id same_owner,
        EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) scheduled
        FROM filing_entries e JOIN messages m ON m.id=e.message LEFT JOIN folders f ON f.id=e.source WHERE e.token=?",[token])?;
    let mut changed=Vec::new();
    for e in &entries {
        if e["source"].is_null() || !on(&e["same_owner"]) || e["trash_root"]!=e["source_trash_root"] || on(&e["scheduled"]) ||
            e["target"]!=e["folder_id"] || e["revision"]!=e["filing_revision"] {continue;}
        let id=n(e,"message");
        store::action(&tx,id,"move",&e["source"])?;
        // Reconnect only the preceding receipt for this exact physical move.
        tx.execute("UPDATE filing_entries SET prior_revision=coalesce(prior_revision,revision-1),
            revision=(SELECT filing_revision FROM messages WHERE id=?1)
            WHERE message=?1 AND target=(SELECT folder_id FROM messages WHERE id=?1) AND revision=?2 AND token<>?3",
            params![id,n(e,"prior"),token])?;
        if n(e,"wake")>chrono::Utc::now().timestamp(){
            tx.execute("UPDATE mail_attention SET wake=? WHERE message_id=? AND wake=0",params![n(e,"wake"),id])?;
        }
        changed.push(id);
    }
    if let Some(raw)=batch["rule_snapshot"].as_str(){
        let expected:Value=serde_json::from_str(raw)?;
        if rows(&tx,"SELECT * FROM rules WHERE id=?",[n(&expected,"id")])?.first()==Some(&expected){
            tx.execute("DELETE FROM rules WHERE id=?",[n(&expected,"id")])?;
        }
    }
    tx.execute("DELETE FROM filing_batches WHERE token=?",[token])?;
    let queued:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE operation='move'
        AND message_id IN(SELECT value FROM json_each(?)))",[json!(changed).to_string()],|r|r.get(0))?;
    tx.commit()?;
    Ok(json!({"ids":changed,"queued":queued,"skipped":entries.len()-changed.len()}))
}
