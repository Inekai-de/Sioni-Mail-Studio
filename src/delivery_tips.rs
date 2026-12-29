//! RFC 3464 delivery reports are local hints, not proof of an invalid mailbox.
//! A separate, explicitly confirmed action requests selected Microsoft MailTips.
//! It never forwards the subject, message, attachments or DSN to Microsoft.
use crate::{mime,store::{self,n,s,Store}};
use anyhow::{ensure,Context,Result};
use mailparse::{MailHeader,MailHeaderMap,ParsedMail};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::collections::{BTreeMap,BTreeSet};
use std::sync::atomic::{AtomicBool,Ordering};

const BAD_ADDRESS:&str="Bitte prüfe die Empfängeradressen.";
const NOT_CONFIRMED:&str="Bitte bestätige die Empfängerabfrage bei Microsoft.";
const BAD_REPLY:&str="Microsoft hat keine auswertbaren Empfängerhinweise geliefert.";

pub fn schema(db:&Connection)->Result<()> {
    let first:bool=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='delivery_failures')",[],|row|row.get(0))?;
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS delivery_failures(
            notice INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
            original TEXT NOT NULL,recipient TEXT NOT NULL,code TEXT NOT NULL,
            PRIMARY KEY(notice,recipient));
        CREATE TABLE IF NOT EXISTS pending_dsn(
            notice INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
        CREATE TRIGGER IF NOT EXISTS delivery_failures_replaced AFTER UPDATE OF raw_path ON messages
        WHEN NEW.raw_path IS NOT OLD.raw_path BEGIN
            DELETE FROM delivery_failures WHERE notice=OLD.id;
            DELETE FROM pending_dsn WHERE notice=OLD.id;
        END;")?;
    // Previous versions kept the delivery-status MIME part in the local attachment
    // table. Defer parsing these few candidates to the first use of that account.
    if first {
        db.execute("INSERT OR IGNORE INTO pending_dsn(notice)
            SELECT a.message_id FROM attachments a JOIN messages m ON m.id=a.message_id
            WHERE a.content_type='message/delivery-status' AND m.raw_path<>'' AND m.body_state='full'",[])?;
    }
    Ok(())
}

fn unique(headers:&[MailHeader<'_>],name:&str)->Option<String> {
    let fields=headers.get_all_values(name);
    let [one]=fields.as_slice() else{return None;};
    Some(one.trim().to_owned())
}
fn recipient(value:&str)->Option<String> {
    let (kind,addr)=value.split_once(';')?;
    let addr=addr.trim();
    if !kind.trim().eq_ignore_ascii_case("rfc822") || !store::valid_email(addr) {return None;}
    Some(addr.to_lowercase())
}

fn failure(block:&str)->Option<(String,String)> {
    let (fields,_)=mailparse::parse_headers(block.as_bytes()).ok()?;
    if !unique(&fields,"Action")?.eq_ignore_ascii_case("failed") {return None;}
    let status=unique(&fields,"Status")?;
    let code=status.split_whitespace().next()?;
    let numbers:Vec<_>=code.split('.').collect();
    if numbers.len()!=3 || numbers[0]!="5" || !numbers[1..].iter().all(|n|
        (1..=3).contains(&n.len()) && n.bytes().all(|c|c.is_ascii_digit())) {return None;}
    let mut address=recipient(&unique(&fields,"Final-Recipient")?)?;
    // A redirect may have failed at another mailbox. Attribute that event
    // only to the envelope address that was actually used to send.
    if !fields.get_all_values("Original-Recipient").is_empty() {
        address=recipient(&unique(&fields,"Original-Recipient")?)?;
    }
    Some((address,code.to_owned()))
}

fn parse(mail:&ParsedMail<'_>)->Option<(String, Vec<(String,String)>)>{
    if mail.ctype.mimetype!="multipart/report" ||
        !mail.ctype.params.get("report-type")?.eq_ignore_ascii_case("delivery-status") {return None;}
    let part=mail.subparts.get(1)?;
    if part.ctype.mimetype!="message/delivery-status" {return None;}
    let status=part.get_body_raw().ok()?;
    let text=String::from_utf8_lossy(&status).replace("\r\n","\n");
    let mut sections=text.trim().split("\n\n");
    let (fields,_)=mailparse::parse_headers(sections.next()?.as_bytes()).ok()?;
    let mut identities=BTreeSet::new();
    if let Some(original)=mail.subparts.get(2) {
        if matches!(original.ctype.mimetype.as_str(),"message/rfc822"|"text/rfc822-headers"|"message/global"|"message/global-headers"){
            let raw=original.get_body_raw().ok()?;
            let (h,_)=mailparse::parse_headers(&raw).ok()?;
            if !h.get_all_values("Message-ID").is_empty(){identities.insert(unique(&h,"Message-ID")?);}
        }
    }
    for (h,key) in [(&fields,"Original-Message-ID"),(&mail.headers,"Original-Message-ID"),(&mail.headers,"In-Reply-To")]{
        if !h.get_all_values(key).is_empty(){identities.insert(unique(h,key)?);}
    }
    if identities.len()!=1 {return None;}
    let mid=identities.pop_first()?;
    if !mid.starts_with('<') || !mid.ends_with('>') || !mime::valid_message_id(&mid){return None;}
    let rows=sections.filter_map(|block|failure(block.trim())).collect();
    Some((mid,rows))
}

pub(crate) fn index(db:&Connection,id:i64,parsed:&ParsedMail<'_>)->Result<()> {
    if let Some((mid,rows))=parse(parsed){
        for (addr,code) in rows {
            db.execute("INSERT OR REPLACE INTO delivery_failures(notice,original,recipient,code)
                VALUES(?,?,?,?)",params![id,mid,addr,code])?;
        }
    }
    Ok(())
}

fn backfill(store:&Store,db:&Connection,account:i64,c:&AtomicBool)->Result<()> {
    let old=store::rows(db,"SELECT m.id,m.body_state,m.raw_path FROM pending_dsn d
        CROSS JOIN messages m ON m.id=d.notice JOIN folders f ON m.folder_id=f.id
        WHERE m.account_id=? AND m.body_state='full' AND f.trash_root IS NULL
          AND f.kind NOT IN ('trash','junk','drafts','sent','outbox')
          AND NOT EXISTS(SELECT 1 FROM mail_file_notices b WHERE b.message=m.id AND b.reason='Vom Virenschutz gesperrt')",[account])?;
    for m in old {
        ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
        let id=n(&m,"id");
        let Ok(bytes)=mime::bytes(store,&m) else{continue;};
        let tx=db.unchecked_transaction()?;
        if tx.execute("DELETE FROM pending_dsn WHERE notice=?1 AND EXISTS(
              SELECT 1 FROM messages WHERE id=?1 AND raw_path=?2 AND account_id=?3)",
              params![id,s(&m,"raw_path"),account])?==1 {
            if let Ok(parsed)=mailparse::parse_mail(&bytes) {index(&tx,id,&parsed)?;}
        }
        tx.commit()?;
    }
    Ok(())
}

fn local(db:&Connection,account:i64)->Result<Value>{
    // Require all three facts: same sending account, exact original Message-ID
    // in Sent, and the same envelope mailbox in To, Cc or Bcc of that message.
    let rows=store::rows(db,"
        SELECT d.recipient AS address,d.code,m.date,o.recipient,o.cc,o.bcc
        FROM delivery_failures d CROSS JOIN messages m ON m.id=d.notice JOIN folders f ON f.id=m.folder_id
        JOIN accounts a ON a.id=m.account_id
        JOIN messages o ON o.account_id=m.account_id AND o.message_id=d.original AND o.message_id<>''
        JOIN folders ofolder ON ofolder.id=o.folder_id
        WHERE m.account_id=? AND a.enabled=1 AND m.body_state='full' AND f.trash_root IS NULL
          AND f.kind NOT IN ('trash','junk','drafts','sent','outbox')
          AND ofolder.kind='sent' AND ofolder.trash_root IS NULL AND o.sender=a.email COLLATE NOCASE
          AND NOT EXISTS(SELECT 1 FROM mail_file_notices b WHERE b.message=m.id AND b.reason='Vom Virenschutz gesperrt')
        ORDER BY m.date DESC,m.id DESC",[account])?;
    let mut failures=BTreeMap::new();
    for row in rows {
        let address=s(&row,"address");
        if !failures.contains_key(address) && crate::mail_receipts::targets(&row).contains(address){
            failures.insert(address.to_owned(),json!({"address":address,"code":row["code"],"date":row["date"]}));
        }
    }
    Ok(Value::Array(failures.into_values().collect()))
}

fn selected(a:&Value)->Result<Vec<String>>{
    ensure!(a["confirmed"]==true,NOT_CONFIRMED);
    let mut addresses=BTreeSet::new();
    for value in a["addresses"].as_array().context(BAD_ADDRESS)? {
        let addr=value.as_str().context(BAD_ADDRESS)?;
        ensure!(store::valid_email(addr) && !crate::protection::sensitive_text(addr),BAD_ADDRESS);
        addresses.insert(addr.to_lowercase());
    }
    ensure!(!addresses.is_empty(),BAD_ADDRESS);
    Ok(addresses.into_iter().collect())
}

fn decode(addresses:&[String],reply:&Value)->Result<Vec<Value>>{
    let mut records=BTreeMap::<String,Option<&Value>>::new();
    for tip in reply["value"].as_array().context(BAD_REPLY)? {
        let addr=s(&tip["emailAddress"],"address").trim().to_lowercase();
        if addr.is_empty(){continue;}
        // Graph may return recipients out of order. An ambiguous duplicate
        // or alias must never assign another person's status to this address.
        records.entry(addr).and_modify(|v|*v=None).or_insert(Some(tip));
    }
    Ok(addresses.iter().map(|addr|{
        let unavailable=||json!({"address":addr,"unavailable":true});
        let Some(Some(tip))=records.get(addr) else{return unavailable();};
        if !tip["error"].is_null() && !s(&tip["error"],"code").eq_ignore_ascii_case("NoError"){
            return unavailable();
        }
        let external=tip["externalMemberCount"].as_u64();
        let total=tip["totalMemberCount"].as_u64();
        if external.zip(total).is_some_and(|(x,t)|x>t){return unavailable();}
        let away=tip["automaticReplies"]["message"].as_str().map(|msg|!msg.trim().is_empty());
        let full=tip["mailboxFull"].as_bool();
        let restricted=tip["deliveryRestricted"].as_bool();
        let moderated=tip["isModerated"].as_bool();
        if away.is_none() && full.is_none() && external.is_none() && restricted.is_none() && moderated.is_none() {
            return unavailable();
        }
        // Never pass back untrusted OOF HTML or a private auto-reply body.
        json!({"address":addr,"auto_reply":away,"full":full,"external":external,"total":total,
            "restricted":restricted,"moderated":moderated})
    }).collect())
}

fn remote(a:&Value,c:&AtomicBool,mut request:impl FnMut(&Value)->Result<Value>)->Result<Value> {
    let targets=selected(a)?;
    let mut output=Vec::new();
    for batch in targets.chunks(20){
        ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
        let body=json!({"EmailAddresses":batch,
            "MailTipsOptions":"automaticReplies, mailboxFullStatus, externalMemberCount, totalMemberCount, deliveryRestriction, moderationStatus"});
        let reply=request(&body)?;
        output.extend(decode(batch,&reply)?);
    }
    Ok(Value::Array(output))
}

// Use only the contact's explicitly saved work and home slots. A company
// name, an address domain or a legacy primary address is not proof of a type.
// Conflicting records leave that address unclassified.
fn address_types(db:&Connection)->Result<Value>{
    let mut kinds=BTreeMap::<String,u8>::new();
    let mut q=db.prepare("SELECT contact_details FROM contacts WHERE contact_details<>''")?;
    let mut rows=q.query([])?;
    while let Some(row)=rows.next()? {
        let Ok(details)=serde_json::from_str::<Value>(row.get_ref(0)?.as_str()?) else{continue};
        for (field,flag) in [("home_email",1),("work_email",2)] {
            let addr=s(&details,field).trim();
            if store::valid_email(addr) {
                *kinds.entry(addr.to_lowercase()).or_default() |= flag;
            }
        }
    }
    Ok(Value::Object(kinds.into_iter().filter_map(|(email,flag)|Some((email,match flag {
        1=>json!("private"),2=>json!("business"),_=>return None,
    }))).collect()))
}

pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let id=n(a,"account");
    ensure!(id>0,"Bitte ein Absenderkonto einrichten.");
    match s(a,"op"){
        "addressTypes"=>address_types(db),
        "local"=>{backfill(store,db,id,c)?;local(db,id)},
        "microsoft"=>remote(a,c,|body|crate::work_graph::request(store,a,c,"tips","POST","me/getMailTips",body)),
        _=>anyhow::bail!("Ungültige Aktion."),
    }
}

#[cfg(test)]
mod tests{
    use super::*;
    const NOTIFY:&str=concat!(
        "From: Mail Delivery System <postmaster@host.test>\r\n",
        "To: me@local.test\r\nMessage-ID: <failure@host.test>\r\n",
        "MIME-Version: 1.0\r\nContent-Type: multipart/report; report-type=delivery-status; boundary=report\r\n\r\n",
        "--report\r\nContent-Type: text/plain\r\n\r\nDo not extract guess@host.test\r\n",
        "--report\r\nContent-Type: message/delivery-status\r\n\r\nReporting-MTA: dns; server.test\r\n\r\n",
        "Final-Recipient: rfc822; Target@host.test\r\nAction: failed\r\nStatus: 5.1.1\r\n\r\n",
        "Final-Recipient: rfc822; other@host.test\r\nAction: failed\r\nStatus: 5.2.2\r\n\r\n",
        "Final-Recipient: rfc822; delayed@host.test\r\nAction: delayed\r\nStatus: 4.2.0\r\n\r\n",
        "Original-Recipient: rfc822; original@host.test\r\nFinal-Recipient: rfc822; redirected@host.test\r\nAction: failed\r\nStatus: 5.2.3\r\n",
        "--report\r\nContent-Type: text/rfc822-headers\r\n\r\nMessage-ID: <orig@local.test>\r\nFrom: me@local.test\r\n\r\n--report--\r\n");
    #[test]
    fn only_structured_permanent_failures_with_unambiguous_identity(){
        let parse_rows=|raw:&str|parse(&mailparse::parse_mail(raw.as_bytes()).unwrap()).map(|x|x.1).unwrap_or_default();
        assert_eq!(parse_rows(NOTIFY).len(),3);
        assert!(parse_rows(&NOTIFY.replace("multipart/report","multipart/mixed")).is_empty());
        assert!(parse_rows(&NOTIFY.replace("message/delivery-status","text/plain")).is_empty());
        assert!(parse_rows(&NOTIFY.replace("MIME-Version","In-Reply-To: <other@host.test>\r\nMIME-Version")).is_empty());
        assert!(parse_rows(&NOTIFY.replace("Status: 5.","Status: 4.")).is_empty());
        assert!(parse_rows(&NOTIFY.replace("Action: failed","Action: failed\r\nAction: delivered")).is_empty());
        assert_eq!(parse_rows(&NOTIFY.replace("text/rfc822-headers","message/rfc822")).len(),3);
    }
    #[test]
    fn exact_sent_recipient_account_and_notice_backfill()->Result<()>{
        let root=tempfile::tempdir()?;
        let store=Store::open(root.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(81,'me@local.test',1),(82,'other@local.test',1);
            INSERT OR REPLACE INTO settings(key,value) VALUES('guard_attachments','false')")?;
        let inbox=store::folder(&db,Some(81),"Posteingang","inbox",None)?;
        let sent=store::folder(&db,Some(81),"Gesendet","sent",None)?;
        let spam=store::folder(&db,Some(81),"Spam","junk",None)?;
        let id=mime::store_raw(&store,&db,NOTIFY.as_bytes(),inbox,Some(81),None,None)?;
        assert_eq!(local(&db,81)?,json!([]));
        db.execute("INSERT INTO messages(account_id,folder_id,sender,message_id,recipient,cc,bcc,source_key)
            VALUES(81,?,'me@local.test','<orig@local.test>','Someone <target@host.test>, delayed@host.test',
            'another@host.test, redirected@host.test','original@host.test','sent')",[sent])?;
        assert_eq!(local(&db,82)?,json!([]));
        let result=local(&db,81)?;
        assert_eq!(result[0]["address"],"original@host.test","{result}");
        assert_eq!(result[0]["code"],"5.2.3");
        assert_eq!(result[1]["address"],"target@host.test");
        assert_eq!(result[1]["code"],"5.1.1");
        assert_eq!(result.as_array().unwrap().len(),2);
        db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![spam,id])?;
        assert_eq!(local(&db,81)?,json!([]));
        db.execute("UPDATE messages SET folder_id=?,account_id=82 WHERE id=?",params![inbox,id])?;
        assert_eq!(local(&db,81)?,json!([]));
        db.execute("UPDATE messages SET account_id=81 WHERE id=?",[id])?;
        db.execute_batch("DROP TRIGGER delivery_failures_replaced; DROP TABLE delivery_failures; DROP TABLE pending_dsn;")?;
        schema(&db)?;
        assert_eq!(local(&db,81)?,json!([]));
        let args=json!({"op":"local","account":81});
        assert_eq!(command(&store,&db,&args,&AtomicBool::new(false))?,result);
        db.execute("DELETE FROM messages WHERE id=?",[id])?;
        assert_eq!(local(&db,81)?,json!([]));
        Ok(())
    }
    #[test]
    fn graph_requires_action_and_never_uses_index_or_transfers_content()->Result<()>{
        let mut args=json!({"addresses":["to@test.invalid","copy@test.invalid","TO@test.invalid","list@test.invalid","missing@test.invalid"],
            "subject":"Secret","body":"Never send this"});
        let c=AtomicBool::new(false);
        assert!(remote(&args,&c,|_|panic!()).is_err());
        args["confirmed"]=json!(true);
        let rows=remote(&args,&c,|body|{
            assert_eq!(body,&json!({"EmailAddresses":["copy@test.invalid","list@test.invalid","missing@test.invalid","to@test.invalid"],
                "MailTipsOptions":"automaticReplies, mailboxFullStatus, externalMemberCount, totalMemberCount, deliveryRestriction, moderationStatus"}));
            Ok(json!({"value":[
                {"emailAddress":{"address":"To@test.invalid"},"automaticReplies":{"message":"<img src=x>Private"},"mailboxFull":false},
                {"emailAddress":{"address":"list@test.invalid"},"totalMemberCount":22,"externalMemberCount":3},
                {"emailAddress":{"address":"unknown@test.invalid"},"mailboxFull":true},
                {"emailAddress":{"address":"copy@test.invalid"},"mailboxFull":true}
            ]}))
        })?;
        assert_eq!(rows[0]["full"],true);
        assert_eq!(rows[1]["external"],3);
        assert_eq!(rows[1]["total"],22);
        assert_eq!(rows[2]["unavailable"],true);
        assert_eq!(rows[3]["auto_reply"],true);
        assert!(!rows.to_string().contains("Private"));
        args["addresses"]=json!(["bad@address.test\r\nsecret"]);
        assert!(remote(&args,&c,|_|panic!()).is_err());
        Ok(())
    }
    #[test]
    fn graph_ambiguous_partial_failed_and_cancelled()->Result<()>{
        let args=json!({"addresses":["a@h.test","b@h.test"],"confirmed":true});
        let c=AtomicBool::new(false);
        let rows=remote(&args,&c,|_|Ok(json!({"value":[
            {"emailAddress":{"address":"a@h.test"},"mailboxFull":true},
            {"emailAddress":{"address":"A@h.test"},"mailboxFull":false},
            {"emailAddress":{"address":"b@h.test"},"error":{"code":"Failed"},"mailboxFull":true}
        ]})))?;
        assert!(rows.as_array().unwrap().iter().all(|r|r["unavailable"]==true));
        assert!(remote(&args,&c,|_|Ok(json!({}))).is_err());
        let many=(0..41).map(|i|format!("user{i}@h.test")).collect::<Vec<_>>();
        let mut batches=Vec::new();
        let args=json!({"addresses":many,"confirmed":true});
        let rows=remote(&args,&c,|b|{batches.push(b["EmailAddresses"].as_array().unwrap().len());Ok(json!({"value":[]}))})?;
        assert_eq!(batches,vec![20,20,1]);
        assert_eq!(rows.as_array().unwrap().len(),41);
        c.store(true,Ordering::Relaxed);
        assert!(remote(&args,&c,|_|panic!()).is_err());
        Ok(())
    }
    #[test]
    fn address_types_do_not_guess_or_disclose_the_contact_card()->Result<()>{
        let db=Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE contacts(contact_details TEXT)")?;
        for entry in [
            json!({"home_email":"Alex@home.test","work_email":"alex@work.test","mobile":"Secret"}),
            json!({"work_email":"shared@work.test","other_emails":["other@other.test"]}),
            json!({"home_email":"SHARED@work.test"}),
            json!({"work_email":"bad address"}),
        ]{
            db.execute("INSERT INTO contacts VALUES(?)",[entry.to_string()])?;
        }
        db.execute("INSERT INTO contacts VALUES(?)",["malformed"])?;
        assert_eq!(address_types(&db)?,json!({"alex@home.test":"private","alex@work.test":"business"}));
        Ok(())
    }
    #[test]
    fn graph_delivery_and_moderation_have_independent_states()->Result<()>{
        let args=json!({"addresses":["a@h.test","b@h.test","c@h.test","d@h.test"],"confirmed":true});
        let rows=remote(&args,&AtomicBool::new(false),|_|Ok(json!({"value":[
            {"emailAddress":{"address":"C@h.test"},"deliveryRestricted":"true","isModerated":1},
            {"emailAddress":{"address":"B@h.test"},"deliveryRestricted":true},
            {"emailAddress":{"address":"a@h.test"},"isModerated":true},
            {"emailAddress":{"address":"d@h.test"},"deliveryRestricted":false,"isModerated":false}
        ]})))?;
        assert_eq!(rows[0]["moderated"],true);
        assert!(rows[0]["restricted"].is_null());
        assert_eq!(rows[1]["restricted"],true);
        assert!(rows[1]["moderated"].is_null());
        assert_eq!(rows[2]["unavailable"],true);
        assert_eq!(rows[3]["restricted"],false);
        assert_eq!(rows[3]["moderated"],false);
        Ok(())
    }
}
