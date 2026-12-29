use crate::store::{self, n, s};
use anyhow::{ensure, Result};
use rusqlite::Connection;
use serde_json::Value;

pub fn initialize(db: &Connection) -> Result<()> {
    for a in store::rows(db, "SELECT id FROM accounts ORDER BY id", [])? {
        account(db, n(&a, "id"))?;
    }
    Ok(())
}
pub fn account(db: &Connection, owner: i64) -> Result<()> {
    for (name, kind) in store::FOLDERS {
        store::folder(db, Some(owner), name, kind, None)?;
    }
    if db.execute(
        "INSERT OR IGNORE INTO mailbox_navigation(account_id) VALUES(?)",
        [owner],
    )? == 1
    {
        let inbox: i64 = db.query_row("SELECT id FROM folders WHERE account_id=? AND kind='inbox' ORDER BY remote_name IS NULL,id LIMIT 1", [owner], |r| r.get(0))?;
        db.execute("INSERT OR IGNORE INTO folder_favorites(folder_id,position) VALUES(?,coalesce((SELECT max(position)+1 FROM folder_favorites),0))",[inbox])?;
    }
    Ok(())
}
pub fn favorite(db: &Connection, a: &Value) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let id = n(a, "id");
    let folder = store::one(&tx, "SELECT * FROM folders WHERE id=?", [id])?;
    if let Some(wire)=a["sharedWire"].as_str() {
        ensure!(!wire.is_empty() && folder["account_id"]==a["account"] && s(&folder,"remote_name")==wire
            && tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=? AND protocol='imap'
                AND enabled<>0) AND NOT EXISTS(SELECT 1 FROM folder_jobs WHERE folder_id=?)",
                rusqlite::params![n(a,"account"),id],|r|r.get::<_,bool>(0))?,
            "Der freigegebene Ordner ist nicht mehr verfügbar.");
    }
    match s(a, "op") {
        "add" => {
            ensure!(
                folder["trash_root"].is_null(),
                "Ein gelöschter Ordner kann nicht zu den Favoriten hinzugefügt werden."
            );
            tx.execute("INSERT OR IGNORE INTO folder_favorites(folder_id,position) VALUES(?,coalesce((SELECT max(position)+1 FROM folder_favorites),0))",[id])?;
        }
        "remove" => {
            tx.execute("DELETE FROM folder_favorites WHERE folder_id=?", [id])?;
            crate::sidebar_order::forget_folder(&tx, id)?;
        }
        "up" | "down" => crate::sidebar_order::step_folder(&tx, id, s(a, "op") == "up")?,
        _ => anyhow::bail!("Unbekannte Favoritenaktion."),
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use serde_json::json;
    #[test]
    fn mailbox_trees_favorites_and_local_queries_survive_restart() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let db = store.db()?;
        db.execute(
            "INSERT INTO accounts(id,email) VALUES(1,'eins@example.test'),(2,'zwei@example.test')",
            [],
        )?;
        initialize(&db)?;
        assert_eq!(
            store::rows(
                &db,
                "SELECT * FROM folders WHERE account_id IS NOT NULL",
                []
            )?
            .len(),
            12
        );
        let one = store::folder(&db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
        let two = store::folder(&db, Some(2), "Posteingang", "inbox", Some("INBOX"))?;
        let local = store::folder(&db, None, "Posteingang", "inbox", None)?;
        for (folder, owner) in [(one, Some(1)), (two, Some(2)), (local, None)] {
            crate::mime::store_raw(
                &store,
                &db,
                format!("From: a@example.test\r\nSubject: Konto {folder}\r\n\r\nMail").as_bytes(),
                folder,
                owner,
                None,
                None,
            )?;
        }
        assert_eq!(
            store::list(&db, &json!({"kind":"inbox","account":1,"folder":one}))?.len(),
            1
        );
        assert!(store::list(&db, &json!({"kind":"inbox","account":1,"folder":two}))?.is_empty());
        assert_eq!(
            store::list(&db, &json!({"kind":"inbox","local_only":true}))?.len(),
            1
        );
        assert_eq!(store::list(&db, &json!({"kind":"inbox"}))?.len(), 3);
        favorite(&db, &json!({"id":one,"op":"remove"}))?;
        favorite(&db, &json!({"id":local,"op":"add"}))?;
        favorite(&db, &json!({"id":local,"op":"up"}))?;
        let reopen = Store::open(dir.path())?;
        let db = reopen.db()?;
        let favorites = store::rows(
            &db,
            "SELECT folder_id FROM folder_favorites ORDER BY position,folder_id",
            [],
        )?;
        assert_eq!(
            favorites
                .iter()
                .map(|r| n(r, "folder_id"))
                .collect::<Vec<_>>(),
            vec![local, two]
        );
        assert_eq!(
            store::rows(
                &db,
                "SELECT * FROM folders WHERE account_id IS NOT NULL",
                []
            )?
            .len(),
            12
        );
        db.execute("DELETE FROM accounts WHERE id=2", [])?;
        assert_eq!(
            store::rows(&db, "SELECT * FROM folder_favorites", [])?.len(),
            1
        );
        Ok(())
    }
}
