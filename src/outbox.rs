use crate::{
    compose, mime, network,
    store::{self, n, s, set, Store},
};
use anyhow::{ensure, Context, Result};
use lettre::{address::Envelope, Transport};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub fn enqueue(store: &Store, form: &Value) -> Result<Value> {
    let db = store.db()?;
    let account = n(form, "account_id");
    let a = store::account(&db, account)?;
    ensure!(
        store::on(&a["enabled"]),
        "Dieses Absenderkonto ist deaktiviert."
    );
    let token = uuid::Uuid::parse_str(s(form, "token"))?.to_string();
    let source = format!("outgoing:{token}");
    if let Some(id) = db
        .query_row(
            "SELECT id FROM messages WHERE source_key=?",
            [&source],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
    {
        if db.query_row(
            "SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?)",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(json!({"id":id}));
        }
    }
    let now = chrono::Utc::now().timestamp();
    let due = n(form, "due");
    ensure!(
        due >= now - 5 && due <= now + 86400 * 3653,
        "Bitte einen gültigen Versandzeitpunkt wählen."
    );
    let due=crate::dispatch_rules::due(&db,form,now,due)?;
    crate::conversations::validate_send_watch(s(form,"reply_due"), due)?;
    let delegation=crate::shared_send::route(&db,&a,form,false)?;
    let old = n(form, "draft_id");
    let event_spec = &form["calendar"];
    let event_seq = if matches!(s(event_spec, "method"), "REQUEST" | "CANCEL") {
        crate::meetings::outgoing_revision(
            &db,
            n(event_spec, "event"),
            account,
            s(&a, "email"),
            s(event_spec, "method"),
        )?
    } else {
        0
    };
    crate::meetings::prepare(&db, form, &a, event_seq)?;
    let (mail, _) = compose::build(store, &db, form, &a, false)?;
    let envelope = mail
        .envelope()
        .to()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let policy = crate::mail_policy::validate(&db,&a,form,mail.envelope())?;
    let raw = crate::smime::outgoing(store, &db, &mail, form, &a, false)?;
    let report = crate::report_log::check(&db,old,&mail)?;
    let drafts = store::folder(&db, Some(account), "Entwürfe", "drafts", None)?;
    let id = mime::store_raw(store, &db, &raw, drafts, Some(account), None, Some(&source))?;
    let tx = db.unchecked_transaction()?;
    if tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?)",
        [id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(json!({"id":id}));
    }
    ensure!(
        tx.query_row("SELECT folder_id FROM messages WHERE id=?", [id], |r| r
            .get::<_, i64>(0))?
            == drafts,
        "Diese Nachricht wurde bereits verarbeitet."
    );
    if old > 0 {
        ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=?1 AND f.kind='drafts' AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?1))",[old],|r|r.get::<_,bool>(0))?,"Der Entwurf wurde bereits verändert.");
    }
    crate::meetings::reserve(&tx, form, &a, id, event_seq)?;
    tx.execute(
        "INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,?,?)",
        params![id, token, due, json!(envelope).to_string()],
    )?;
    if due>now {tx.execute("INSERT OR IGNORE INTO plans28 VALUES(?)",[id])?;}
    if n(form,"archive26")>0 {
        ensure!(tx.execute("INSERT INTO archive_answer26 SELECT ?,m.id,m.filing_revision FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.id=? AND f.kind='inbox' AND f.trash_root IS NULL AND m.account_id=?",params![id,n(form,"archive26"),account])?==1,"Antwortkonto oder Posteingang hat sich geändert. Bitte ohne Archivierung senden.");
    }
    crate::invite_policy::reserve(store,&tx,form,&a,id)?;
    tx.execute(
        "UPDATE messages SET recipient=?,cc=?,unread=0,
            read_origin=CASE WHEN unread<>0 THEN 'queued' ELSE read_origin END,
            read_origin_at=CASE WHEN unread<>0 THEN unixepoch() ELSE read_origin_at END WHERE id=?",
        params![s(form, "to"), s(form, "cc"), id],
    )?;
    tx.execute("UPDATE messages SET bcc=? WHERE id=?",params![s(form,"bcc"),id])?;
    set(
        &tx,
        &format!("draft_extra_{id}"),
        &json!({"shared_send":delegation,"shared_confirmed":delegation.is_object(),"classification":form["classification"],"policy_lists":form["policy_lists"],"policy":policy,"reply_due":s(form,"reply_due"),"is_reply":crate::reply_contacts::is_reply(form),"reply_name":form["reply_name"],"reply_name_address":form["reply_name_address"],"reply_check":form["reply_check"],"bcc":s(form,"bcc"),"references":s(form,"references"),"in_reply_to":s(form,"in_reply_to"),"importance":s(form,"importance"),"request_receipt":form["request_receipt"],"calendar":form["calendar"],"pgp":form["pgp"],"smime":form["smime"]}),
    )?;
    crate::report_log::queued(&tx,old,id,report)?;
    let mut old_files = vec![];
    if old > 0 && old != id {
        old_files = mime::file_references(&tx, old)?;
        tx.execute("UPDATE messages SET (starred,category)=(SELECT starred,category FROM messages WHERE id=?2) WHERE id=?1",params![id,old])?;
        crate::favorites::copy(&tx, old, id)?;
        crate::message_notes::move_draft(&tx, old, id)?;
        tx.execute(
            "UPDATE mail_followups SET message_id=? WHERE message_id=?",
            params![id, old],
        )?;
        tx.execute(
            "UPDATE task_details SET source_message=? WHERE source_message=?",
            params![id, old],
        )?;
        tx.execute("DELETE FROM messages WHERE id=?", [old])?;
        tx.execute(
            "DELETE FROM settings WHERE key=?",
            [format!("draft_extra_{old}")],
        )?;
    }
    if n(form,"inline_source")>0 {
        tx.execute("DELETE FROM inline_replies WHERE message=? AND body=? AND html=? AND options=?",params![n(form,"inline_source"),s(form,"inline_text"),s(form,"inline_html"),form.get("inline_options").map(Value::to_string).unwrap_or_else(||"{}".to_owned())])?;
    }
    tx.commit()?;
    if !old_files.is_empty() {
        let _ = mime::remove_unreferenced(store, &db, &old_files);
    }
    Ok(json!({"id":id,"due":due,"mime_bytes":raw.len()}))
}

