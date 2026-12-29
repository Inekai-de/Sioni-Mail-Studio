// Inbox-only archiving. A thread token survives a merge of thread components.
// No subject matching and no deletion, including on rule removal.
use crate::store::{self, n, one, rows, s};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

fn rule_for(db: &Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    let source=one(db,"SELECT COALESCE(m.account_id,0) owner,m.sender_key,m.subject,
        coalesce(ac.email,'') AS mailbox,
        (SELECT x.token FROM thread_nodes x JOIN thread_members t ON x.thread_id=t.thread_id
         WHERE t.message_id=m.id AND x.owner=coalesce(m.account_id,0) ORDER BY x.id LIMIT 1) token
        FROM mail_sender_keys m JOIN folders f ON m.folder_id=f.id LEFT JOIN accounts ac ON ac.id=m.account_id
        WHERE m.id=? AND f.kind IN ('inbox','archive','custom','sent') AND f.trash_root IS NULL
          AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)",[id])
        .context("Bitte eine Nachricht im betreffenden Postfach auswählen.")?;
    let owner = n(&source, "owner");
    let mode = s(a, "mode");
    let thread = mode == "thread";
    ensure!(
        matches!(mode, "thread" | "latest" | "age"),
        "Unbekannte Aufräumaktion."
    );
    let days = if mode == "age" { n(a, "days") } else { 0 };
    ensure!(
        mode != "age" || (1..=36500).contains(&days),
        "Bitte 1 bis 36500 Tage angeben."
    );
    let key = if thread {
        s(&source, "token")
    } else {
        s(&source, "sender_key")
    };
    if thread {
        ensure!(!key.is_empty(),"Diese Nachricht hat keine eindeutige Unterhaltungskennung. Prüfe, ob sie vollständig geladen wurde.");
    } else {
        ensure!(store::valid_email(key), "Keine eindeutige Absenderadresse.");
    }
    let exists:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM inbox_cleanup r WHERE r.owner=?1 AND
        ((?3 AND r.mode='thread' AND r.match_key IN (SELECT token FROM thread_nodes WHERE owner=?1 AND thread_id=(
             SELECT thread_id FROM thread_nodes WHERE owner=?1 AND token=?2)))
         OR (NOT ?3 AND r.mode<>'thread' AND r.match_key=?2)))", params![owner,key,thread],|r|r.get(0))?;
    ensure!(
        !exists,
        "Dafür gibt es bereits eine aktive Regel. Öffne „Aufräumregeln verwalten“."
    );
    let subject = s(&source, "subject").trim();
    let label = if thread {
        if subject.is_empty() {
            key
        } else {
            subject
        }
    } else {
        key
    };
    Ok(
        json!({"owner":owner,"mode":mode,"days":days,"match_key":key,"label":label,"mailbox":source["mailbox"]}),
    )
}

fn candidates(db: &Connection, rule: &Value) -> Result<Vec<Value>> {
    let mode = s(rule, "mode");
    let matcher = if mode == "thread" {
        "m.id IN (SELECT t.message_id FROM thread_members t JOIN thread_nodes x ON x.thread_id=t.thread_id
                  WHERE x.owner=?1 AND x.token=?2)"
    } else {
        "m.sender_key=?2"
    };
    // A manually restored mail is exempt from its old rule. Retain the newest
    // comparison row even if it is protected by a pin or an active reminder.
    let sql=format!("SELECT m.id,m.folder_id,m.filing_revision,m.subject,m.date,
        coalesce(unixepoch(m.date),unixepoch(m.created),0) stamp,
        (EXISTS(SELECT 1 FROM mail_attention a WHERE a.message_id=m.id AND (a.pinned=1 OR a.wake>unixepoch()))
          OR EXISTS(SELECT 1 FROM mail_followups p WHERE p.message_id=m.id AND p.done=0)
          OR EXISTS(SELECT 1 FROM inbox_cleanup_moves h WHERE h.rule=?3 AND h.message=m.id)
          OR m.body_state='blocked' OR m.rule_queue LIKE '[_%' AND m.rule_queue<>'[]') AS protected
        FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id
        WHERE f.kind='inbox' AND f.trash_root IS NULL AND f.id IN (SELECT id FROM inbox_folders)
        AND coalesce(m.account_id,0)=?1 AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id)
        AND {matcher} ORDER BY stamp DESC,m.id DESC");
    let mut list = rows(
        db,
        &sql,
        params![n(rule, "owner"), s(rule, "match_key"), n(rule, "id")],
    )?;
    if mode == "latest" && !list.is_empty() {
        list.remove(0);
    }
    let cutoff = chrono::Utc::now().timestamp() - 86400 * n(rule, "days");
    list.retain(|m| {
        n(m, "protected") == 0 && (mode != "age" || (n(m, "stamp") > 0 && n(m, "stamp") < cutoff))
    });
    Ok(list)
}

