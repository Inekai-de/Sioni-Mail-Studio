use crate::store::{self, n, s};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub(crate) fn validate_label(name: &str, color: &str) -> Result<()> {
    ensure!(!name.is_empty() && name.chars().count() <= 48 && !name.chars().any(char::is_control), "Bitte einen Namen mit 1 bis 48 Zeichen eingeben.");
    ensure!(color.len() == 7 && color.starts_with('#') && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit), "Ungültige Favoritenfarbe.");
    Ok(())
}

pub fn change_label(db: &mut Connection, request: &Value) -> Result<Value> {
    let tx = db.transaction()?;
    let id = n(request, "id");
    if s(request, "op") == "remove" {
        ensure!(tx.execute("DELETE FROM favorite_labels WHERE id=?", [id])? == 1, "Diese Favoritenfarbe existiert nicht mehr.");
        tx.commit()?;
        return Ok(Value::Null);
    }
    ensure!(matches!(s(request,"op"),"save"), "Unbekannte Favoritenaktion.");
    let name = s(request, "name").trim();
    let color = s(request, "color");
    validate_label(name, color)?;
    ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM favorite_labels WHERE name=? COLLATE SIONI_NAME AND id<>?)", params![name,id], |r|r.get::<_,bool>(0))?, "Diesen Namen gibt es bereits.");
    let label = if id == 0 {
        ensure!(tx.query_row("SELECT count(*) FROM favorite_labels", [], |r|r.get::<_,i64>(0))? < 128, "Es können bis zu 128 Favoritenfarben angelegt werden.");
        tx.execute("INSERT INTO favorite_labels(name,color) VALUES(?,?)",params![name,color])?;
        tx.last_insert_rowid()
    } else {
        ensure!(tx.execute("UPDATE favorite_labels SET name=?,color=? WHERE id=?", params![name,color,id])? == 1, "Diese Favoritenfarbe existiert nicht mehr.");
        id
    };
    if let Some(ids) = request["ids"].as_array() {
        for value in ids {
            let message = value.as_i64().ok_or_else(|| anyhow::anyhow!("Ungültige Nachricht."))?;
            store::action(&tx, message, "favorite", &json!(label))?;
        }
    }
    tx.commit()?;
    Ok(json!(label))
}

pub fn migrate_sender_colors(db:&Connection) -> Result<()> {
    if store::on(&store::setting(db,"sender_favorites_migrated",json!(false))?) {return Ok(());}
    // 0.1.20 has no assignment timestamps. Carry over unambiguous choices only.
    let saved=store::rows(db,"SELECT m.sender_key,min(v.label_id) AS label FROM mail_sender_keys m
        LEFT JOIN message_favorites v ON v.message_id=m.id WHERE m.starred<>0 GROUP BY m.sender_key
        HAVING count(DISTINCT v.label_id)<=1",[])?;
    for row in saved {
        let sender=s(&row,"sender_key");
        if store::valid_email(sender) {
            db.execute("INSERT OR IGNORE INTO sender_favorites(sender,label_id) VALUES(?,?)",params![sender,row["label"].as_i64()])?;
        }
    }
    store::set(db,"sender_favorites_migrated",&json!(true))
}
pub fn apply(db: &Connection, id: i64, choice: i64) -> Result<()> {
    if choice > 0 {
        ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM favorite_labels WHERE id=?)", [choice], |r|r.get::<_,bool>(0))?, "Diese Favoritenfarbe existiert nicht mehr.");
    }
    let sender:String=db.query_row("SELECT sender_key FROM mail_sender_keys WHERE id=?",[id],|r|r.get(0))?;
    if store::valid_email(&sender) {
        if choice<0 {
            db.execute("DELETE FROM sender_favorites WHERE sender=?",[&sender])?;
        } else {
            db.execute("INSERT INTO sender_favorites(sender,label_id) VALUES(?,?) ON CONFLICT(sender)
                DO UPDATE SET label_id=excluded.label_id WHERE label_id IS NOT excluded.label_id",
                params![sender,(choice>0).then_some(choice)])?;
        }
        // Drop superseded individual colours, including conflicting choices in old profiles.
        db.execute("DELETE FROM message_favorites WHERE message_id IN
            (SELECT v.message_id FROM message_favorites v JOIN mail_sender_keys m ON m.id=v.message_id WHERE m.sender_key=?)",[&sender])?;
    } else {
        if choice >= 0 {
            db.execute("INSERT OR IGNORE INTO local_favorites135(message_id) VALUES(?)",[id])?;
        } else {
            db.execute("DELETE FROM local_favorites135 WHERE message_id=?",[id])?;
        }
        if choice > 0 {
        db.execute("INSERT INTO message_favorites(message_id,label_id) VALUES(?,?) ON CONFLICT(message_id) DO UPDATE SET label_id=excluded.label_id",params![id,choice])?;
    } else {
        db.execute("DELETE FROM message_favorites WHERE message_id=?", [id])?;
    }
    }
    Ok(())
}

pub fn copy(db: &Connection, old: i64, new: i64) -> Result<()> {
    for table in ["legacy_color_stars135","local_favorites135"] {
        db.execute(&format!("INSERT OR IGNORE INTO {table}(message_id) SELECT ? FROM {table} WHERE message_id=?"),params![new,old])?;
    }
    db.execute("INSERT OR REPLACE INTO message_favorites(message_id,label_id) SELECT ?,label_id FROM message_favorites WHERE message_id=?",params![new,old])?;
    Ok(())
}
