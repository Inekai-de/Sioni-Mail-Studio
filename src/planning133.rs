use crate::{store::{n,s,rows,one,Store},work_graph};
use anyhow::{ensure,Context,Result,bail};
use rusqlite::Connection;
use serde_json::{json,Value};
use std::sync::atomic::AtomicBool;
const BAD:&str="Ungültige Auswahl.";
fn schedule(db:&Connection,now:i64)->Result<Value>{
 let mut holds=vec![]; let mut due=vec![];
 for row in rows(db,"SELECT spec FROM mail_polls p WHERE closed=0 AND json_extract(spec,'$.dates')=1 AND NOT EXISTS(SELECT 1 FROM events e WHERE e.source_key='planner:'||p.id)",[])?{
 let v:Value=serde_json::from_str(s(&row,"spec"))?;
 if n(&v,"deadline")>0 && n(&v,"deadline")<=now {continue}
 let mut future=false;
 for o in v["options"].as_array().into_iter().flatten(){
 let start=chrono::DateTime::parse_from_rfc3339(s(o,"start"))?.timestamp_millis();
 let end=chrono::DateTime::parse_from_rfc3339(s(o,"end"))?.timestamp_millis();
 if start>now*1000 {future=true}
 if v["reserve"]==true && end>now*1000{holds.push(json!({"poll":v["id"],"begin":start,"end":end,"title":v["question"]}));}
 }
 if future && n(&v,"remindAt")>0 && n(&v,"remindAt")<=now {due.push(v["id"].clone());}
 }
 Ok(json!({"holds":holds,"due":due}))
}
fn segment(id:&str)->Result<String>{
 ensure!(!id.is_empty()&&!matches!(id,"."|"..")&&!id.chars().any(char::is_control),BAD);
 Ok(percent_encoding::utf8_percent_encode(id,percent_encoding::NON_ALPHANUMERIC).to_string())
}
fn listing(v:Value)->Result<Value>{
 let mut out=vec![];
 for x in v["value"].as_array().context(BAD)?{
 if s(x,"id").is_empty(){continue}
 let mut members=x["members"].as_array().into_iter().flatten().map(|m|format!("{} {}",s(m,"displayName"),s(m,"email"))).collect::<Vec<_>>();members.sort();
 let item=json!({"id":x["id"],"title":x["title"].as_str().unwrap_or(s(x,"topic")),"members":members});
 out.push(item);
 }
 Ok(json!(out))
}
#[path="providers18.rs"] mod providers18;
#[path="provider17.rs"] mod provider17;
pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
 let req=|feature:&str,path:&str|work_graph::request(store,a,c,feature,"GET",path,&Value::Null);
 let chats=||listing(req("share133","me/chats?$expand=members&$top=50")?);
 match s(a,"op"){
 "mask18"|"rwz18"|"upload18"|"revoke18"|"linkStatus19"=>providers18::run(store,db,a,c),
 "todoRead17"=>req("todo134",&format!("me/todo/lists/{}/tasks/{}",segment(s(a,"list"))?,segment(s(a,"remote"))?)),
 "edit18"|"rooms18"|"step24"|"step25"|"steps22"|"todoLists"|"todoTasks"|"away17"|"rules17"|"recovery17"=>provider17::command17(store,db,a,c),
 "todoWrite"|"todoDelete"=>{
    let list=segment(s(a,"list"))?;
    let path=format!("me/todo/lists/{list}/tasks");

    ensure!(a["confirmed"]==true,BAD);
    let id=s(a,"remote");
    let (url,method)=if id.is_empty(){ensure!(s(a,"op")=="todoWrite",BAD);(path,"POST")}else{
       let url=format!("{path}/{}",segment(id)?);
       let current=req("todo134",&url)?;
       ensure!(current["id"]==id&&current["lastModifiedDateTime"].is_string()&&current["lastModifiedDateTime"]==a["version"],"Diese Aufgabe wurde geändert. Bitte neu laden.");
       (url,if s(a,"op")=="todoDelete"{"DELETE"}else{"PATCH"})
    };
    let mut body=Value::Null;
    if method!="DELETE" {
      let title=s(a,"title").trim();ensure!(!title.is_empty()&&title.len()<1024,BAD);
      body=json!({"title":title,"status":if a["done"]==true{"completed"}else{"notStarted"}});
      task22(&mut body,a)?;
      let due=s(a,"due");
      if !due.is_empty(){chrono::NaiveDate::parse_from_str(due,"%Y-%m-%d")?;
        body["dueDateTime"]=json!({"dateTime":format!("{due}T00:00:00"),"timeZone":"UTC"});
      }else{body["dueDateTime"]=Value::Null}
      let repeat=s(a,"repeat");
      if repeat!="keep"{
        if repeat.is_empty(){body["recurrence"]=Value::Null}
        else {
          use chrono::Datelike;
          let date=chrono::NaiveDate::parse_from_str(due,"%Y-%m-%d")?;
          let mut pattern=json!({"type":repeat,"interval":1});
          match repeat{
           "weekly"=>{pattern["daysOfWeek"]=json!([date.format("%A").to_string().to_lowercase()]);pattern["firstDayOfWeek"]=json!("monday")},
           "absoluteMonthly"=>pattern["dayOfMonth"]=date.day().into(),
           "daily"=>(), _=>anyhow::bail!(BAD)
          }
          body["recurrence"]=json!({"pattern":pattern,"range":{"type":"noEnd","startDate":due}});
        }
      }
    }
    work_graph::request(store,a,c,"todo134",method,&url,&body)
 }
 "schedule"=>schedule(db,chrono::Utc::now().timestamp()),
 "privacy"=>{
 let e=one(db,"SELECT privacy133,calendar_private,ical_raw,length(trim(coalesce(description,'')))>0 AS details FROM events WHERE id=?",[n(a,"id")])?;
 Ok(json!({"calendar_private":crate::organizer::is_private(&e),"details":e["details"],"privacy133":e["privacy133"]}))
 },
 "pages"=>listing(req("notesRead133","me/onenote/pages?$select=id,title,lastModifiedDateTime&$orderby=lastModifiedDateTime%20desc&$top=50")?),
 "content"=>req("notesRead133",&format!("me/onenote/pages/{}/content",segment(s(a,"page"))?)),
 "presence"=>{
 let email=s(a,"email");ensure!(crate::store::valid_email(email),BAD);
 let u=req("presence133",&format!("users/{}?$select=id,mail,userPrincipalName",segment(email)?))?;
 ensure!(["mail","userPrincipalName"].iter().any(|k|s(&u,k).eq_ignore_ascii_case(email)),BAD);
 let id=uuid::Uuid::parse_str(s(&u,"id"))?;
 let p=req("presence133",&format!("users/{id}/presence"))?;
 Ok(json!({"availability":p["availability"],"activity":p["activity"]}))
 },
 "chats"=>chats(),
 "preview"|"share"=>{
 ensure!(s(a,"kind")=="mail",BAD);
 let v=crate::daily::preview(db,a)?;
 if s(a,"op")=="preview"{return Ok(v)}
 ensure!(a["confirmed"]==true && a["revision"]==v["revision"] && chats()?.as_array().context(BAD)?.contains(&a["chat"]),BAD);
 let path=format!("chats/{}/messages",segment(s(&a["chat"],"id"))?);
 let msg=json!({"body":{"contentType":"text","content":format!("{}\n\n{}",s(&v,"title"),s(&v,"text"))}});
 let result=work_graph::request(store,a,c,"share133","POST",&path,&msg)?;
 ensure!(!s(&result,"id").is_empty(),"Keine eindeutige Serverantwort.");Ok(json!(true))
 },
 _=>bail!(BAD)
 }
}
#[cfg(test)]
mod tests{
use super::*;
#[test] fn holds_and_deadlines()->Result<()>{
 let db=Connection::open_in_memory()?;
 db.execute_batch("CREATE TABLE mail_polls(id,spec,closed);CREATE TABLE events(source_key);")?;
 let spec=json!({"id":"a","dates":true,"options":[{"start":"2030-01-01T10:00:00Z","end":"2030-01-01T11:00:00Z"}],"reserve":true,"deadline":50,"remindAt":20});
 db.execute("INSERT INTO mail_polls VALUES('a',?,0)",[spec.to_string()])?;
 assert_eq!(schedule(&db,19)?["due"],json!([])); assert_eq!(schedule(&db,20)?["due"],json!(["a"]));
 assert_eq!(schedule(&db,40)?["holds"][0]["end"],1893495600000_i64);
 assert_eq!(schedule(&db,50)?["holds"],json!([]));
 db.execute("INSERT INTO events VALUES('planner:a')",[])?;
 assert_eq!(schedule(&db,20)?,json!({"holds":[],"due":[]}));
 Ok(())
}
#[test] fn chat_selection_bound_to_members()->Result<()>{
 assert!(segment("..").is_err());assert!(!segment("19:a/b?")?.contains('/'));
 let v=listing(json!({"value":[{"id":"a","members":[{"email":"a@b.de"}],"token":"secret"}]}))?;
 assert!(v[0].get("token").is_none());assert_eq!(v[0]["members"][0]," a@b.de");Ok(())
}
}