pub fn change(db: &Connection, id: i64, op: &str, due: i64) -> Result<()> {
    let modified = match op {
        "cancel" => db.execute(
            "DELETE FROM scheduled_mail WHERE message_id=? AND state!='sending'",
            [id],
        )?,
        "schedule" => {
            let now = chrono::Utc::now().timestamp();
            ensure!(
                due >= now - 5 && due <= now + 86400 * 3653,
                "Bitte einen gültigen Versandzeitpunkt wählen."
            );
            let extra=store::setting(db,&format!("draft_extra_{id}"),json!({}))?;
            crate::conversations::validate_send_watch(s(&extra,"reply_due"),due)?;
            db.execute("UPDATE scheduled_mail SET state='ready',due=?,error='' WHERE message_id=? AND state!='sending'",params![due,id])?
        }
        _ => anyhow::bail!("Unbekannte Versandaktion."),
    };
    ensure!(
        modified == 1,
        "Diese Nachricht ist bereits im Versand oder wurde gesendet."
    );
    Ok(())
}

pub(crate) fn claim(db: &Connection, now: i64) -> Result<Option<i64>> {
    let tx = db.unchecked_transaction()?;
    crate::comfort28::hold(&tx,now)?;
    let next=tx.query_row("SELECT message_id FROM scheduled_mail WHERE state='ready' AND due<=? ORDER BY due,message_id LIMIT 1",[now],|r|r.get::<_,i64>(0)).optional()?;
    if let Some(id) = next {
        tx.execute(
            "UPDATE scheduled_mail SET state='sending' WHERE message_id=?",
            [id],
        )?;
    }
    tx.commit()?;
    Ok(next)
}

