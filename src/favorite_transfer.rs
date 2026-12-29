use crate::{mime::DuplicatePolicy, store};
use anyhow::{ensure, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::Write;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Label {
    pub name: String,
    pub color: String,
}

impl Label {
    pub fn validate(&self) -> Result<()> {
        crate::favorites::validate_label(&self.name, &self.color)?;
        ensure!(
            self.name.trim() == self.name,
            "Ungültiger Favoritenname im Import."
        );
        Ok(())
    }

    pub fn resolve(&self, db: &Connection) -> Result<i64> {
        self.validate()?;
        // Names are unique in the sidebar. Keep the colour of unrelated local mail
        // when two profiles independently gave the same name to different colours.
        let mut name = self.name.clone();
        let mut suffix_index = 1;
        loop {
            let found = db
                .query_row(
                    "SELECT id,color FROM favorite_labels WHERE name=? COLLATE SIONI_NAME",
                    [&name],
                    |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?;
            match found {
                None => {
                    ensure!(
                        db.query_row("SELECT count(*) FROM favorite_labels", [], |r| r
                            .get::<_, i64>(0))?
                            < 128,
                        "Der Import benötigt mehr als 128 Favoritenfarben."
                    );
                    db.execute(
                        "INSERT INTO favorite_labels(name,color) VALUES(?,?)",
                        params![name, self.color],
                    )?;
                    return Ok(db.last_insert_rowid());
                }
                Some((id, existing)) => {
                    if existing.eq_ignore_ascii_case(&self.color) {
                        return Ok(id);
                    }
                    let factory = matches!(
                        (name.as_str(), existing.as_str()),
                        ("Wichtig", "#ef827c") | ("Arbeit", "#65b5f8") | ("Privat", "#68c59a")
                    );
                    if factory && !db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sender_favorites WHERE label_id=?1 UNION ALL SELECT 1 FROM message_favorites WHERE label_id=?1)",
                        [id], |r| r.get::<_, bool>(0),
                    )? {
                        db.execute("UPDATE favorite_labels SET color=? WHERE id=?", params![self.color,id])?;
                        return Ok(id);
                    }
                }
            }
            let color = self.color.to_ascii_lowercase();
            let suffix = if suffix_index == 1 {
                format!(" ({color})")
            } else {
                format!(" ({color} {suffix_index})")
            };
            name = self
                .name
                .chars()
                .take(48 - suffix.len())
                .collect::<String>()
                + &suffix;
            suffix_index += 1;
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Mark {
    pub sender: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

impl Mark {
    pub fn from_message(message: &Value) -> Option<Self> {
        if !store::on(&message["starred"]) {
            return None;
        }
        Some(Self {
            sender: message["favorite_sender"].is_string(),
            label: message["favorite_name"].as_str().map(|name| Label {
                name: name.into(),
                color: store::s(message, "favorite_color").into(),
            }),
        })
    }

    pub fn apply(&self, db: &Connection, id: i64, policy: DuplicatePolicy) -> Result<()> {
        let label = self
            .label
            .as_ref()
            .map(|entry| entry.resolve(db))
            .transpose()?;
        if self.sender {
            let address: String = db.query_row(
                "SELECT sender_key FROM mail_sender_keys WHERE id=?",
                [id],
                |r| r.get(0),
            )?;
            if store::valid_email(&address) {
                return restore_sender(db, &address, label, policy);
            }
        }
        db.execute(
            "UPDATE messages SET starred=1 WHERE id=? AND starred=0",
            [id],
        )?;
        if let Some(label) = label {
            db.execute("INSERT INTO message_favorites(message_id,label_id) VALUES(?,?)
                ON CONFLICT(message_id) DO UPDATE SET label_id=excluded.label_id WHERE ? AND label_id<>excluded.label_id",
                params![id,label,policy == DuplicatePolicy::Replace])?;
        } else if policy == DuplicatePolicy::Replace {
            db.execute("DELETE FROM message_favorites WHERE message_id=?", [id])?;
        }
        Ok(())
    }
}

pub fn restore_sender(
    db: &Connection,
    sender: &str,
    label: Option<i64>,
    policy: DuplicatePolicy,
) -> Result<()> {
    db.execute("INSERT INTO sender_favorites(sender,label_id) VALUES(?,?)
        ON CONFLICT(sender) DO UPDATE SET label_id=excluded.label_id WHERE ? AND label_id IS NOT excluded.label_id",
        params![sender,label,policy == DuplicatePolicy::Replace])?;
    Ok(())
}

// Only explicit file import/export uses this envelope. The original MIME bytes are
// stored without it, and normal IMAP, POP3 and SMTP never evaluate the marker.
const HEADER: &[u8] = b"X-Sioni-Export-Favorite-V1: ";
#[derive(Serialize, Deserialize)]
struct FileMark {
    #[serde(flatten)]
    mark: Mark,
    octets: usize,
}

pub fn write_header(writer: &mut impl Write, mark: &Mark, octets: usize) -> Result<()> {
    let data = serde_json::to_vec(&FileMark {
        mark: mark.clone(),
        octets,
    })?;
    writer.write_all(HEADER)?;
    writer.write_all(URL_SAFE_NO_PAD.encode(data).as_bytes())?;
    writer.write_all(b"\r\n")?;
    Ok(())
}

pub fn read_header(raw: &[u8]) -> (&[u8], Option<Mark>) {
    let Some(payload) = raw.strip_prefix(HEADER) else {
        return (raw, None);
    };
    let Some(end) = payload
        .iter()
        .take(997 - HEADER.len())
        .position(|b| *b == b'\n')
    else {
        return (raw, None);
    };
    let line = payload[..end]
        .strip_suffix(b"\r")
        .unwrap_or(&payload[..end]);
    let file_mark = URL_SAFE_NO_PAD
        .decode(line)
        .ok()
        .and_then(|v| serde_json::from_slice::<FileMark>(&v).ok())
        .filter(|f| f.mark.label.as_ref().is_none_or(|l| l.validate().is_ok()));
    let Some(file_mark) = file_mark else {
        return (raw, None);
    };
    let message = &payload[end + 1..];
    // MBOX adds a record separator. Strip only that extra newline, keeping the
    // original ending (including signed messages and mail without a final LF).
    if let Some(remainder) = message.get(file_mark.octets..) {
        if remainder == b"\n" || remainder == b"\r\n" {
            return (&message[..file_mark.octets], Some(file_mark.mark));
        }
    }
    (message, Some(file_mark.mark))
}