fn archive(db: &Connection, rule: &Value, list: &[Value], ids: &mut Vec<i64>) -> Result<()> {
    if list.is_empty() {
        return Ok(());
    }
    let owner = n(rule, "owner");
    let folder = store::folder(db, (owner > 0).then_some(owner), "Archiv", "archive", None)?;
    let target = crate::import_sync::logical_folder(db, folder)?;
    ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND coalesce(account_id,0)=? AND kind='archive' AND trash_root IS NULL)",params![target,owner],|r|r.get::<_,bool>(0))?,"Kein gültiger Archivordner im Postfach.");
    let mut receipt = db.prepare_cached(
        "INSERT INTO inbox_cleanup_moves(rule,message,source,target,revision)
        SELECT ?1,id,?2,folder_id,filing_revision FROM messages WHERE id=?3 AND folder_id=?4",
    )?;
    for m in list {
        let id = n(m, "id");
        store::action_with_read_origin(db, id, "move", &json!(target), "rule")?;
        ensure!(
            receipt.execute(params![n(rule, "id"), n(m, "folder_id"), id, target])? == 1,
            "Das Archiv hat sich geändert."
        );
        ids.push(id);
    }
    Ok(())
}

fn stop(db: &Connection, a: &Value, ids: &mut Vec<i64>) -> Result<usize> {
    let rid = n(a, "rule");
    let mut skipped = 0;
    if a["restore"] == true {
        let moves=rows(db,"SELECT h.message,h.source,m.folder_id=h.target AND m.filing_revision=h.revision AND
             f.kind='inbox' AND f.trash_root IS NULL AND f.account_id IS m.account_id AND
             NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) AS safe
            FROM inbox_cleanup_moves h JOIN messages m ON m.id=h.message LEFT JOIN folders f ON f.id=h.source
            WHERE h.rule=?",[rid])?;
        for m in moves {
            if n(&m, "safe") != 1 {
                skipped += 1;
                continue;
            }
            let id = n(&m, "message");
            store::action(db, id, "move", &m["source"])?;
            ids.push(id);
        }
    }
    ensure!(
        db.execute("DELETE FROM inbox_cleanup WHERE id=?", [rid])? == 1,
        "Diese Regel ist nicht mehr aktiv."
    );
    Ok(skipped)
}

fn active(db: &Connection) -> Result<bool> {
    Ok(
        db.query_row("SELECT EXISTS(SELECT 1 FROM inbox_cleanup)", [], |r| {
            r.get(0)
        })?,
    )
}

// Called after the normal incoming rules, inside the existing sync transaction.
pub(crate) fn incoming(db: &Connection, ids: &[i64]) -> Result<()> {
    if ids.is_empty() || !active(db)? {
        return Ok(());
    }
    let affected = rows(
        db,
        "SELECT r.* FROM inbox_cleanup r WHERE EXISTS(
        SELECT 1 FROM mail_sender_keys m WHERE m.id IN (SELECT value FROM json_each(?))
          AND coalesce(m.account_id,0)=r.owner AND
          ((r.mode<>'thread' AND r.match_key=m.sender_key) OR (r.mode='thread' AND EXISTS(
              SELECT 1 FROM thread_nodes x JOIN thread_members t ON x.thread_id=t.thread_id
              WHERE x.owner=r.owner AND x.token=r.match_key AND t.message_id=m.id))))
        ORDER BY r.mode='thread' DESC,r.id",
        [json!(ids).to_string()],
    )?;
    for rule in affected {
        archive(db, &rule, &candidates(db, &rule)?, &mut Vec::new())?;
    }
    Ok(())
}

