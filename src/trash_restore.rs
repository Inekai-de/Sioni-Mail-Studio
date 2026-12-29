use crate::{move_rules, store};
use anyhow::{ensure, Result};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

struct Mail {
    id: i64,
    owner: Option<i64>,
    revision: i64,
    origin: Option<i64>,
}

fn candidates(db: &Connection, ids: &[i64]) -> Result<Vec<Mail>> {
    let mut query = db.prepare(
        "WITH picked AS (
            SELECT m.id,m.account_id,m.filing_revision,
                CASE WHEN o.message IS NOT NULL THEN o.source ELSE (
                    SELECT e.source FROM filing_entries e
                    WHERE e.message=m.id AND e.target=m.folder_id AND e.revision=m.filing_revision LIMIT 1
                ) END AS origin
            FROM messages m JOIN folders current ON current.id=m.folder_id
            LEFT JOIN mail_trash_origins o ON o.message=m.id
            WHERE m.id IN (SELECT value FROM json_each(?))
              AND (current.kind='trash' OR current.trash_root IS NOT NULL)
              AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
        )
        SELECT p.id,p.account_id,p.filing_revision,f.id FROM picked p
        LEFT JOIN import_folder_merges merged ON merged.source=p.origin
        LEFT JOIN folders f ON f.id=coalesce(merged.target,p.origin) AND f.account_id IS p.account_id
            AND f.kind NOT IN ('trash','outbox') AND f.trash_root IS NULL
            AND NOT EXISTS(SELECT 1 FROM hidden_outlook_folders hidden WHERE hidden.folder=f.id)
        ORDER BY p.id"
    )?;
    let result = query.query_map([serde_json::to_string(ids)?], |row| Ok(Mail {
        id: row.get(0)?, owner: row.get(1)?, revision: row.get(2)?, origin: row.get(3)?,
    }))?.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(result)
}

pub(crate) fn inbox(db: &Connection, owner: Option<i64>) -> Result<i64> {
    let visible = "SELECT f.id FROM folders f JOIN inbox_folders i ON i.id=f.id
        WHERE f.account_id IS ? AND f.kind='inbox' ORDER BY coalesce(f.remote_name,'')='',f.id LIMIT 1";
    if let Some(id) = db.query_row(visible, [owner], |r| r.get(0)).optional()? {
        return Ok(id);
    }
    store::folder(db, owner, "Posteingang", "inbox", None)?;
    Ok(db.query_row(visible, [owner], |r| r.get(0))?)
}

pub fn restore(db: &mut Connection, args: &Value) -> Result<Value> {
    let ids: Vec<i64> = serde_json::from_value(args["ids"].clone())?;
    let count = ids.iter().collect::<HashSet<_>>().len();
    ensure!(count > 0, "Bitte mindestens eine Mail auswählen.");
    let reviewed: Option<Vec<(i64,i64,Option<i64>)>> = serde_json::from_value(args["reviewed"].clone())?;
    let reviewed = reviewed.map(|items| items.into_iter()
        .map(|(id, revision, folder)| (id, (revision, folder))).collect::<HashMap<_,_>>());
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut mails = candidates(&tx, &ids)?;
    if let Some(previous) = &reviewed {
        // A second deletion of the same mail is a separate user action.
        mails.retain(|m| previous.get(&m.id).is_some_and(|(rev,_)| *rev == m.revision));
    }
    let unknown = mails.iter().filter(|m| m.origin.is_none()).count();
    let needs_confirmation = mails.iter().any(|m| m.origin.is_none() &&
        !reviewed.as_ref().is_some_and(|r| r.get(&m.id) == Some(&(m.revision, None))));
    if needs_confirmation {
        let snapshot: Vec<_> = mails.iter().map(|m| (m.id,m.revision,m.origin)).collect();
        return Ok(json!({"needsConfirmation":true,"fallback":unknown,"reviewed":snapshot}));
    }
    let mut inboxes = HashMap::new();
    let mut destinations = Vec::with_capacity(mails.len());
    for mail in mails {
        let target = match mail.origin {
            Some(id) => id,
            None => match inboxes.entry(mail.owner) {
                std::collections::hash_map::Entry::Occupied(e) => *e.get(),
                std::collections::hash_map::Entry::Vacant(e) => *e.insert(inbox(&tx,mail.owner)?),
            },
        };
        destinations.push((mail.id,target));
    }
    let mut result = move_rules::restore_folders(&tx,&destinations)?;
    result["skipped"] = (count-destinations.len()).into();
    result["fallback"] = unknown.into();
    tx.commit()?;
    Ok(result)
}

#[cfg(test)]
mod tests;
