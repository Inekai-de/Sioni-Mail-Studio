// RFC 8098. Receiving, reading or previewing a message never submits an MDN.
// Only a fresh explicit decision in the reader may add one to the local outbox.
use crate::{
    compose, mime,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Result};
use mailparse::{MailHeader, MailHeaderMap, ParsedMail};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeSet;

fn one(headers: &[MailHeader<'_>], name: &str) -> Option<String> {
    let values = headers.get_all_values(name);
    let [v] = values.as_slice() else { return None };
    Some(v.trim().to_owned())
}
fn mailbox(v: &str) -> Option<String> {
    let list = mailparse::addrparse(v).ok()?;
    let [mailparse::MailAddr::Single(m)] = list.as_slice() else {
        return None;
    };
    let addr = m.addr.trim();
    (addr.is_ascii() && store::valid_email(addr)).then(|| addr.to_owned())
}
fn message_id(v: &str) -> bool {
    v.starts_with('<')
        && v.ends_with('>')
        && v.is_ascii()
        && v.len() <= 960
        && mime::valid_message_id(v)
}
// Never use a display value as an envelope address. Legacy and conflicting
// requests are informational only, including during header-only sync.
const REQUEST_FIELDS: [&str; 4] = ["Disposition-Notification-To", "Return-Receipt-To",
    "X-Confirm-Reading-To", "Read-Receipt-To"];
fn clean(value: &str) -> String {
    value.chars().filter(|c| !c.is_control() && !matches!(*c as u32,0x202a..=0x202e|0x2066..=0x2069))
        .take(320).collect()
}
pub(crate) fn reason28(head:&[MailHeader<'_>],sender:&str)->&'static str {
 if REQUEST_FIELDS.iter().map(|k|head.get_all_values(k).len()).sum::<usize>()>1{return "Mehrere Anfragen in derselben Mail."}
 if REQUEST_FIELDS[1..].iter().any(|k|head.get_first_value(k).is_some()){return "Älteres Anfrageformat. Sioni antwortet darauf nicht."}
 let Some(addr)=one(head,REQUEST_FIELDS[0]).and_then(|v|mailbox(&v)) else{return "Keine eindeutige Antwortadresse."};
 if !addr.eq_ignore_ascii_case(sender)||!one(head,"From").and_then(|v|mailbox(&v)).is_some_and(|from|addr.eq_ignore_ascii_case(&from)){return "Die Antwort soll an eine andere Adresse gehen."}
 if !one(head,"Message-ID").is_some_and(|v|message_id(&v)){return "Die Kennung der Nachricht fehlt oder ist ungültig."}
 if head.get_first_value("Auto-Submitted").is_some_and(|v|!v.eq_ignore_ascii_case("no")) || head.get_all_values("Disposition-Notification-Options").iter().any(|v|v.to_ascii_lowercase().contains("required")){return "Automatische Nachricht oder nicht unterstützte Pflichtoption."}
 ""
}
pub(crate) fn notice(head: &[MailHeader<'_>], sender: &str) -> Option<Value> {
    let mut fields = Vec::new();
    for h in head {
        let name=h.get_key_ref();
        if let Some(key)=REQUEST_FIELDS.iter().find(|k|name.eq_ignore_ascii_case(k)){
            let raw=h.get_value();
            let addr=mailbox(raw.trim()).unwrap_or_else(||clean(&raw));
            fields.push(format!("{} → {}",key,if addr.trim().is_empty(){"(leer)"}else{&addr}));
            if fields.len()==8 {fields.push("Weitere Angaben in den Kopfzeilen".into());break}
        }
    }
    if fields.is_empty(){return None}
    Some(json!({"sender":clean(sender),"fields":fields,"blocked":reason28(head,sender)}))
}
pub(crate) fn arrival(h:&Value)->Option<Value>{
    let info=h.get("receipt_notice")?.as_object()?;
    Some(json!({"sender":info["sender"],"fields":info["fields"],"subject":clean(s(h,"subject"))}))
}
fn request(head: &[MailHeader<'_>], m: &Value) -> Option<String> {
    if s(m, "body_state") != "full"
        || n(m, "account_id") < 1
        || head
            .get_first_value("Auto-Submitted")
            .is_some_and(|s| !s.eq_ignore_ascii_case("no"))
        || head
            .get_all_values("Disposition-Notification-Options")
            .iter()
            .any(|s| s.to_ascii_lowercase().contains("required"))
        || head.get_first_value("Content-Type").is_some_and(|v| {
            matches!(
                mailparse::parse_content_type(&v).mimetype.as_str(),
                "multipart/report" | "message/disposition-notification"
            )
        })
    {
        return None;
    }
    if REQUEST_FIELDS[1..].iter().any(|name|head.get_first_value(name).is_some()){return None}
    let mid = one(head, "Message-ID")?;
    if !message_id(&mid) || mid != s(m, "message_id") {
        return None;
    }
    let to = mailbox(&one(head, "Disposition-Notification-To")?)?;
    // Never redirect a response to an unrelated address, or a list of addresses.
    if !to.eq_ignore_ascii_case(&mailbox(&one(head, "From")?)?)
        || !to.eq_ignore_ascii_case(s(m, "sender"))
    {
        return None;
    }
    Some(to)
}
fn report(parsed: &ParsedMail<'_>, sender: &str) -> Option<(String, String, String)> {
    if parsed.ctype.mimetype != "multipart/report"
        || !parsed
            .ctype
            .params
            .get("report-type")?
            .eq_ignore_ascii_case("disposition-notification")
    {
        return None;
    }
    let part = parsed.subparts.get(1)?;
    if part.ctype.mimetype != "message/disposition-notification" {
        return None;
    }
    let bytes = part.get_body_raw().ok()?;
    let (fields, _) = mailparse::parse_headers(&bytes).ok()?;
    let mid = one(&fields, "Original-Message-ID")?;
    let recipient = one(&fields, "Final-Recipient")?;
    let (typ, address) = recipient.split_once(';')?;
    let who = mailbox(address.trim())?;
    if !message_id(&mid)
        || !typ.trim().eq_ignore_ascii_case("rfc822")
        || !who.eq_ignore_ascii_case(sender)
        || !who.eq_ignore_ascii_case(&mailbox(&one(&parsed.headers, "From")?)?)
    {
        return None;
    }
    let disposition = one(&fields, "Disposition")?.to_ascii_lowercase();
    let (modes, result) = disposition.split_once(';')?;
    let (action, delivery) = modes.split_once('/')?;
    if !matches!(action.trim(), "manual-action" | "automatic-action")
        || !matches!(
            delivery.trim(),
            "mdn-sent-manually" | "mdn-sent-automatically"
        )
    {
        return None;
    }
    let kind = match result.trim() {
        "displayed" => "displayed",
        "deleted" => "deleted",
        "dispatched" => "dispatched",
        "processed" => "processed",
        _ => return None,
    };
    Some((mid, who.to_ascii_lowercase(), kind.to_owned()))
}
pub(crate) fn index(db: &Connection, id: i64, parsed: &ParsedMail<'_>, sender: &str) -> Result<()> {
    crate::delivery_tips::index(db,id,parsed)?;
    if let Some(expires)=one(&parsed.headers,"Expires").and_then(|v|mailparse::dateparse(&v).ok()){
        db.execute("INSERT OR REPLACE INTO expiration16 VALUES(?,?)",params![id,expires])?;
    }else{db.execute("DELETE FROM expiration16 WHERE mid=?",[id])?;}
    db.execute("DELETE FROM mdn_reports WHERE message=?", [id])?;
    if let Some((mid, who, kind)) = report(parsed, sender) {
        db.execute(
            "INSERT INTO mdn_reports(message,original,recipient,kind) VALUES(?,?,?,?)",
            params![id, mid, who, kind],
        )?;
    }
    Ok(())
}
pub(crate) fn targets(m: &Value) -> BTreeSet<String> {
    ["recipient", "cc", "bcc"]
        .into_iter()
        .flat_map(|key| compose::recipients(s(m, key)).unwrap_or_default())
        .map(|mb| mb.email.to_string().to_ascii_lowercase())
        .collect()
}
pub(crate) fn annotate(db: &Connection, m: &mut Value, head: &[MailHeader<'_>]) -> Result<()> {
    if !matches!(s(m,"folder_kind"),"sent"|"drafts"|"outbox") {
        if let Some(info)=notice(head,s(m,"sender")) { m["receipt_notice"]=info; }
    }
    let Some(target) = request(head, m) else {
        return Ok(());
    };
    let aid = n(m, "account_id");
    let account = store::account(db, aid)?;
    let own = s(&account, "email");
    if target.eq_ignore_ascii_case(own) {
        if s(m, "folder_kind") != "sent" {
            return Ok(());
        }
        let recipients = targets(m);
        // Only use reports for the same mailbox and an actual original addressee.
        // An MDN is a claim by a peer, never proof that someone understood the mail.
        let reports=store::rows(db,"SELECT r.recipient,r.kind,m.date FROM mdn_reports r JOIN messages m ON m.id=r.message JOIN folders f ON m.folder_id=f.id
            WHERE r.original=?1 AND m.account_id=?2 AND m.body_state='full' AND f.trash_root IS NULL
            AND f.kind NOT IN ('trash','junk','drafts','sent','outbox') ORDER BY m.date DESC,m.id DESC",params![s(m,"message_id"),aid])?;
        let mut done = BTreeSet::new();
        let actual: Vec<_> = reports
            .into_iter()
            .filter(|row| {
                let who = s(row, "recipient");
                recipients.contains(who) && done.insert(who.to_owned())
            })
            .collect();
        m["receipt_status"] = json!({"total":recipients.len(),"reports":actual});
    } else if !matches!(
        s(m, "folder_kind"),
        "sent" | "drafts" | "junk" | "trash" | "outbox"
    ) && own.is_ascii()
        && store::valid_email(own)
        && store::on(&account["enabled"])
    {
        let decided:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM mdn_decisions WHERE account=? AND original=? AND target=?)",
            params![aid,s(m,"message_id"),target],|r|r.get(0))?;
        if decided {
            m["receipt_notice"]=Value::Null;
            m["decision28"]=store::rows(db,"SELECT d.action,d.stamp,d.target,t.state FROM decisions28 d LEFT JOIN scheduled_mail t ON t.message_id=d.outgoing WHERE d.account=? AND d.original=? AND d.target=?",params![aid,s(m,"message_id"),target])?.into_iter().next().unwrap_or(json!({"action":"Früher entschieden · Ergebnis unbekannt","target":target}));
        }
        if !decided {
            m["receipt_request"] = json!({"from":own,"to":target,"original":s(m,"message_id")});
        }
    }
    Ok(())
}
fn mdn(own: &str, target: &str, original: &str) -> Vec<u8> {
    let id = uuid::Uuid::new_v4();
    let boundary = format!("sioni-{id}");
    let domain = own.rsplit_once('@').map(|x| x.1).unwrap_or("localhost");
    let now = chrono::Utc::now().to_rfc2822();
    format!("From: {own}\r\nTo: {target}\r\nDate: {now}\r\nSubject: Lesebestaetigung\r\nMessage-ID: <{id}@{domain}>\r\nIn-Reply-To: {original}\r\nAuto-Submitted: auto-replied\r\nMIME-Version: 1.0\r\nContent-Type: multipart/report; report-type=disposition-notification;\r\n boundary=\"{boundary}\"\r\n\r\n--{boundary}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\nDie Nachricht wurde angezeigt. Dies ist kein Nachweis, dass sie gelesen wurde.\r\n\r\n--{boundary}\r\nContent-Type: message/disposition-notification\r\n\r\nFinal-Recipient: rfc822; {own}\r\nOriginal-Message-ID: {original}\r\nDisposition: manual-action/MDN-sent-manually; displayed\r\n\r\n--{boundary}--\r\n").into_bytes()
}
pub(crate) fn is_mdn(db: &Connection, id: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM mdn_decisions WHERE outgoing=?)",
        [id],
        |r| r.get(0),
    )?)
}
fn history(db: &Connection, aid: i64) -> Result<Value> {
    let mut known = BTreeSet::new();
    let mut query = db.prepare(
        "SELECT m.recipient,m.cc,m.bcc FROM messages m JOIN folders f ON f.id=m.folder_id
        JOIN accounts a ON a.id=m.account_id WHERE a.id=? AND f.kind='sent' AND f.trash_root IS NULL
        AND m.sender=a.email COLLATE NOCASE ORDER BY m.date DESC,m.id DESC LIMIT 300",
    )?;
    let mut rows = query.query([aid])?;
    while let Some(row) = rows.next()? {
        for col in 0..3 {
            for mb in compose::recipients(row.get_ref(col)?.as_str()?).unwrap_or_default() {
                known.insert(mb.email.to_string().to_ascii_lowercase());
            }
        }
    }
    Ok(json!(known))
}
pub(crate) fn command(store: &Store, db: &Connection, cmd: &str, args: &Value) -> Result<Value> {
    if cmd == "recipientHints" {
        return history(db, n(args, "account_id"));
    }
    let id = n(args, "id");
    let m = store::message(db, id)?;
    let aid = n(&m, "account_id");
    ensure!(
        s(&m, "body_state") == "full" && !s(&m, "raw_path").is_empty(),
        "Die Originalnachricht ist nicht mehr verfügbar."
    );
    let mut item = m.clone();
    let h = mime::original_headers(store, db, id, &std::sync::atomic::AtomicBool::new(false))?;
    let (fields, _) = mailparse::parse_headers(h.as_bytes())?;
    annotate(db, &mut item, &fields)?;
    let r = &item["receipt_request"];
    ensure!(
        r.is_object() && args["request"] == *r,
        "Anfrage bereits beantwortet oder geändert."
    );
    let own = s(r, "from");
    let target = s(r, "to");
    let mid = s(r, "original");
    let record = |tx: &Connection, outgoing: Option<i64>| -> Result<()> {
        tx.execute("INSERT INTO decisions28 VALUES(?,?,?,?,unixepoch(),?)",params![aid,mid,target,if outgoing.is_some(){"Beauftragt"}else{"Abgelehnt"},outgoing])?;
        ensure!(tx.execute("INSERT OR IGNORE INTO mdn_decisions(account,original,target,outgoing)
        SELECT ?1,?2,?3,?4 WHERE EXISTS (
            SELECT 1 FROM messages m JOIN accounts a ON m.account_id=a.id JOIN folders f ON f.id=m.folder_id
            WHERE m.id=?5 AND m.account_id=?1 AND m.message_id=?2 AND m.sender=?3 COLLATE NOCASE AND a.email=?6 AND a.enabled=1
            AND m.body_state='full' AND m.raw_path=?7 AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash','sent','outbox','drafts'))",
            params![aid,mid,target,outgoing,id,own,s(&m,"raw_path")])?==1,"Anfrage bereits beantwortet oder geändert.");
        Ok(())
    };
    match s(args, "choice") {
        "decline" => {
            record(db, None)?;
            Ok(Value::Null)
        }
        "send" => {
            ensure!(args["confirmed"]==true && args["automatic"]!=true,"Bitte bestätige den Versand persönlich.");
            let folder = store::folder(db, Some(aid), "Entwürfe", "drafts", None)?;
            let raw = mdn(own, target, mid);
            let token = uuid::Uuid::new_v4().to_string();
            let outgoing = mime::store_outgoing(
                store,
                db,
                &raw,
                folder,
                aid,
                &format!("outgoing:{token}"),
                &|tx, oid| {
                    record(tx, Some(oid))?;
                    tx.execute("INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,unixepoch(),?)",
                    params![oid,token,json!([target]).to_string()])?;
                    tx.execute("UPDATE messages SET unread=0,read_origin='queued',read_origin_at=unixepoch() WHERE id=?",[oid])?;
                    Ok(())
                },
            )?;
            Ok(json!({"queued":outgoing}))
        }
        _ => Err(anyhow::anyhow!("Entscheidung zur Lesebestätigung fehlt.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> Result<(tempfile::TempDir, Store, Connection, i64, i64)> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        let db = store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(81,'owner@local.test',1),(82,'other@local.test',1)")?;
        let inbox = store::folder(&db, Some(81), "Posteingang", "inbox", None)?;
        let sent = store::folder(&db, Some(81), "Gesendet", "sent", None)?;
        Ok((root, store, db, inbox, sent))
    }
    fn sample(from: &str, to: &str, request: &str, mid: &str) -> Vec<u8> {
        format!("From: {from}\r\nTo: {to}\r\nSubject: Test\r\nMessage-ID: {mid}\r\nDisposition-Notification-To: {request}\r\n\r\nSecret words\r\n").into()
    }
    #[test]
    fn only_a_fresh_explicit_decision_can_queue_one_report() -> Result<()> {
        let (_root, store, db, inbox, _) = profile()?;
        let peer = "peer@other.test";
        let owner = "owner@local.test";
        let a = sample(peer, owner, peer, "<one@other.test>");
        let id = mime::store_raw(&store, &db, &a, inbox, Some(81), None, None)?;
        let m = mime::details(&store, &db, id)?;
        assert_eq!(m["receipt_request"]["to"], peer);
        let count = || {
            db.query_row("SELECT count(*) FROM scheduled_mail", [], |r| {
                r.get::<_, i64>(0)
            })
        };
        assert_eq!(count()?, 0);
        let mut args = json!({"id":id,"choice":"send","request":m["receipt_request"]});
        args["request"]["to"] = "changed@other.test".into();
        assert!(command(&store, &db, "receiptDecision", &args).is_err());
        assert_eq!(count()?, 0);
        args["request"]["to"] = peer.into();
        assert!(command(&store,&db,"receiptDecision",&args).is_err());
        args["confirmed"]=true.into();
        args["automatic"]=true.into();
        assert!(command(&store,&db,"receiptDecision",&args).is_err());
        args["automatic"]=false.into();
        assert_eq!(count()?,0);
        let reply = command(&store, &db, "receiptDecision", &args)?;
        assert_eq!(count()?, 1);
        assert!(command(&store, &db, "receiptDecision", &args).is_err());
        assert_eq!(count()?, 1);
        let queued = n(&reply, "queued");
        assert!(is_mdn(&db, queued)?);
        assert!(!is_mdn(&db, id)?);
        let raw = mime::bytes(&store, &store::message(&db, queued)?)?;
        let body = String::from_utf8_lossy(&raw);
        assert!(!body.contains("Secret words"));
        assert!(!body.contains("Disposition-Notification-To:"));
        assert_eq!(
            report(&mailparse::parse_mail(&raw)?, owner),
            Some(("<one@other.test>".into(), owner.into(), "displayed".into()))
        );
        assert!(mime::details(&store, &db, id)?["receipt_request"].is_null());
        Ok(())
    }
    #[test]
    fn incoming_headers_never_send_or_allow_legacy_targets() -> Result<()> {
        let (_root, store, db, inbox, _) = profile()?;
        for (i,key) in REQUEST_FIELDS.iter().enumerate() {
            let raw=format!("From: sender@example.org\r\nTo: owner@local.test\r\nSubject: Probe\r\nMessage-ID: <{i}@example.org>\r\n{key}: other@example.org\r\n\r\nTest");
            let h=mime::headers(raw.as_bytes())?;
            assert_eq!(arrival(&h).unwrap()["sender"],"sender@example.org");
            let id=mime::store_raw(&store,&db,raw.as_bytes(),inbox,Some(81),None,None)?;
            for _ in 0..2 {
                let m=mime::details(&store,&db,id)?;
                assert!(m["receipt_request"].is_null());
                assert!(m["receipt_notice"]["fields"][0].as_str().unwrap().contains("other@example.org"));
            }
            assert!(command(&store,&db,"receiptDecision",&json!({"id":id,"choice":"send","confirmed":true})).is_err());
        }
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }
    #[test]
    fn decline_and_unsafe_redirections_never_queue() -> Result<()> {
        let (_root, store, db, inbox, _) = profile()?;
        let peer = "peer@other.test";
        for (i, v) in [
            peer,
            "third@other.test",
            "peer@other.test, third@other.test",
            "peer@other.test\r\nDisposition-Notification-To: third@other.test",
            "peer@other.test\r\nAuto-Submitted: auto-replied",
        ]
        .iter()
        .enumerate()
        {
            let raw = sample(peer, "owner@local.test", v, &format!("<{i}@other.test>"));
            let id = mime::store_raw(&store, &db, &raw, inbox, Some(81), None, None)?;
            let m = mime::details(&store, &db, id)?;
            if i == 0 {
                command(
                    &store,
                    &db,
                    "receiptDecision",
                    &json!({"id":id,"request":m["receipt_request"],"choice":"decline"}),
                )?;
            }
            assert!(mime::details(&store, &db, id)?["receipt_request"].is_null());
        }
        assert_eq!(
            db.query_row("SELECT count(*) FROM scheduled_mail", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
    #[test]
    fn reports_match_original_id_recipient_and_account_only() -> Result<()> {
        let (_root, store, db, inbox, sent) = profile()?;
        let orig = "<sent@local.test>";
        let owner = "owner@local.test";
        let peer = "peer@other.test";
        let id = mime::store_raw(
            &store,
            &db,
            &sample(owner, peer, owner, orig),
            sent,
            Some(81),
            None,
            None,
        )?;
        let status = || mime::details(&store, &db, id).map(|m| m["receipt_status"].clone());
        assert_eq!(status()?["total"], 1);
        let other = store::folder(&db, Some(82), "Posteingang", "inbox", None)?;
        mime::store_raw(
            &store,
            &db,
            &mdn(peer, owner, orig),
            other,
            Some(82),
            None,
            None,
        )?;
        mime::store_raw(
            &store,
            &db,
            &mdn("third@else.test", owner, orig),
            inbox,
            Some(81),
            None,
            None,
        )?;
        mime::store_raw(
            &store,
            &db,
            &mdn(peer, owner, "<other@local.test>"),
            inbox,
            Some(81),
            None,
            None,
        )?;
        assert_eq!(status()?["reports"], json!([]));
        for _ in 0..2 {
            mime::store_raw(
                &store,
                &db,
                &mdn(peer, owner, orig),
                inbox,
                Some(81),
                None,
                None,
            )?;
        }
        let result = status()?;
        assert_eq!(result["reports"].as_array().unwrap().len(), 1);
        assert_eq!(result["reports"][0]["kind"], "displayed");
        assert_eq!(result["reports"][0]["recipient"], peer);
        assert_eq!(history(&db, 81)?, json!([peer]));
        assert_eq!(history(&db, 82)?, json!([]));
        Ok(())
    }
}
