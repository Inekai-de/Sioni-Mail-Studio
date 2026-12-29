// A plain access denial can also be a permissions problem. Only the user can
// associate it with a quarantine entry; Windows errors 225/226 identify one directly.
use crate::store::Store;
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fmt, fs, io,
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub(crate) const REMOVED: &str =
    "Die Originaldatei oder ein Anhang wurde entfernt. Bitte Datenordner und Schutzverlauf prüfen.";
const CONFIRMED: &str =
    "Diese Mail bleibt auf deinen Wunsch gesperrt. Die Kopfzeilen sind weiterhin verfügbar.";

pub(crate) fn hash(raw: &str) -> Option<&str> {
    raw.strip_prefix("raw/")?
        .strip_suffix(".eml")
        .filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub(crate) fn os_error(err: &anyhow::Error) -> Option<&io::Error> {
    err.chain().find_map(|e| e.downcast_ref::<io::Error>())
}
pub(crate) fn virus(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(225 | 226))
}

/// Caller supplies a content-addressed raw file, including for an existing header whose
/// downloaded body could not be published. Keep flags, UID, folder and original headers.
pub(crate) fn block(db: &Connection, id: i64, raw: &str, note: &str) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    block_rows(&tx, id, raw, note)?;
    tx.commit()?;
    Ok(())
}
fn block_rows(tx: &Connection, id: i64, raw: &str, note: &str) -> Result<()> {
    let digest = hash(raw).context("Ungültiger Dateiverweis.")?;
    tx.execute(
        "INSERT OR IGNORE INTO blocked_mail_files(digest,reason) VALUES(?,?)",
        params![digest, note],
    )?;
    tx.execute("DELETE FROM attachments WHERE message_id IN (SELECT id FROM messages WHERE raw_path=?1 OR (id=?2 AND body_state='headers'))", params![raw,id])?;
    tx.execute("UPDATE messages SET body_state='blocked',body_note=?3,raw_path='',body_text='',body_html='',preview='',has_attachments=0
        WHERE raw_path=?1 OR (id=?2 AND body_state='headers')", params![raw,id,note])?;
    Ok(())
}

#[derive(Debug, Clone)]
pub(crate) struct FileIssue {
    pub(crate) id: i64,
    raw: String,
    file: String,
}
impl fmt::Display for FileIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Nachrichtendatei nicht verfügbar ({})", self.file)
    }
}
impl std::error::Error for FileIssue {}

pub(crate) fn isolated(
    store: &Store,
    id: i64,
    raw: &str,
    file: &str,
    error: &anyhow::Error,
    writing: bool,
) -> Option<FileIssue> {
    let e = os_error(error)?;
    let digest = hash(raw)?;
    if !matches!(
        e.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    ) {
        return None;
    }
    let attachment_prefix = format!("attachments/{digest}/");
    if file != raw
        && !file.strip_prefix(&attachment_prefix).is_some_and(|v| {
            !v.is_empty() && Path::new(v).file_name().and_then(|p| p.to_str()) == Some(v)
        })
    {
        return None;
    }
    let parent = store.root.join(file).parent()?.canonicalize().ok()?;
    if !parent.starts_with(&store.root) || fs::read_dir(&parent).is_err() {
        return None;
    }
    if writing {
        // A denied directory must not be mistaken for a blocked message.
        // Use an empty unrelated test file to check ordinary creation and renaming.
        let from = tempfile::NamedTempFile::new_in(&parent).ok()?;
        let to = tempfile::NamedTempFile::new_in(&parent)
            .ok()?
            .into_temp_path();
        from.persist(&to).ok()?;
    }
    Some(FileIssue {
        id,
        raw: raw.into(),
        file: file.into(),
    })
}

type Key = (PathBuf, i64);
struct Pending {
    token: String,
    issue: FileIssue,
    identity: (String, String),
    at: Instant,
}
static PENDING: LazyLock<Mutex<HashMap<Key, Pending>>> = LazyLock::new(Default::default);
fn identity(
    db: &Connection,
    account: i64,
    issue: &FileIssue,
) -> Result<(String, String, String, String)> {
    db.query_row("SELECT m.source_key,m.body_state,m.subject,f.name FROM messages m JOIN folders f ON f.id=m.folder_id
        JOIN accounts a ON a.id=m.account_id WHERE a.id=?1 AND a.protocol='imap' AND m.id=?2
        AND ((m.body_state='full' AND m.raw_path=?3) OR m.body_state='headers')",
        params![account,issue.id,issue.raw],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))
        .optional()?.context("Der lokale Bestand hat sich geändert. Bitte die Vorschau aktualisieren.")
}
pub(crate) fn review(
    store: &Store,
    db: &Connection,
    account: i64,
    issue: &FileIssue,
) -> Result<Value> {
    let (source, state, subject, folder) = identity(db, account, issue)?;
    let token = uuid::Uuid::new_v4().to_string();
    let result =
        json!({"fileReview":{"token":token,"subject":subject,"folder":folder,"file":issue.file}});
    PENDING.lock().unwrap().insert(
        (store.root.clone(), account),
        Pending {
            token,
            issue: issue.clone(),
            identity: (source, state),
            at: Instant::now(),
        },
    );
    Ok(result)
}
pub(crate) fn confirm(store: &Store, db: &Connection, account: i64, token: &str) -> Result<()> {
    let key = (store.root.clone(), account);
    let pending = {
        let mut map = PENDING.lock().unwrap();
        ensure!(
            map.get(&key)
                .is_some_and(|p| p.token == token && p.at.elapsed() < Duration::from_secs(1800)),
            "Bitte die Vorschau aktualisieren."
        );
        map.remove(&key).unwrap()
    };
    let _files = crate::mime::MAIL_FILES
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let tx = db.unchecked_transaction()?;
    let (source, state, _, _) = identity(&tx, account, &pending.issue)?;
    ensure!(
        pending.identity == (source, state),
        "Der lokale Bestand hat sich geändert. Bitte die Vorschau aktualisieren."
    );
    block_rows(&tx, pending.issue.id, &pending.issue.raw, CONFIRMED)?;
    Ok(tx.commit()?)
}
