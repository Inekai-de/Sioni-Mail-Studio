use crate::{conversations, mime, outbox, pdf_search, planning, rules, store::{self, n, Store}};
use anyhow::Result;
use rusqlite::params;
use serde_json::json;

#[test]
fn reply_alert_starts_after_acceptance_and_ignores_unrelated_or_automatic_replies() -> Result<()> {
    let directory=tempfile::tempdir()?;
    let profile=Store::open(directory.path())?;
    let db=profile.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'me@example.test')",[])?;
    let now=chrono::Local::now();
    let due=(now.date_naive()+chrono::Days::new(2)).to_string();
    let mut form=json!({"account_id":1,"to":"me@example.test","bcc":"family@example.test","subject":"Einladung",
        "text":"Kommst du?","due":now.timestamp(),"reply_due":due,"token":uuid::Uuid::new_v4().to_string()});
    let draft=n(&outbox::enqueue(&profile,&form)?,"id");
    assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM reply_alert)",[],|row|row.get::<_,bool>(0))?);
    assert!(outbox::change(&db,draft,"schedule",now.timestamp()+6*86400).is_err());
    outbox::change(&db,draft,"cancel",0)?;
    assert!(!db.query_row("SELECT EXISTS(SELECT 1 FROM reply_alert)",[],|row|row.get::<_,bool>(0))?);
    form["token"]=uuid::Uuid::new_v4().to_string().into();
    let sent=n(&outbox::enqueue(&profile,&form)?,"id");
    assert_eq!(outbox::claim(&db,now.timestamp()+5)?,Some(sent));
    outbox::accepted(&db,sent,1)?;
    let alarm:i64=db.query_row("SELECT due FROM reply_alert WHERE message=?",[sent],|r|r.get(0))?;
    assert_eq!(planning::reminders(&db,alarm-1,false)?["items"],json!([]));
    assert_eq!(planning::reminders(&db,alarm,true)?["fresh"],1);
    let bell=planning::reminders(&db,alarm,true)?;
    assert_eq!(bell["fresh"],0);
    assert_eq!(bell["items"][0]["kind"],"reply");
    assert_eq!(bell["items"][0]["item"],sent);
    let reference:String=db.query_row("SELECT message_id FROM messages WHERE id=?",[sent],|r|r.get(0))?;
    let inbox=store::folder(&db,Some(1),"Eingang","inbox",None)?;
    for (sender,header,answered) in [("other@example.test","",false),("family@example.test","Auto-Submitted: auto-replied\r\n",false),("family@example.test","",true)] {
        let raw=format!("From: {sender}\r\nIn-Reply-To: {reference}\r\n{header}Message-ID: <{}@reply.test>\r\n\r\nAntwort",uuid::Uuid::new_v4());
        mime::store_raw(&profile,&db,raw.as_bytes(),inbox,Some(1),None,None)?;
        assert_eq!(planning::reminders(&db,alarm,false)?["items"].as_array().unwrap().is_empty(),answered);
    }
    conversations::watch(&db,sent,"")?;
    Ok(())
}

#[test]
fn pdf_search_resumes_checkpoints_invalidates_replaced_files_and_respects_folders() -> Result<()> {
    let d=tempfile::tempdir()?;
    let store=Store::open(d.path())?;
    let mut db=store.db()?;
    store::set(&db,"guard_attachments",&json!(false))?;
    let inbox=store::folder(&db,None,"Eingang","inbox",None)?;
    let raw=b"From: school@example.test\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nBrief\r\n--b\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=Brief.pdf\r\n\r\n%PDF-1.4\r\n%%EOF\r\n--b--\r\n";
    let mail=mime::store_raw(&store,&db,raw,inbox,None,None,None)?;
    let job=pdf_search::next(&store,&mut db)?;
    let id=n(&job,"id");assert!(id>0 && job["page"]==1);
    assert_eq!(pdf_search::commit(&mut db,&json!({"id":id,"token":job["token"],"page":1,"pages":["Grüße zur Einladung"]}))?,true);
    db.execute("UPDATE pdf_search_queue SET available=0 WHERE attachment=?",[id])?;
    let resumed=pdf_search::next(&store,&mut db)?;assert_eq!(resumed["page"],2);
    assert_eq!(pdf_search::commit(&mut db,&json!({"id":id,"token":job["token"],"page":2,"pages":["alt"],"done":true}))?,false);
    assert_eq!(pdf_search::commit(&mut db,&json!({"id":id,"token":resumed["token"],"page":2,"pages":["Einladung zum Elternsprechtag","Einladung zum Sommerfest"],"done":true}))?,true);
    let search=|db:&rusqlite::Connection,query:&str,offset:i64|pdf_search::find(db,&json!({"query":query,"offset":offset}),false,2);
    assert_eq!(search(&db,"Einladung",0)?.len(),2);
    assert_eq!(search(&db,"Einladung",2)?[0]["page"],3);
    assert!(search(&db,"Elternsprech",0)?[0]["excerpt"].as_str().unwrap().contains("\u{1}Elternsprechtag\u{2}"));
    let ok=pdf_search::reuse(&store,&db,&json!({"id":id}))?;assert_eq!(ok["filename"],"Brief.pdf");
    let trash=store::folder(&db,None,"Papierkorb","trash",None)?;
    db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![trash,mail])?;
    assert!(search(&db,"Elternsprech",0)?.is_empty());
    assert!(pdf_search::reuse(&store,&db,&json!({"id":id})).is_err());
    db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![inbox,mail])?;
    db.execute("UPDATE attachments SET filename='Neu.pdf' WHERE id=?",[id])?;
    assert!(search(&db,"Elternsprech",0)?.is_empty());
    assert_eq!(pdf_search::next(&store,&mut db)?["page"],1);
    Ok(())
}

#[test]
fn rule_history_keeps_the_applied_name_and_clears_on_a_manual_move() -> Result<()> {
    let d=tempfile::tempdir()?;let profile=Store::open(d.path())?;let db=profile.db()?;
    let inbox=store::folder(&db,None,"Eingang","inbox",None)?;
    let target=store::folder(&db,None,"Schule","custom",None)?;
    let mid=mime::store_raw(&profile,&db,b"From: school@example.test\r\nSubject: Elternbrief\r\n\r\nTest",inbox,None,None,None)?;
    let mut rule=json!({"owner":0,"name":"Schulpost","enabled":true,
        "conditions":[{"field":"sender","operator":"equals","value":"school@example.test"}],"actions":[{"type":"move","value":target}]});
    let service=|cmd,args|crate::service::run(&profile,cmd,&args,&std::sync::atomic::AtomicBool::new(false),&|_|{});
    let rid=service("saveItem",json!({"table":"rules","data":rule}))?;
    service("ruleRun",json!({"id":rid,"apply":false}))?;assert!(rules::filing_reason(&db,mid)?.is_null());
    service("ruleRun",json!({"id":rid,"apply":true}))?;
    assert_eq!(rules::filing_reason(&db,mid)?["rule_name"],"Schulpost");
    rule["id"]=rid.clone();rule["name"]="Neue Schulpost".into();
    service("saveItem",json!({"table":"rules","data":rule}))?;assert_eq!(rules::filing_reason(&db,mid)?["rule_name"],"Schulpost");
    service("deleteItem",json!({"table":"rules","id":rid}))?;
    let historical=rules::filing_reason(&db,mid)?;assert!(historical["rule"].is_null());assert_eq!(historical["rule_name"],"Schulpost");
    store::action_with_read_origin(&db,mid,"move",&inbox.into(),"manual")?;
    assert!(rules::filing_reason(&db,mid)?.is_null());
    Ok(())
}
