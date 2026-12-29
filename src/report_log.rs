//! Local provenance of manually prepared reports. No recipient is inferred from
//! the suspicious message. A queued draft is never proof of SMTP acceptance.
use crate::{mime, store::{self, n, s}};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const STALE: &str = "Die Meldung wurde geändert. Bitte öffne den Dialog erneut.";

pub fn schema(db:&Connection) -> Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS report_endpoints(
            account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
            email TEXT NOT NULL, provider TEXT NOT NULL
        );
        CREATE TABLE IF NOT EXISTS report_history(
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            account INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
            original INTEGER REFERENCES messages(id) ON DELETE SET NULL,
            digest TEXT NOT NULL, provider TEXT NOT NULL,
            draft INTEGER UNIQUE REFERENCES messages(id) ON DELETE SET NULL,
            created INTEGER NOT NULL DEFAULT (unixepoch()), sent_at INTEGER,
            modified INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX IF NOT EXISTS report_inbox ON report_history(account,digest,id);
        CREATE INDEX IF NOT EXISTS report_source ON report_history(original);")?;
    Ok(())
}

pub fn endpoint(db:&Connection,account:i64,email:&str,provider:&str)->Result<()> {
    ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=? AND email=?)",
        params![account,email],|r|r.get::<_,bool>(0))?,STALE);
    if provider.is_empty() {
        db.execute("DELETE FROM report_endpoints WHERE account=?",[account])?;
    } else {
        db.execute("INSERT INTO report_endpoints(account,email,provider) VALUES(?,?,?)
            ON CONFLICT(account) DO UPDATE SET email=excluded.email,provider=excluded.provider",
            params![account,email,provider])?;
    }
    Ok(())
}

