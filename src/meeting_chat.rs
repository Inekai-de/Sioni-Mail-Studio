//! Resolve a stored Teams meeting to its own conversation. Never build a
//! chat from a subject, mail address, or a URL supplied by the UI.
use crate::{store::{n,s,Store},work_graph};
use anyhow::{ensure,Context,Result};
use rusqlite::{Connection,OptionalExtension};
use serde_json::{json,Value};
use std::sync::atomic::{AtomicBool,Ordering};
use url::Url;

const UNAVAILABLE:&str="Für diese Besprechung ist kein eindeutiger Teams-Chat verfügbar.";
fn source(db:&Connection,id:i64)->Result<String>{
    let mut q=db.prepare("SELECT o.body,e.metadata FROM events e
        JOIN dav_links l ON l.kind='events' AND l.item=e.id AND l.slot='event'
        JOIN dav_objects o ON o.id=l.object JOIN ms_calendars m ON m.source=o.source
        WHERE e.id=?")?;
    let item:Option<(String,String)>=q.query_row([id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let (body,meta)=item.context(UNAVAILABLE)?;
    let v:Value=serde_json::from_str(&body).context(UNAVAILABLE)?;
    let m:Value=serde_json::from_str(&meta).context(UNAVAILABLE)?;
    let join=s(&v["onlineMeeting"],"joinUrl");
    ensure!(v["isCancelled"]!=true && m["ms_online"]==true && s(&m,"ms_join_url")==join,UNAVAILABLE);
    let u=Url::parse(join).context(UNAVAILABLE)?;
    ensure!(u.scheme()=="https" && u.username().is_empty() && u.password().is_none() && u.port().is_none()
        && matches!(u.domain(),Some("teams.microsoft.com"|"teams.cloud.microsoft"))
        && !join.chars().any(|c|c.is_control()) && u.path().len()>1,UNAVAILABLE);
    Ok(join.into())
}
fn lookup(join:&str)->String{
    let filter=format!("JoinWebUrl eq '{}'",join.replace('\'',"''"));
    let query=url::form_urlencoded::Serializer::new(String::new()).append_pair("$filter",&filter).finish();
    format!("me/onlineMeetings?{}",query.replace('+',"%20"))
}
fn destination(join:&str,response:&Value)->Result<String>{
    let records=response["value"].as_array().context(UNAVAILABLE)?;
    ensure!(records.len()==1 && response["@odata.nextLink"].is_null(),UNAVAILABLE);
    let row=&records[0];
    ensure!(s(row,"joinWebUrl")==join && s(row,"allowMeetingChat")!="disabled",UNAVAILABLE);
    let thread=s(&row["chatInfo"],"threadId");
    let (key,suffix)=thread.split_once('@').context(UNAVAILABLE)?;
    let key=key.strip_prefix("19:").context(UNAVAILABLE)?;
    ensure!(matches!(suffix,"thread.v2"|"thread.skype"|"thread.tacv2")
        && !key.is_empty() && key.len()<=1024 && key.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.=".contains(&c)),UNAVAILABLE);
    Ok(format!("https://teams.microsoft.com/l/chat/{thread}/conversations"))
}
fn resolve(db:&Connection,a:&Value,c:&AtomicBool,fetch:impl FnOnce(&str)->Result<Value>)->Result<Value>{
    ensure!(a["confirmed"]==true && n(a,"id")>0 && !c.load(Ordering::Acquire),"Ungültige Auswahl.");
    let join=source(db,n(a,"id"))?;
    ensure!(join==s(a,"expected"),UNAVAILABLE);
    let result=fetch(&lookup(&join))?;
    ensure!(!c.load(Ordering::Acquire) && source(db,n(a,"id"))?==join,UNAVAILABLE);
    Ok(json!({"url":destination(&join,&result)?}))
}
pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    resolve(db,a,c,|path|work_graph::request(store,a,c,"chat","GET",path,&Value::Null))
}
#[cfg(test)]
mod tests{
    use super::*;
    const JOIN:&str="https://teams.microsoft.com/l/meetup-join/19%3ameeting_001?context=%7Babc%7D&v=a+b";
    fn response()->Value{json!({"value":[{"joinWebUrl":JOIN,"chatInfo":{"threadId":"19:meeting_MDI2ZA==@thread.v2"}}]})}
    #[test]
    fn chat_returns_only_the_matching_conversation()->Result<()>{
        let r=response();
        assert_eq!(destination(JOIN,&r)?,"https://teams.microsoft.com/l/chat/19:meeting_MDI2ZA==@thread.v2/conversations");
        let u=Url::parse(&format!("https://graph.microsoft.com/v1.0/{}",lookup(JOIN)))?;
        assert_eq!(u.query_pairs().collect::<Vec<_>>(),[("$filter".into(),format!("JoinWebUrl eq '{JOIN}'").into())]);
        assert!(destination("other",&r).is_err());
        assert!(destination(JOIN,&json!({"value":[r["value"][0],r["value"][0]]})).is_err());
        for v in ["","19:@thread.v2","19:fake@thread.v2/../../x","19:x?link=http@thread.v2","19:x@other.com"]{
            let mut r=response();r["value"][0]["chatInfo"]["threadId"]=v.into();assert!(destination(JOIN,&r).is_err());
        }
        let mut r=response();r["value"][0]["allowMeetingChat"]="disabled".into();assert!(destination(JOIN,&r).is_err());
        Ok(())
    }
    #[test]
    fn chat_checks_consent_and_revalidates_saved_event()->Result<()>{
        let d=tempfile::tempdir()?;
        let root=Store::open(d.path())?;
        let db=root.db()?;
        db.execute_batch("INSERT INTO dav_sources(id,kind,name,url,username) VALUES(99,'events','Office','https://graph.microsoft.com/','test');
            INSERT INTO ms_calendars VALUES(99,'work','me@example.test',1,'sample');")?;
        db.execute("INSERT INTO events(id,title,start,end,metadata) VALUES(88,'Private','2027-01-19T13:00','2027-01-19T14:00',?)",
            [json!({"ms_online":true,"ms_join_url":JOIN}).to_string()])?;
        db.execute("INSERT INTO dav_objects VALUES(99,99,'obj','tag',?)",[json!({"onlineMeeting":{"joinUrl":JOIN}}).to_string()])?;
        db.execute("INSERT INTO dav_links VALUES(99,'events',88,'event')",[])?;
        let c=AtomicBool::new(false);
        let mut a=json!({"id":88,"expected":JOIN});
        assert!(resolve(&db,&a,&c,|_|panic!()).is_err());
        a["confirmed"]=true.into();
        let data=resolve(&db,&a,&c,|path|{assert!(!path.contains("Private"));Ok(response())})?;
        assert_eq!(data["url"],destination(JOIN,&response())?);
        a["expected"]="https://teams.microsoft.com/l/other".into();
        assert!(resolve(&db,&a,&c,|_|panic!()).is_err());
        a["expected"]=JOIN.into();
        assert!(resolve(&db,&a,&c,|_|{db.execute("DELETE FROM dav_links",[])?;Ok(response())}).is_err());
        Ok(())
    }
}
