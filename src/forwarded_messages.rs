use crate::{
    attachment_guard::{self, Verdict},
    compose,
    language::Language,
    mime,
    store::{self, s, Store},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};



// Only the outer addressing and content headers are needed by an .eml reader. In
// particular, blind recipients, envelope recipients and local client headers stay private.
fn shareable(raw: &[u8]) -> Option<Vec<u8>> {
    let end = mime::header_end(raw)?;
    let mut out = Vec::with_capacity(raw.len());
    let mut include = false;
    for line in raw[..end].split_inclusive(|&b| b == b'\n') {
        if !matches!(line.first(), Some(b' ' | b'\t')) {
            include = line.iter().position(|&b| b == b':').is_some_and(|colon| {
                let key = &line[..colon];
                [
                    b"from".as_slice(),
                    b"sender",
                    b"reply-to",
                    b"to",
                    b"cc",
                    b"date",
                    b"subject",
                    b"message-id",
                    b"in-reply-to",
                    b"references",
                    b"mime-version",
                    b"content-type",
                    b"content-transfer-encoding",
                    b"content-disposition",
                    b"content-id",
                    b"content-description",
                    b"content-language",
                    b"content-location",
                    b"content-base",
                ]
                .iter()
                .any(|name| key.eq_ignore_ascii_case(name))
            });
        }
        if include {
            out.extend_from_slice(line);
        }
    }
    out.extend_from_slice(&raw[end..]);
    Some(out)
}

#[derive(Default)]
struct Names {
    used: HashSet<String>,
    next: HashMap<String, usize>,
}
impl Names {
    fn assign(&mut self, subject: &str) -> String {
        let clean = mime::clean_name(&subject.replace(['/', '\\'], "_"));
        let mut base = String::new();
        for ch in clean.chars().take(132) {
            if base.len() + ch.len_utf8() > 175 {
                break;
            }
            base.push(ch);
        }
        let lower = base.to_lowercase();
        let number = self.next.entry(lower).or_insert(1);
        loop {
            let name = if *number == 1 {
                format!("{base}.eml")
            } else {
                format!("{base} ({}).eml", *number)
            };
            *number += 1;
            if self.used.insert(name.to_lowercase()) {
                return name;
            }
        }
    }
}

fn sender(db: &Connection, owners: &HashSet<i64>) -> Result<Option<i64>> {
    let common = if owners.len() == 1 {
        owners.iter().next().copied().unwrap_or(0)
    } else {
        0
    };
    let default = store::setting(db, "default_sender", json!(0))?
        .as_i64()
        .unwrap_or(0);
    Ok(db
        .query_row(
            "SELECT id FROM accounts WHERE enabled=1
        ORDER BY (id=?1) DESC, (id=?2) DESC, id LIMIT 1",
            params![common, default],
            |r| r.get(0),
        )
        .optional()?)
}

