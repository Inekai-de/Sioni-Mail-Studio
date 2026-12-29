//! Local delivery preferences and a phishing-report draft. A report never
//! retrieves headers, changes sender trust, creates a queue entry or sends mail.
use crate::{
    attachment_guard::{self, Verdict},
    compose, language::Language, mime,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const PREF: &str = "dispatch_rules";
const INVALID: &str = "Bitte eine gültige Regel mit einer Verzögerung in ganzen Minuten eingeben.";
const PROVIDER: &str = "Bitte genau eine gültige Meldeadresse eingeben.";

pub fn options(db:&Connection) -> Result<Value> {
    store::setting(db,PREF,json!({"rules":[],"provider":""}))
}

fn domain(input:&str) -> Option<String> {
    let host=input.strip_prefix('@').unwrap_or(input);
    if host.contains(['/',':','%','@','?','#','*','\\']) || crate::protection::sensitive_text(host) {return None;}
    let url::Host::Domain(host)=url::Host::parse(host).ok()? else {return None;};
    if !host.contains('.') || host.len()>253 || !host.split('.').all(|part|
        !part.is_empty() && part.len()<=63 && !part.starts_with('-') && !part.ends_with('-')
            && part.bytes().all(|ch|ch.is_ascii_alphanumeric() || ch==b'-')) {return None;}
    Some(host)
}
fn address(input:&str) -> Option<String> {
    if !store::valid_email(input) || crate::protection::sensitive_text(input) {return None;}
    let (local,host)=input.rsplit_once('@')?;
    Some(format!("{}@{}",local.to_lowercase(),domain(host)?))
}
fn provider(input:&str) -> Result<&str> {
    let value=input.trim();
    ensure!(address(value).is_some() && !input.chars().any(char::is_control),PROVIDER);
    Ok(value)
}
pub fn save(db:&Connection,args:&Value) -> Result<Value> {
    let source=args["rules"].as_array().context(INVALID)?;
    let target=args["provider"].as_str().context(PROVIDER)?;
    let target=if target.trim().is_empty(){""}else{provider(target)?};
    let mut rules=Vec::new();
    for rule in source {
        let kind=s(rule,"kind");
        let text=s(rule,"value").trim();
        let minutes=n(rule,"minutes");
        ensure!(!text.is_empty() && !text.chars().any(char::is_control) && (1..=3653*1440).contains(&minutes),INVALID);
        let value=match kind {
            "recipient"=>address(text).context("Bitte eine gültige E-Mail-Adresse eingeben.")?,
            "domain"=>domain(text).context("Bitte eine gültige Empfängerdomain eingeben.")?,
            "subject"=>text.to_owned(),
            _=>anyhow::bail!(INVALID),
        };
        rules.push(json!({"kind":kind,"value":value,"minutes":minutes}));
    }
    let settings=json!({"rules":rules,"provider":target});
    let tx=db.unchecked_transaction()?;
    if let Some(changes)=args.get("endpoints") {
        for entry in changes.as_array().context(PROVIDER)? {
            let item=entry["provider"].as_str().context(PROVIDER)?;
            let target=if item.trim().is_empty(){""}else{provider(item)?};
            crate::report_log::endpoint(&tx,n(entry,"id"),s(entry,"email"),target)?;
        }
    }
    store::set(&tx,PREF,&settings)?;
    tx.commit()?;
    Ok(settings)
}

// Match parsed mailboxes, never nicknames or a suffix of an unrelated domain.
// Sending to a subdomain requires its own rule. Subject matching is literal.
fn delay(db:&Connection,form:&Value)->Result<i64>{
    if form["calendar"]["auto_decline"]==true {return Ok(0);}
    let prefs=options(db)?;
    let rules=prefs["rules"].as_array().context(INVALID)?;
    if rules.is_empty(){return Ok(0);}
    let mut emails=Vec::new();
    for key in ["to","cc","bcc"] {
        for mailbox in compose::recipients(s(form,key))? {
            if let Some(email)=address(&mailbox.email.to_string()){emails.push(email);}
        }
    }
    let subject=s(form,"subject").to_lowercase();
    let mut seconds=0;
    for rule in rules {
        let key=s(rule,"value");
        let matches=match s(rule,"kind"){
            "recipient"=>emails.iter().any(|email|email==key),
            "domain"=>emails.iter().any(|email|email.rsplit_once('@').is_some_and(|(_,host)|host==key)),
            "subject"=>subject.contains(&key.to_lowercase()),
            _=>anyhow::bail!(INVALID),
        };
        if matches {
            let minutes=n(rule,"minutes");
            ensure!((1..=3653*1440).contains(&minutes),INVALID);
            seconds=seconds.max(minutes*60);
        }
    }
    Ok(seconds)
}

pub(crate) fn due(db:&Connection,form:&Value,now:i64,requested:i64)->Result<i64>{
    if form["manual_schedule"]==true {return Ok(requested);}
    let seconds=delay(db,form)?;
    Ok(if seconds==0 {requested} else {requested.max(now+seconds)})
}

pub fn direct(store:&Store,db:&Connection,args:&Value) -> Result<Value> {
    let seconds=delay(db,args)?;
    if seconds==0 {return compose::deliver(store,args,false);}
    // The composer may have undo disabled. Delayed sends still use the same
    // persistent queue, allowing cancellation, review and manual rescheduling.
    let mut form=args.clone();
    form["due"]=(chrono::Utc::now().timestamp()+seconds).into();
    if !form["token"].is_string(){form["token"]=uuid::Uuid::new_v4().to_string().into();}
    crate::outbox::enqueue(store,&form)
}

pub fn report(store:&Store,db:&Connection,args:&Value)->Result<Value>{
    ensure!(args["confirmed"]==true,"Bitte die Weitergabe der vollständigen Originalnachricht bestätigen.");
    let recipient=provider(s(args,"provider"))?;
    let id=n(args,"id");
    let source=store::one(db,"SELECT m.account_id,m.raw_path,m.body_state FROM messages m
        JOIN folders f ON m.folder_id=f.id WHERE m.id=? AND f.kind NOT IN ('sent','drafts','outbox')
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",[id])?;
    ensure!(s(&source,"body_state")!="blocked","Vom Virenschutz gesperrt");
    ensure!(s(&source,"body_state")=="full" && !s(&source,"raw_path").is_empty(),
        "Für die Meldung muss die vollständige Originalnachricht lokal vorliegen.");
    let path=store.local_file(s(&source,"raw_path"),"raw")?;
    let bytes=attachment_guard::read_file(&path)?;
    ensure!(mime::header_end(&bytes).is_some(),"Die Originalnachricht ist unvollständig.");
    let digest=mime::digest(&bytes);
    let verify=|conn:&Connection| -> Result<()> {
        ensure!(conn.query_row("SELECT EXISTS(SELECT 1 FROM messages m WHERE m.id=? AND m.account_id IS ? AND m.raw_path=?
                AND m.body_state='full' AND NOT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)
                AND NOT EXISTS(SELECT 1 FROM mail_file_notices WHERE message=m.id AND reason='Vom Virenschutz gesperrt'))",
                params![id,source["account_id"].as_i64(),s(&source,"raw_path"),digest],|row|row.get::<_,bool>(0))?,
            "Das Original wurde geändert oder vom Virenschutz gesperrt.");
        Ok(())
    };
    verify(db)?;
    let source_account=n(&source,"account_id");
    let previous=crate::report_log::active(db,source_account,&digest)?;
    if previous!=0 && previous!=n(args,"repeat_id") {
        return Ok(json!({"repeat_id":previous}));
    }
    if attachment_guard::enabled(db)? {
        let (verdict,part)=mime::inspect_forward(&bytes).unwrap_or((Verdict::Incomplete,String::new()));
        if verdict==Verdict::Blocked {
            attachment_guard::record(db,id,&part,verdict)?;
            anyhow::bail!("Vom Virenschutz gesperrt");
        }
        let token=format!("{digest}/{}",verdict.label());
        if verdict!=Verdict::Clear && s(args,"reviewed")!=token {
            return Ok(json!({"review":token,"detail":verdict.label()}));
        }
    }
    let default=store::setting(db,"default_sender",json!(0))?.as_i64().unwrap_or(0);
    let account_id=db.query_row("SELECT id FROM accounts WHERE enabled=1 ORDER BY (id=?1) DESC,(id=?2) DESC,id LIMIT 1",
        params![n(&source,"account_id"),default],|r|r.get::<_,i64>(0)).optional()?
        .context("Bitte zuerst ein E-Mail-Konto einrichten.")?;
    let account=store::account(db,account_id)?;
    let lang=Language::saved(db)?;
    let mut body=lang.label("Bitte prüfen Sie die angehängte Originalnachricht auf Phishing. Sie enthält die vollständigen Nachrichtenkopfzeilen.").to_string();
    let note=s(args,"comment").trim();
    if !note.is_empty(){body.push_str("\n\n"); body.push_str(note);}
    let form=json!({"to":recipient,"mail_format":"plain","subject":lang.label("Phishingverdacht"),"text":body});
    let (mail,_)=compose::build_with_messages(store,db,&form,&account,true,vec![("Original.eml".into(),bytes)])?;
    let folder=store::folder(db,Some(account_id),"Entwürfe","drafts",None)?;
    let draft=mime::store_prepared_draft(store,db,&mail.formatted(),folder,Some(account_id),&|tx,draft| {
        verify(tx)?;
        let file:String=tx.query_row("SELECT path FROM attachments WHERE message_id=? AND filename='Original.eml' AND is_attachment=1",
            [draft],|r|r.get(0)).context("Die Originalnachricht konnte nicht vollständig angehängt werden.")?;
        let copy=attachment_guard::read_file(&store.local_file(&file,"attachments")?)?;
        ensure!(mime::digest(&copy)==digest,"Die Originalnachricht konnte nicht vollständig angehängt werden.");
        tx.execute("UPDATE messages SET recipient=?,cc='',bcc='',unread=0,read_origin='draft',read_origin_at=unixepoch() WHERE id=?",params![recipient,draft])?;
        store::set(tx,&format!("draft_extra_{draft}"),&json!({"mail_format":"plain","is_reply":false,"bcc":""}))?;
        crate::report_log::record(tx,args,source_account,draft,&digest,recipient)?;
        if args["remember"]==true {
            if source_account>0 && args.get("account").is_some() {
                crate::report_log::endpoint(tx,source_account,s(args,"email"),recipient)?;
            } else {
                // Older clients and imported mail without an account use the shared default.
                let mut prefs=options(tx)?;
                prefs["provider"]=recipient.into();
                store::set(tx,PREF,&prefs)?;
            }
        }
        Ok(())
    })?;
    Ok(json!({"draft":draft,"account_id":account_id}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn run(store:&Store,cmd:&str,args:Value)->Result<Value>{
        crate::service::run(store,cmd,&args,&AtomicBool::new(false),&|_|{})
    }
    fn configure(store:&Store)->Result<()> {
        store.db()?.execute("INSERT INTO accounts(id,email,enabled) VALUES(1,'me@example.test',1)",[])?;
        run(store,"setDispatchOptions",json!({"provider":"report@security.test","rules":[
            {"kind":"recipient","value":"Officer@Bank.test","minutes":7},
            {"kind":"domain","value":"@partner.test","minutes":5},
            {"kind":"subject","value":"Freigabe","minutes":12}
        ]}))?;
        Ok(())
    }

    #[test]
    fn exact_addresses_all_envelope_fields_longest_rule_and_manual_overrides() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=Store::open(home.path())?;
        configure(&store)?;
        let db=store.db()?;
        assert_eq!(delay(&db,&json!({"to":"Officer@BANK.test"}))?,420);
        assert_eq!(delay(&db,&json!({"cc":"Office <OFFICER@bank.test>"}))?,420);
        assert_eq!(delay(&db,&json!({"bcc":"boss@partner.test"}))?,300);
        assert_eq!(delay(&db,&json!({"to":"a@sub.partner.test,b@evilpartner.test,c@partner.test.invalid"}))?,0);
        assert_eq!(delay(&db,&json!({"to":"\"Officer@bank.test\" <person@else.test>"}))?,0);
        let mut f=json!({"to":"a@partner.test","bcc":"officer@bank.test","subject":"AW: FREIGABE"});
        assert_eq!(due(&db,&f,100,105)?,820);
        assert_eq!(due(&db,&f,100,930)?,930);
        f["manual_schedule"]=true.into();
        assert_eq!(due(&db,&f,100,110)?,110);
        f["calendar"]=json!({"auto_decline":true});
        assert_eq!(delay(&db,&f)?,0);
        let saved=options(&db)?;
        for invalid in [json!({"provider":"a@b.test,b@c.test","rules":[]}),
            json!({"provider":"x@example.test\r\nBcc: extra@example.test","rules":[]}),
            json!({"provider":"","rules":[{"kind":"domain","value":"*.example.test","minutes":5}]}),
            json!({"provider":"","rules":[{"kind":"subject","value":"A","minutes":0}]})] {
            assert!(save(&db,&invalid).is_err());
        }
        assert_eq!(options(&db)?,saved);
        Ok(())
    }

    #[test]
    fn delivery_without_undo_is_queued_exactly_once_and_can_be_changed_or_cancelled() -> Result<()> {
        let root=tempfile::tempdir()?;
        let store=Store::open(root.path())?;
        configure(&store)?;
        let db=store.db()?;
        store::set(&db,"undo_seconds",&json!(0))?;
        let form=json!({"token":uuid::Uuid::new_v4().to_string(),"account_id":1,"subject":"Freigabe",
            "to":"person@example.test","text":"Local test","mail_format":"plain"});
        let start=chrono::Utc::now().timestamp();
        let reply=run(&store,"send",form.clone())?;
        let id=n(&reply,"id");
        assert!(id>0 && n(&reply,"due")>=start+720);
        assert_eq!(run(&store,"send",form)?["id"],id);
        assert_eq!(crate::outbox::claim(&db,start+700)?,None);
        let reopened=Store::open(root.path())?;
        let outbox=run(&reopened,"list",json!({"kind":"outbox"}))?;
        assert_eq!(outbox.as_array().unwrap().len(),1);
        assert_eq!(outbox[0]["send_due"],reply["due"]);
        run(&reopened,"changeDispatch",json!({"id":id,"op":"schedule","due":start+180}))?;
        assert_eq!(store::message(&db,id)?["send_due"],start+180);
        run(&reopened,"changeDispatch",json!({"id":id,"op":"cancel"}))?;
        assert_eq!(store::message(&db,id)?["folder_kind"],"drafts");
        assert_eq!(crate::outbox::claim(&db,start+9999)?,None);
        Ok(())
    }

    #[test]
    fn phishing_report_is_plain_local_draft_with_byte_exact_original_and_private_headers() -> Result<()> {
        let root=tempfile::tempdir()?;
        let store=Store::open(root.path())?;
        configure(&store)?;
        let db=store.db()?;
        store::set(&db,"guard_attachments",&json!(false))?;
        store::set(&db,"work_offline",&json!(true))?;
        let inbox=store::folder(&db,Some(1),"Eingang","inbox",None)?;
        for body in ["Line one\r\nLine two\r\n","Äöü & Unicode\n","End without final newline"] {
            let bytes=format!("Received: from sender.test by mailhost.example\r\nAuthentication-Results: mailhost.example; spf=fail\r\nFrom: phish@sender.test\r\nReply-To: stranger@sender.test\r\nTo: me@example.test\r\nBcc: other@company.test\r\nSubject: Payment\r\nContent-Type: text/plain; charset=UTF-8\r\n\r\n{body}").into_bytes();
            let id=mime::store_raw(&store,&db,&bytes,inbox,Some(1),None,None)?;
            let target="security@report.test";
            let mut args=json!({"id":id,"provider":target,"remember":true});
            assert!(run(&store,"reportPhishing",args.clone()).is_err());
            args["confirmed"]=true.into();
            let result=run(&store,"reportPhishing",args)?;
            let draft=n(&result,"draft");
            let saved=store::message(&db,draft)?;
            assert_eq!(saved["folder_kind"],"drafts");
            assert_eq!(saved["recipient"],target);
            assert_eq!(saved["bcc"],"");
            assert_eq!(saved["cc"],"");
            assert!(!s(&saved,"body_text").contains("phish@sender.test"));
            let row=store::one(&db,"SELECT id,path FROM attachments WHERE message_id=?",[draft])?;
            assert_eq!(std::fs::read(store.local_file(s(&row,"path"),"attachments")?)?,bytes);
            let outgoing=json!({"to":target,"subject":"Report","text":"Review","files":[{"id":row["id"]}]});
            let msg=compose::build(&store,&db,&outgoing,&store::account(&db,1)?,false)?.0.formatted();
            let rebuilt=mailparse::parse_mail(&msg)?;
            assert_eq!(rebuilt.subparts.last().unwrap().get_body_raw()?,bytes);
            assert_eq!(options(&db)?["rules"].as_array().unwrap().len(),3);
            assert_eq!(options(&db)?["provider"],target);
            assert_eq!(store::message(&db,id)?["folder_id"],inbox);
            assert_eq!(store::message(&db,id)?["unread"],1);
        }
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,usize>(0))?,0);
        Ok(())
    }
    #[test]
    fn phishing_report_rejects_missing_blocked_or_multiple_recipients() -> Result<()> {
        let root=tempfile::tempdir()?;
        let store=Store::open(root.path())?;
        configure(&store)?;
        let db=store.db()?;
        let folder=store::folder(&db,Some(1),"Spam","junk",None)?;
        let source=mime::store_raw(&store,&db,b"From: mail@example.test\r\nSubject: test\r\n\r\nText",folder,Some(1),None,None)?;
        let mut args=json!({"id":source,"provider":"x@test.example,y@test.example","confirmed":true});
        assert!(report(&store,&db,&args).is_err());
        args["provider"]="x@test.example".into();
        attachment_guard::record(&db,source,"attachment",Verdict::Blocked)?;
        assert!(report(&store,&db,&args).is_err());
        db.execute("INSERT INTO messages(account_id,folder_id,body_state,source_key) VALUES(1,?,'headers','pending')",[folder])?;
        args["id"]=db.last_insert_rowid().into();
        let error=report(&store,&db,&args).unwrap_err();
        assert!(error.to_string().contains("lokal"));
        assert_eq!(db.query_row("SELECT count(*) FROM messages m JOIN folders f ON m.folder_id=f.id WHERE f.kind='drafts'",[],|r|r.get::<_,usize>(0))?,0);
        Ok(())
    }
}