fn task22(body:&mut Value,a:&Value)->Result<()>{
    if let Some(priority)=a.get("priority"){
        body["importance"]=match priority.as_i64(){Some(0)=>"low",Some(1)=>"normal",Some(2)=>"high",_=>bail!(BAD)}.into();
    }
    if let Some(value)=a.get("remind_at"){
        let time=value.as_i64().filter(|n|(0..=253402300799).contains(n)).context(BAD)?;
        body["isReminderOn"]=(time>0).into();
        body["reminderDateTime"]=if time==0{Value::Null}else{
            let date=chrono::DateTime::from_timestamp(time,0).context(BAD)?;
            json!({"timeZone":"UTC","dateTime":date.format("%Y-%m-%dT%H:%M:%S").to_string()})
        };
    }
    Ok(())
}
#[test]
fn task_fields22()->Result<()>{
    let mut body=json!({});
    task22(&mut body,&json!({"priority":2,"remind_at":3600}))?;
    assert_eq!(body["importance"],"high");assert_eq!(body["reminderDateTime"]["dateTime"],"1970-01-01T01:00:00");
    task22(&mut body,&json!({"remind_at":0}))?;assert_eq!(body["isReminderOn"],false);
    assert!(task22(&mut body,&json!({"priority":3})).is_err());Ok(())
}
