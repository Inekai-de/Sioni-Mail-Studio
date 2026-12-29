use crate::store::{n, rows, s, Store};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::Value;
use std::io::{BufRead, BufReader, Read};

fn tokens(header: &Value) -> Vec<String> {
    let mut ids = Vec::new();
    for name in ["message_id", "references", "in_reply_to"] {
        for part in s(header, name).split('<').skip(1) {
            let Some((id, _)) = part.split_once('>') else {
                continue;
            };
            if id.len() <= 254
                && id.contains('@')
                && !id.chars().any(|c| c.is_whitespace() || c.is_control())
                && !ids.iter().any(|v| v == id)
            {
                ids.push(id.to_owned());
                if ids.len() == 64 {
                    return ids;
                }
            }
        }
    }
    ids
}

// All nodes for a reference chain share one indexed component per account. A parent
// arriving after two replies can join previously independent components.
pub fn index(db: &Connection, mid: i64, owner: i64, header: &Value, complete: bool) -> Result<()> {
    let mut group = 0;
    for token in tokens(header) {
        let fresh = db.execute(
            "INSERT OR IGNORE INTO thread_nodes(owner,token,thread_id) VALUES(?,?,?)",
            params![owner, token, group],
        )? > 0;
        let (id, other): (i64, i64) = db.query_row(
            "SELECT id,thread_id FROM thread_nodes WHERE owner=? AND token=?",
            params![owner, token],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if fresh && group == 0 {
            group = id;
            db.execute("UPDATE thread_nodes SET thread_id=?1 WHERE id=?1", [id])?;
        } else if group == 0 {
            group = other;
        } else if other != group {
            let (keep, drop) = (group.min(other), group.max(other));
            db.execute(
                "UPDATE thread_members SET thread_id=? WHERE thread_id=?",
                params![keep, drop],
            )?;
            db.execute(
                "UPDATE thread_nodes SET thread_id=? WHERE thread_id=?",
                params![keep, drop],
            )?;
            group = keep;
        }
    }
    db.execute("INSERT INTO thread_members VALUES(?,?,?) ON CONFLICT(message_id) DO UPDATE SET thread_id=excluded.thread_id,complete=MAX(complete,excluded.complete)",params![mid,if group==0 {-mid} else {group},complete])?;
    track_reply(db, mid, owner, header)
}

pub fn backfill(store: &Store, db: &Connection) -> Result<usize> {
    let batch=rows(db,"SELECT m.id,m.account_id,m.message_id,m.raw_path FROM pending_thread_index p CROSS JOIN messages m WHERE m.id=p.message_id ORDER BY p.message_id DESC LIMIT 32",[])?;
    for mail in &batch {
        let read = || -> Option<Value> {
            let path = store.local_file(s(mail, "raw_path"), "raw").ok()?;
            let mut reader = BufReader::new(std::fs::File::open(path).ok()?.take(65536));
            let mut buf = Vec::new();
            loop {
                let pos = buf.len();
                if reader.read_until(b'\n', &mut buf).ok()? == 0
                    || matches!(&buf[pos..], b"\r\n" | b"\n")
                {
                    break;
                }
            }
            crate::mime::headers(&buf).ok()
        };
        let header = read();
        let tx = db.unchecked_transaction()?;
        let mid = n(mail, "id");
        if tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?1) AND NOT EXISTS(SELECT 1 FROM thread_members WHERE message_id=?1)",[mid],|r|r.get::<_,bool>(0))? {
            index(&tx,mid,n(mail,"account_id"),header.as_ref().unwrap_or(mail),header.is_some())?;
        }
        tx.commit()?;
    }
    Ok(batch.len())
}

