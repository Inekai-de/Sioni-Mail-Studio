use crate::store::one;
use anyhow::{bail, ensure, Result};
use rusqlite::{params, Connection};
use serde_json::Value;

pub fn attention(db: &Connection, id: i64, op: &str, value: &Value) -> Result<()> {
    match op {
        "pin" => {
            db.execute("INSERT INTO mail_attention(message_id,pinned) VALUES(?,?) ON CONFLICT(message_id) DO UPDATE SET pinned=excluded.pinned",params![id,value.as_bool().unwrap_or(false)])?;
        }
        "snooze" => {
            let wake = value.as_i64().unwrap_or(0);
            let now = chrono::Utc::now().timestamp();
            ensure!(
                wake == 0 || (wake > now && wake <= now + 86400 * 3653),
                "Bitte einen zukünftigen Zeitpunkt wählen."
            );
            if wake > 0 {
                let eligible=db.query_row("SELECT EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND f.trash_root IS NULL AND f.kind IN ('inbox','archive','custom'))",[id],|r|r.get::<_,bool>(0))?;
                ensure!(
                    eligible,
                    "Zurückstellen ist im Posteingang, Archiv und in eigenen Ordnern möglich."
                );
            }
            db.execute("INSERT INTO mail_attention(message_id,wake) VALUES(?,?) ON CONFLICT(message_id) DO UPDATE SET wake=excluded.wake",params![id,wake])?;
        }
        _ => bail!("Unbekannte Aktion."),
    }
    db.execute(
        "DELETE FROM mail_attention WHERE message_id=? AND pinned=0 AND wake=0",
        [id],
    )?;
    Ok(())
}

mod contact_lists;
pub use contact_lists::{lists, save_list, delete_list, list_tools, normalize as list_email};

pub fn attachments(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    crate::pdf_search::find(db,a,true,100)
}
pub fn marks(db: &Connection, id: i64) -> Result<Value> {
    one(db,"SELECT m.id,coalesce(x.pinned,0) AS pinned,coalesce(x.wake,0) AS wake FROM messages m LEFT JOIN mail_attention x ON x.message_id=m.id WHERE m.id=?",[id])
}