pub(crate) fn prepare(store: &Store, db: &Connection, args: &Value) -> Result<Value> {
    let ids = args["ids"]
        .as_array()
        .context("Bitte mindestens eine E-Mail auswählen.")?;
    ensure!(!ids.is_empty(), "Bitte mindestens eine E-Mail auswählen.");

    let lang = Language::saved(db)?;
    let guard = attachment_guard::enabled(db)?;
    let mut lookup = db.prepare_cached("SELECT subject, coalesce(account_id,0), body_state, raw_path,
        EXISTS(SELECT 1 FROM mail_file_notices WHERE message=m.id AND reason='Vom Virenschutz gesperrt'),
        EXISTS(SELECT 1 FROM accounts a WHERE a.id=m.account_id AND a.enabled=1) AND coalesce(uid,'')<>''
        FROM messages m WHERE id=?")?;
    let receipts = args["reviewed"].as_object();
    let mut seen = HashSet::new();
    let mut eligible = Vec::new();
    let mut issues = Vec::new();
    let mut names = Names::default();
    let mut parts = Vec::new();
    let mut owners = HashSet::new();
    let mut hashes = Vec::new();
    let mut first_subject = String::new();

    for value in ids {
        let id = value
            .as_i64()
            .filter(|v| *v > 0)
            .context("Ungültige Nachrichtenauswahl.")?;
        if !seen.insert(id) {
            continue;
        }
        let entry = lookup
            .query_row([id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    r.get::<_, bool>(4)?,
                    r.get::<_, bool>(5)?,
                ))
            })
            .optional()?;
        let Some((title, owner, state, path, blocked, remote)) = entry else {
            issues.push(json!({"id":id,"reason":"missing"}));
            continue;
        };
        let subject = if title.trim().is_empty() {
            lang.label("Ohne Betreff")
        } else {
            title.trim()
        };
        let mut issue = json!({"id":id,"subject":subject});
        let mut skip = |reason: &str| {
            issue["reason"] = reason.into();
            issues.push(issue.clone());
        };
        if blocked || state == "blocked" {
            skip("blocked");
            continue;
        }
        if state != "full" {
            skip(if state == "headers" && remote {
                "fetch"
            } else {
                "missing"
            });
            continue;
        }
        let Some(path) = store.local_file(&path, "raw").ok() else {
            skip("missing");
            continue;
        };
        let Ok(size) = path.metadata().map(|m| m.len()) else {
            skip("missing");
            continue;
        };
        ensure!(size <= mime::MAX_MAIL as u64, "Nachricht ist zu groß.");
        let Ok(raw) = attachment_guard::read_file(&path) else {
            skip("missing");
            continue;
        };
        let digest = mime::digest(&raw);
        let known: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",
            [&digest],
            |row| row.get(0),
        )?;
        if known {
            skip("blocked");
            continue;
        }
        let (verdict, part) = if guard {
            mime::inspect_forward(&raw).unwrap_or((Verdict::Incomplete, String::new()))
        } else {
            (Verdict::Clear, String::new())
        };
        if verdict == Verdict::Blocked {
            attachment_guard::record(db, id, &part, verdict)?;
            skip("blocked");
            continue;
        }
        let Some(bytes) = shareable(&raw) else {
            skip("missing");
            continue;
        };

        eligible.push(id);
        if verdict != Verdict::Clear {
            let token = format!("{digest}/{}", verdict.label());
            if receipts
                .and_then(|items| items.get(&id.to_string()))
                .and_then(Value::as_str)
                != Some(&token)
            {
                issues.push(json!({"id":id,"subject":subject,"reason":"review","detail":verdict.label(),"token":token}));
            }
        }
        if parts.is_empty() {
            first_subject = subject.to_owned();
        }
        owners.insert(owner);
        hashes.push((id, digest));
        parts.push((names.assign(subject), bytes));
    }
    if !issues.is_empty() {
        return Ok(json!({"eligible":eligible,"issues":issues}));
    }
    let count = parts.len();
    ensure!(count > 0, "Bitte mindestens eine E-Mail auswählen.");
    let account_id = sender(db, &owners)?;
    let account = match account_id {
        Some(id) => store::account(db, id)?,
        None => json!({"email":"entwurf@localhost.invalid","name":lang.label("Entwurf")}),
    };
    let heading = if count == 1 {
        let prefix = lang.label("WG:");
        if first_subject
            .to_lowercase()
            .starts_with(&prefix.to_lowercase())
        {
            first_subject
        } else {
            format!("{prefix} {first_subject}")
        }
    } else {
        lang.label("Weitergeleitete Nachrichten ({count})")
            .replace("{count}", &count.to_string())
    };
    let format = store::setting(db, "compose_format", json!("html"))?;
    let signature = store::setting(
        db,
        &format!("signature_{}", account_id.unwrap_or(0)),
        json!({}),
    )?;
    let text = if signature["reply"] != false {
        s(&signature, "text")
    } else {
        ""
    };
    let form = json!({"subject":heading,"text":text,"mail_format":format});
    let (message, _) = compose::build_with_messages(store, db, &form, &account, true, parts)?;
    let drafts = store::folder(db, account_id, "Entwürfe", "drafts", None)?;
    let id = mime::store_prepared_draft(
        store,
        db,
        &message.formatted(),
        drafts,
        account_id,
        &|tx, id| {
            let mut check = tx.prepare_cached("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?2)
            OR EXISTS(SELECT 1 FROM mail_file_notices WHERE message=?1 AND reason='Vom Virenschutz gesperrt')
            OR EXISTS(SELECT 1 FROM messages WHERE id=?1 AND body_state='blocked')")?;
            for (source, hash) in &hashes {
                ensure!(
                    !check.query_row(params![source, hash], |r| r.get::<_, bool>(0))?,
                    "Vom Virenschutz gesperrt"
                );
            }
            let actual: usize = tx.query_row(
                "SELECT count(*) FROM attachments WHERE message_id=? AND is_attachment=1",
                [id],
                |r| r.get(0),
            )?;
            ensure!(
                actual == count,
                "Die ausgewählten E-Mails konnten nicht vollständig angehängt werden."
            );
            tx.execute("UPDATE messages SET recipient='',cc='',bcc='',unread=0,read_origin='draft',read_origin_at=unixepoch() WHERE id=?",[id])?;
            store::set(
                tx,
                &format!("draft_extra_{id}"),
                &json!({"mail_format":format,"is_reply":false,"bcc":""}),
            )
        },
    )?;
    Ok(json!({"draft":id,"count":count,"account_id":account_id}))
}

#[cfg(test)]
mod tests;
