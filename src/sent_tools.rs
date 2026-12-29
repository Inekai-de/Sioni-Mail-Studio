//! Recall is strictly two phase. The server message ID and version never come from the UI.
use crate::store::{self, n, s, on, Store};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{Connection, params};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};

const SENT: &str = "Bitte öffne die Nachricht in „Gesendet“.";
const ACCOUNT: &str = "Für den Rückruf muss das ursprüngliche Microsoft-365-Geschäftskonto verbunden sein.";
const EXACT: &str = "Die gesendete Nachricht ließ sich bei Microsoft nicht eindeutig zuordnen.";
const REVIEW: &str = "Die Rückrufprüfung ist nicht mehr aktuell. Bitte prüfe die Nachricht erneut.";
const ALREADY: &str = "Für diese Nachricht wurde bereits ein Rückruf angefordert.";
const BAD_CHAT: &str = "Für den Chat wird eine einzelne gültige Absenderadresse benötigt.";
const OFFLINE: &str = "Für diese Aktion brauchst du eine Internetverbindung.";
const UNCERTAIN: &str = "Microsoft hat die Anfrage nicht bestätigt. Bitte vor einem neuen Versuch den Rückrufbericht prüfen.";

struct Ticket {
    token: String,
    record: Value,
    cloud: Value,
    expires: Instant,
}
static TICKETS: LazyLock<Mutex<HashMap<String, Ticket>>> = LazyLock::new(Default::default);

