// Daily mail actions. Tokens, credentials and provider URLs never enter the webview.
use crate::{store::{self, n, s, rows, one, Store},work_graph};
use anyhow::{bail,ensure,Context,Result};
use rusqlite::{Connection,params,OptionalExtension};
use serde_json::{json,Value};
use std::sync::atomic::AtomicBool;

const CHANGED:&str="Die Auswahl hat sich inzwischen geändert.";
const BAD:&str="Ungültige Auswahl.";

fn people(db:&Connection)->Result<Vec<Value>>{
    let mut list=Vec::new();
    for mut item in rows(db,"SELECT name,email,contact_details,raw_vcard FROM contacts ORDER BY id",[])? {
        crate::contact_details::expand(&mut item);
        let mut emails=crate::contact_details::addresses(&item);
        emails.push(s(&item,"email").to_owned());
        for addr in emails {
            let addr=addr.trim().to_lowercase();
            if store::valid_email(&addr){list.push(json!([item["name"],addr]));}
        }
    }
    Ok(list)
}

pub fn command(store:&Store,db:&mut Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let id=n(a,"id");
    match s(a,"op"){
        op if op.starts_with("pst")=>crate::pst134::run(store,db,a,c),
        "counters"=> {
            let mut out=json!({});
            for key in ["all","unread","starred"] {
                let v=&a["scopes"][key];
                if v.is_object(){out[key]=store::counter134(db,v)?.into();}
            }
            Ok(out)
        }
        "prefs"=>{
            let p=&a["prefs"];
            ensure!(p.is_object()&&matches!(s(p,"density"),"normal"|"compact"|"roomy")
              && (10..=20).contains(&n(p,"font"))&&p["alerts"].is_boolean()&&p["dict"].is_string(),BAD);
            store::set(db,"daily132",&json!({"density":p["density"],"font":p["font"],"alerts":p["alerts"],"dict":p["dict"]}))?;
            Ok(Value::Null)
        }
        "people"=>Ok(people(db)?.into()),
        "spam"=>{
            let sql=format!("SELECT coalesce(m.account_id,0) account,count(*) total,sum(m.unread) unread FROM messages m JOIN folders f ON m.folder_id=f.id WHERE f.kind='junk' AND {} AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) GROUP BY m.account_id",store::ACTIVE_JUNK);
            let mut list=vec![];
            if store::setting(db,"daily132",json!({}))?["alerts"]==true{
                let known=people(db)?.into_iter().map(|v|v[1].as_str().unwrap_or("").to_string()).collect::<std::collections::HashSet<_>>();
                let sql=format!("SELECT m.id,m.sender_key FROM mail_sender_keys m JOIN folders f ON m.folder_id=f.id WHERE f.kind='junk' AND {} AND m.unread=1 ORDER BY m.id DESC",store::ACTIVE_JUNK);
                for row in rows(db,&sql,[])?{if known.contains(&s(&row,"sender_key").to_lowercase()){list.push(n(&row,"id"));}}
            }
            let undo=db.query_row("SELECT json_extract(payload,'$.token') FROM last_correction132 WHERE stamp>=unixepoch()-86400",[],|r|r.get::<_,String>(0)).optional()?;
            Ok(json!({"counts":rows(db,&sql,[])?, "contacts":list, "undo":undo}))
        }
        "undo"=>undo(db,s(a,"token")),
        "coverage"=>Ok(rows(db,"SELECT a.id,a.email,count(m.id) AS total,sum(CASE WHEN m.body_state='headers' THEN 1 ELSE 0 END) AS missing,sum(CASE WHEN m.body_state NOT IN ('full','headers') THEN 1 ELSE 0 END) AS blocked,count(p.id) AS kept FROM accounts a LEFT JOIN messages m ON m.account_id=a.id LEFT JOIN offline_pins132 p ON p.id=m.id GROUP BY a.id ORDER BY a.id",[])?.into()),
        "keep"=>{
            if a["keep"]==false{db.execute("DELETE FROM offline_pins132 WHERE id=?",[id])?;return Ok(Value::Null)}
            ensure!(a["keep"]==true&&id>0,BAD);
            crate::network::body(store,id,c)?;
            let tx=db.transaction()?;
            let m=one(&tx,"SELECT raw_path,size FROM messages WHERE id=? AND body_state='full'",[id])?;
            let valid=|path:&str,group:&str,size:i64|->bool{
                store.local_file(path,group).and_then(|f|Ok(f.metadata()?)).is_ok_and(|f|f.is_file()&&f.len() as i64==size)
            };
            ensure!(valid(s(&m,"raw_path"),"raw",n(&m,"size")),"Die Originalmail ist lokal unvollständig.");
            for r in rows(&tx,"SELECT path,size FROM attachments WHERE message_id=?",[id])?{
                ensure!(valid(s(&r,"path"),"attachments",n(&r,"size")),"Mindestens ein Anhang ist lokal unvollständig.");
            }
            tx.execute("INSERT OR IGNORE INTO offline_pins132(id) VALUES(?)",[id])?;
            tx.commit()?;Ok(Value::Null)
        }
        _=>bail!(BAD)
    }
}