pub(crate) fn accepted(db: &Connection, id: i64, account: i64) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let archive:Option<(i64,i64)>=tx.query_row("SELECT original,revision FROM archive_answer26 WHERE sent=?",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    crate::meetings::sent(&tx, id)?;
    crate::invite_policy::accepted(&tx,id,account)?;
    crate::report_log::accepted(&tx,id)?;
    tx.execute("UPDATE rule_forwards SET source=NULL WHERE token=(SELECT token FROM scheduled_mail WHERE message_id=?)",[id])?;
    ensure!(
        tx.execute(
            "DELETE FROM scheduled_mail WHERE message_id=? AND state='sending'",
            [id]
        )? == 1,
        "Der Versandstatus hat sich geändert."
    );
    tx.execute("UPDATE decisions28 SET action='Gesendet',stamp=unixepoch() WHERE outgoing=?",[id])?;
    let sent = store::folder(&tx, Some(account), "Gesendet", "sent", None)?;
    tx.execute(
        "UPDATE messages SET folder_id=?,date=?,unread=0,
            read_origin=CASE WHEN unread<>0 THEN 'sent' ELSE read_origin END,
            read_origin_at=CASE WHEN unread<>0 THEN unixepoch() ELSE read_origin_at END WHERE id=?",
        params![sent, store::now(), id],
    )?;
    let extra=store::setting(&tx,&format!("draft_extra_{id}"),json!({}))?;
    if !s(&extra,"reply_due").is_empty(){crate::conversations::set_watch(&tx,id,s(&extra,"reply_due"))?;}
    tx.commit()?;
    // The accepted message is final. A filing failure must never retry SMTP.
    if let Some((mid,revision))=archive {
        let file=||->Result<()>{
            let tx=db.unchecked_transaction()?;
            ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND m.account_id=? AND m.filing_revision=? AND f.kind='inbox' AND f.trash_root IS NULL)",params![mid,account,revision],|r|r.get::<_,bool>(0))?,"Original wurde verschoben.");
            let target=store::folder(&tx,Some(account),"Archiv","archive",None)?;
            store::action_with_read_origin(&tx,mid,"move",&json!(target),"rule")?;
            tx.commit()?;Ok(())
        };
        if file().is_err(){let _=set(db,"filing_failed26",&json!(mid));}
    }
    Ok(())
}

pub fn dispatch(store: &Store) -> Result<Value> {
    let db = store.db()?;
    let ready: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE state='ready' AND due<=unixepoch())",[],|r|r.get(0))?;
    if !ready {
        if let Some(error) = crate::rule_forward::prepare_next(store,&db)? {return Ok(error);}
    }
    dispatch_with_credentials(store, |account| network::credential(store, account))
}
pub(crate) fn dispatch_with_credentials(
    store: &Store,
    credentials: impl FnOnce(&Value) -> Result<String>,
) -> Result<Value> {
    let db = store.db()?;
    let Some(id) = claim(&db, chrono::Utc::now().timestamp())? else {
        return Ok(Value::Null);
    };
    let mut uncertain = false;
    let result = (|| -> Result<Value> {
        ensure!(
            !store::on(&store::setting(&db, "demo_mode", json!(false))?),
            "Demoprofil ist offline."
        );
        let automatic=crate::invite_policy::is_automatic(&db,id)?;
        if automatic && !crate::invite_policy::permit_dispatch(store,&db,id)? {
            return Ok(json!({"id":id,"discarded":true}));
        }
        let m = store::message(&db, id)?;
        let a = store::account(&db, n(&m, "account_id"))?;
        ensure!(store::on(&a["enabled"]), "Konto ist deaktiviert.");
        let raw = mime::bytes(store, &m)?;
        let rule_forward:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail q JOIN rule_forwards r ON r.token=q.token WHERE q.message_id=?)",[id],|r|r.get(0))?;
        if rule_forward {
            let known:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail q JOIN rule_forwards r ON q.token=r.token
                LEFT JOIN messages src ON src.id=r.source WHERE q.message_id=?1 AND (src.body_state='blocked' OR EXISTS(
                SELECT 1 FROM mail_file_notices f WHERE f.message IN (?1,r.source) AND f.reason='Vom Virenschutz gesperrt')))",[id],|r|r.get(0))?;
            if known {
                let lang=crate::language::Language::saved(&db)?;
                anyhow::bail!("{} · {}",lang.label("Automatische Weiterleitung angehalten"),lang.label("Vom Virenschutz gesperrt"));
            }
        }
        if rule_forward && crate::attachment_guard::enabled(&db)? {
            let (verdict,name)=mime::inspect_forward(&raw)?;
            if verdict!=crate::attachment_guard::Verdict::Clear {crate::attachment_guard::record(&db,id,&name,verdict)?;}
            let lang=crate::language::Language::saved(&db)?;
            ensure!(verdict==crate::attachment_guard::Verdict::Clear,"{} · {} {}",lang.label("Automatische Weiterleitung angehalten"),lang.label(verdict.label()),name);
        }
        let recipients: String = db.query_row(
            "SELECT envelope FROM scheduled_mail WHERE message_id=?",
            [id],
            |r| r.get(0),
        )?;
        let addresses = serde_json::from_str::<Vec<String>>(&recipients)?
            .into_iter()
            .map(|e| e.parse())
            .collect::<Result<Vec<_>, _>>()?;
        let original: lettre::Address = s(&m, "sender").parse()?;
        ensure!(
            s(&a, "email").eq_ignore_ascii_case(&original.to_string()),
            "Die Absenderadresse des Kontos hat sich geändert. Bitte den Entwurf prüfen."
        );
        // RFC 8098 §3. MDNs require a null reverse path to avoid receipt loops.
        let envelope = Envelope::new((!crate::mail_receipts::is_mdn(&db,id)?).then_some(original), addresses)?;
        crate::mail_polls::before_send(&db,id)?;
        crate::mail_policy::queued(&db,&a,&m,&envelope)?;
        let delegation=crate::shared_send::route(&db,&a,&m["extra"],false)?;
        let mut secret=String::new();
        if delegation.is_object(){
            ensure!(!rule_forward && !automatic && !crate::mail_receipts::is_mdn(&db,id)?,crate::shared_send::DENIED);
            crate::shared_send::deliver(store,&db,&delegation,&envelope,&raw,&mut uncertain,||{
                crate::mail_polls::before_send(&db,id)?;
                crate::mail_policy::queued(&db,&a,&m,&envelope)
            })?;
        }else{
            secret = credentials(&a)?;
            let smtp = network::smtp(&a, &secret)?;
            // OAuth/credential acquisition may have taken minutes. Re-read the
            // invitation, rules, calendar and exceptions just before submission.
            if automatic && !crate::invite_policy::permit_dispatch(store,&db,id)? {
                return Ok(json!({"id":id,"discarded":true}));
            }
            crate::mail_policy::queued(&db,&a,&m,&envelope)?;
            if let Err(e) = smtp.send_raw(&envelope, &raw) {
                uncertain = !e.is_transient() && !e.is_permanent() && !e.is_client();
                return Err(e).with_context(||format!("SMTP-Versand wurde nicht bestätigt ({} Bytes)",raw.len()));
            }
        }
        uncertain = true;
        accepted(&db, id, n(&a, "id"))?;
        let contact_error = crate::reply_contacts::record_queued(&db, id).err();
        let copy = if delegation.is_object(){Ok(())}else{network::sent_copy(store, &a, &secret, &raw, id, s(&m, "message_id"))};
        Ok(match copy {
            Ok(_) => match contact_error {
                Some(e) => json!({"id":id,"sent":true,"warning":format!("Versendet. Antwortkontakte konnten nicht gespeichert werden. {e}")}),
                None => json!({"id":id,"sent":true,"mime_bytes":raw.len()}),
            },
            Err(e) => {
                json!({"id":id,"sent":true,"warning":format!("Versendet und lokal gespeichert. Serverkopie: {e}")})
            }
        })
    })();
    match result {
        Ok(v) => Ok(v),
        Err(e) => {
            let state = if uncertain { "uncertain" } else { "error" };
            let note = if uncertain {
                format!("Versand unklar. Vor erneutem Senden im Postfach prüfen. {e:#}")
            } else {
                format!("{e:#}")
            };
            db.execute(
                "UPDATE scheduled_mail SET state=?,error=? WHERE message_id=?",
                params![state, note, id],
            )?;
            Ok(json!({"id":id,"error":note}))
        }
    }
}

