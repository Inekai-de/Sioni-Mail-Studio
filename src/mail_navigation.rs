// Profile-local histories. Never store message contents or titles as history.
use crate::store::{n, rows, s};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};

const LIMIT: i64 = 12;

pub fn run(db: &mut Connection, cmd: &str, a: &Value) -> Result<Value> {
    if cmd == "navigationHistory" {
        // Resolve current subjects and folders on each open. Imported trash
        // subfolders may have no trash_root, as in the main search view.
        let mail = rows(
            db,
            "SELECT m.id,m.folder_id,m.subject,m.sender,m.sender_name,f.account_id
             FROM recent_mail r JOIN messages m ON m.id=r.message_id JOIN folders f ON f.id=m.folder_id
             WHERE f.kind NOT IN ('trash','outbox','drafts') AND f.trash_root IS NULL
             AND NOT EXISTS (SELECT 1 FROM folders bin WHERE bin.kind='trash'
                AND bin.account_id IS f.account_id AND (instr(lower(f.name),lower(bin.name)||'/')=1 OR
                  (bin.remote_name IS NOT NULL AND bin.remote_name<>'' AND
                    instr(f.remote_name,bin.remote_name||coalesce(nullif(bin.delimiter,''),'/'))=1)))
             ORDER BY r.rowid DESC LIMIT ?",
            [LIMIT],
        )?;
        let searches = db
            .prepare("SELECT criteria FROM recent_search ORDER BY rowid DESC LIMIT ?")?
            .query_map([LIMIT], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .filter_map(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(Value::is_object)
            .collect::<Vec<_>>();
        return Ok(json!({"mail":mail,"searches":searches}));
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match cmd {
        "rememberMail" => {
            tx.execute(
                "INSERT OR REPLACE INTO recent_mail(message_id)
                 SELECT m.id FROM messages m JOIN folders f ON f.id=m.folder_id
                 WHERE m.id=? AND f.kind NOT IN ('trash','drafts','outbox') AND f.trash_root IS NULL",
                [n(a, "id")],
            )?;
            tx.execute(
                "DELETE FROM recent_mail WHERE rowid NOT IN
                 (SELECT rowid FROM recent_mail ORDER BY rowid DESC LIMIT ?)",
                [LIMIT],
            )?;
        }
        "rememberSearch" => {
            let item = &a["criteria"];
            let encoded = item.to_string();
            ensure!(
                encoded.len() <= 16384
                    && matches!(s(item, "scope"), "mail" | "all" | "pdf" | "files")
                    && (!s(item, "query").trim().is_empty()
                        || item["filters"].as_object().is_some_and(|f| !f.is_empty())),
                "Ungültige Suche."
            );
            tx.execute(
                "INSERT OR REPLACE INTO recent_search(criteria) VALUES(?)",
                params![encoded],
            )?;
            tx.execute(
                "DELETE FROM recent_search WHERE rowid NOT IN
                 (SELECT rowid FROM recent_search ORDER BY rowid DESC LIMIT ?)",
                [LIMIT],
            )?;
        }
        "clearHistory" if s(a, "kind") == "mail" => {
            tx.execute("DELETE FROM recent_mail", [])?;
        }
        "clearHistory" if s(a, "kind") == "searches" => {
            tx.execute("DELETE FROM recent_search", [])?;
        }
        _ => anyhow::bail!("Ungültiger Verlauf."),
    }
    tx.commit()?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store;

    #[test]
    fn exact_domain_and_focus_do_not_change_mail_or_lose_the_next_page() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = store::Store::open(dir.path())?;
        let db = profile.db()?;
        let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
        let trash = store::folder(&db, None, "Papierkorb", "trash", None)?;
        let mut ids = Vec::new();
        for (folder, sender) in [
            (inbox, "team@example.org"),
            (inbox, "Team <OTHER@Example.ORG>"),
            (inbox, "team@test.example.org"),
            (inbox, "team@example.org.example"),
            (inbox, "example.org <team@other.org>"),
            (trash, "team@example.org"),
        ] {
            db.execute(
                "INSERT INTO messages(folder_id,sender,source_key) VALUES(?,?,?)",
                params![folder, sender, format!("domain-{}", ids.len())],
            )?;
            ids.push(db.last_insert_rowid());
        }
        let query = json!({"kind":"all","sender_domain":"example.org"});
        let matches = store::list(&db, &query)?;
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0]["id"], ids[1]);
        assert_eq!(matches[1]["id"], ids[0]);
        let mut focused = json!({"folder":inbox,"focus_id":ids[0],"limit":2});
        let first = store::list(&db, &focused)?;
        assert_eq!(first[0]["id"], ids[0]);
        assert_eq!(first[0]["pinned"], 0);
        assert_eq!(first[0]["unread"], 1);
        assert_eq!(first[1]["id"], ids[4]);
        focused["offset"] = 2.into();
        let second = store::list(&db, &focused)?;
        assert_eq!(second[0]["id"], ids[3]);
        assert_eq!(second[1]["id"], ids[2]);
        let normal = store::list(&db, &json!({"folder":inbox}))?;
        assert_eq!(normal[0]["id"], ids[4]);
        Ok(())
    }

    #[test]
    fn recent_history_is_profile_local_bounded_deduplicated_and_clearable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = store::Store::open(dir.path())?;
        let mut db = profile.db()?;
        let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
        let trash = store::folder(&db, None, "Papierkorb", "trash", None)?;
        let mut last = 0;
        for index in 0..15 {
            db.execute(
                "INSERT INTO messages(folder_id,source_key) VALUES(?,?)",
                params![inbox, format!("m-{index}")],
            )?;
            last = db.last_insert_rowid();
            run(&mut db, "rememberMail", &json!({"id":last}))?;
            run(
                &mut db,
                "rememberSearch",
                &json!({"criteria":{"scope":"mail","query":format!("Äpfel {index}")}}),
            )?;
        }
        run(&mut db, "rememberMail", &json!({"id":last - 1}))?;
        run(
            &mut db,
            "rememberSearch",
            &json!({"criteria":{"scope":"mail","query":"Äpfel 8"}}),
        )?;
        let history = run(&mut db, "navigationHistory", &Value::Null)?;
        assert_eq!(history["mail"].as_array().unwrap().len(), LIMIT as usize);
        assert_eq!(history["mail"][0]["id"], last - 1);
        assert_eq!(history["mail"][1]["id"], last);
        assert_eq!(
            history["searches"].as_array().unwrap().len(),
            LIMIT as usize
        );
        assert_eq!(history["searches"][0]["query"], "Äpfel 8");
        db.execute(
            "UPDATE messages SET folder_id=? WHERE id=?",
            params![trash, last],
        )?;
        db.execute("DELETE FROM messages WHERE id=?", [last - 1])?;
        run(&mut db, "clearHistory", &json!({"kind":"searches"}))?;
        let after = run(&mut db, "navigationHistory", &Value::Null)?;
        assert_eq!(after["mail"].as_array().unwrap().len(), LIMIT as usize - 2);
        assert_eq!(after["searches"], json!([]));
        let other_dir = tempfile::tempdir()?;
        let other = store::Store::open(other_dir.path())?;
        let empty = json!({"mail":[],"searches":[]});
        assert_eq!(
            run(&mut other.db()?, "navigationHistory", &Value::Null)?,
            empty
        );
        run(&mut db, "clearHistory", &json!({"kind":"mail"}))?;
        assert_eq!(run(&mut db, "navigationHistory", &Value::Null)?, empty);
        Ok(())
    }
}
