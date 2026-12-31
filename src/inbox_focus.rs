//! Local inbox classification and offline transport gates. Neither mechanism
//! changes folder membership, read state, spam scoring or sender trust.
use crate::{network, store::{self, n, on, s, Store}};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

pub fn initialize(db:&Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS inbox_choices(
        message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
        focused INTEGER NOT NULL CHECK(focused IN (0,1)));
        CREATE TABLE IF NOT EXISTS inbox_senders(
            owner INTEGER NOT NULL, sender TEXT NOT NULL, focused INTEGER NOT NULL CHECK(focused IN (0,1)),
            PRIMARY KEY(owner,sender)) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS inbox_senders_remove AFTER DELETE ON accounts
            BEGIN DELETE FROM inbox_senders WHERE owner=OLD.id; END;
        CREATE INDEX IF NOT EXISTS inbox_contact_key ON contacts(lower(trim(email)));")?;
    Ok(())
}

// The default is "Relevant" for ordinary correspondence. Only high-confidence
// bulk markers are demoted. Exceptions apply before contacts or content hints.
// Apply before thread grouping, date counts and paging so nothing falls between pages.
const FOCUSED:&str = "coalesce(
    (SELECT i.focused FROM inbox_choices i WHERE i.message=m.id),
    (SELECT b.focused FROM inbox_senders b WHERE b.owner=coalesce(m.account_id,0) AND b.sender=m.sender_key),
    CASE WHEN m.favorite_starred<>0 OR x.pinned=1 OR u.done=0
           OR (m.sender_key<>'' AND EXISTS(SELECT 1 FROM contacts c WHERE lower(trim(c.email))=m.sender_key))
           THEN 1
         WHEN m.sender_key GLOB 'newsletter*@*' OR m.sender_key GLOB 'marketing@*'
           OR m.sender_key GLOB 'angebote@*' OR m.sender_key GLOB 'deals@*'
           OR m.sender_key GLOB 'promotions@*' OR m.sender_key GLOB 'newsletters@*'
           OR lower(m.subject) LIKE '%newsletter%' OR lower(m.subject) LIKE '%sonderangebote%'
           OR lower(m.subject) LIKE '%abverkauf%' OR lower(m.subject) LIKE '%flash sale%'
           OR lower(m.subject) LIKE '%jetzt sparen%' OR lower(m.subject) LIKE '%rabattcode%'
           OR lower(m.subject) LIKE '%unsubscribe%' THEN 0
         ELSE 1 END)";

pub fn filter(a:&Value) -> Option<String> {
    if !matches!(s(a,"kind"),"inbox"|"account_inboxes"|"mailbox_unread") || on(&a["search_active"])
        || !s(a,"query").trim().is_empty() || n(a,"focus_id")>0 { return None; }
    match s(a,"inbox_bucket") {
        "focused" => Some(format!("{FOCUSED}=1")),
        "other" => Some(format!("{FOCUSED}=0")),
        _ => None,
    }
}

