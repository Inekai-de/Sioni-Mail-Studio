use crate::{mime, network, organizer, outbox, pop3, rule_forward, rules, store::{self,n,Store}};
use anyhow::Result;
use mailparse::MailHeaderMap;
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::{io::{self,BufReader,Cursor,Read,Write},sync::atomic::AtomicBool};

const PORTAL: &str = "office@school.example";
const TARGET: &str = "parent@example.test";

fn rule(account: i64, sender: &str, recipient: &str) -> Value {
    json!({"name":"Schulpost","owner":account,"enabled":true,"match_all":true,
        "conditions":[{"field":"sender","operator":"equals","value":sender}],
        "exceptions":[{"field":"subject","operator":"contains","value":"Ausnahme"}],
        "actions":[{"type":"category","value":"Schule"},{"type":"forward","value":recipient}]})
}
fn account(db: &Connection, protocol: &str) -> Result<i64> {
    store::set(db,"guard_attachments",&json!(false))?; // Transport tests use a synthetic PDF and no Windows scanner.
    db.execute("INSERT INTO accounts(name,email,protocol) VALUES('Familie','home@example.test',?)",[protocol])?;
    Ok(db.last_insert_rowid())
}
fn count(db: &Connection, what: &str) -> i64 {
    db.query_row(&format!("SELECT count(*) FROM {what}"),[],|r|r.get(0)).unwrap()
}
fn letter(subject: &str, extra: &str) -> Vec<u8> {
    format!("From: Eltern-Portal <{PORTAL}>\r\nTo: home@example.test\r\nBcc: hidden@example.test\r\nSubject: {subject}\r\nMessage-ID: <letter@school.example>\r\nDate: Fri, 20 Nov 2026 10:00:00 +0000\r\n{extra}MIME-Version: 1.0\r\nContent-Type: multipart/mixed;\r\n boundary=school\r\n\r\n--school\r\nContent-Type: multipart/alternative; boundary=alternative\r\n\r\n--alternative\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nElternabend\r\n--alternative\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Elternabend<img src=\"cid:logo@school\"></p>\r\n--alternative--\r\n--school\r\nContent-Type: image/png\r\nContent-Disposition: inline\r\nContent-ID: <logo@school>\r\nContent-Transfer-Encoding: base64\r\n\r\naWNvbg==\r\n--school\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"Terminplan.pdf\"\r\nContent-Transfer-Encoding: base64\r\n\r\nJVBERi0xLjQK\r\n--school--\r\n").into_bytes()
}
fn receive(store: &Store, owner:i64, raw:&[u8], source:&str, fresh:bool) -> Result<i64> {
    let db=store.db()?;
    let folder=store::folder(&db,Some(owner),"Posteingang","inbox",None)?;
    let h=mime::headers(raw)?;
    let tx=db.unchecked_transaction()?;
    tx.execute("INSERT INTO messages(account_id,folder_id,message_id,sender,sender_name,subject,body_state,source_key) VALUES(?,?,?,?,?,?,'headers',?)",
        params![owner,folder,h["message_id"].as_str(),h["sender"].as_str(),h["sender_name"].as_str(),h["subject"].as_str(),source])?;
    let id=tx.last_insert_rowid();
    crate::protection::register_header(&tx,id,&h,0)?;
    let ids=[id];
    rules::incoming_batch(&tx,&ids,false,if fresh {&ids} else {&[]})?;
    tx.commit()?;
    mime::store_raw(store,&db,raw,folder,Some(owner),Some(id),None)?;
    Ok(id)
}
#[test]
fn forward_preserves_mime_and_delivers_once_per_account_and_address() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;let db=store.db()?;
    let aid=account(&db,"imap")?;
    let r=rule(aid,PORTAL,TARGET);
    organizer::save(&db,"rules",&r)?;
    organizer::save(&db,"rules",&r)?;
    let original=letter("Elternabend", "Auto-Submitted: auto-generated\r\n");
    let mid=receive(&store,aid,&original,"imap:42",true)?;
    assert_eq!(store::message(&db,mid)?["category"],"Schule");
    assert_eq!(store::message(&db,mid)?["unread"],1);
    receive(&store,aid,&original,"imap:43",true)?;
    let reopened=Store::open(dir.path())?;
    assert_eq!(count(&db,"rule_forwards"),1);
    assert!(store::summary(&db)?["dispatch"]["next"].is_number());
    assert!(rule_forward::prepare_next(&reopened,&db)?.is_none());
    let sent_id=outbox::claim(&db,i64::MAX)?.unwrap();
    let copy=store::message(&db,sent_id)?;
    assert_eq!(copy["sender"],"home@example.test");
    assert_eq!(copy["recipient"],TARGET);
    assert_eq!(copy["subject"],"WG: Elternabend");
    let bytes=mime::bytes(&reopened,&copy)?;
    let parsed=mailparse::parse_mail(&bytes)?;
    assert_eq!(parsed.headers.get_first_value("X-Forwarded-From").as_deref(),Some(PORTAL));
    assert_eq!(parsed.headers.get_first_value("X-Sioni-Auto-Forward").as_deref(),Some("1"));
    assert!(parsed.headers.get_first_header("Bcc").is_none() && parsed.headers.get_first_header("Cc").is_none());
    assert_ne!(parsed.headers.get_first_value("Message-ID").unwrap(),"<letter@school.example>");
    assert_eq!(parsed.subparts[0].subparts[0].get_body()?.trim(),"Elternabend");
    assert!(parsed.subparts[0].subparts[1].get_body()?.contains("cid:logo@school"));
    assert_eq!(parsed.subparts[1].get_body_raw()?,b"icon");
    assert_eq!(parsed.subparts[2].get_body_raw()?,b"%PDF-1.4\n");
    assert_eq!(parsed.subparts[2].get_content_disposition().params["filename"],"Terminplan.pdf");
    let envelope:String=db.query_row("SELECT envelope FROM scheduled_mail WHERE message_id=?",[sent_id],|r|r.get(0))?;
    assert_eq!(serde_json::from_str::<Value>(&envelope)?,json!([TARGET]));
    outbox::accepted(&db,sent_id,aid)?;
    assert_eq!(store::message(&db,sent_id)?["folder_kind"],"sent");
    db.execute("DELETE FROM messages WHERE id=?",[sent_id])?;
    receive(&store,aid,&original,"imap:44",true)?;
    rule_forward::prepare_next(&store,&db)?;
    assert_eq!(count(&db,"scheduled_mail"),0);
    assert!(store::summary(&db)?["dispatch"]["next"].is_null());
    Ok(())
}
#[test]
fn forward_scope_exceptions_preview_disabling_and_loop_protection() -> Result<()> {
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let a=account(&db,"pop3")?;
    db.execute("INSERT INTO accounts(email) VALUES('elsewhere@example.test')",[])?;
    for target in ["","two@example.test, extra@example.test","HOME@example.test","abc\r\nBcc: extra@example.test"] {
        assert!(organizer::save(&db,"rules",&rule(a,PORTAL,target)).is_err(),"{target:?}");
    }
    assert!(organizer::save(&db,"rules",&rule(0,PORTAL,TARGET)).is_err());
    let rule_id=organizer::save(&db,"rules",&rule(a,PORTAL,TARGET))?;
    receive(&store,a,&letter("Alt",""),"history",false)?;
    receive(&store,a,&letter("Ausnahme",""),"ex",true)?;
    receive(&store,2,&letter("Anderes Konto",""),"other",true)?;
    let rule=rules::list(&db)?.remove(0);
    assert_eq!(rules::run(&db,&rule,false)?["count"],1);
    assert!(rules::run(&db,&rule,true).is_err());
    assert_eq!(count(&db,"rule_forwards"),0);
    for (i,header) in ["X-Sioni-Auto-Forward: 1\r\n","Auto-Submitted: auto-replied\r\n","Return-Path: <>\r\n"].iter().enumerate() {
        let raw=String::from_utf8(letter("Automatischer Rücklauf",header))?.replace("<letter@", &format!("<loop{i}@"));
        receive(&store,a,raw.as_bytes(),&format!("loop{i}"),true)?;
        rule_forward::prepare_next(&store,&db)?;
        assert_eq!(count(&db,"scheduled_mail"),0);
    }
    receive(&store,a,&letter("Neue Mail",""),"new",true)?;
    db.execute("UPDATE rules SET enabled=0 WHERE id=?",[rule_id])?;
    rule_forward::prepare_next(&store,&db)?;
    assert!(store::summary(&db)?["dispatch"]["next"].is_null());
    assert_eq!(count(&db,"scheduled_mail"),0);
    Ok(())
}
#[test]
fn imap_forward_fetches_only_new_matching_bodies_with_peek_and_survives_restart() -> Result<()> {
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let id=account(&db,"imap")?;let a=store::account(&db,id)?;
    let rule=rule(id,"post@example.test",TARGET);
    organizer::save(&db,"rules",&rule)?;
    let stop=AtomicBool::new(false);
    let sync=|size| -> Result<Vec<String>> {
        let (session, commands)=crate::tests::session(size);
        let result=network::sync_session(&store,&a,session,&stop,&|_|{})?;
        assert_eq!(result["issues"],json!([]));let logged=commands.borrow().clone();Ok(logged)
    };
    assert!(!sync(1)?.iter().any(|v|v.contains("BODY.PEEK[]")));
    assert!(sync(2)?.iter().any(|v|v.contains("BODY.PEEK[]")));
    assert_eq!(count(&db,"rule_forwards"),1);
    let again=sync(2)?;assert!(!again.iter().any(|v|v.contains("BODY.PEEK[]")||v.contains("FLAGS.SILENT")));
    assert_eq!(count(&db,"messages WHERE unread=1 AND opened_at IS NULL"),2);
    rule_forward::prepare_next(&Store::open(dir.path())?,&db)?;
    assert_eq!(count(&db,"scheduled_mail"),1);
    Ok(())
}

