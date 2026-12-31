use crate::{
    mime, network,
    store::{self, folder, n, s, set, Store},
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use lettre::{
    message::{header::ContentType, Attachment, Mailbox, Mailboxes, MultiPart, SinglePart},
    Message, Transport,
};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;

pub(crate) mod comfort;

pub(crate) fn recipients(value: &str) -> Result<Vec<Mailbox>> {
    if value.trim().is_empty() {
        return Ok(vec![]);
    }
    ensure!(
        !value.contains(['\r', '\n', '\0']),
        "Ungültige Empfängerliste."
    );
    Ok(value.parse::<Mailboxes>()?.into_iter().collect())
}
fn msg_ids(v: &str) -> String {
    v.split_whitespace()
        .filter(|v| {
            v.starts_with('<')
                && v.ends_with('>')
                && v.len() <= 254
                && v.contains('@')
                && !v.chars().any(char::is_control)
        })
        .take(40)
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn build(
    store: &Store,
    db: &Connection,
    form: &Value,
    a: &Value,
    draft: bool,
) -> Result<(Message, String)> {
    build_with_messages(store, db, form, a, draft, Vec::new())
}

pub(crate) fn build_with_messages(
    store: &Store, db: &Connection, form: &Value, a: &Value, draft: bool,
    messages: Vec<(String, Vec<u8>)>,
) -> Result<(Message, String)> {
    let from = Mailbox::new(Some(s(a, "name").into()), s(a, "email").parse()?);
    let msgid = format!(
        "<{}@{}>",
        uuid::Uuid::new_v4(),
        s(a, "email").split('@').next_back().unwrap_or("localhost")
    );
    let mut builder = Message::builder()
        .from(from.clone())
        .subject(s(form, "subject").replace(['\r', '\n'], " "))
        .message_id(Some(msgid.clone()));
    if let Some(sender)=crate::shared_send::sender(db,a)? {
        builder=builder.sender(sender);
    }
    use lettre::message::header::{HeaderName, HeaderValue};
    if form["calendar"]["auto_decline"] == true {
        builder = builder.raw_header(HeaderValue::new(
            HeaderName::new_from_ascii_str("Auto-Submitted"), "auto-replied".into(),
        ));
    }
    if form["delivery16"]==true {
        builder=builder.raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("X-Sioni-Delivery"),"yes".into()));
    }
    if !s(form,"expires16").is_empty(){
        let expiry=chrono::DateTime::parse_from_rfc3339(s(form,"expires16"))?;
        builder=builder.raw_header(HeaderValue::new(HeaderName::new_from_ascii_str("Expires"),expiry.to_rfc2822()));
    }
    if crate::store::on(&form["request_receipt"]) {
        builder = builder.raw_header(HeaderValue::new(
            HeaderName::new_from_ascii_str("Disposition-Notification-To"),
            s(a, "email").into(),
        ));
    }
    if let importance @ ("high" | "low") = s(form, "importance") {
        builder = builder.raw_header(HeaderValue::new(
            HeaderName::new_from_ascii_str("Importance"),
            importance.into(),
        ));
    }
    let mut count = 0;
    for key in ["to", "cc", "bcc"] {
        let parsed = recipients(s(form, key));
        let list = if draft {
            parsed.unwrap_or_default()
        } else {
            parsed.map_err(|_| anyhow::anyhow!(match key {
                "to" => "Bitte prüfe die Adressen im Feld „An“.",
                "cc" => "Bitte prüfe die Adressen im Feld „Cc“.",
                _ => "Bitte prüfe die Adressen im Feld „Bcc“.",
            }))?
        };
        for address in list {
            count += 1;
            builder = match key {
                "cc" => builder.cc(address),
                "bcc" => builder.bcc(address),
                _ => builder.to(address),
            };
        }
    }
    if draft {
        builder = builder.keep_bcc();
        if count == 0 {
            // A draft needs a local envelope for MIME assembly, even before anyone is addressed.
            builder = builder.envelope(lettre::address::Envelope::new(None, vec![from.email])?);
        }
    } else {
        ensure!(count > 0, "Bitte einen Empfänger angeben.")
    }
    let reply = msg_ids(s(form, "in_reply_to"));
    let refs = msg_ids(s(form, "references"));
    if !reply.is_empty() {
        builder = builder.in_reply_to(reply)
    }
    if !refs.is_empty() {
        builder = builder.references(refs)
    }
    if form.get("reaction_preview").is_some() {
        ensure!(!draft && messages.is_empty(), "Für diese Nachricht ist keine Reaktion möglich.");
        crate::reactions::validate(store, db, form, a)?;
        if form["reaction_plain"] != true {
            builder = builder.raw_header(HeaderValue::new(
                HeaderName::new_from_ascii_str("Content-Disposition"), "reaction".into(),
            ));
        }
        let body = format!("{}\r\n", s(form, "text"));
        return Ok((builder.header(lettre::message::header::MIME_VERSION_1_0)
            .header(ContentType::TEXT_PLAIN).body(body)?, msgid));
    }
    let text = SinglePart::builder()
        .header(ContentType::TEXT_PLAIN)
        .body(s(form, "text").to_owned());
    let base = MultiPart::mixed();
    let html = if s(form, "mail_format") == "plain" { "" } else { s(form, "html") };
    let mut alt = MultiPart::alternative().singlepart(text.clone());
    let inline = form["inline_images"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    ensure!(inline.is_empty() || !html.is_empty(), "Fehlender HTML-Text für eingebettete Bilder.");
    if !html.is_empty() {
        let body = SinglePart::builder().header(ContentType::TEXT_HTML).body(html.to_owned());
        if inline.is_empty() {
            alt = alt.singlepart(body);
        } else {
            let mut related = MultiPart::related().singlepart(body);
            let mut seen = std::collections::HashSet::new();
            for image in inline {
                let cid = s(image, "cid");
                ensure!(!cid.is_empty() && cid.len()<=120 && cid.bytes().all(|b| b.is_ascii_alphanumeric() || b".@_-".contains(&b)) && seen.insert(cid), "Ungültige Bildkennung.");
                let encoded=s(image,"data");
                let bytes=STANDARD.decode(encoded).context("Ungültige Bilddaten.")?;
                let kind=crate::images::raster_type(&bytes).context("Das Bild ist beschädigt oder hat ein unbekanntes Format.")?;
                let name=mime::clean_name(s(image,"name"));
                related=related.singlepart(Attachment::new_inline_with_name(cid.to_owned(),name).body(bytes,ContentType::parse(&format!("image/{kind}"))?));
            }
            alt=alt.multipart(related);
        }
    }
    let calendar=crate::invitations::build(store,db,form,a)?;
    if s(form, "mail_format") == "plain" && calendar.is_none() && messages.is_empty()
        && form["files"].as_array().is_none_or(Vec::is_empty) {
        return Ok((builder.singlepart(text)?, msgid));
    }
    let mut parts=if let Some((method,calendar))=calendar {
        base.multipart(alt.singlepart(SinglePart::builder().header(ContentType::parse(&format!("text/calendar; charset=utf-8; method={method}"))?).body(calendar)))
    } else if html.is_empty() { base.singlepart(text) } else { base.multipart(alt) };
    for f in form["files"].as_array().into_iter().flatten() {
        // Plain text drawings enter the normal attachment lifecycle on the
        // first draft save. No persistent temporary files are created.
        if let Some(card)=f["vcard28"].as_str(){
            ensure!(card.len()<=2_000_000&&card.starts_with("BEGIN:VCARD\r\nVERSION:3.0\r\n")&&card.ends_with("END:VCARD\r\n")&&card.split("\r\n").all(|line|line.is_empty()||line.starts_with(' ')||matches!(line.split(':').next(),Some("BEGIN"|"VERSION"|"FN"|"N"|"ORG"|"TITLE"|"EMAIL"|"TEL;TYPE=WORK"|"TEL;TYPE=CELL"|"TEL;TYPE=HOME"|"PHOTO;ENCODING=b;TYPE=JPEG"|"PHOTO;ENCODING=b;TYPE=PNG"|"PHOTO;ENCODING=b;TYPE=GIF"|"PHOTO;ENCODING=b;TYPE=WEBP"|"END"))),"Visitenkarte prüfen.");
            let name=s(f,"filename").strip_prefix("Kontakt-").and_then(|v|v.strip_suffix(".vcf")).and_then(|v|v.parse::<u64>().ok()).map(|id|format!("Kontakt-{id}.vcf")).unwrap_or_else(||"Kontakt.vcf".into());
            parts=parts.singlepart(file_part(name,card.as_bytes().to_vec(),ContentType::parse("text/vcard")?)?);
            continue;
        }
        if let Some(encoded) = f.get("ink_png").and_then(Value::as_str) {
            let bytes=STANDARD.decode(encoded).context("Ungültige Bilddaten.")?;
            let name=mime::clean_name(s(f,"filename"));
            ensure!(name.to_ascii_lowercase().ends_with(".png") &&
                crate::images::raster_type(&bytes)==Some("png"),
                "Das Bild ist beschädigt oder hat ein unbekanntes Format.");
            parts=parts.singlepart(file_part(name,bytes,ContentType::parse("image/png")?)?);
            continue;
        }
        if let Some(copy)=f["copy24"].as_str(){
            let (name,bytes):(String,Vec<u8>)=db.query_row("SELECT name,bytes FROM template_copies24 WHERE id=?",[copy],|r|Ok((r.get(0)?,r.get(1)?)))?;
            ensure!(name==s(f,"filename") && crate::attachment_guard::inspect(&name,&bytes)!=crate::attachment_guard::Verdict::Blocked,"Vorlagenanlage prüfen.");
            let typ=ContentType::parse(mime_guess::from_path(&name).first_or_octet_stream().as_ref())?;
            parts=parts.singlepart(file_part(name,bytes,typ)?);continue;
        }
        if let Some(id) = f["secure_message"].as_i64() {
            let (name, data) = crate::openpgp::attachment(store, db, id, n(f, "secure_part"))?;
            let typ = ContentType::parse(
                mime_guess::from_path(&name)
                    .first_or_octet_stream()
                    .as_ref(),
            )?;
            parts = parts.singlepart(file_part(name, data, typ)?);
            continue;
        }
        let (name, path) = if let Some(id) = f["id"].as_i64() {
            mime::attach_path(store, db, id)?
        } else {
            let p = Path::new(s(f, "path"));
            (
                mime::clean_name(p.file_name().and_then(|v| v.to_str()).unwrap_or("Anhang")),
                p.to_owned(),
            )
        };
        let typ = ContentType::parse(
            mime_guess::from_path(&name)
                .first_or_octet_stream()
                .as_ref(),
        )?;
        let bytes=crate::attachment_guard::read_file(&path)?;
        if let Some(id)=f["id"].as_i64() {
            let owner:i64=db.query_row("SELECT message_id FROM attachments WHERE id=?",[id],|r|r.get(0))?;
            crate::attachment_guard::for_action(db,owner,&name,&bytes)?;
        }
        parts = parts.singlepart(file_part(name, bytes, typ)?);
    }
    for (name, bytes) in messages {
        parts = parts.singlepart(file_part(name, bytes, ContentType::parse("message/rfc822")?)?);
    }
    Ok((builder.multipart(parts)?, msgid))
}
// Keep a portable .eml file byte-for-byte, including non-ASCII mail imported from older clients.
fn file_part(name: String, bytes: Vec<u8>, typ: ContentType) -> Result<SinglePart> {
    if !name.to_ascii_lowercase().ends_with(".eml") {
        return Ok(Attachment::new(name).body(bytes, typ));
    }
    let attachment = Attachment::new(name);
    let canonical = bytes.split_inclusive(|&b| b == b'\n').all(|line| {
        let text = line.strip_suffix(b"\r\n").unwrap_or(line);
        text.len() <= 998 && text.iter().all(|b| matches!(b, b'\t' | 32..=126))
    });
    if canonical {
        // The check above guarantees ASCII and canonical line endings; lettre may
        // still prefer a different encoding for unusually long or sparse text.
        let wire = String::from_utf8(bytes)?;
        match lettre::message::Body::new_with_encoding(wire, lettre::message::header::ContentTransferEncoding::SevenBit) {
            Ok(body) => return Ok(attachment.body(body, ContentType::parse("message/rfc822")?)),
            Err(bytes) => return Ok(attachment.body(bytes, ContentType::parse("application/octet-stream")?)),
        }
    }
    Ok(attachment.body(bytes, ContentType::parse("application/octet-stream")?))
}

pub fn deliver(store: &Store, form: &Value, draft: bool) -> Result<Value> {
    let db = store.db()?;
    let aid = n(form, "account_id");
    let a = if aid > 0 {
        store::account(&db, aid)?
    } else {
        ensure!(draft, "Bitte ein Absenderkonto einrichten.");
        json!({"email":"entwurf@localhost.invalid","name":"Entwurf"})
    };
    let account_id = (aid > 0).then_some(aid);
    let old = n(form, "draft_id");
    if old > 0 {
        ensure!(
            !db.query_row(
                "SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?)",
                [old],
                |r| r.get::<_, bool>(0)
            )?,
            "Dieser Entwurf ist bereits im Postausgang."
        );
        ensure!(
            store::message(&db, old)?["folder_kind"] == "drafts",
            "Dieser Eintrag ist kein Entwurf."
        )
    }
    if !draft {crate::conversations::validate_send_watch(s(form,"reply_due"),chrono::Utc::now().timestamp())?;}
    let delegation=crate::shared_send::route(&db,&a,form,draft)?;
    let (mail, header_id) = build(store, &db, form, &a, draft)?;
    let raw = crate::smime::outgoing(store, &db, &mail, form, &a, draft)?;
    let dest = if draft {
        folder(&db, account_id, "Entwürfe", "drafts", None)?
    } else {
        folder(&db, account_id, "Gesendet", "sent", None)?
    };
    let mut secret = String::new();
    let report=if draft { None } else {crate::report_log::check(&db,old,&mail)?};
    if !draft {
        crate::mail_policy::validate(&db,&a,form,mail.envelope())?;
        if delegation.is_object(){
            crate::shared_send::deliver(store,&db,&delegation,mail.envelope(),&raw,&mut false,|| {
                crate::mail_policy::validate(&db,&a,form,mail.envelope()).map(|_|())
            })?;
        }else{
            secret = network::credential(store, &a)?;
            crate::mail_policy::validate(&db,&a,form,mail.envelope())?;
            network::smtp(&a,&secret)?.send_raw(mail.envelope(), &raw).with_context(||format!(
                "SMTP-Versand nicht bestätigt ({} Bytes). Bei Verbindungsabbruch vor einem neuen Versand den Ordner Gesendet prüfen.",raw.len()))?;
        }
    }
    let report_error = crate::report_log::direct(&db,old,report).err();
    let contact_error = if draft { None } else {
        crate::reply_contacts::record(&db, form, s(form,"to"), s(form,"cc")).err()
    };
    let mut cleanup = None;
    let save = (|| -> Result<i64> {
        let id = mime::store_raw(store, &db, &raw, dest, account_id, None, None)?;
        let tx = db.unchecked_transaction()?;
        let old_files = if old > 0 && old != id {
            mime::file_references(&tx, old)?
        } else {
            vec![]
        };
        tx.execute(
            "UPDATE messages SET recipient=?1,cc=?2,bcc=?5,unread=0,
                read_origin=CASE WHEN unread<>0 THEN ?3 ELSE read_origin END,
                read_origin_at=CASE WHEN unread<>0 THEN unixepoch() ELSE read_origin_at END WHERE id=?4",
            params![s(form, "to"), s(form, "cc"), if draft { "draft" } else { "sent" }, id,s(form,"bcc")],
        )?;
        if draft || delegation.is_object() || form["classification"].is_object() {
            set(
                &tx,
                &format!("draft_extra_{id}"),
                &json!({"slots29":if draft {form["slots29"].clone()}else{Value::Null},"shared_send":delegation,"classification":form["classification"],"policy_lists":form["policy_lists"],"reply_due":s(form,"reply_due"),"mail_format":form["mail_format"],"is_reply":crate::reply_contacts::is_reply(form),"reply_name":form["reply_name"],"reply_name_address":form["reply_name_address"],"reply_check":form["reply_check"],"bcc":s(form,"bcc"),"in_reply_to":s(form,"in_reply_to"),"references":s(form,"references"),"importance":s(form,"importance"),"delivery16":form["delivery16"],"expires16":form["expires16"],"request_receipt":form["request_receipt"],"calendar":form["calendar"],"pgp":form["pgp"],"smime":form["smime"]}),
            )?;
        }
        if old > 0 && old != id {
            // Saving creates a fresh MIME message. Carry its local filing and follow-up across the replacement.
            tx.execute("UPDATE messages AS copy SET (starred,category)=(SELECT starred,category FROM messages WHERE id=?2)
                        WHERE copy.id=?1 AND EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id
                        WHERE m.id=?2 AND f.kind='drafts')",params![id,old])?;
            crate::favorites::copy(&tx, old, id)?;
            crate::message_notes::move_draft(&tx, old, id)?;
            if draft {crate::report_log::follow(&tx,old,id)?;}
        tx.execute("INSERT OR IGNORE INTO mail_followups(message_id,due,done)
                        SELECT ?1,u.due,u.done FROM mail_followups u JOIN messages m ON m.id=u.message_id
                        JOIN folders f ON f.id=m.folder_id WHERE u.message_id=?2 AND f.kind='drafts'",params![id,old])?;
            tx.execute(
                "UPDATE task_details SET source_message=? WHERE source_message=?",
                params![id, old],
            )?;
            tx.execute("DELETE FROM messages WHERE id=? AND folder_id IN(SELECT id FROM folders WHERE kind='drafts')",[old])?;
            tx.execute(
                "DELETE FROM settings WHERE key=?",
                [format!("draft_extra_{old}")],
            )?;
        }
        if !draft && !s(form,"reply_due").is_empty(){crate::conversations::set_watch(&tx,id,s(form,"reply_due"))?;}
        tx.commit()?;
        if !old_files.is_empty() {
            cleanup = mime::remove_unreferenced(store, &db, &old_files).err().map(|e| e.to_string());
        }
        Ok(id)
    })();
    let id = match save {
        Ok(id) => id,
        Err(e) if !draft => {
            return Ok(
                json!({"sent":true,"warning":format!("Versendet. Lokale Kopie fehlgeschlagen: {e}")}),
            )
        }
        Err(e) => return Err(e),
    };
    if !draft && !delegation.is_object() {
        if let Err(e) = network::sent_copy(store, &a, &secret, &raw, id, &header_id) {
            return Ok(
                json!({"sent":true,"id":id,"warning":format!("Versendet und lokal gespeichert. Serverkopie: {e}")}),
            );
        }
    }
    if let Some(e) = report_error {
        let lang=crate::language::Language::saved(&db).unwrap_or_default();
        let warning=lang.label("Versendet. Meldehistorie konnte nicht gespeichert werden.");
        return Ok(json!({"sent":true,"id":id,"warning":format!("{warning} {e}")}));
    }
    if let Some(e) = contact_error {
        return Ok(json!({"sent":true,"id":id,"warning":format!("Versendet. Antwortkontakte konnten nicht gespeichert werden. {e}")}));
    }
    if draft {
        let count = form["files"].as_array().map_or(0, Vec::len);
        let skip = usize::from(form["calendar"].is_object()) + form["inline_images"].as_array().map_or(0,Vec::len);
        let refs = if matches!(s(form, "pgp"), "encrypt" | "both") || matches!(s(form, "smime"), "encrypt" | "both") {
            (0..count)
                .map(|i| json!({"secure_message":id,"secure_part":i+skip}))
                .collect()
        } else {
            store::rows(
                &db,
                "SELECT id FROM (SELECT id FROM attachments WHERE message_id=? ORDER BY id DESC LIMIT ?) ORDER BY id",
                params![id,count as i64],
            )?
            .into_iter()
            .collect::<Vec<_>>()
        };
        return Ok(json!({"sent":false,"id":id,"file_refs":refs,"cleanup":cleanup,"mime_bytes":raw.len()}));
    }
    if let Some(detail) = cleanup {
        let lang = crate::language::Language::saved(&db).unwrap_or_default();
        return Ok(json!({"sent":true,"id":id,"warning":format!("{} {}",lang.label("Dateibereinigung ausstehend."),detail)}));
    }
    Ok(json!({"sent":true,"id":id}))
}