pub fn command(db: &mut Connection, a: &Value) -> Result<Value> {
    let op = s(a, "op");
    if op == "list" {
        return Ok(rows(
            db,
            "SELECT r.id,r.label,r.mode,r.days,coalesce(ac.email,'') mailbox,
          (SELECT count(*) FROM inbox_cleanup_moves h WHERE h.rule=r.id) moved
          FROM inbox_cleanup r LEFT JOIN accounts ac ON ac.id=r.owner ORDER BY r.id DESC",
            [],
        )?
        .into());
    }
    if op == "tick" && !active(db)? {
        return Ok(json!({"ids":[],"queued":false}));
    }
    let tx = db.transaction_with_behavior(if op == "preview" {
        TransactionBehavior::Deferred
    } else {
        TransactionBehavior::Immediate
    })?;
    let mut ids = Vec::new();
    let mut skipped = 0;
    match op {
        "preview" | "apply" => {
            let mut rule = rule_for(&tx, a)?;
            let list = candidates(&tx, &rule)?;
            let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&(&rule, &list))?));
            if op == "preview" {
                return Ok(
                    json!({"count":list.len(),"sample":list.iter().take(8).collect::<Vec<_>>(),
                    "label":rule["label"],"mailbox":rule["mailbox"],"digest":digest}),
                );
            }
            ensure!(
                digest == s(a, "digest"),
                "Die Auswahl hat sich geändert. Bitte nochmals die Vorschau öffnen."
            );
            tx.execute(
                "INSERT INTO inbox_cleanup(owner,mode,match_key,label,days) VALUES(?,?,?,?,?)",
                params![
                    n(&rule, "owner"),
                    s(&rule, "mode"),
                    s(&rule, "match_key"),
                    s(&rule, "label"),
                    n(&rule, "days")
                ],
            )?;
            rule["id"] = tx.last_insert_rowid().into();
            archive(&tx, &rule, &list, &mut ids)?;
        }
        "tick" => {
            for rule in rows(
                &tx,
                "SELECT * FROM inbox_cleanup ORDER BY mode='thread' DESC,id",
                [],
            )? {
                archive(&tx, &rule, &candidates(&tx, &rule)?, &mut ids)?;
            }
        }
        "stop" => {
            skipped = stop(&tx, a, &mut ids)?;
        }
        _ => anyhow::bail!("Unbekannte Aufräumaktion."),
    }
    let queued = !ids.is_empty()
        && tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM remote_operations WHERE operation='move'
        AND message_id IN (SELECT value FROM json_each(?)))",
            [json!(ids).to_string()],
            |r| r.get::<_, bool>(0),
        )?;
    tx.commit()?;
    Ok(json!({"ids":ids,"queued":queued,"skipped":skipped}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{conversations, desktop_settings::Arrival, rules};
    fn setup() -> Result<(tempfile::TempDir, Connection)> {
        let dir = tempfile::tempdir()?;
        let db = store::Store::open(dir.path())?.db()?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'first@example.test'),(2,'other@example.test');")?;
        Ok((dir, db))
    }
    fn mail(
        db: &Connection,
        owner: i64,
        key: &str,
        parent: &str,
        sender: &str,
        age: i64,
    ) -> Result<i64> {
        let folder = store::folder(db, Some(owner), "Posteingang", "inbox", None)?;
        db.execute("INSERT INTO messages(account_id,folder_id,sender,message_id,subject,source_key,date,created)
          VALUES(?1,?2,?3,?4,'Gleicher Betreff',?5,datetime(unixepoch()-?6*86400,'unixepoch'),datetime('now'))",
          params![owner,folder,sender,key,format!("{owner}-{key}"),age])?;
        let mid = db.last_insert_rowid();
        conversations::index(
            db,
            mid,
            owner,
            &json!({"message_id":key,"in_reply_to":parent,"sender":sender}),
            true,
        )?;
        Ok(mid)
    }
    fn folder(db: &Connection, id: i64) -> Result<String> {
        Ok(db.query_row(
            "SELECT f.kind FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.id=?",
            [id],
            |r| r.get(0),
        )?)
    }
    fn activate(db: &mut Connection, mut args: Value) -> Result<Value> {
        args["op"] = json!("preview");
        let preview = command(db, &args)?;
        args["op"] = json!("apply");
        args["digest"] = preview["digest"].clone();
        command(db, &args)
    }
    #[test]
    fn ignore_follows_thread_merges_persists_is_scoped_and_can_restore() -> Result<()> {
        let (dir, mut db) = setup()?;
        let other = mail(&db, 1, "<earlier@t>", "", "a@example.test", 4)?;
        let first = mail(&db, 1, "<parent@t>", "", "a@example.test", 3)?;
        let other_box = mail(&db, 2, "<parent@t>", "", "a@example.test", 3)?;
        let reply = mail(&db, 1, "<reply@t>", "<parent@t>", "b@example.test", 2)?;
        let res = activate(&mut db, json!({"id":first,"mode":"thread"}))?;
        assert_eq!(res["ids"], json!([reply, first]));
        assert_eq!(folder(&db, other)?, "inbox");
        assert_eq!(folder(&db, other_box)?, "inbox");
        drop(db);
        let mut db = store::Store::open(dir.path())?.db()?;
        let next = mail(&db, 1, "<next@t>", "<reply@t>", "c@example.test", 1)?;
        conversations::index(
            &db,
            next,
            1,
            &json!({"message_id":"<next@t>","references":"<earlier@t> <reply@t>"}),
            true,
        )?;
        rules::incoming_batch(&db, &[next], false, &[next])?;
        assert_eq!(folder(&db, next)?, "archive");
        assert_eq!(Arrival::from_messages(&db, &[next])?.count, 0);
        assert!(activate(&mut db, json!({"id":next,"mode":"thread"})).is_err());
        let rid = command(&mut db, &json!({"op":"list"}))?[0]["id"].clone();
        store::action(&db, first, "trash", &Value::Null)?;
        let restored = command(&mut db, &json!({"op":"stop","rule":rid,"restore":true}))?;
        assert_eq!(restored["skipped"], 1);
        assert_eq!(folder(&db, next)?, "inbox");
        assert_eq!(folder(&db, first)?, "trash");
        let later = mail(&db, 1, "<later@t>", "<reply@t>", "other@example.test", 0)?;
        rules::incoming_batch(&db, &[later], false, &[later])?;
        assert_eq!(folder(&db, later)?, "inbox");
        assert_eq!(Arrival::from_messages(&db, &[later])?.count, 1);
        Ok(())
    }
    #[test]
    fn latest_revalidates_preview_and_ignores_other_mailboxes() -> Result<()> {
        let (_dir, mut db) = setup()?;
        let a = mail(&db, 1, "<a@t>", "", "News@EXAMPLE.test", 5)?;
        let b = mail(&db, 1, "<b@t>", "", "news@example.test", 2)?;
        let c = mail(&db, 2, "<c@t>", "", "news@example.test", 5)?;
        let d = mail(&db, 1, "<d@t>", "", "other@example.test", 4)?;
        let mut args = json!({"id":a,"mode":"latest","op":"preview"});
        let preview = command(&mut db, &args)?;
        assert_eq!(preview["count"], 1);
        assert_eq!(folder(&db, a)?, "inbox");
        let e = mail(&db, 1, "<e@t>", "", "news@example.test", 1)?;
        args["op"] = json!("apply");
        args["digest"] = preview["digest"].clone();
        assert!(command(&mut db, &args).is_err());
        assert_eq!(folder(&db, a)?, "inbox");
        let result = activate(&mut db, args)?;
        assert_eq!(result["ids"], json!([b, a]));
        let later = mail(&db, 1, "<later@t>", "", "news@example.test", 0)?;
        rules::incoming_batch(&db, &[later], false, &[later])?;
        for id in [c, d, later] {
            assert_eq!(folder(&db, id)?, "inbox");
        }
        assert_eq!(folder(&db, e)?, "archive");
        store::action(&db, e, "inbox", &Value::Null)?;
        assert_eq!(command(&mut db, &json!({"op":"tick"}))?["ids"], json!([]));
        assert_eq!(folder(&db, e)?, "inbox");
        db.execute("DELETE FROM accounts WHERE id=1", [])?;
        assert_eq!(command(&mut db, &json!({"op":"list"}))?, json!([]));
        Ok(())
    }
    #[test]
    fn age_advances_without_new_mail_and_respects_pins_and_todos() -> Result<()> {
        let (_dir, mut db) = setup()?;
        let a = mail(&db, 1, "<a@t>", "", "news@example.test", 40)?;
        let b = mail(&db, 1, "<b@t>", "", "news@example.test", 2)?;
        let pin = mail(&db, 1, "<p@t>", "", "news@example.test", 42)?;
        let flag = mail(&db, 1, "<f@t>", "", "news@example.test", 43)?;
        db.execute(
            "INSERT INTO mail_attention(message_id,pinned) VALUES(?,1)",
            [pin],
        )?;
        store::action(&db, flag, "followup", &json!("tomorrow"))?;
        assert!(activate(&mut db, json!({"id":a,"mode":"age","days":0})).is_err());
        assert_eq!(
            activate(&mut db, json!({"id":a,"mode":"age","days":30}))?["ids"],
            json!([a])
        );
        db.execute(
            "UPDATE messages SET date=datetime('now','-31 days') WHERE id=?",
            [b],
        )?;
        assert_eq!(command(&mut db, &json!({"op":"tick"}))?["ids"], json!([b]));
        assert_eq!(folder(&db, pin)?, "inbox");
        assert_eq!(folder(&db, flag)?, "inbox");
        assert_eq!(
            db.query_row("SELECT count(*) FROM messages", [], |r| r
                .get::<_, usize>(0))?,
            4
        );
        Ok(())
    }
}