#[test]
fn archive26_only_after_acceptance() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let st=Store::open(dir.path())?;
    let db=st.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'qa@example.org')",[])?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    let drafts=store::folder(&db,Some(1),"Entwürfe","drafts",None)?;
    for (i,action) in ["cancel","failed","accepted","changed"].iter().enumerate(){
        let mid=i as i64+1;let reply=mid+10;
        db.execute("INSERT INTO messages(id,account_id,folder_id,source_key) VALUES(?,1,?,?), (?,1,?,?)",params![mid,inbox,mid.to_string(),reply,drafts,reply.to_string()])?;
        db.execute("INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,1,'[]')",params![reply,action])?;
        db.execute("INSERT INTO archive_answer26 SELECT ?,id,filing_revision FROM messages WHERE id=?",params![reply,mid])?;
        let location=||db.query_row("SELECT f.kind FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.id=?",[mid],|r|r.get::<_,String>(0));
        assert_eq!(location()?,"inbox");
        match *action{
            "cancel"=>change(&db,reply,"cancel",0)?,
            "failed"=>{db.execute("UPDATE scheduled_mail SET state='failed' WHERE message_id=?",[reply])?;},
            _=>{
                db.execute("UPDATE scheduled_mail SET state='sending' WHERE message_id=?",[reply])?;
                if *action=="changed"{db.execute("UPDATE messages SET filing_revision=filing_revision+1 WHERE id=?",[mid])?;}
                accepted(&db,reply,1)?;
                assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail WHERE message_id=?",[reply],|r|r.get::<_,i64>(0))?,0);
            }
        }
        assert_eq!(location()?,if *action=="accepted"{"archive"}else{"inbox"});
    }
    Ok(())
}
