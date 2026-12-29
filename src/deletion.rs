use crate::{mime, store::{self, Store}};
use anyhow::{ensure, Context, Result};
use rusqlite::{params_from_iter, types::Value as Sql, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeSet;

// A folder confirmation freezes the IDs. Recheck their folder and owner in the write transaction.
fn candidates(db: &Connection, a: &Value, applying: bool) -> Result<Vec<i64>> {
    let op = a["op"].as_str().context("Löschaktion fehlt.")?;
    let source = a["source"].as_str().context("Nachrichtenauswahl fehlt.")?;
    ensure!(matches!(op, "trash" | "purge") && matches!(source, "folder" | "selected"), "Unbekannte Löschaktion.");
    let owner = a["owner"].as_i64().context("Postfach fehlt.")?;
    let folder = a["folder"].as_i64().context("Ordner fehlt.")?;
    ensure!(owner >= -1 && folder >= 0, "Ungültiger Ordnerbereich.");
    let mut terms = vec!["NOT EXISTS (SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)"];
    let mut args = Vec::<Sql>::new();
    if owner >= 0 {
        terms.push("coalesce(m.account_id,0)=?");
        args.push(owner.into());
    }
    if folder > 0 {
        terms.push("m.folder_id=?");
        args.push(folder.into());
    }
    if op == "purge" {
        terms.push("(f.kind='trash' OR f.trash_root IS NOT NULL)");
    } else {
        terms.push("f.kind<>'trash' AND f.trash_root IS NULL");
        if source == "folder" { terms.push("f.kind='junk'"); }
    }
    if source == "selected" || applying {
        let ids = a["ids"].as_array().context("Bestätigte Nachrichtenauswahl fehlt.")?;
        ensure!(ids.iter().all(|v| v.as_i64().is_some_and(|id| id > 0)), "Ungültige Nachrichtenauswahl.");
        terms.push("m.id IN (SELECT value FROM json_each(?))");
        args.push(serde_json::to_string(ids)?.into());
    }
    let sql = format!("SELECT m.id FROM messages m JOIN folders f ON f.id=m.folder_id WHERE {} ORDER BY m.id", terms.join(" AND "));
    let mut stmt = db.prepare(&sql)?;
    let ids = stmt.query_map(params_from_iter(args), |row| row.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

pub fn plan(db: &Connection, a: &Value) -> Result<Value> {
    let ids = candidates(db, a, false)?;
    Ok(json!({"count":ids.len(), "ids":ids}))
}

pub fn clean_on_exit(store: &Store, options: &crate::desktop_settings::Options) -> Result<()> {
    use crate::desktop_settings::SpamCleanup;
    if !options.cleanup_on_exit() { return Ok(()); }
    let mut db = store.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let all_spam = options.spam_cleanup == SpamCleanup::All;
    let selected = if options.spam_cleanup == SpamCleanup::Selected { &options.spam_folder_ids[..] } else { &[] };
    // Folder IDs never get reused. Check their current role as well, in case a folder was reclassified.
    let messages = store::rows(&tx, "SELECT m.id,m.account_id,m.folder_id,m.remote_folder_id,m.uid,m.uidvalidity
        FROM folders f JOIN messages m ON m.folder_id=f.id
        WHERE ((?1 AND (f.kind='trash' OR f.trash_root IS NOT NULL))
            OR (f.kind='junk' AND f.trash_root IS NULL AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
                AND (?2 OR f.id IN (SELECT value FROM json_each(?3)))))
          AND NOT EXISTS (SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",
        rusqlite::params![options.empty_trash_on_exit, all_spam, serde_json::to_string(selected)?])?;
    let mut files = BTreeSet::new();
    for message in messages {
        files.extend(mime::file_references(&tx, store::n(&message, "id"))?);
        store::purge_message(&tx, &message)?;
    }
    tx.commit()?;
    if !files.is_empty() { mime::remove_unreferenced(store, &db, &files.into_iter().collect::<Vec<_>>())?; }
    Ok(())
}

pub fn apply(store: &Store, db: &mut Connection, a: &Value) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids = candidates(&tx, a, true)?;
    let mut files = BTreeSet::new();
    let op = a["op"].as_str().unwrap_or_default();
    if op == "trash" {
        let mut result = crate::move_rules::trash(&tx, &ids)?;
        result["count"] = result["ids"].as_array().map_or(0, Vec::len).into();
        tx.commit()?;
        return Ok(result);
    }
    for &id in &ids {
        files.extend(mime::file_references(&tx, id)?);
        store::action(&tx, id, op, &Value::Null)?;
    }
    let queued: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE message_id IN (SELECT value FROM json_each(?)))", [serde_json::to_string(&ids)?], |r|r.get(0))?;
    tx.commit()?;
    let files = files.into_iter().collect::<Vec<_>>();
    let cleanup = if files.is_empty() { None } else { mime::remove_unreferenced(store, db, &files).err().map(|e|e.to_string()) };
    Ok(json!({"count":ids.len(),"ids":ids,"queued":queued,"cleanup":cleanup}))
}
