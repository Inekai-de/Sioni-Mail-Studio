use crate::{
    language::Language, mime, protection,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Context, Result};
use lettre::{
    message::{header::{HeaderName, HeaderValue}, Mailbox},
    Address, Message,
};
use mailparse::MailHeaderMap;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub fn has_action(rule: &Value) -> bool {
    rule["actions"].as_array().is_some_and(|actions| actions.iter().any(|a| s(a, "type") == "forward"))
}

pub fn validate(db: &Connection, owner: i64, rule: &mut Value) -> Result<()> {
    if !has_action(rule) { return Ok(()); }
    ensure!(owner != 0, "Für die Weiterleitung ein E-Mail-Postfach wählen.");
    let from: Option<String> = db.query_row("SELECT email FROM accounts WHERE id=?", [owner], |r| r.get(0)).optional()?;
    for action in rule["actions"].as_array_mut().unwrap().iter_mut().filter(|a| s(a,"type") == "forward") {
        let value = s(action, "value").trim();
        let recipient: Address = value.parse().ok().filter(|_: &Address| !value.chars().any(char::is_control))
            .context("Bitte eine gültige E-Mail-Adresse für die Weiterleitung eingeben.")?;
        ensure!(!from.as_ref().is_some_and(|v| v.eq_ignore_ascii_case(value)), "Die Zieladresse gehört zum empfangenden Postfach.");
        action["value"] = recipient.to_string().into();
    }
    Ok(())
}

pub fn too_large(db: &Connection, id: i64, issues: &mut Vec<String>) -> Result<()> {
    db.execute("DELETE FROM forward_rule_pending WHERE message=?", [id])?;
    issues.push(Language::saved(db)?.label("Automatische Weiterleitung übersprungen. Die Nachricht überschreitet 64 MiB.").to_owned());
    Ok(())
}

// Called by incoming rules only after the full message passed the normal content checks.
pub fn schedule(db: &Connection, m: &Value, rule: &Value, recipient: &str) -> Result<()> {
    let id = n(m, "id");
    let account = n(m, "account_id");
    if account == 0 || recipient.parse::<Address>().is_err() || protection::links_blocked(db, id)? { return Ok(()); }
    let sender = s(m,"sender").trim();
    let from: String = db.query_row("SELECT email FROM accounts WHERE id=?", [account], |r|r.get(0))?;
    if [sender, &from].iter().any(|addr| addr.eq_ignore_ascii_case(recipient)) || from.eq_ignore_ascii_case(sender) {
        return Ok(());
    }
    let message_id = s(m,"message_id").trim();
    let identity = if message_id.is_empty() {
        // A fresh UID can refer to the same unlabelled message after a server move.
        s(m,"raw_path").to_owned()
    } else {
        mime::digest(format!("{}\n{message_id}",sender.to_lowercase()).as_bytes())
    };
    db.execute("INSERT INTO rule_forwards(token,account,identity,recipient,source,rule,due)
        VALUES(?,?,?,?,?,?,unixepoch()) ON CONFLICT(account,identity,recipient) DO NOTHING",
        params![uuid::Uuid::new_v4().to_string(),account,identity,recipient,id,n(rule,"id")])?;
    Ok(())
}

fn clean_label(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(|c| !c.is_control()).collect()
}

fn generated_loop(headers: &[mailparse::MailHeader]) -> bool {
    // Ordinary automated school newsletters often use auto-generated and must still be delivered.
    headers.get_first_header("X-Sioni-Auto-Forward").is_some()
        || headers.get_all_values("Auto-Submitted").iter().any(|h| {
            let kind = h.split(';').next().unwrap_or("").trim();
            ["auto-replied","auto-forwarded"].iter().any(|s| kind.eq_ignore_ascii_case(s))
        })
        || headers.get_first_value("Return-Path").is_some_and(|p|p.trim()=="<>")
        || headers.get_first_value("Content-Type").is_some_and(|h|h.to_ascii_lowercase().starts_with("multipart/report")
            && h.to_ascii_lowercase().contains("delivery-status"))
}