// Snapshot only the corrected messages and the corresponding training records.
// Do not replay an old inverse over a more recent change.
const TRAIN:&[(&str,&str,&str)]=&[
    ("learned_patterns","source","seq,source,spam,pattern"),
    ("learned_phrases","source","phrase,source"),
    ("campaign_samples","message","message,pattern"),
    ("campaign_phrases","message","message,phrase"),
    ("pending_spam_training","message","message,spam"),
    ("mail_screening","message","message,flags,complete,inbound,server_mark,reviewed,filed,engine,retry_at"),
];
fn state(db:&Connection,ids:&str)->Result<Value>{
    let mut data=json!({});
    data["items"]=rows(db,"SELECT m.id,m.account_id,m.folder_id,m.source_key,coalesce(x.wake,0) wake FROM messages m LEFT JOIN mail_attention x ON x.message_id=m.id WHERE m.id IN (SELECT value FROM json_each(?)) ORDER BY m.id",[ids])?.into();
    data["model"]=store::setting(db,"spam_model",Value::Null)?;
    for (table,key,cols) in TRAIN{
        data[*table]=rows(db,&format!("SELECT {cols} FROM {table} WHERE {key} IN (SELECT value FROM json_each(?)) ORDER BY 1,2"),[ids])?.into();
    }
    let mut keys=std::collections::BTreeSet::new();
    for x in rows(db,"SELECT DISTINCT sender_key FROM mail_sender_keys WHERE id IN (SELECT value FROM json_each(?))",[ids])?{
        if let Some((source,legacy))=crate::safe_senders::rule_keys(s(&x,"sender_key")){keys.insert(source);keys.insert(legacy);}
    }
    data["keys"]=json!(keys);
    let list=data["keys"].to_string();
    data["local"]=rows(db,"SELECT owner,address,blocked FROM spam_senders WHERE address IN (SELECT value FROM json_each(?)) ORDER BY owner,address",[&list])?.into();
    data["rules"]=rows(db,"SELECT source,blocked FROM global_sender_rules WHERE kind='address' AND source IN(SELECT value FROM json_each(?)) ORDER BY source",[&list])?.into();
    Ok(data)
}
fn fingerprint(v:&Value)->String{crate::mime::digest(v.to_string().as_bytes())}
pub fn before(db:&Connection,ids:&[i64])->Result<Value>{state(db,&json!(ids).to_string())}
pub fn after(db:&Connection,ids:&[i64],prior:Value)->Result<String>{
    let token=uuid::Uuid::new_v4().to_string();
    let ids=json!(ids);
    let next=state(db,&ids.to_string())?;
    db.execute("INSERT OR REPLACE INTO last_correction132 VALUES(1,unixepoch(),?)",[json!({"token":token,"ids":ids,"before":prior,"check":fingerprint(&next)}).to_string()])?;
    Ok(token)
}
fn undo(db:&mut Connection,token:&str)->Result<Value>{
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let saved:Value=serde_json::from_str(&tx.query_row("SELECT payload FROM last_correction132 WHERE stamp>=unixepoch()-86400",[],|r|r.get::<_,String>(0)).optional()?.context(CHANGED)?)?;
    let ids=saved["ids"].to_string();
    ensure!(!token.is_empty()&&s(&saved,"token")==token&&fingerprint(&state(&tx,&ids)?)==s(&saved,"check"),CHANGED);
    let data=&saved["before"];
    let mut moved=Vec::new();
    for row in data["items"].as_array().context(CHANGED)?{
        let id=n(row,"id");
        ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND trash_root IS NULL)",[n(row,"folder_id")],|r|r.get::<_,bool>(0))?,CHANGED);
        store::action(&tx,id,"move",&row["folder_id"])?;
        tx.execute("UPDATE mail_attention SET wake=? WHERE message_id=?",params![n(row,"wake"),id])?;
        moved.push(id);
    }
    for (table,key,cols) in TRAIN{
        tx.execute(&format!("DELETE FROM {table} WHERE {key} IN (SELECT value FROM json_each(?))"),[&ids])?;
        let values=cols.split(',').map(|col|format!("json_extract(value,'$.{col}')")).collect::<Vec<_>>().join(",");
        tx.execute(&format!("INSERT INTO {table}({cols}) SELECT {values} FROM json_each(?)"),[data[*table].to_string()])?;
    }
    if data["model"].is_null(){tx.execute("DELETE FROM settings WHERE key='spam_model'",[])?;}else{store::set(&tx,"spam_model",&data["model"])?;}
    let list=data["keys"].to_string();
    tx.execute("DELETE FROM spam_senders WHERE address IN (SELECT value FROM json_each(?))",[&list])?;
    for r in data["local"].as_array().context(CHANGED)?{
        tx.execute("INSERT INTO spam_senders(owner,address,blocked) VALUES(?,?,?)",params![n(r,"owner"),s(r,"address"),n(r,"blocked")])?;
    }
    tx.execute("DELETE FROM global_sender_rules WHERE kind='address' AND source IN(SELECT value FROM json_each(?))",[&list])?;
    for rule in data["rules"].as_array().context(CHANGED)?{
        tx.execute("INSERT INTO global_sender_rules VALUES('address',?,?)",params![s(rule,"source"),n(rule,"blocked")])?;
    }
    tx.execute("DELETE FROM last_correction132",[])?;
    let queued=tx.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE operation='move' AND message_id IN (SELECT value FROM json_each(?)))",[&ids],|r|r.get::<_,bool>(0))?;
    tx.commit()?;
    Ok(json!({"ids":moved,"count":moved.len(),"queued":queued}))
}