pub fn members(db: &Connection, id: i64, offset: i64) -> Result<Vec<Value>> {
    ensure!(offset >= 0, "Ungültige Listenposition.");
    rows(db,"SELECT m.id,m.subject,m.sender,m.sender_name,m.date,m.unread,f.name AS folder,f.kind AS folder_kind
        FROM messages anchor JOIN folders origin ON origin.id=anchor.folder_id
        LEFT JOIN thread_members a ON a.message_id=anchor.id
        JOIN messages m ON m.id=anchor.id OR m.id IN(SELECT message_id FROM thread_members WHERE thread_id=a.thread_id)
        JOIN folders f ON f.id=m.folder_id
        WHERE anchor.id=?1 AND m.account_id IS anchor.account_id AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
        AND (m.id=anchor.id OR (f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')) OR (f.kind=origin.kind AND origin.kind IN ('junk','trash')))
        ORDER BY m.date,m.id LIMIT 100 OFFSET ?2",params![id,offset])
}

fn recipient_match(to: &str, cc: &str, bcc: &str, address: &str) -> bool {
    [to, cc, bcc]
        .iter()
        .filter_map(|s| mailparse::addrparse(s).ok())
        .any(|list| {
            list.iter().any(|v| match v {
                mailparse::MailAddr::Single(a) => a.addr.eq_ignore_ascii_case(address),
                mailparse::MailAddr::Group(g) => {
                    g.addrs.iter().any(|a| a.addr.eq_ignore_ascii_case(address))
                }
            })
        })
}
fn time18(due:&str)->Result<chrono::NaiveDateTime>{
 let fmt="%Y-%m-%dT%H:%M";
 let full=if due.len()==10{format!("{due}T09:00")}else{due.to_owned()};
 let local=chrono::NaiveDateTime::parse_from_str(&full,fmt)?;
 ensure!(local.format(fmt).to_string()==full,"Ungültige Uhrzeit.");
 Ok(local)
}
pub(crate) fn validate_send_watch(due:&str,send:i64) -> Result<()> {
    if due.is_empty(){return Ok(())}
    use chrono::TimeZone;
    let local=time18(due)?;let date=local.date();
    let sent=chrono::Local.timestamp_opt(send,0).single().context("Ungültiges Erinnerungsdatum.")?;
    anyhow::ensure!(date>=sent.date_naive() && (due.len()==10 || chrono::Local.from_local_datetime(&local).single().is_some_and(|t|t.timestamp()>=send)),"Die Antworterinnerung muss am Versandtag oder später liegen.");
    Ok(())
}
#[allow(dead_code)]
pub fn watch(db: &Connection, id: i64, due: &str) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    set_watch(&tx,id,due)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn set_watch(tx:&Connection,id:i64,due:&str)->Result<()> { choose18(tx,id,due,&Value::Null) }
pub fn people18(db:&Connection,id:i64)->Result<Value>{
 let m=crate::store::one(db,"SELECT recipient,cc,bcc FROM messages WHERE id=?",[id])?;
 let mut out=std::collections::BTreeSet::new();
 for k in ["recipient","cc","bcc"]{if let Ok(list)=mailparse::addrparse(s(&m,k)){for v in list.iter(){if let mailparse::MailAddr::Single(a)=v{out.insert(a.addr.to_lowercase());}}}}
 Ok(serde_json::json!({"all":out,"picked":rows(db,"SELECT email,done FROM people18 WHERE mid=?",[id])?,"due":db.query_row("SELECT due FROM reply_alert WHERE message=?",[id],|r|r.get::<_,i64>(0)).ok()}))
}
pub fn watch18(db:&Connection,id:i64,due:&str,people:&Value)->Result<()>{
 if people.is_null(){return watch(db,id,due)}
 let tx=db.unchecked_transaction()?;choose18(&tx,id,due,people)?;tx.commit()?;Ok(())
}
fn answer18(db:&Connection,id:i64,sender:&str)->Result<()>{
 db.execute("UPDATE people18 SET done=1 WHERE mid=? AND email=? COLLATE NOCASE",params![id,sender])?;
 if !db.query_row("SELECT EXISTS(SELECT 1 FROM people18 WHERE mid=? AND done=0)",[id],|r|r.get::<_,bool>(0))?{finish_watch(db,id)?;}Ok(())
}
fn choose18(tx:&Connection,id:i64,due:&str,people:&Value)->Result<()> {
    let sent=crate::store::one(tx,"SELECT m.account_id,m.message_id,m.recipient,m.cc,m.bcc FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND f.kind='sent' AND m.message_id<>''",[id])?;
    tx.execute("DELETE FROM people18 WHERE mid=?",[id])?;
    if due.is_empty() {
        tx.execute("DELETE FROM reply_watch WHERE message_id=?", [id])?;
        tx.execute("DELETE FROM mail_followups WHERE message_id=?", [id])?;
    } else {
        let local=time18(due)?;
        for p in people.as_array().into_iter().flatten(){let addr=p.as_str().unwrap_or("");
          ensure!(recipient_match(s(&sent,"recipient"),s(&sent,"cc"),s(&sent,"bcc"),addr),"Empfänger ungültig");
          tx.execute("INSERT INTO people18(mid,email) VALUES(?,?)",params![id,addr])?;
        }
        crate::workflows::followup(&tx, id, &serde_json::json!({"date":local.date().to_string()}))?;
        tx.execute(
            "INSERT INTO reply_watch(message_id,answered) VALUES(?,0) ON CONFLICT(message_id) DO UPDATE SET answered=0",
            [id],
        )?;
        use chrono::TimeZone;
        
        let alarm=chrono::Local.from_local_datetime(&local).single().context("Ungültiges Erinnerungsdatum.")?.timestamp();
        tx.execute("INSERT INTO reply_alert(message,due) VALUES(?,?) ON CONFLICT(message) DO UPDATE SET
            due=excluded.due,wake=0,dismissed=0,alerted=0 WHERE due<>excluded.due",params![id,alarm])?;
        let found=rows(tx,"SELECT m.sender FROM reply_links r JOIN messages m ON m.id=r.message_id JOIN folders f ON f.id=m.folder_id WHERE r.owner=? AND r.parent=? AND f.kind NOT IN ('junk','trash','sent','drafts') AND f.trash_root IS NULL", params![n(&sent,"account_id"),s(&sent,"message_id").trim()])?;
        for r in found {if recipient_match(s(&sent,"recipient"),s(&sent,"cc"),s(&sent,"bcc"),s(&r,"sender")){answer18(tx,id,s(&r,"sender"))?;}}
    }
    Ok(())
}
fn finish_watch(db: &Connection, id: i64) -> Result<()> {
    db.execute("DELETE FROM reply_alert WHERE message=?",[id])?;
    db.execute("UPDATE reply_watch SET answered=1 WHERE message_id=?", [id])?;
    db.execute("UPDATE mail_followups SET done=1 WHERE message_id=?", [id])?;
    Ok(())
}
fn track_reply(db: &Connection, mid: i64, owner: i64, h: &Value) -> Result<()> {
    if h["automated_reply"]==true {return Ok(());}
    let refs = serde_json::json!({"references":h["references"],"in_reply_to":h["in_reply_to"]});
    let parents = tokens(&refs);
    if parents.is_empty() {
        return Ok(());
    }
    let incoming:bool=db.query_row("SELECT f.kind NOT IN ('junk','trash','sent','drafts') AND f.trash_root IS NULL FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=?",[mid],|r|r.get(0))?;
    let allowed = incoming && crate::rules::sender_status(db, owner, s(h, "sender"))? != Some(true);
    for parent in parents {
        let token = format!("<{parent}>");
        db.execute(
            "INSERT OR IGNORE INTO reply_links VALUES(?,?,?)",
            params![mid, owner, token],
        )?;
        if allowed {
            for v in rows(db,"SELECT m.id,m.recipient,m.cc,m.bcc FROM reply_watch w JOIN messages m ON m.id=w.message_id WHERE w.answered=0 AND COALESCE(m.account_id,0)=? AND m.message_id=?",params![owner,token])?{
                if recipient_match(s(&v,"recipient"),s(&v,"cc"),s(&v,"bcc"),s(h,"sender")){answer18(db,n(&v,"id"),s(h,"sender"))?;}
            }
        }
    }
    Ok(())
}