fn append_header(output: &mut Vec<u8>, name: &str, header: &mailparse::MailHeader) {
    output.extend_from_slice(name.as_bytes());
    output.extend_from_slice(b": ");
    // Retain folding but canonicalise line endings before copying a header from the source.
    for (index,line) in header.get_value_raw().split(|&b| b == b'\n').enumerate() {
        if index > 0 { output.extend_from_slice(b"\r\n "); }
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        output.extend(line.iter().map(|&b| if matches!(b,0|b'\r') {b' '} else {b}));
    }
    output.extend_from_slice(b"\r\n");
}

// Re-envelope the original MIME entity. Inline image CIDs, attachment filenames, signed MIME
// parts and transfer encodings stay intact. The new transport envelope has just one recipient.
fn forwarded_mail(raw: &[u8], m: &Value, account: &Value, recipient: &str, token: &str, lang: Language) -> Result<Option<Vec<u8>>> {
    let (original, body) = mailparse::parse_headers(raw)?;
    if generated_loop(&original) { return Ok(None); }
    let from: Address = s(account,"email").parse()?;
    let sender = clean_label(if s(m,"sender_name").trim().is_empty() {s(m,"sender")} else {s(m,"sender_name")});
    let via = clean_label(if s(account,"name").trim().is_empty() {s(account,"email")} else {s(account,"name")});
    let name = format!("{sender} via {via}");
    let envelope = Message::builder()
        .message_id(Some(format!("<{token}@{}>",from.domain())))
        .from(Mailbox::new(Some(name),from))
        .to(Mailbox::new(None,recipient.parse()?))
        .subject(format!("{} {}",lang.label("WG:"),clean_label(s(m,"subject"))))
        .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("Auto-Submitted"),"auto-generated".into()))
        .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("X-Sioni-Auto-Forward"),"1".into()))
        .raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("X-Forwarded-From"),clean_label(s(m,"sender"))))
        .body(String::new())?.formatted();
    let (headers, _) = mailparse::parse_headers(&envelope)?;
    let mut output = Vec::with_capacity(raw.len() + 512);
    for h in &headers {
        let key = h.get_key_ref();
        if !key.to_ascii_lowercase().starts_with("content-") && !key.eq_ignore_ascii_case("MIME-Version") {
            append_header(&mut output,&key,h);
        }
    }
    output.extend_from_slice(b"MIME-Version: 1.0\r\n");
    for name in ["Content-Type","Content-Transfer-Encoding","Content-Disposition","Content-ID",
                 "Content-Description","Content-Language","Content-Location","Content-Base"] {
        if let Some(h) = original.get_first_header(name) { append_header(&mut output,name,h); }
    }
    output.extend_from_slice(b"\r\n");
    output.extend_from_slice(&raw[body..]);
    Ok(Some(output))
}

struct Job { token: String, recipient: String, account: i64, source: i64 }