fn message(db: &Connection, id:i64) -> Result<Value> {
    // Never load message bodies, Bcc, attachments, or external images for these actions.
    store::one(db, "SELECT m.id,m.account_id,m.message_id,m.sender,m.subject,m.recipient,m.cc,
        m.folder_id,f.kind,f.account_id AS folder_owner,a.email,a.enabled,a.imap_host,a.smtp_host
        FROM messages m JOIN folders f ON m.folder_id=f.id LEFT JOIN accounts a ON a.id=m.account_id
        WHERE m.id=? AND f.trash_root IS NULL
          AND NOT EXISTS (SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)", [id])
}

fn chat(m:&Value) -> Result<Value> {
    ensure!(matches!(s(m,"kind"),"inbox"|"archive"|"custom"), BAD_CHAT);
    // Teams interprets commas as more users. Reject separators, query syntax, bot IDs
    // and percent escapes, including when a sender would otherwise be valid RFC mail.
    let sender=s(m,"sender").trim();
    ensure!(sender.len()<=254 && sender.bytes().all(|c|c.is_ascii_alphanumeric() ||
        b"@._+-'".contains(&c)) && sender.parse::<lettre::Address>().is_ok(), BAD_CHAT);
    let mut url = url::Url::parse("https://teams.microsoft.com/l/chat/0/0")?;
    url.query_pairs_mut().append_pair("users",sender);
    Ok(json!({"address":sender,"url":url.as_str()}))
}

fn eligible(m:&Value) -> bool {
    let mid=s(m,"message_id");
    let email=s(m,"email");
    let sender=s(m,"sender");
    on(&m["enabled"]) && n(m,"account_id")>0 && n(m,"folder_owner")==n(m,"account_id") &&
        email.parse::<lettre::Address>().is_ok() && sender.eq_ignore_ascii_case(email) &&
        crate::oauth::provider(m)==Some("Microsoft") &&
        s(m,"smtp_host").eq_ignore_ascii_case("smtp.office365.com") &&
        mid.starts_with('<') && mid.ends_with('>') && mid.len()<=998 &&
        mid.is_ascii() && mid.bytes().all(|c|c.is_ascii_graphic()) &&
        mid[1..mid.len()-1].split_once('@').is_some_and(|(lhs,rhs)|
            !lhs.is_empty() && !rhs.is_empty() && !lhs.contains(['<','>']) && !rhs.contains(['@','<','>']))
}
fn marker(m:&Value) -> String {
    let source=json!([m["account_id"],s(m,"email").to_ascii_lowercase(),m["message_id"]]);
    format!("sent_recall_{:x}", Sha256::digest(source.to_string().as_bytes()))
}

fn selection(m:&Value) -> String {
    let message_id=s(m,"message_id");
    let filter=format!("internetMessageId eq '{}'",message_id.replace('\'', "''"));
    let query=url::form_urlencoded::Serializer::new(String::new())
        .append_pair("$filter",&filter)
        .append_pair("$select","id,changeKey,internetMessageId,subject,sender,from,isDraft")
        .append_pair("$top","2").finish().replace('+',"%20");
    format!("me/mailFolders/sentitems/messages?{query}")
}

fn exactly_one(cloud:&Value, local:&Value) -> Result<Value> {
    let list=cloud["value"].as_array().context(EXACT)?;
    ensure!(list.len()==1 && cloud["@odata.nextLink"].is_null(),EXACT);
    let entry=&list[0];
    let id=s(entry,"id");
    ensure!(!id.is_empty() && id.len()<=2048 && id.bytes().all(|c|c.is_ascii_alphanumeric()
        || b"+/_=-".contains(&c)) && !s(entry,"changeKey").is_empty(), EXACT);
    ensure!(entry["isDraft"]==false && s(entry,"internetMessageId")==s(local,"message_id")
        && entry["subject"]==local["subject"], EXACT);
    for role in ["from","sender"] {
        ensure!(s(&entry[role]["emailAddress"],"address").eq_ignore_ascii_case(s(local,"email")), EXACT);
    }
    Ok(json!({"id":id,"changeKey":entry["changeKey"]}))
}

fn operation(
    store:&Store,db:&Connection,a:&Value,c:&AtomicBool,
    mut request:impl FnMut(&str,&str)->Result<Value>,
) -> Result<Value> {
    let id=n(a,"id");
    let m=message(db,id)?;
    let op=s(a,"op");
    if op=="chat" { return chat(&m); }
    ensure!(s(&m,"kind")=="sent", SENT);
    let key=marker(&m);
    let state=store::setting(db,&key, Value::Null)?;
    if op=="preview" {
        return Ok(json!({
            "account":m["account_id"],"email":m["email"],"sender":m["sender"],
            "to":m["recipient"],"cc":m["cc"],"subject":m["subject"],
            "eligible":eligible(&m),"status":state
        }));
    }
    ensure!(matches!(op,"inspect"|"request") && a["confirmed"]==true,REVIEW);
    ensure!(eligible(&m) && n(a,"account")==n(&m,"account_id"),ACCOUNT);
    ensure!(s(&state,"state")!="requested",ALREADY);
    ensure!(s(&state,"state")!="unknown" || n(&state,"at")<chrono::Utc::now().timestamp()-300,UNCERTAIN);
    ensure!(!c.load(Ordering::Acquire) && !crate::inbox_focus::offline(db)?,OFFLINE);
    let slot=format!("{}|{}",store.root.display(),key);
    // Consume a ticket before any second lookup. A stale click cannot repeat a POST.
    let ticket=if op=="request" {
        let mut current=TICKETS.lock().map_err(|_|anyhow::anyhow!(REVIEW))?;
        let checked=current.get(&slot).context(REVIEW)?;
        ensure!(checked.token==s(a,"token") && checked.expires>Instant::now() && checked.record==m,REVIEW);
        current.remove(&slot)
    }else{None};
    let route=selection(&m);
    let cloud=exactly_one(&request("GET",&route)?,&m)?;
    ensure!(message(db,id)?==m && !c.load(Ordering::Acquire) && !crate::inbox_focus::offline(db)?,REVIEW);
    if let Some(ticket)=ticket {
        ensure!(cloud==ticket.cloud && ticket.expires>Instant::now(),REVIEW);
        let encoded:String=url::form_urlencoded::byte_serialize(s(&cloud,"id").as_bytes()).collect();
        let path=format!("me/mailFolders/sentitems/messages/{encoded}/recall");
        // Crash or dropped response: never claim delivery, never retry automatically.
        let uncertain=json!({"state":"unknown","at":chrono::Utc::now().timestamp()});
        let reserved=db.execute("INSERT INTO settings (key,value) VALUES (?1,?2)
            ON CONFLICT(key) DO UPDATE SET value=excluded.value
            WHERE json_extract(settings.value,'$.state')='unknown'
              AND json_extract(settings.value,'$.at')<?3",
            params![key,uncertain.to_string(),chrono::Utc::now().timestamp()-300])?;
        ensure!(reserved==1,UNCERTAIN);
        // work_graph enforces 202, only for this exact beta route with no body.
        if !matches!(request("POST",&path),Ok(response) if response["status"]==202 && response["accepted"]==true){bail!(UNCERTAIN);}
        let result=json!({"state":"requested","at":chrono::Utc::now().timestamp()});
        store::set(db,&key,&result).context(UNCERTAIN)?;
        return Ok(result);
    }
    let token=uuid::Uuid::new_v4().to_string();
    let mut all=TICKETS.lock().map_err(|_|anyhow::anyhow!(REVIEW))?;
    all.retain(|_,t|t.expires>Instant::now());
    all.insert(slot,Ticket{token:token.clone(),record:m,cloud,expires:Instant::now()+Duration::from_secs(300)});
    Ok(json!({"token":token}))
}

pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    operation(store,db,a,c,|method,path|
        crate::work_graph::request(store,a,c,"recall",method,path,&Value::Null))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample()->Result<(tempfile::TempDir,Store,Connection)>{
        let d=tempfile::tempdir()?;
        let store=Store::open(d.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,imap_host,smtp_host) VALUES(1,'alex@example.test','outlook.office365.com','smtp.office365.com');
            INSERT INTO folders(id,account_id,name,kind) VALUES(70,1,'Gesendet','sent');
            INSERT INTO messages(id,folder_id,account_id,message_id,sender,recipient,cc,subject,source_key)
              VALUES(70,70,1,'<alpha+reply@example.test>','alex@example.test','team@example.test','copy@example.test','Plan','senttest');")?;
        Ok((d,store,db))
    }
    fn lookup()->Value {json!({"op":"inspect","id":70,"account":1,"confirmed":true})}
    fn hit()->Value {
        let address=json!({"emailAddress":{"address":"alex@example.test"}});
        json!({"value":[{"id":"AQ+7/v==","changeKey":"v1","subject":"Plan","sender":address,"from":address,
            "internetMessageId":"<alpha+reply@example.test>","isDraft":false}]})
    }
    fn checked(store:&Store,db:&Connection,c:&AtomicBool)->Result<Value>{
        let ticket=operation(store,db,&lookup(),c,|verb,path|{
            assert_eq!(verb,"GET");
            let (endpoint,query)=path.split_once('?').unwrap();
            assert_eq!(endpoint,"me/mailFolders/sentitems/messages");
            let args=url::form_urlencoded::parse(query.as_bytes()).into_owned().collect::<HashMap<_,_>>();
            assert_eq!(args["$filter"],"internetMessageId eq '<alpha+reply@example.test>'");
            assert_eq!(args["$top"],"2");
            Ok(hit())
        })?;
        let mut req=lookup();
        req["op"]=json!("request");
        req["token"]=ticket["token"].clone();
        Ok(req)
    }
    fn forbidden(_: &str,_:&str)->Result<Value>{panic!("unexpected provider request")}
    #[test]
    fn recall_only_one_verified_request_and_no_delivery_claim()->Result<()>{
        let (_d,store,db)=sample()?;
        let c=AtomicBool::new(false);
        let req=checked(&store,&db,&c)?;
        let mut posts=0;
        let result=operation(&store,&db,&req,&c,|verb,path|{
            if verb=="GET" {return Ok(hit())}
            assert_eq!(verb,"POST");
            assert_eq!(path,"me/mailFolders/sentitems/messages/AQ%2B7%2Fv%3D%3D/recall");
            posts+=1;
            Ok(json!({"accepted":true,"status":202}))
        })?;
        assert_eq!(posts,1);
        assert_eq!(result["state"],"requested");
        assert!(operation(&store,&db,&req,&c,forbidden).is_err());
        assert!(operation(&store,&db,&lookup(),&c,forbidden).is_err());
        let preview=operation(&store,&store.db()?,&json!({"id":70,"op":"preview"}),&c,forbidden)?;
        assert_eq!(preview["status"],result);
        assert!(preview.get("bcc").is_none());
        Ok(())
    }
    #[test]
    fn recall_refuses_missing_consent_ambiguity_foreign_or_changed_mail()->Result<()>{
        let (_d,store,db)=sample()?;
        let c=AtomicBool::new(false);
        for (k,v) in [("account",json!(7)),("confirmed",json!(false)),("op",json!("request"))]{
            let mut input=lookup();
            input[k]=v;
            assert!(operation(&store,&db,&input,&c,forbidden).is_err());
        }
        assert!(operation(&store,&db,&lookup(),&AtomicBool::new(true),forbidden).is_err());
        let m=message(&db,70)?;
        let item=hit()["value"][0].clone();
        assert!(exactly_one(&json!({"value":[]}),&m).is_err());
        assert!(exactly_one(&json!({"value":[item,item]}),&m).is_err());
        assert!(exactly_one(&json!({"value":[item],"@odata.nextLink":"more"}),&m).is_err());
        for (k,v) in [("id",json!("../other")),("isDraft",json!(true)),("from",json!({})),("sender",json!({})),("internetMessageId",json!("other")),("subject",json!("other"))] {
            let mut wrong=hit();
            wrong["value"][0][k]=v;
            assert!(exactly_one(&wrong,&m).is_err());
        }
        for (k,v) in [("folder_owner",json!(2)),("sender",json!("alt@example.test")),("message_id",json!("")),("enabled",json!(0))] {
            let mut wrong=m.clone();
            wrong[k]=v;
            assert!(!eligible(&wrong));
        }
        let req=checked(&store,&db,&c)?;
        assert!(operation(&store,&db,&req,&c,|verb,_|{
            assert_eq!(verb,"GET");
            let mut changed=hit();
            changed["value"][0]["changeKey"]=json!("v2");
            Ok(changed)
        }).is_err());
        assert!(operation(&store,&db,&req,&c,forbidden).is_err());
        let req=checked(&store,&db,&c)?;
        db.execute("UPDATE folders SET kind='inbox' WHERE id=70",[])?;
        assert!(operation(&store,&db,&req,&c,forbidden).is_err());
        Ok(())
    }
    #[test]
    fn recall_uncertain_response_blocks_replay()->Result<()>{
        let (_d,store,db)=sample()?;
        let c=AtomicBool::new(false);
        let req=checked(&store,&db,&c)?;
        assert!(operation(&store,&db,&req,&c,|v,_|if v=="GET"{Ok(hit())}else{Ok(json!({"accepted":true,"status":200}))}).is_err());
        let preview=operation(&store,&db,&json!({"id":70,"op":"preview"}),&c,forbidden)?;
        assert_eq!(preview["status"]["state"],"unknown");
        assert!(operation(&store,&db,&req,&c,forbidden).is_err());
        Ok(())
    }
    #[test]
    fn chat_shares_only_a_single_valid_sender()->Result<()>{
        let out=chat(&json!({"kind":"inbox","sender":"a+qa@example.test","recipient":"other@example.test","subject":"secret"}))?;
        assert_eq!(out["url"],"https://teams.microsoft.com/l/chat/0/0?users=a%2Bqa%40example.test");
        for bad in ["a@b.test,b@c.test","a%2Cb@c.test","a&message=hi@b.test","<a@b.test>",""]{
            assert!(chat(&json!({"kind":"custom","sender":bad})).is_err());
        }
        assert!(chat(&json!({"kind":"sent","sender":"a@b.test"})).is_err());
        Ok(())
    }
}