struct Wire { reply: Cursor<Vec<u8>>, commands: std::sync::Arc<std::sync::Mutex<Vec<u8>>> }
impl Read for Wire {fn read(&mut self,b:&mut[u8])->io::Result<usize>{self.reply.read(b)}}
impl Write for Wire {
    fn write(&mut self,b:&[u8])->io::Result<usize>{self.commands.lock().unwrap().extend_from_slice(b);Ok(b.len())}
    fn flush(&mut self)->io::Result<()>{Ok(())}
}
#[test]
fn pop_forward_uses_uidl_and_fetches_large_matches_without_offline_mode() -> Result<()> {
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let id=account(&db,"pop3")?;let a=store::account(&db,id)?;
    let mut r=rule(id,PORTAL,TARGET);r["conditions"].as_array_mut().unwrap().push(json!({"field":"body","operator":"contains","value":"Elternabend"}));
    r["conditions"].as_array_mut().unwrap().push(json!({"field":"has_attachments","operator":"equals","value":true}));
    organizer::save(&db,"rules",&r)?;
    let raw=String::from_utf8(letter("Elternabend",""))?;
    let h=raw.split_once("\r\n\r\n").unwrap().0;
    let sync=|reply:String| -> Result<String>{
        let commands=std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let wire=Wire{reply:Cursor::new(reply.into_bytes()),commands:commands.clone()};
        let res=pop3::sync_session(&store,&a,pop3::Session(BufReader::new(wire)),&AtomicBool::new(false),&|_|{})?;
        assert_eq!(res["issues"],json!([]));
        let text=String::from_utf8(commands.lock().unwrap().clone())?;Ok(text)
    };
    let _=sync("+OK\r\n.\r\n+OK\r\n.\r\n+OK\r\n".into())?;
    let inventory="+OK\r\n1 new-school\r\n.\r\n+OK\r\n1 9450300\r\n.\r\n";
    let got=sync(format!("{inventory}+OK\r\n{h}\r\n\r\n.\r\n+OK\r\n{raw}.\r\n+OK\r\n"))?;
    assert!(got.contains("TOP 1 0") && got.contains("RETR 1") && !got.contains("DELE"));
    assert_eq!(count(&db,"rule_forwards"),1);
    assert!(!sync(format!("{inventory}+OK\r\n"))?.contains("RETR"));
    rule_forward::prepare_next(&store,&db)?;
    assert_eq!(count(&db,"scheduled_mail"),1);
    Ok(())
}
#[test]
#[ignore = "Requires the local TLS mail fixture"]
fn forwarded_school_mail_crosses_smtp_once_and_reaches_sent() -> Result<()> {
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let aid=account(&db,"imap")?;
    db.execute("UPDATE accounts SET username='test',smtp_host='localhost',smtp_port=?,imap_host='localhost',imap_port=? WHERE id=?",
        params![std::env::var("SIONI_TEST_SMTP")?,std::env::var("SIONI_TEST_IMAP")?,aid])?;
    organizer::save(&db,"rules",&rule(aid,PORTAL,TARGET))?;
    receive(&store,aid,&letter("Elternabend","Auto-Submitted: auto-generated\r\n"),"mock:1",true)?;
    rule_forward::prepare_next(&store,&db)?;
    let result=outbox::dispatch_with_credentials(&store,|_|Ok("test-only".into()))?;
    assert_eq!(result["sent"],true,"{result}");assert!(result["warning"].is_null(),"{result}");
    assert_eq!(store::message(&db,n(&result,"id"))?["folder_kind"],"sent");
    rule_forward::prepare_next(&store,&db)?;
    assert!(outbox::dispatch_with_credentials(&store,|_|panic!("duplicate SMTP delivery"))?.is_null());
    Ok(())
}