impl Job {
    fn active(&self, db: &Connection) -> Result<bool> {
        let valid = db.query_row("SELECT EXISTS(SELECT 1 FROM rule_forwards j JOIN accounts a ON a.id=j.account
            JOIN rules r ON r.id=j.rule JOIN messages m ON m.id=j.source JOIN folders f ON f.id=m.folder_id
            WHERE j.token=?1 AND j.due IS NOT NULL AND a.enabled=1 AND r.enabled=1 AND (r.owner=-1 OR r.owner=j.account)
            AND m.account_id=j.account AND m.body_state='full' AND f.kind NOT IN ('junk','trash','sent','drafts','outbox')
            AND f.trash_root IS NULL AND a.email<>j.recipient COLLATE NOCASE
            AND EXISTS(SELECT 1 FROM json_each(r.actions) WHERE json_extract(value,'$.type')='forward'
            AND json_extract(value,'$.value')=j.recipient COLLATE NOCASE))", [&self.token], |row|row.get::<_,bool>(0))?;
        Ok(valid && !protection::links_blocked(db,self.source)?)
    }
    fn finish(&self, db: &Connection) -> Result<()> {
        db.execute("UPDATE rule_forwards SET due=NULL,source=NULL,rule=NULL WHERE token=?",[&self.token])?;
        Ok(())
    }
    fn stage(&self, store: &Store, db: &Connection) -> Result<Option<Value>> {
        if !self.active(db)? { self.finish(db)?; return Ok(None); }
        let m = store::message(db,self.source)?;
        let account = store::account(db,self.account)?;
        let original = mime::bytes(store,&m)?;
        let blocked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM mail_file_notices WHERE message=? AND reason='Vom Virenschutz gesperrt')",[self.source],|r|r.get(0))?;
        if blocked {
            self.finish(db)?;
            let lang=Language::saved(db)?;
            return Ok(Some(json!({"error":format!("{} · {}",lang.label("Automatische Weiterleitung angehalten"),lang.label("Vom Virenschutz gesperrt"))})));
        }
        if crate::attachment_guard::enabled(db)? {
            use crate::attachment_guard::{record,Verdict};
            let (verdict,name)=mime::inspect_forward(&original)?;
            if verdict!=Verdict::Clear {
                record(db,self.source,&name,verdict)?;
                let lang=Language::saved(db)?;
                let reason=format!("{} · {} {}",lang.label("Automatische Weiterleitung angehalten"),lang.label(verdict.label()),name);
                if verdict==Verdict::Unavailable {anyhow::bail!("{reason}");}
                self.finish(db)?;
                return Ok(Some(json!({"error":reason})));
            }
            db.execute("DELETE FROM mail_file_notices WHERE message=? AND reason<>'Vom Virenschutz gesperrt'",[self.source])?;
        }
        let Some(raw) = forwarded_mail(&original,&m,&account,&self.recipient,&self.token,Language::saved(db)?)? else {
            self.finish(db)?;
            return Ok(None);
        };
        if raw.len() > mime::MAX_MAIL {
            self.finish(db)?;
            return Ok(Some(json!({"error":Language::saved(db)?.label("Automatische Weiterleitung übersprungen. Die Nachricht überschreitet 64 MiB.")})));
        }
        let drafts = store::folder(db,Some(self.account),"Entwürfe","drafts",None)?;
        mime::store_outgoing(store,db,&raw,drafts,self.account,&format!("outgoing:{}",self.token),&|tx, id| {
            ensure!(self.active(tx)?, "Die Weiterleitungsregel oder die Nachricht wurde inzwischen geändert.");
            tx.execute("INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,unixepoch(),?)",
                params![id,self.token,json!([self.recipient]).to_string()])?;
            tx.execute("UPDATE messages SET unread=0,read_origin='queued',read_origin_at=unixepoch() WHERE id=?",[id])?;
            tx.execute("UPDATE rule_forwards SET due=NULL,rule=NULL WHERE token=?",[&self.token])?;
            Ok(())
        })?;
        Ok(None)
    }
}

pub(crate) fn prepare_next(store: &Store, db: &Connection) -> Result<Option<Value>> {
    let job = db.query_row("SELECT token,recipient,account,coalesce(source,0) FROM rule_forwards
        WHERE due<=unixepoch() ORDER BY due,rowid LIMIT 1",[],|r|Ok(Job{
            token:r.get(0)?,recipient:r.get(1)?,account:r.get(2)?,source:r.get(3)?
        })).optional()?;
    if let Some(job) = job {
        match job.stage(store,db) {
            Ok(result) => return Ok(result),
            Err(error) => {
            if !job.active(db)? {job.finish(db)?;return Ok(None);}
            db.execute("UPDATE rule_forwards SET attempts=attempts+1,due=unixepoch()+min(3600,60*(1<<min(attempts,6)))
                WHERE token=? AND due IS NOT NULL",[&job.token])?;
            let message = format!("{} {} · {error:#}",Language::saved(db)?.label("Weiterleiten an"),job.recipient);
            return Ok(Some(json!({"error":message})));
            }
        }
    }
    Ok(None)
}
