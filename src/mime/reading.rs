//! Local read-only sources for the message inspector and standalone EML viewer.
//! Never invoke the normal display, import, image or read-status paths here.
use super::{digest, header_end, header_text, private_parts};
use crate::{
    attachment_guard,
    store::{one, s, Store},
};
use anyhow::{ensure, Context, Result};
use mailparse::MailHeaderMap;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{fs, io::Read, path::Path};

const INVALID: &str = "Diese Datei enthält keine lesbare E-Mail.";
const LIMIT: &str = "Die Nachricht ist zu umfangreich für diese Vorschau.";
const MAX_HEADER: usize = 1024 * 1024;
const MAX_CONTENT: usize = 4 * 1024 * 1024;

fn content_limit(value: &mut Value) {
    for k in ["body_text", "body_html"] {
        if let Some(text) = value[k].as_str().filter(|s| s.len() > MAX_CONTENT) {
            let mut end = MAX_CONTENT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            value[k] = text[..end].into();
            value["truncated"] = true.into();
        }
    }
}

pub(crate) fn inspect(store: &Store, db: &Connection, id: i64) -> Result<Value> {
    let mut m = one(
        db,
        "SELECT id,subject,sender,sender_name,raw_path,body_state,body_text,body_html
        FROM messages WHERE id=?",
        [id],
    )?;
    ensure!(s(&m, "body_state") != "blocked", "Vom Virenschutz gesperrt");
    let mut bytes: Option<Vec<u8>> = db.query_row(
        "SELECT content FROM original_message_headers WHERE message_id=? AND length(content)<=?",
        (id, MAX_HEADER), |r| r.get(0)
    ).optional()?;
    if bytes.is_none() && !s(&m, "raw_path").is_empty() {
        // Original headers may be absent from older, locally imported messages.
        if let Ok(path) = store.local_file(s(&m, "raw_path"), "raw") {
            if let Ok(file) = fs::File::open(path) {
                let mut part = Vec::new();
                if file.take(MAX_HEADER as u64).read_to_end(&mut part).is_ok() {
                    if let Some(end) = header_end(&part) {
                        part.truncate(end);
                        bytes = Some(part);
                    }
                }
            }
        }
    }
    if let Some(part) = bytes {
        if let Ok((head, _)) = mailparse::parse_headers(&part) {
            m["reply_to"] = head.get_all_values("Reply-To").join(", ").into();
            let from = head.get_all_values("From");
            if !from.is_empty() {
                m["from"] = from.join(", ").into();
            }
        }
    }
    m.as_object_mut().unwrap().remove("raw_path");
    let names = crate::store::rows(
        db,
        "SELECT filename FROM attachments WHERE message_id=?",
        [id],
    )?;
    m["attachment_flags"] = names
        .iter()
        .fold(0_i64, |flags, a| {
            flags | crate::protection::file_flags(s(a, "filename"))
        })
        .into();
    m["attachments"] = names.into();
    content_limit(&mut m);
    m["assessment"] = crate::protection::inspect_summary(&m);
    Ok(m)
}

pub(crate) fn preview_eml(db: &Connection, path: &Path) -> Result<Value> {
    crate::transfer::eml::validate_name(path)?;
    #[cfg(windows)]
    ensure!(
        matches!(path.components().next(), Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))),
        INVALID
    );
    ensure!(fs::symlink_metadata(path)?.is_file(), INVALID);
    let raw = attachment_guard::read_file(path)?;
    let blocked: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",
        [digest(&raw)],
        |r| r.get(0),
    )?;
    ensure!(!blocked, "Vom Virenschutz gesperrt");
    if attachment_guard::enabled(db)? {
        ensure!(
            attachment_guard::inspect("Nachricht.eml", &raw) != attachment_guard::Verdict::Blocked,
            "Vom Virenschutz gesperrt"
        );
    }
    preview_bytes(&raw)
}

fn preview_bytes(raw: &[u8]) -> Result<Value> {
    let end = header_end(raw).context(INVALID)?;
    ensure!(end <= MAX_HEADER, LIMIT);
    // Bound recursive multipart parsing before mailparse allocates the tree.
    let mut count = 0;
    for line in raw.split(|&v| v == b'\n') {
        if line
            .get(..13)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"content-type:"))
        {
            count += 1;
            ensure!(count <= 256, LIMIT);
        }
    }
    let mail = mailparse::parse_mail(raw).context(INVALID)?;
    let headers = &mail.headers;
    ensure!(
        ["From", "To", "Date", "Subject", "Message-ID"]
            .iter()
            .any(|k| headers.get_first_header(k).is_some()),
        INVALID
    );
    let body = private_parts(&mail).context(INVALID)?;
    let source = super::headers(&raw[..end]).context(INVALID)?;
    let names: Vec<_> = body
        .attachments
        .into_iter()
        .filter(|a| a.listed)
        .map(|a| json!({"filename":a.filename}))
        .collect();
    let mut result = json!({
        "sender":source["sender"], "sender_name":source["sender_name"], "attachment_flags":body.attachment_flags,
        "from":headers.get_all_values("From").join(", "),
        "reply_to":headers.get_all_values("Reply-To").join(", "),
        "subject":headers.get_first_value("Subject").unwrap_or_default(),
        "recipient":headers.get_all_values("To").join(", "),
        "date":headers.get_first_value("Date").unwrap_or_default(),
        "body_text":body.text, "body_html":body.html, "attachments":names,
        "headers":header_text(raw[..end].to_vec())
    });
    content_limit(&mut result);
    result["assessment"] = crate::protection::inspect_summary(&result);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_eml_decodes_headers_text_and_names_without_exposing_attachment_data() {
        let v = preview_bytes(concat!(
            "From: Sender <x@example.test>\r\nReply-To: y@other.test\r\n",
            "Subject: =?utf-8?Q?Pr=C3=BCfung?=\r\nContent-Type: multipart/mixed; boundary=bb\r\n\r\n",
            "--bb\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: base64\r\n\r\nSGFsbG8=\r\n",
            "--bb\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=test.bin\r\n\r\nprivate-bytes\r\n--bb--\r\n"
        ).as_bytes()).unwrap();
        assert_eq!(v["subject"], "Prüfung");
        assert_eq!(v["reply_to"], "y@other.test");
        assert_eq!(v["body_text"], "Hallo");
        assert_eq!(v["attachments"], json!([{"filename":"test.bin"}]));
        assert_eq!(v["sender"], "x@example.test");
        assert!(!v.to_string().contains("private-bytes"));
        assert!(preview_bytes(b"not a message").is_err());
        assert!(preview_bytes(b"X: arbitrary\r\n\r\nnot mail").is_err());
        assert!(preview_bytes(&b"Content-Type: text/plain\n\n".repeat(257)).is_err());
    }
}
