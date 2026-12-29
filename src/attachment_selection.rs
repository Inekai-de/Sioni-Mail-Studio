use crate::store::Store;
use anyhow::{Context, Result};
use mailparse::MailHeaderMap;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::io::Read;

#[cfg(test)]
mod tests;

pub fn file_type(filename: &str, media: &str) -> &'static str {
    let ext = filename.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "pdf" => "pdf",
        "jpg"|"jpeg"|"jfif"|"png"|"gif"|"webp"|"svg"|"bmp"|"tif"|"tiff"|"heic"|"heif"|"avif"|"ico" => "image",
        "zip"|"7z"|"rar"|"gz"|"tgz"|"tar"|"bz2"|"xz"|"zst"|"cab" => "archive",
        "txt"|"rtf"|"doc"|"docx"|"docm"|"odt"|"xls"|"xlsx"|"xlsm"|"ods"|"ppt"|"pptx"|"pptm"|"odp"|"csv"|"tsv"|"md" => "document",
        _ => {
            let mime = media.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
            match mime.as_str() {
                "application/pdf" => "pdf",
                "application/zip"|"application/gzip"|"application/x-gzip"|"application/x-tar"|
                "application/x-7z-compressed"|"application/vnd.rar"|"application/x-rar-compressed"|
                "application/x-bzip2"|"application/x-xz"|"application/zstd" => "archive",
                "application/msword"|"application/rtf"|"text/plain"|"text/csv"|"text/rtf"|"text/markdown"|
                "text/tab-separated-values" => "document",
                _ if mime.starts_with("image/") => "image",
                _ if ["application/vnd.oasis.opendocument.","application/vnd.openxmlformats-officedocument.",
                    "application/vnd.ms-excel","application/vnd.ms-powerpoint","application/vnd.ms-word"]
                    .iter().any(|prefix| mime.starts_with(prefix)) => "document",
                _ => "other",
            }
        }
    }
}

pub fn protected(ct: &mailparse::ParsedContentType) -> bool {
    crate::openpgp::kind(ct) == "encrypt" || !crate::smime::kind(ct).is_empty()
}

fn legacy_protection(store: &Store, db: &Connection, id: i64, raw: &str) -> Result<bool> {
    let cached: Option<Vec<u8>> = db.query_row("SELECT content FROM original_message_headers WHERE message_id=?",
        [id], |row| row.get(0)).optional()?;
    let bytes = match cached {
        Some(bytes) => bytes,
        None if raw.is_empty() => return Ok(false),
        None => {
            let mut bytes = Vec::new();
            std::fs::File::open(store.local_file(raw,"raw")?)?.take(64*1024).read_to_end(&mut bytes)?;
            bytes
        }
    };
    Ok(mailparse::parse_headers(&bytes).ok().and_then(|(h,_)| h.get_first_value("Content-Type"))
        .is_some_and(|value| protected(&mailparse::parse_content_type(&value))))
}

// Read only attachment metadata. Each chunk uses the message and attachment indexes and never opens a message in the reader.
pub fn for_messages(store: &Store, db: &Connection, ids: &[i64]) -> Result<Value> {
    let ordered = serde_json::to_string(ids)?;
    let mut messages = db.prepare_cached("SELECT x.value,m.id,m.subject,m.body_state,m.has_attachments,m.attachment_checked,
        m.raw_path,coalesce(m.protected_parts,-1),
        CASE WHEN m.protected_parts IS NULL THEN (m.body_state='headers' OR
        (m.raw_path<>'' AND m.body_text='' AND m.body_html='') OR EXISTS(SELECT 1 FROM attachments t WHERE t.message_id=m.id
        AND lower(t.content_type) LIKE 'application/%pkcs7%')) ELSE 0 END,
        EXISTS(SELECT 1 FROM mail_file_notices w WHERE w.message=m.id AND w.filename='' AND w.reason='Vom Virenschutz gesperrt')
        FROM json_each(?1) x LEFT JOIN messages m ON m.id=x.value ORDER BY x.key")?;
    let mut all = messages.query([ordered])?;
    let mut attached = db.prepare_cached("SELECT id,filename FROM attachments WHERE message_id=? AND is_attachment=1 ORDER BY id")?;
    let mut files = Vec::new();
    let mut pending = Vec::new();
    while let Some(row) = all.next()? {
        let id: i64 = row.get(0)?;
        let subject: Option<String> = row.get(2)?;
        let mut problem = "";
        if row.get::<_,Option<i64>>(1)?.is_none() {
            problem = "missing";
        } else if row.get::<_,bool>(9)? || row.get::<_,String>(3)? == "blocked" {
            problem = "blocked";
        } else {
            let state: String = row.get(3)?;
            let protection: i64 = row.get(7)?;
            let private = if protection < 0 && row.get::<_,bool>(8)? {
                legacy_protection(store, db, id, &row.get::<_,String>(6)?)
            } else { Ok(protection == 1) };
            match private {
                Err(_) => problem = "unavailable",
                Ok(true) => problem = "protected",
                Ok(false) if state != "full" && state != "headers" => problem = "unavailable",
                Ok(false) if state == "headers" => {
                    if row.get::<_,bool>(4)? || !row.get::<_,bool>(5)? { problem = "fetch"; }
                }
                Ok(false) if row.get::<_,bool>(5)? && !row.get::<_,bool>(4)? => (),
                Ok(false) => {
                    let mut parts = attached.query([id])?;
                    while let Some(file) = parts.next()? {
                        files.push(json!({"id":file.get::<_,i64>(0)?,"filename":file.get::<_,String>(1)?,"message_id":id}));
                    }
                }
            }
        }
        if !problem.is_empty() {
            pending.push(json!({"message_id":id,"subject":subject,"reason":problem}));
        }
    }
    Ok(json!({"files":files,"pending":pending}))
}

pub fn for_compose(store: &Store, db: &Connection, args: &Value) -> Result<Value> {
    let ids = args["ids"].as_array().filter(|v| !v.is_empty()).context("Bitte Anhänge auswählen.")?;
    let mut seen = HashSet::new();
    let mut files = Vec::new();
    for entry in ids {
        let id = entry.as_i64().filter(|v| *v>0).context("Dieser Anhang ist nicht mehr verfügbar.")?;
        if !seen.insert(id) { continue; }
        let file = crate::pdf_search::reuse(store,db,&json!({"id":id,"reviewed":args["reviewed"]})).map_err(|error| {
            // Append the stored name only on error, which keeps the normal path inexpensive.
            let name = db.query_row("SELECT filename FROM attachments WHERE id=?",[id],|r|r.get::<_,String>(0)).optional();
            match name {
                Ok(Some(name)) => anyhow::anyhow!("{error} · {name}"),
                _ => error,
            }
        })?;
        files.push(file);
    }
    Ok(files.into())
}