pub fn active(db:&Connection,account:i64,digest:&str)->Result<i64> {
    Ok(db.query_row("SELECT COALESCE(max(id),0) FROM report_history WHERE account IS NULLIF(?,0)
        AND digest=? AND (sent_at IS NOT NULL OR draft IS NOT NULL)",params![account,digest],|r|r.get(0))?)
}

pub fn record(db:&Connection,args:&Value,account:i64,draft:i64,digest:&str,provider:&str)->Result<()> {
    let repeated=active(db,account,digest)?;
    ensure!(repeated==0 || repeated==n(args,"repeat_id"),STALE);
    if args.get("account").is_some() {
        ensure!(n(args,"account")==account,STALE);
    }
    db.execute("INSERT INTO report_history(account,original,digest,provider,draft) VALUES(NULLIF(?,0),?,?,?,?)",
        params![account,n(args,"id"),digest,provider,draft])?;
    Ok(())
}

// The log holds a content fingerprint and filing information, never another
// copy of the EML, user comments or even subject. Join the live subject only.
pub fn query(db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    let source=if id>0 {store::one(db,
        "SELECT coalesce(m.account_id,0) account,coalesce(a.email,'') email, m.raw_path,
          coalesce(p.provider,'') provider FROM messages m LEFT JOIN accounts a ON a.id=m.account_id
          LEFT JOIN report_endpoints p ON p.account=a.id AND a.email=p.email WHERE m.id=?",[id])?
    } else {json!({})};
    let email=s(&source,"email");
    let account=n(&source,"account");
    let digest=s(&source,"raw_path").strip_prefix("raw/").and_then(|v|v.strip_suffix(".eml")).unwrap_or_default();
    let repeated=if id>0 {active(db,account,digest)?} else {0};
    let mut rows=store::rows(db,"SELECT h.id,h.provider,h.created,h.sent_at,
        coalesce(m.subject,'') subject,coalesce(a.email,'') email,
        CASE WHEN h.sent_at IS NOT NULL THEN 'sent'
             WHEN h.modified=1 THEN 'modified'
             WHEN h.draft IS NULL OR f.kind='trash' THEN 'removed'
             WHEN q.state IS NOT NULL THEN q.state
             WHEN f.kind='drafts' THEN 'draft' ELSE 'moved' END status
        FROM report_history h LEFT JOIN messages m ON m.id=h.original
        LEFT JOIN accounts a ON a.id=h.account
        LEFT JOIN messages d ON d.id=h.draft LEFT JOIN folders f ON f.id=d.folder_id
        LEFT JOIN scheduled_mail q ON q.message_id=d.id
        WHERE (?1=0 OR (h.account IS NULLIF(?2,0) AND (h.original=?1 OR h.digest=?3)))
        AND (?4=0 OR h.id<?4) ORDER BY h.id DESC LIMIT 21",
        params![id,account,digest,n(a,"before")])?;
    let more=rows.len()>20;
    rows.truncate(20);
    let list=if id>0 {vec![]} else {
        store::rows(db,"SELECT a.id,a.email,coalesce(p.provider,'') provider FROM accounts a
            LEFT JOIN report_endpoints p ON p.account=a.id AND p.email=a.email ORDER BY a.id",[])?
    };
    Ok(json!({"accounts":list,"account":account,"email":email,"provider":source["provider"],
              "repeat_id":repeated,"rows":rows,"more":more}))
}

pub fn follow(db:&Connection,old:i64,new:i64)->Result<()> {
    if old>0 && old!=new {
        db.execute("UPDATE report_history SET draft=? WHERE draft=? AND sent_at IS NULL",params![new,old])?;
    }
    Ok(())
}

// A user can edit the draft freely. If they repurpose it, never count a
// different message as having reported the original to the selected provider.
pub fn check(db:&Connection,old:i64,mail:&lettre::Message)->Result<Option<bool>> {
    if old<=0{return Ok(None);}
    let Some((provider,digest))=db.query_row(
        "SELECT provider,digest FROM report_history WHERE draft=? AND sent_at IS NULL",[old],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?))).optional()? else{return Ok(None);};
    let to=mail.envelope().to();
    if to.len()!=1 || !to[0].to_string().eq_ignore_ascii_case(&provider){return Ok(Some(false));}
    let bytes=mail.formatted();
    let matches=mailparse::parse_mail(&bytes).is_ok_and(|msg|msg.subparts.iter().any(|part|{
        let disposition=part.get_content_disposition();
        disposition.params.get("filename").is_some_and(|p|p.eq_ignore_ascii_case("Original.eml"))
          && part.get_body_raw().is_ok_and(|data|mime::digest(&data)==digest)
    }));
    Ok(Some(matches))
}

pub fn queued(db:&Connection,old:i64,new:i64,valid:Option<bool>)->Result<()> {
    if let Some(matches)=valid {
        db.execute("UPDATE report_history SET draft=?,modified=? WHERE draft=? AND sent_at IS NULL",
            params![new,!matches,old])?;
    }
    Ok(())
}

// Called only after send_raw has confirmed delivery to the outgoing server.
// A later failure filing the Sent copy must not undo the confirmed status.
pub fn direct(db:&Connection,old:i64,valid:Option<bool>)->Result<()> {
    if let Some(matches)=valid {
        db.execute("UPDATE report_history SET sent_at=CASE WHEN ? THEN unixepoch() END,
            modified=?,draft=NULL WHERE draft=? AND sent_at IS NULL",params![matches,!matches,old])?;
    }
    Ok(())
}
pub fn accepted(db:&Connection,id:i64)->Result<()> {
    db.execute("UPDATE report_history SET sent_at=unixepoch(),draft=NULL
        WHERE draft=? AND sent_at IS NULL AND modified=0",[id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compose,dispatch_rules,outbox,store::Store};

    fn setup(root:&std::path::Path)->Result<(Store,i64,i64)> {
        let p=Store::open(root)?;
        let db=p.db()?;
        store::set(&db,"guard_attachments",&json!(false))?;
        db.execute_batch("INSERT INTO accounts(id,email,username) VALUES(1,'me@example.test','me'),(2,'other@example.test','other');")?;
        let original=b"From: sender@example.test\r\nTo: me@example.test\r\nSubject: Example\r\n\r\nExample message\r\n";
        let folder=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
        let id=mime::store_raw(&p,&db,original,folder,Some(1),None,None)?;
        let draft=dispatch_rules::report(&p,&db,&json!({
            "account":1,"id":id,"provider":"abuse@example.test","confirmed":true,
            "remember":true,"email":"me@example.test","comment":"Prüfhinweis"
        }))?;
        Ok((p,id,n(&draft,"draft")))
    }

    fn send(db:&Connection,draft:i64)->Result<Value>{
        let file:i64=db.query_row("SELECT id FROM attachments WHERE message_id=?",[draft],|r|r.get(0))?;
        Ok(json!({"to":"abuse@example.test","draft_id":draft,"account_id":1,
            "mail_format":"plain","text":"Bitte prüfen.","subject":"Phishingverdacht",
            "files":[{"id":file}],"due":chrono::Utc::now().timestamp(),
            "token":uuid::Uuid::new_v4().to_string()}))
    }

    #[test]
    fn report_survives_restart_and_warns_without_automatic_send()->Result<()> {
        let root=tempfile::tempdir()?;
        let (p,id,draft)=setup(root.path())?;
        let db=p.db()?;
        let changed=compose::deliver(&p,&send(&db,draft)?,true)?;
        let draft=n(&changed,"id");
        drop(db);drop(p);
        let reopened=Store::open(root.path())?;
        let db=reopened.db()?;
        let row=query(&db,&json!({"id":id}))?;
        assert_eq!(row["provider"],"abuse@example.test");
        assert_eq!(row["rows"][0]["status"],"draft");
        assert!(n(&row,"repeat_id")>0);
        let mut args=json!({"id":id,"account":1,"provider":"abuse@example.test","confirmed":true});
        let warning=dispatch_rules::report(&reopened,&db,&args)?;
        assert_eq!(warning["repeat_id"],row["repeat_id"]);
        assert!(warning["draft"].is_null());
        let list=query(&db,&json!({}))?;
        assert_eq!(list["accounts"][1]["provider"],"");
        assert_eq!(list["rows"].as_array().unwrap().len(),1);
        assert!(dispatch_rules::save(&db,&json!({"provider":"","rules":[],"endpoints":[
          {"id":1,"email":"me@example.test","provider":"change@example.test"},
          {"id":2,"email":"other@example.test","provider":"x@example.test,y@example.test"}]})).is_err());
        assert_eq!(query(&db,&json!({"id":id}))?["provider"],"abuse@example.test");
        let queued=n(&outbox::enqueue(&reopened,&send(&db,draft)?)?,"id");
        assert_eq!(query(&db,&json!({}))?["rows"][0]["status"],"ready");
        outbox::change(&db,queued,"cancel",0)?;
        assert_eq!(query(&db,&json!({}))?["rows"][0]["status"],"draft");
        let mut form=send(&db,queued)?;
        form["files"]=json!([]);
        let modified=n(&outbox::enqueue(&reopened,&form)?,"id");
        assert_eq!(outbox::claim(&db,i64::MAX)?,Some(modified));
        outbox::accepted(&db,modified,1)?;
        assert_eq!(query(&db,&json!({}))?["rows"][0]["status"],"modified");
        args["repeat_id"]=row["repeat_id"].clone();
        assert!(dispatch_rules::report(&reopened,&db,&args)?["draft"].is_i64());
        assert!(dispatch_rules::report(&reopened,&db,&args)?["draft"].is_null());
        Ok(())
    }

    #[test]
    fn direct_report_confirmation_keeps_no_private_note_in_log()->Result<()> {
        let root=tempfile::tempdir()?;
        let (p,id,draft)=setup(root.path())?;
        let db=p.db()?;
        let form=send(&db,draft)?;
        let generate=|form:&Value|->Result<Option<bool>>{
            let mail=compose::build(&p,&db,form,&store::account(&db,1)?,false)?.0;
            check(&db,draft,&mail)
        };
        let mut different=form.clone();
        different["to"]="someone@example.test".into();
        assert_eq!(generate(&different)?,Some(false));
        let valid=generate(&form)?;
        assert_eq!(valid,Some(true));
        direct(&db,draft,valid)?;
        db.execute("DELETE FROM messages WHERE id IN (?1,?2)",params![draft,id])?;
        let log=query(&db,&json!({}))?;
        assert_eq!(log["rows"][0]["status"],"sent");
        assert!(!log.to_string().contains("Prüfhinweis"));
        Ok(())
    }

    #[test]
    #[ignore="Uses a local test fixture for SMTP and IMAP over TLS"]
    fn report_marked_sent_only_after_smtp_acceptance()->Result<()> {
        let root=tempfile::tempdir()?;
        let (p,source,draft)=setup(root.path())?;
        let db=p.db()?;
        let smtp=std::env::var("SIONI_TEST_SMTP")?.parse::<u16>()?;
        let imap=std::env::var("SIONI_TEST_IMAP")?.parse::<u16>()?;
        db.execute("UPDATE accounts SET smtp_host='localhost',imap_host='localhost',smtp_port=?,imap_port=? WHERE id=1",params![smtp,imap])?;
        let mid=n(&outbox::enqueue(&p,&send(&db,draft)?)?,"id");
        let history=||query(&db,&json!({"id":source}));
        assert_eq!(history()?["rows"][0]["status"],"ready");
        let result=outbox::dispatch_with_credentials(&p,|_|{
            assert_eq!(history()?["rows"][0]["status"],"sending");
            Ok("test-only".into())
        })?;
        assert_eq!(result["sent"],true,"{result}");
        assert!(result["warning"].is_null(),"{result}");
        assert_eq!(store::message(&db,mid)?["uid"],"41");
        assert_eq!(history()?["rows"][0]["status"],"sent");
        assert!(history()?["rows"][0]["sent_at"].is_i64());
        Ok(())
    }
}