pub fn set(db:&Connection,a:&Value) -> Result<Value> {
    let choice=match s(a,"bucket") {
        "focused"=>Some(true), "other"=>Some(false), "auto"=>None,
        _=>anyhow::bail!("Ungültige Posteingangsauswahl."),
    };
    let id=n(a,"id");
    let tx=db.unchecked_transaction()?;
    let row=store::one(&tx,"SELECT m.account_id,m.sender_key FROM mail_sender_keys m JOIN folders f ON m.folder_id=f.id
        WHERE m.id=? AND f.trash_root IS NULL AND (f.kind='inbox' OR f.id IN (SELECT id FROM configured_inboxes))
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",[id])?;
    tx.execute("DELETE FROM inbox_choices WHERE message=?",[id])?;
    match s(a,"scope") {
        "message"=>{
            if let Some(value)=choice {
                tx.execute("INSERT INTO inbox_choices(message,focused) VALUES(?,?)",params![id,value])?;
            }
        }
        "sender"=>{
            let owner=n(&row,"account_id");
            let sender=s(&row,"sender_key");
            ensure!(sender.contains('@') && !sender.contains(['\n','\r','<','>',',',';',' ']),
                "Keine eindeutige Absenderadresse.");
            tx.execute("DELETE FROM inbox_senders WHERE owner=? AND sender=?",params![owner,sender])?;
            if let Some(value)=choice {
                tx.execute("INSERT INTO inbox_senders(owner,sender,focused) VALUES(?,?,?)",params![owner,sender,value])?;
            }
        }
        _=>anyhow::bail!("Ungültige Posteingangsauswahl."),
    }
    tx.commit()?;
    Ok(Value::Null)
}

const OFFLINE:&str="Du arbeitest offline. Wechsle für diese Aktion wieder in den Onlinemodus.";
pub fn offline(db:&Connection)->Result<bool>{
    Ok(crate::comfort28::diagnostic() || on(&store::setting(db,"work_offline",json!(false))?))
}
pub fn require_online(db:&Connection)->Result<()> {
    ensure!(!offline(db)?,OFFLINE);
    Ok(())
}

// Check before claiming an outgoing message, making DNS requests, or opening
// a remote collection. Local calendar writes, cached bodies and drafts stay usable.
pub fn guard(store:&Store,cmd:&str,a:&Value) -> Result<()> {
    if cmd=="setting" && matches!(s(a,"key"),"work_offline"|"focused_inbox") {
        ensure!(a["value"].is_boolean(),"Ungültige Posteingangsauswahl.");
    }
    if matches!(cmd,"dispatchMail"|"sync"|"resumeOffline"|"syncMarked"|"syncFolders"|"offlineFetch"|
        "shareTick"|"syncFeed"|"syncDav"|"send"|"discover"|"account"|"popSwitch"|"imapSwitch"|
        "imapSwitchPreview"|"sharedFolders"|"sharedRights"|"changeSharedRights"|"openSharedFolder"|
        "resumeCalendar"|"msCalendarLogin"|"msCalendarInstall"|"msCalendarRange"|"msGetSchedule"|"saveDav"|
        "appUpdateCheck"|"appUpdateDownload"|"appUpdateInstall") {
        require_online(&store.db()?)?;
    } else if matches!(cmd,"saveItem"|"deleteItem") && matches!(s(a,"table"),"contacts"|"tasks") {
        let db=store.db()?;
        if offline(&db)? {
            let item=if cmd=="deleteItem" {n(a,"id")} else {n(&a["data"],"id")};
            ensure!(n(&a["data"],"dav_source")==0 && !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM dav_links WHERE kind=? AND item=?)",
                params![s(a,"table"),item], |r|r.get::<_,bool>(0))?,OFFLINE);
        }
    }
    Ok(())
}

