use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;

pub fn body(db: &Connection, id: i64) -> Result<String> {
    Ok(db.query_row("SELECT body FROM message_notes WHERE message=?", [id], |r| r.get(0))
        .optional()?.unwrap_or_default())
}

pub fn snippet(db: &Connection, id: i64) -> Result<String> {
    Ok(db.query_row("SELECT substr(body,1,160) FROM message_notes WHERE message=?", [id], |r| r.get(0))
        .optional()?.unwrap_or_default())
}

pub fn save(db: &mut Connection, id: i64, before: &str, next: &str) -> Result<()> {
    let next = next.trim();
    ensure!(next.chars().count() <= 16_000, "Die Notiz darf bis zu 16.000 Zeichen enthalten.");
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)", [id], |r| r.get(0))?;
    ensure!(exists,"Diese Nachricht existiert nicht mehr.");
    let current = body(&tx,id)?;
    if current != next {
        ensure!(current == before, "Die Notiz wurde in einem anderen Fenster geändert. Öffne sie erneut.");
        if next.is_empty() {
            tx.execute("DELETE FROM message_notes WHERE message=?", [id])?;
        } else {
            tx.execute("INSERT INTO message_notes(message,body,updated) VALUES(?1,?2,unixepoch())
                ON CONFLICT(message) DO UPDATE SET body=excluded.body,updated=excluded.updated",params![id,next])?;
        }
    }
    tx.commit()?;
    Ok(())
}

pub fn move_draft(db: &Connection, old: i64, new: i64) -> Result<()> {
    db.execute("UPDATE message_notes SET message=?1 WHERE message=?2 AND EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=?2 AND f.kind='drafts')", [new, old])?;
    Ok(())
}

pub fn list(db: &Connection, query: &str, offset: i64, limit: i64) -> Result<Vec<Value>> {
    let query = query.trim();
    ensure!(query.chars().count() <= 256, "Der Suchbegriff ist zu lang.");
    crate::store::rows(db, "SELECT n.message AS id,m.subject AS title,
        substr(n.body,1,160) AS hint, f.name AS folder, coalesce(a.email,'') AS account
        FROM message_notes n JOIN messages m ON m.id=n.message JOIN folders f ON f.id=m.folder_id
        LEFT JOIN accounts a ON a.id=m.account_id
        WHERE ?1='' OR instr(sioni_search_fold(n.body||' '||m.subject||' '||m.sender),sioni_search_fold(?1))>0
        ORDER BY n.updated DESC,n.message DESC LIMIT ?2 OFFSET ?3",params![query,limit,offset.max(0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{mime,store::{self, Store}};
    use std::sync::atomic::AtomicBool;

    #[test]
    fn notes_follow_mail_survive_restart_and_stay_out_of_the_export() -> Result<()> {
        let directory=tempfile::tempdir()?;
        let profile=Store::open(directory.path())?;
        let mut db=profile.db()?;
        let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
        let archive=store::folder(&db,None,"Archiv","archive",None)?;
        let raw=b"From: office@example.test\r\nSubject: Einladung\r\n\r\nBring the form.";
        let id=mime::store_raw(&profile,&db,raw,inbox,None,None,None)?;
        let secret="Rücksprache ausschließlich intern";
        save(&mut db,id,"",secret)?;
        assert!(save(&mut db,id,"","Veraltete Änderung").is_err());
        save(&mut db,id,"",secret)?; // Idempotent retry of the first write.
        db.execute("UPDATE messages SET folder_id=? WHERE id=?",[archive,id])?;
        drop(db);drop(profile);
        let profile=Store::open(directory.path())?;
        let mut db=profile.db()?;
        assert_eq!(body(&db,id)?,secret);
        assert_eq!(list(&db,"rücksprache",0,9)?[0]["folder"],"Archiv");
        assert!(list(&db,"rücksprache",1,9)?.is_empty());
        let target=directory.path().join("export.mbox");
        let result=crate::transfer::export(&profile,"mbox",&[id],&target,&AtomicBool::new(false),&|_|{})?;
        assert_eq!(result["count"],1);
        let exported=std::fs::read_to_string(target)?;
        assert!(exported.contains("Bring the form.") && !exported.contains(secret));
        save(&mut db,id,secret,"  ")?;
        assert!(list(&db,"",0,9)?.is_empty());
        save(&mut db,id,"","Wieder da")?;
        db.execute("DELETE FROM messages WHERE id=?",[id])?;
        assert!(list(&db,"",0,9)?.is_empty() && save(&mut db,id,"","X").is_err());
        Ok(())
    }
}
