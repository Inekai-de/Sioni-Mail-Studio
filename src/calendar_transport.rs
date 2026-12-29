use crate::{calendar_share, network, store::{self,n,on,rows,s,Store}};
use anyhow::{ensure,Result};
use lettre::{message::{header::{ContentType, HeaderName, HeaderValue}, MultiPart, SinglePart}, Message,Transport};
use rusqlite::{params,Connection,OptionalExtension};
use serde_json::{json,Value};
use std::{collections::HashSet, io::{Read,Write}, sync::{atomic::{AtomicBool,Ordering},Mutex}};

pub(crate) fn message(job:&Value) -> Result<Message> {
    let packet:Value=serde_json::from_str(s(job,"packet"))?;
    let invite=s(job,"op")=="invite";
    let subject=if invite {"Einladung zum gemeinsamen Kalender"} else {"Sioni · Kalenderabgleich"};
    let text=if invite {
        format!("{} möchte einen Kalender zum Lesen mit dir teilen.\n\nÖffne in Sioni Mail Studio den Kalender und wähle bei der Einladung „Verbinden“. Erst nach deiner Zustimmung werden Termine übertragen.",s(&packet,"from"))
    } else {"Diese Nachricht gleicht eine persönliche Kalenderfreigabe in Sioni Mail Studio ab.".into()};
    let content=SinglePart::builder().header(ContentType::parse(calendar_share::MIME)?).body(s(job,"packet").as_bytes().to_vec());
    Ok(Message::builder().from(s(&packet,"from").parse()?).to(s(&packet,"to").parse()?).subject(subject)
        .message_id(Some(format!("<{}@kalender.sioni>",uuid::Uuid::new_v4())))
        .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("X-Sioni-Kalender"),"1".into()))
        .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("Auto-Submitted"),"auto-generated".into()))
        .multipart(MultiPart::mixed().singlepart(SinglePart::plain(text)).singlepart(content))?)
}
fn send_queue(db:&Connection, force:bool, cancel:&AtomicBool, credential:&impl Fn(&Value)->Result<String>) -> Result<()> {
    let jobs=rows(db,"SELECT q.*,s.account,s.local_email FROM calendar_share_queue q JOIN calendar_shares s ON s.id=q.share WHERE q.retry<=unixepoch() OR ? ORDER BY q.id LIMIT 24",[force])?;
    for job in jobs {
        if cancel.load(Ordering::Relaxed){break;}
        let id=n(&job,"id");let share=n(&job,"share");
        let sent=(||->Result<()>{
            let account=store::account(db,n(&job,"account"))?;
            ensure!(on(&account["enabled"]) && s(&account,"email").eq_ignore_ascii_case(s(&job,"local_email")),"Das ursprüngliche Freigabepostfach ist nicht aktiv.");
            let smtp=network::smtp(&account,&credential(&account)?)?;
            let msg=message(&job)?;
            if db.query_row("SELECT EXISTS(SELECT 1 FROM calendar_share_queue WHERE id=?)",[id],|r|r.get::<_,bool>(0))? {smtp.send(&msg)?;}
            Ok(())
        })();
        let tx=db.unchecked_transaction()?;
        match sent {
            Ok(())=>{
                if tx.execute("DELETE FROM calendar_share_queue WHERE id=?",[id])?>0{
                    tx.execute("UPDATE calendar_shares SET problem='',stamp=unixepoch() WHERE id=?",[share])?;
                }
            }
            Err(e)=>{
                let delay=30*(1_i64<<(n(&job,"tries").clamp(0,6) as u32));
                if tx.execute("UPDATE calendar_share_queue SET tries=tries+1,retry=unixepoch()+? WHERE id=?",params![delay,id])?>0 {
                    calendar_share::remember_problem(&tx,share,&format!("Versand wartet. {e}"))?;
                }
            }
        }
        tx.commit()?;
    }
    Ok(())
}
pub(crate) fn handle_imap<S:Read+Write>(db:&Connection,account:&Value,client:&mut imap::Session<S>,mailbox:&str,valid:&str,uid:u32,size:u32,stop:&AtomicBool) -> Result<bool>{
    if size==0 || size as usize>calendar_share::WIRE_LIMIT{return Ok(false);}
    let raw=network::fetch_body(client,uid,size as usize,stop)?;
    let processed=if mailbox=="INBOX" {calendar_share::receive(db,account,&raw)?} else {calendar_share::known_copy(db,account,&raw)?};
    if !processed {return Ok(false);}
    db.execute("INSERT OR IGNORE INTO calendar_imap_seen VALUES(?,?,?,?)",params![n(account,"id"),mailbox,valid,uid])?;
    Ok(true)
}
pub(crate) fn poll_imap<S:Read+Write>(db:&Connection,account:&Value,client:&mut imap::Session<S>,stop:&AtomicBool) -> Result<()>{
    let boxinfo=client.examine("INBOX")?;
    let Some(valid)=boxinfo.uid_validity else {return Ok(())};
    let aid=n(account,"id");let validity=valid.to_string();
    let last=db.query_row("SELECT uid FROM calendar_imap_cursor WHERE account=? AND validity=?",params![aid,validity],|r|r.get::<_,u32>(0)).optional()?.unwrap_or(0);
    let last_possible=boxinfo.uid_next.and_then(|v|v.checked_sub(1));
    if last==u32::MAX || last_possible.is_some_and(|v|v<=last) {return Ok(());}
    let end=last_possible.map(|x|x.to_string()).unwrap_or_else(||"*".into());
    let mut uids:Vec<_>=client.uid_search(format!("UID {}:{} HEADER X-Sioni-Kalender \"1\"",last+1,end))?.into_iter().filter(|uid|*uid>last).collect();
    uids.sort_unstable();let more=uids.len()>32;uids.truncate(32);
    let mut cursor=last;
    if !uids.is_empty() {
        let ids=uids.iter().map(u32::to_string).collect::<Vec<_>>().join(",");
        let sizes=client.uid_fetch(&ids,"(UID RFC822.SIZE)")?;
        for uid in &uids {
            if stop.load(Ordering::Relaxed){return Ok(());}
            if let Some(size)=sizes.iter().find(|f|f.uid==Some(*uid)).and_then(|f|f.size){
                handle_imap(db,account,client,"INBOX",&validity,*uid,size,stop)?;
            }
            cursor=*uid;
        }
    }
    if !more {cursor=last_possible.unwrap_or(cursor).max(cursor);}
    db.execute("INSERT INTO calendar_imap_cursor VALUES(?,?,?) ON CONFLICT(account) DO UPDATE SET validity=excluded.validity,uid=CASE WHEN validity=excluded.validity THEN MAX(uid,excluded.uid) ELSE excluded.uid END",params![aid,validity,cursor])?;
    Ok(())
}
// The account fetcher also processes incoming shares during normal mail retrieval.
// A short, header-only IMAP search keeps connected calendars current between mail runs.
pub fn tick(store:&Store,a:&Value,stop:&AtomicBool) -> Result<Value>{
    tick_with_credentials(store,a,stop,|account|network::credential(store,account))
}
pub(crate) fn tick_with_credentials(store:&Store,a:&Value,stop:&AtomicBool,credential:impl Fn(&Value)->Result<String>) -> Result<Value>{
    static RUN:Mutex<()>=Mutex::new(());
    let Ok(_guard)=RUN.try_lock() else {return Ok(json!({"issues":[]}))};
    let db=store.db()?;
    if on(&store::setting(&db,"demo_mode",json!(false))?) {return Ok(json!({"issues":[]}));}
    let force=on(&a["force"]);let fetch=on(&a["fetch"]);
    send_queue(&db,force,stop,&credential)?;
    let mut issues=Vec::new();
    if fetch {
        let all=on(&a["open"]);
        for account in rows(&db,"SELECT * FROM accounts a WHERE enabled=1 AND NOT EXISTS(SELECT 1 FROM shared_accounts sa WHERE sa.account=a.id) AND (? OR EXISTS(SELECT 1 FROM calendar_shares s WHERE s.account=a.id AND s.phase!='ended'))",[all])? {
            if stop.load(Ordering::Relaxed){break;}
            let result=(||->Result<()>{
                let _use=crate::protocol_switch::using(store,n(&account,"id"))?;
                let account=store::account(&db,n(&account,"id"))?;
                if s(&account,"protocol")=="pop3" {
                    let password=if s(&account,"pop_secret_key").is_empty(){credential(&account)?}else{crate::pop3::credential(store,&account)?};
                    let session=crate::pop3::connect(&account,&password)?;
                    crate::pop3::sync_session(store,&account,session,stop,&|_|{})?;
                }else{
                    let mut client=if s(&account,"imap_secret_key").is_empty(){network::connect(&account,&credential(&account)?)?}else{network::connect_saved(store,&account)?};
                    let got=poll_imap(&db,&account,&mut client,stop);
                    let _=client.logout();got?;
                }
                Ok(())
            })();
            if let Err(err)=result {issues.push(format!("{} · {err}",s(&account,"email")));}
        }
    }
    Ok(json!({"issues":issues}))
}
pub fn hidden(db:&Connection,account:i64,mailbox:&str,valid:&str)->Result<HashSet<u32>>{
    db.execute("DELETE FROM calendar_imap_seen WHERE account=? AND mailbox=? AND validity!=?",params![account,mailbox,valid])?;
    let mut q=db.prepare("SELECT uid FROM calendar_imap_seen WHERE account=? AND mailbox=? AND validity=?")?;
    let set=q.query_map(params![account,mailbox,valid],|r|r.get(0))?.collect::<Result<HashSet<_>,_>>()?;
    Ok(set)
}