fn html(raw:&str)->String{
    raw.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;").replace('\n',"<br/>")
}
fn page(v:&Value)->String{
    format!("<!DOCTYPE html><html><head><title>{}</title></head><body><p>{}</p></body></html>",html(s(v,"title")),html(s(v,"text")))
}
pub(crate) fn preview(db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    let account=n(a,"account");
    let recipient=one(db,"SELECT email FROM accounts WHERE id=? AND enabled=1",[account])?;
    let op=s(a,"kind");
    let mut v=if op=="event"{
        let e=one(db,"SELECT title,start,end,location,description,coalesce((SELECT content FROM meeting_minutes WHERE event=e.id),'') minutes FROM events e WHERE id=?",[id])?;
        let members=rows(db,"SELECT address FROM meeting_members WHERE event=? ORDER BY address",[id])?;
        let people=members.iter().map(|m|s(m,"address")).collect::<Vec<_>>().join(", ");
        let mut text=format!("{} – {}\n{}\n{}\n\n{}",s(&e,"start"),s(&e,"end"),s(&e,"location"),people,s(&e,"description"));
        if !s(&e,"minutes").is_empty(){text.push_str("\n\n");text.push_str(s(&e,"minutes"));}
        json!({"title":e["title"],"text":text})
    }else{
        let m=one(db,"SELECT account_id,subject,message_id,sender,date,body_state,CASE WHEN ?2='mail' THEN body_text ELSE '' END AS content FROM messages WHERE id=?1",params![id,op])?;
        if op=="mail"{
            ensure!(s(&m,"body_state")=="full"&&!s(&m,"content").trim().is_empty(),"Zum Export bitte zuerst den vollständigen Nachrichtentext laden.");
        }else{
            ensure!(matches!(op,"junk"|"phish")&&n(&m,"account_id")==account&&crate::mime::valid_message_id(s(&m,"message_id")),BAD);
        }
        json!({"title":m["subject"],"sender":m["sender"],"message_id":m["message_id"],"text":format!("{}\n{}\n\n{}",s(&m,"sender"),s(&m,"date"),s(&m,"content"))})
    };
    v["destination"]=recipient["email"].clone();
    v["kind"]=op.into();v["id"]=id.into();v["account"]=account.into();
    v["revision"]=fingerprint(&v).into();
    Ok(v)
}
fn report_path(cloud:&Value,v:&Value)->Result<String>{
    let exact="Keine eindeutige Nachricht im Microsoft-Postfach gefunden.";
    let matches=cloud["value"].as_array().context(exact)?;
    ensure!(matches.len()==1&&cloud["@odata.nextLink"].is_null(),exact);
    let entry=&matches[0];let id=s(entry,"id");
    ensure!(entry["isDraft"]==false&&entry["internetMessageId"]==v["message_id"]&&entry["subject"]==v["title"]
        &&!s(v,"sender").is_empty()&&s(&entry["from"]["emailAddress"],"address").eq_ignore_ascii_case(s(v,"sender"))
        &&!id.is_empty()&&id.bytes().all(|b|b.is_ascii_alphanumeric()||b"+/_=-".contains(&b)),exact);
    Ok(format!("me/messages/{}/reportMessage",url::form_urlencoded::byte_serialize(id.as_bytes()).collect::<String>()))
}
pub fn publish(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let mut v=preview(db,a)?;let rich=if s(a,"kind")=="mail"&&a["rich"]==true{Some(crate::note134::prepare(store,db,n(a,"id"),&mut v)?)}else{None};
    if a["preview"]==true{return Ok(v);}
    ensure!(a["confirmed"]==true&&a["revision"]==v["revision"],CHANGED);
    let op=s(a,"kind");
    let send=|feature:&str,method:&str,path:&str,body:&Value|work_graph::request(store,a,c,feature,method,path,body);
    if matches!(op,"mail"|"event"){
        let r=send("notes132","POST","me/onenote/pages",&rich.unwrap_or_else(||Value::String(page(&v))))?;
        ensure!(!s(&r,"id").is_empty(),"Keine eindeutige Serverantwort.");
    }else{
        let filter=format!("internetMessageId eq '{}'",s(&v,"message_id").replace('\'',"''"));
        let query=url::form_urlencoded::Serializer::new(String::new()).append_pair("$filter",&filter)
           .append_pair("$select","id,subject,internetMessageId,from,isDraft").append_pair("$top","2").finish().replace('+',"%20");
        let matches=send("report132","GET",&format!("me/messages?{query}"),&Value::Null)?;
        let path=report_path(&matches,&v)?;
        ensure!(preview(db,a)?==v,CHANGED);
        let r=send("report132","POST",&path,&json!({"ReportAction":op,"IsMessageMoveRequested":false}))?;
        ensure!(!s(&r,"id").is_empty(),"Keine eindeutige Serverantwort.");
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn note_text_only(){
        let text=page(&json!({"title":"<x>&","text":"<img src=x>\na & b"}));
        assert!(text.contains("&lt;x&gt;&amp;")&&text.contains("<br/>")&&!text.contains("<img"));
    }
    #[test]fn report_identity()->Result<()>{
        let v=json!({"title":"Test","sender":"a@example.test","message_id":"<m@test>"});
        let m=json!({"subject":"Test","id":"a/b==","internetMessageId":"<m@test>","isDraft":false,"from":{"emailAddress":{"address":"a@example.test"}}});
        assert_eq!(report_path(&json!({"value":[m]}),&v)?,"me/messages/a%2Fb%3D%3D/reportMessage");
        assert!(report_path(&json!({"value":[m,m]}),&v).is_err());
        assert!(report_path(&json!({"value":[m]}),&json!({"sender":"other@example.test"})).is_err());
        Ok(())
    }
}
