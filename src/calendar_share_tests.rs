use crate::{calendar_share as shares,calendar_transport,store::{self, Store}};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json,Value};

fn mailbox(email:&str)->Result<(tempfile::TempDir,Store,Connection,Value)> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email,enabled) VALUES(1,?,1)",[email])?;
    let account=store::account(&db,1)?;
    Ok((dir,store,db,account))
}
fn spec()->Value {json!({"period":"laufend","from":"","until":"","group":"Privat","calendar":"Mein Kalender"})}
fn queued(db:&Connection,op:&str)->Result<Vec<u8>>{
    let row=store::one(db,"SELECT * FROM calendar_share_queue WHERE op=? ORDER BY id DESC LIMIT 1",[op])?;
    Ok(calendar_transport::message(&row)?.formatted())
}
fn send_data(db:&Connection,id:i64,title:&str)->Result<Vec<u8>>{
    let rev=shares::work(db)?["revision"].clone();
    let records=if title.is_empty(){json!([])}else{json!([{"title":title,"start":"2026-11-18T09:00","end":"2026-11-18T10:00"}])};
    assert!(shares::publish(db,&json!({"id":id,"records":records,"revision":rev}))?);
    queued(db,"update")
}
#[test]
fn consent_updates_replay_read_only_and_revocation()->Result<()>{
    let (_a,_,db,owner)=mailbox("person-a@example.test")?;
    let (_b,reader_profile,other,reader)=mailbox("person-b@example.test")?;
    let (_c,_,third,wrong)=mailbox("person-c@example.test")?;
    let args=json!({"account":1,"peer":"person-b@example.test","source":0,"spec":spec()});
    let id=shares::invite(&db,&args)?;
    assert_eq!(shares::invite(&db,&args)?,id);
    assert!(shares::work(&db)?["jobs"].as_array().unwrap().is_empty());
    let invitation=queued(&db,"invite")?;
    assert!(!shares::receive(&third,&wrong,&invitation)?);
    assert!(shares::status(&third)?["shares"].as_array().unwrap().is_empty());
    assert!(!shares::receive(&other,&reader,&invitation)?);
    let status=shares::status(&other)?;
    let sub=&status["shares"][0];let rid=sub["id"].as_i64().unwrap();
    assert_eq!(sub["phase"],"pending"); assert!(sub.get("secret").is_none());
    assert!(shares::records(&other)?.is_empty());
    shares::change(&other,rid,"accept",true)?;
    assert!(shares::receive(&db,&owner,&queued(&other,"accept")?)?);
    let old=send_data(&db,id,"Arzttermin")?;
    assert!(shares::known_copy(&db,&owner,&old)?);
    assert!(shares::known_copy(&other,&reader,&old)?);
    assert!(!shares::known_copy(&third,&wrong,&old)?);
    assert!(!shares::known_copy(&db,&owner,&invitation)?);
    assert!(shares::receive(&other,&reader,&old)?);
    assert_eq!(shares::records(&other)?[0]["title"],"Arzttermin");
    let fresh=send_data(&db,id,"Verschobener Termin")?;
    assert!(shares::receive(&other,&reader,&fresh)?);
    shares::receive(&other,&reader,&old)?;
    assert_eq!(shares::records(&other)?[0]["title"],"Verschobener Termin");
    let bad=json!({"id":rid,"revision":1,"records":[]});
    assert!(!shares::publish(&other,&bad)?);
    assert!(shares::records(&db)?.is_empty());
    assert!(shares::receive(&other,&reader,&send_data(&db,id,"")?)?);
    assert!(shares::records(&other)?.is_empty());
    shares::receive(&other,&reader,&send_data(&db,id,"Neuer Termin")?)?;
    shares::change(&other,rid,"visibility",false)?;
    assert!(shares::records(&other)?.is_empty());
    shares::change(&other,rid,"visibility",true)?;
    let reopened=Store::open(&reader_profile.root)?;
    assert_eq!(shares::records(&reopened.db()?)?[0]["title"],"Neuer Termin");
    shares::change(&db,id,"end",false)?;
    assert!(shares::receive(&other,&reader,&queued(&db,"revoke")?)?);
    shares::receive(&other,&reader,&fresh)?;shares::receive(&other,&reader,&invitation)?;
    assert!(shares::records(&other)?.is_empty());
    assert_eq!(other.query_row("SELECT phase FROM calendar_shares WHERE id=?",[rid],|r|r.get::<_,String>(0))?,"ended");
    Ok(())
}
#[test]
fn early_revoke_invalid_scope_and_blocked_sender()->Result<()> {
    let (_a,_,db,_)=mailbox("a@example.test")?;
    let (_b,_,other,reader)=mailbox("b@example.test")?;
    let mut args=json!({"account":1,"peer":"b@example.test","source":0,"spec":spec()});
    args["spec"]["period"]=json!("Woche");args["spec"]["from"]=json!("2026-11-16");args["spec"]["until"]=json!("2026-11-24");
    assert!(shares::invite(&db,&args).is_err());
    args["spec"]["until"]=json!("2026-11-23");args["spec"]["group"]=json!("Arbeit");
    let id=shares::invite(&db,&args)?;
    assert_eq!(shares::status(&db)?["group"],"Arbeit");
    let invite=queued(&db,"invite")?;
    shares::change(&db,id,"end",false)?;
    shares::receive(&other,&reader,&queued(&db,"revoke")?)?;
    shares::receive(&other,&reader,&invite)?;
    assert!(shares::status(&other)?["shares"].as_array().unwrap().is_empty());
    let (_c,_,blocked,person)=mailbox("b@example.test")?;
    crate::rules::sender_rule(&blocked,1,"a@example.test",Some(true))?;
    shares::receive(&blocked,&person,&invite)?;
    assert!(shares::status(&blocked)?["shares"].as_array().unwrap().is_empty());
    Ok(())
}
