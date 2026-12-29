use crate::store::{n, s};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::Value;
use std::{collections::HashSet, path::Path};

/// Only suggest an account for a single addressee, with at least three independent,
/// consistent sends. Limit the history per folder using messages_folder_date.
pub(crate) fn usual_sender(db: &Connection, form: &Value) -> Result<Option<i64>> {
    if !s(form, "cc").is_empty() || !s(form, "bcc").is_empty() {
        return Ok(None);
    }
    let Ok(list) = super::recipients(s(form, "to")) else {
        return Ok(None);
    };
    let [to] = list.as_slice() else {
        return Ok(None);
    };
    let target = to.email.to_string().to_ascii_lowercase();
    let mut folders = db.prepare(
        "SELECT f.id,a.id,a.email FROM folders f INNER JOIN accounts a ON f.account_id=a.id
         WHERE f.kind='sent' AND f.trash_root IS NULL AND a.enabled=1
           AND NOT EXISTS (SELECT 1 FROM accounts WHERE email=? COLLATE NOCASE)",
    )?;
    let mut history = db.prepare(
        "SELECT recipient,message_id FROM (
            SELECT recipient,message_id,sender,cc,bcc,account_id FROM messages
            WHERE folder_id=?1 ORDER BY date DESC,id DESC LIMIT 500
         ) WHERE account_id=?2 AND sender=?3 COLLATE NOCASE AND cc='' AND bcc=''
           AND message_id<>'' AND instr(lower(recipient),?4)>0",
    )?;
    let mut candidate = None;
    let mut seen = HashSet::new();
    let mut rows = folders.query([&target])?;
    while let Some(row) = rows.next()? {
        let folder: i64 = row.get(0)?;
        let account: i64 = row.get(1)?;
        let sender: String = row.get(2)?;
        let mut messages = history.query(params![folder, account, sender, target])?;
        while let Some(message) = messages.next()? {
            let raw: String = message.get(0)?;
            let Ok(addrs) = super::recipients(&raw) else {
                continue;
            };
            if addrs.len() != 1 || !addrs[0].email.to_string().eq_ignore_ascii_case(&target) {
                continue;
            }
            if account == n(form, "account_id") || candidate.is_some_and(|id| id != account) {
                return Ok(None);
            }
            candidate = Some(account);
            seen.insert(message.get::<_, String>(1)?);
            if seen.len() >= 3 {
                break;
            }
        }
    }
    Ok(candidate.filter(|_| seen.len() >= 3))
}

const FILES_ONLY: &str = "Bitte ziehe nur verfügbare Dateien ins Schreibfenster. Ordner kannst du vorher als ZIP-Datei packen.";

/// Explorer supplies full paths. Validate the entire drop before changing the draft.
/// Run filesystem checks on the command worker, not inside Windows' drag callback.
pub(crate) fn dropped_files(args: &Value) -> Result<Vec<String>> {
    let paths = args["paths"].as_array().context(FILES_ONLY)?;
    ensure!(!paths.is_empty(), FILES_ONLY);
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    for path in paths {
        let text = path.as_str().context(FILES_ONLY)?;
        if !seen.insert(text) {
            continue;
        }
        let path = Path::new(text);
        ensure!(path.is_absolute(), FILES_ONLY);
        let info = path.metadata().ok().context(FILES_ONLY)?;
        ensure!(info.is_file(), FILES_ONLY);
        files.push(text.to_owned());
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_ignores_duplicates_lookalikes_and_mixed_senders() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = crate::store::Store::open(root.path())?;
        let db = store.db()?;
        db.execute_batch(
            "INSERT INTO accounts(id,email) VALUES(91,'a@example.test'),(92,'b@example.test');
             INSERT INTO folders(id,name,kind,account_id) VALUES(91,'Sent','sent',91),(92,'Sent','sent',92);"
        )?;
        let form = json!({"to":"Test <Person@example.test>", "account_id":91});
        let add = |account: i64, to: &str, id: &str| {
            db.execute(
                "INSERT INTO messages(account_id,folder_id,sender,recipient,message_id,source_key)
             SELECT id,id,email,?1,?2,hex(randomblob(16)) FROM accounts WHERE id=?3",
                params![to, id, account],
            )
        };
        add(92, "person@example.test", "a")?;
        add(92, "person@example.test", "b")?;
        add(92, "person@example.test", "b")?;
        add(92, "otherperson@example.test", "c")?;
        assert_eq!(usual_sender(&db, &form)?, None);
        add(92, "Person <person@example.test>", "d")?;
        assert_eq!(usual_sender(&db, &form)?, Some(92));
        let mut changed = form.clone();
        changed["account_id"] = 92.into();
        assert_eq!(usual_sender(&db, &changed)?, None);
        changed = form.clone();
        changed["bcc"] = "friend@example.test".into();
        assert_eq!(usual_sender(&db, &changed)?, None);
        add(91, "person@example.test", "e")?;
        assert_eq!(usual_sender(&db, &form)?, None);
        Ok(())
    }

    #[test]
    fn drop_accepts_real_files_once_and_rejects_mixed_batches() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("Über uns.txt");
        std::fs::write(&path, "Test")?;
        assert_eq!(
            dropped_files(&json!({"paths":[path,path]}))?,
            [path.to_string_lossy()]
        );
        std::fs::File::create(&path)?.set_len(48*1024*1024)?;
        assert_eq!(dropped_files(&json!({"paths":vec![&path;1025]}))?.len(),1);
        for bad in [root.path(), Path::new("relativ.txt"), Path::new("..")] {
            assert!(dropped_files(&json!({"paths":[path,bad]})).is_err());
        }
        Ok(())
    }
}