#[test]
fn rule_checks_before_queue_and_again_before_contacting_smtp()->Result<()>{
    use crate::{attachment_guard as guard,security_providers::Scan};
    let dir=tempfile::tempdir()?;let profile=Store::open(dir.path())?;let db=profile.db()?;
    let owner=account(&db,"imap")?;
    organizer::save(&db,"rules",&rule(owner,PORTAL,TARGET))?;
    let id=receive(&profile,owner,&letter("Hinweis",""),"imap:543",true)?;
    store::set(&db,"guard_attachments",&json!(true))?;
    struct Reset;
    impl Drop for Reset {fn drop(&mut self){guard::TEST_PROVIDER.with(|p|p.set(None));}}
    let _reset=Reset;
    guard::TEST_PROVIDER.with(|p|p.set(Some(|_,_|Scan::Unavailable)));
    let held=rule_forward::prepare_next(&profile,&db)?.unwrap();
    assert!(held["error"].as_str().unwrap().contains("Virenscanner"));
    assert_eq!(count(&db,"scheduled_mail"),0);
    assert_eq!(db.query_row("SELECT count(*) FROM rule_forwards WHERE due IS NOT NULL",[],|r|r.get::<_,i64>(0))?,1);
    guard::TEST_PROVIDER.with(|p|p.set(Some(|_,_|Scan::Checked)));
    db.execute("UPDATE rule_forwards SET due=0",[])?;
    assert!(rule_forward::prepare_next(&profile,&db)?.is_none());
    assert_eq!(count(&db,"scheduled_mail"),1);
    guard::TEST_PROVIDER.with(|p|p.set(Some(|_,_|Scan::Blocked)));
    let result=outbox::dispatch_with_credentials(&profile, |_|panic!("blocked mail must never reach SMTP"))?;
    assert!(result["error"].as_str().unwrap().contains("Vom Virenschutz gesperrt"));
    store::set(&db,"guard_attachments",&json!(false))?;
    db.execute("UPDATE scheduled_mail SET state='ready',due=0",[])?;
    let held=outbox::dispatch_with_credentials(&profile, |_|panic!("a previously blocked attachment must stay blocked"))?;
    assert!(held["error"].as_str().unwrap().contains("Vom Virenschutz gesperrt"));
    assert_eq!(store::message(&db,id)?["unread"],1);
    Ok(())
}