// With automatic receive turned off, send only already-queued local IMAP changes.
// The ordinary full sync uses these very same two journal flushes.
pub fn resume(store:&Store,cancel:&AtomicBool,progress:&dyn Fn(Value))->Result<Value> {
    let db=store.db()?;
    require_online(&db)?;
    ensure!(!on(&store::setting(&db,"demo_mode",json!(false))?),"Demoprofil ist offline.");
    let accounts=store::rows(&db,"SELECT a.id FROM accounts a WHERE enabled=1 AND protocol='imap'
        AND NOT EXISTS(SELECT 1 FROM shared_accounts sa WHERE sa.account=a.id AND
            (sa.revoked<>0 OR sa.auto_sync=0 OR NOT EXISTS(SELECT 1 FROM accounts own
                WHERE own.id=sa.parent AND own.email=sa.actor COLLATE NOCASE AND own.enabled=1)))
        AND a.id IN (SELECT account_id FROM remote_operations UNION
        SELECT f.account_id FROM folder_jobs j JOIN folders f ON f.id=j.folder_id) ORDER BY a.id",[])?;
    let mut issues=Vec::new();
    for row in accounts {
        if cancel.load(Ordering::Relaxed) || offline(&db)? {break;}
        let id=n(&row,"id");
        let run=(||->Result<()> {
            let _guard=crate::protocol_switch::using(store,id)?;
            let account=store::account(&db,id)?;
            if !on(&account["enabled"]) || s(&account,"protocol")!="imap" {return Ok(());}
            progress(json!({"label":format!("Nachrichtenstatus abgleichen · {}",s(&account,"email"))}));
            let mut session=network::connect_saved(store,&account)?;
            crate::mailboxes::flush(&db,&mut session,id,cancel,&mut issues)?;
            if !cancel.load(Ordering::Relaxed) && !offline(&db)? {
                network::flush(&db,&mut session,id,cancel,&mut issues,None)?;
            }
            let _=session.logout();
            Ok(())
        })();
        if let Err(e)=run {issues.push(e.to_string());}
    }
    Ok(json!({"cancelled":cancel.load(Ordering::Relaxed),"issues":issues}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service;

    fn run(store:&Store,cmd:&str,args:Value)->Result<Value>{
        service::run(store,cmd,&args,&AtomicBool::new(false),&|_|{})
    }
    fn seed(db:&Connection)->Result<()> {
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'one@example.test'),(2,'two@example.test');
            INSERT INTO folders(id,account_id,name,kind) VALUES
            (101,1,'Inbox','inbox'),(102,2,'Inbox','inbox'),(103,1,'Spam','junk');
            INSERT INTO contacts(name,email) VALUES('Team','Team@company.test');
            INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,body_state) VALUES
                (1,1,101,'newsletter@shop.test','News','one','headers'),
                (2,1,101,'Shop <NewsLetter@shop.test>','News','two','headers'),
                (3,2,102,'newsletter@shop.test','News','three','headers'),
                (4,1,101,'noreply@company.test','Ihre Bestellung','four','headers'),
                (5,1,101,'team@company.test','Newsletter','five','headers'),
                (6,1,101,'deals@other.test','Newsletter','six','headers'),
                (7,1,103,'other@shop.test','News','seven','headers');
            UPDATE messages SET starred=1 WHERE id=6;")?;
        Ok(())
    }
    fn ids(db:&Connection,bucket:&str)->Result<Vec<i64>> {
        let q=json!({"kind":"account_inboxes","inbox_bucket":bucket});
        let mut ids=store::selection_ids(db,&q)?;
        ids.sort_unstable();
        let mut displayed=store::list(db,&q)?.iter().map(|m|n(m,"id")).collect::<Vec<_>>();
        displayed.sort_unstable();
        assert_eq!(ids,displayed);
        Ok(ids)
    }
    #[test]
    fn inbox_partition_is_local_persistent_and_scoped_to_mailbox() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        seed(&db)?;
        assert!(!on(&store::summary(&db)?["prefs"]["focused_inbox"]));
        assert_eq!(ids(&db,"")?,[1,2,3,4,5,6]);
        run(&store,"setting",json!({"key":"focused_inbox","value":true}))?;
        assert_eq!(ids(&db,"focused")?,[4,5,6]);
        assert_eq!(ids(&db,"other")?,[1,2,3]);
        run(&store,"setInboxFocus",json!({"id":1,"bucket":"focused","scope":"sender"}))?;
        assert_eq!(ids(&db,"other")?,[3]);
        run(&store,"setInboxFocus",json!({"id":2,"bucket":"other","scope":"message"}))?;
        assert_eq!(ids(&db,"other")?,[2,3]);
        let reopened=Store::open(dir.path())?;
        let again=reopened.db()?;
        assert_eq!(store::summary(&again)?["prefs"]["focused_inbox"],true);
        assert_eq!(ids(&again,"other")?,[2,3]);
        assert_eq!(store::selection_ids(&again,&json!({"kind":"account_inboxes","search_active":true,"inbox_bucket":"other"}))?.len(),6);
        run(&reopened,"setInboxFocus",json!({"id":2,"bucket":"auto","scope":"message"}))?;
        run(&reopened,"setInboxFocus",json!({"id":1,"bucket":"auto","scope":"sender"}))?;
        assert_eq!(ids(&again,"other")?,[1,2,3]);
        assert!(run(&reopened,"setInboxFocus",json!({"id":7,"bucket":"other","scope":"message"})).is_err());
        assert_eq!(again.query_row("SELECT sum(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,7);
        assert_eq!(again.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }

    #[test]
    fn offline_pauses_outbox_sync_and_remote_images_without_changing_trust() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        seed(&db)?;
        run(&store,"setting",json!({"key":"work_offline","value":true}))?;
        assert!(run(&store,"setting",json!({"key":"work_offline","value":"false"})).is_err());
        assert_eq!(store::summary(&db)?["prefs"]["work_offline"],true);
        db.execute_batch("INSERT INTO scheduled_mail(message_id,token,due,state,envelope) VALUES
            (6,'queue',1,'ready','[]'),(5,'uncertain',1,'uncertain','[]');
            INSERT INTO remote_operations(account_id,message_id,source_folder_id,uid,uidvalidity,operation,created)
                VALUES(1,1,101,'1','1','flag_read','');")?;
        assert!(on(&store::summary(&db)?["dispatch"]["pending_changes"]));
        for cmd in ["sync","dispatchMail","offlineFetch","syncMarked","syncFolders","resumeOffline","shareTick",
            "msGetSchedule","syncDav","syncFeed","body","originalHeaders"] {
            let error=run(&store,cmd,json!({"id":1})).unwrap_err();
            assert!(error.to_string().contains("offline"),"{cmd}: {error}");
        }
        run(&store,"saveItem",json!({"table":"tasks","data":{"title":"Lokale Aufgabe"}}))?;
        let args=json!({"id":1,"urls":["https://invalid.invalid/picture.png"],"once":true});
        let (files,failures)=crate::images::load_files(&db,&args)?;
        assert!(files.is_empty());
        assert_eq!(failures["https://invalid.invalid/picture.png"],"offline");
        assert!(crate::images::load_files(&db,&json!({"id":1,"urls":[]})).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail WHERE state IN ('ready','uncertain')",[],|row|row.get::<_,i64>(0))?,2);
        db.execute("UPDATE accounts SET enabled=0 WHERE id=1",[])?;
        run(&store,"setting",json!({"key":"work_offline","value":false}))?;
        assert_eq!(run(&store,"resumeOffline",json!({}))?["issues"],json!([]));
        assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }
}
