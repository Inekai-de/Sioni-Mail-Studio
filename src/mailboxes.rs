use crate::{
    network::{decode_folder, encode_folder},
    store::{n, one, rows, s},
};
use anyhow::{bail, ensure, Context, Result};
use imap::Session;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};

fn item(db: &Connection, id: i64) -> Result<Value> {
    one(db,"SELECT f.*,j.op AS pending_op,j.started FROM folders f LEFT JOIN folder_jobs j ON j.folder_id=f.id WHERE f.id=?",[id])
}
pub(crate) fn path(f: &Value) -> String {
    f["remote_name"]
        .as_str()
        .map(decode_folder)
        .unwrap_or_else(|| s(f, "name").to_owned())
}
pub(crate) fn separator(db: &Connection, f: &Value) -> Result<String> {
    if f["account_id"].is_null() {
        return Ok("/".into());
    }
    if let Some(d) = f["delimiter"].as_str() {
        return Ok(d.to_owned());
    }
    Ok(db.query_row("SELECT delimiter FROM folders WHERE account_id=? AND delimiter IS NOT NULL ORDER BY kind!='inbox',id LIMIT 1",[n(f,"account_id")],|r|r.get(0)).optional()?.unwrap_or_else(||"/".into()))
}
fn leaf<'a>(name: &'a str, sep: &str) -> &'a str {
    if sep.is_empty() {
        name
    } else {
        name.rsplit(sep).next().unwrap_or(name)
    }
}
fn child(parent: &str, sep: &str, name: &str) -> Result<String> {
    if parent.is_empty() {
        return Ok(name.to_owned());
    }
    ensure!(
        !sep.is_empty(),
        "Dieses Postfach unterstützt keine Unterordner."
    );
    Ok(format!("{parent}{sep}{name}"))
}
fn sibling(old: &str, sep: &str, name: &str) -> String {
    if sep.is_empty() {
        return name.to_owned();
    }
    old.rsplit_once(sep)
        .map(|(parent, _)| format!("{parent}{sep}{name}"))
        .unwrap_or_else(|| name.to_owned())
}
pub(crate) fn in_tree(parent: &str, candidate: &str, sep: &str) -> bool {
    parent == candidate
        || (!sep.is_empty()
            && candidate
                .strip_prefix(parent)
                .is_some_and(|tail| tail.starts_with(sep)))
}
fn validate(name: &str, sep: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.chars().count() <= 180
            && !name.chars().any(char::is_control)
            && (sep.is_empty() || !name.contains(sep)),
        "Bitte einen Ordnernamen ohne Hierarchietrenner oder Steuerzeichen eingeben."
    );
    Ok(())
}
fn unique(db: &Connection, owner: Option<i64>, name: &str, exclude: i64) -> Result<()> {
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE account_id IS ?1 AND id<>?3 AND (name=?2 COLLATE NOCASE OR remote_name=?4))",
        params![owner,name,exclude,encode_folder(name)],|r|r.get::<_,bool>(0))?,"In diesem Postfach existiert bereits ein Ordner mit diesem Namen.");
    Ok(())
}
fn members(db: &Connection, f: &Value, sep: &str) -> Result<Vec<Value>> {
    let root = path(f);
    Ok(rows(
        db,
        "SELECT * FROM folders WHERE account_id IS ? ORDER BY id",
        [f["account_id"].as_i64()],
    )?
    .into_iter()
    .filter(|v| in_tree(&root, &path(v), sep))
    .collect())
}
fn change_local(
    db: &Connection,
    f: &Value,
    op: &str,
    dest: &str,
    sep: &str,
    remote: bool,
) -> Result<()> {
    let old = path(f);
    let root = n(f, "id");
    let tree = members(db, f, sep)?;
    ensure!(
        tree.iter().all(|m| s(m, "kind") == "custom"),
        "Dieser Zweig enthält einen Standardordner des Postfachs."
    );
    for m in &tree {
        let new = format!("{}{}", dest, &path(m)[old.len()..]);
        unique(db, m["account_id"].as_i64(), &new, n(m, "id"))?;
    }
    for m in &tree {
        let current = path(m);
        let new = format!("{}{}", dest, &current[old.len()..]);
        let wire = if remote && m["remote_name"].is_string() {
            Some(encode_folder(&new))
        } else {
            None
        };
        db.execute("UPDATE folders SET name=?1,remote_name=coalesce(?2,remote_name),delimiter=?3,
            trash_root=CASE ?4 WHEN 'trash' THEN ?5 WHEN 'restore' THEN NULL ELSE trash_root END WHERE id=?6",
            params![new,wire,sep,op,root,n(m,"id")])?;
    }
    if op == "trash" {
        db.execute(
            "INSERT INTO trashed_folders(folder_id,previous_name) VALUES(?,?)",
            params![root, old],
        )?;
    }
    if op == "restore" {
        db.execute("DELETE FROM trashed_folders WHERE folder_id=?", [root])?;
    }
    Ok(())
}
fn previous(db: &Connection, id: i64) -> Result<String> {
    Ok(db.query_row(
        "SELECT previous_name FROM trashed_folders WHERE folder_id=?",
        [id],
        |r| r.get(0),
    )?)
}
fn unique_trash_path(
    base: &str,
    sep: &str,
    old: &str,
    used: impl Fn(&str) -> bool,
) -> Result<String> {
    let name = leaf(old, sep);
    let base = if sep.is_empty() {
        format!("{base} · {name}")
    } else {
        child(base, sep, name)?
    };
    if !used(&base) {
        return Ok(base);
    }
    for ix in 2..10000 {
        let p = format!("{base} ({ix})");
        if !used(&p) {
            return Ok(p);
        }
    }
    bail!("Kein freier Name im Papierkorb gefunden.")
}
fn protect_branch(
    db: &Connection,
    owner: Option<i64>,
    id: i64,
    location: &str,
    sep: &str,
) -> Result<()> {
    for j in rows(db,"SELECT f.*,j.op,j.started,j.parent_id AS job_parent_id FROM folder_jobs j JOIN folders f ON f.id=j.folder_id WHERE f.account_id IS ?",[owner])?{
        if n(&j,"id")==id{continue}
        let p=path(&j);
        if s(&j,"op")=="move" && n(&j,"job_parent_id")>0 {
            let target=path(&item(db,n(&j,"job_parent_id"))?);
            ensure!(!in_tree(location,&target,sep),"Ein anderer Ordner wird gerade in diesen Zweig verschoben.");
        }
        if s(&j,"op")!="create" && (in_tree(&p,location,sep)||in_tree(location,&p,sep)) {
            bail!("Für diesen Ordnerzweig läuft bereits ein Auftrag.");
        }
    }
    Ok(())
}
pub fn create(db: &Connection, a: &Value) -> Result<i64> {
    let owner = a["account_id"].as_i64().filter(|id| *id > 0);
    let tx = db.unchecked_transaction()?;
    let parent = n(a, "parent_id");
    let f = if parent > 0 {
        let p = item(&tx, parent)?;
        ensure!(p["account_id"].as_i64()==owner && p["trash_root"].is_null() && !matches!(s(&p,"kind"),"trash"|"junk"),
            "Der übergeordnete Ordner gehört nicht zu diesem Postfach oder liegt im Papierkorb bzw. Spam.");
        p
    } else {
        json!({"account_id":owner})
    };
    let sep = separator(&tx, &f)?;
    let name = s(a, "name").trim();
    validate(name, &sep)?;
    let full = child(&path(&f), &sep, name)?;
    protect_branch(&tx, owner, 0, &full, &sep)?;
    unique(&tx, owner, &full, 0)?;
    tx.execute(
        "INSERT INTO folders(account_id,name,kind,delimiter) VALUES(?,?,'custom',?)",
        params![owner, full, f["delimiter"].as_str()],
    )?;
    let id = tx.last_insert_rowid();
    let remote = owner
        .map(|id| {
            tx.query_row(
                "SELECT protocol!='pop3' FROM accounts WHERE id=?",
                [id],
                |r| r.get::<_, bool>(0),
            )
        })
        .transpose()?
        .unwrap_or(false);
    if remote {
        tx.execute(
            "INSERT INTO folder_jobs(folder_id,op,argument,parent_id) VALUES(?,'create',?,?)",
            params![id, name, (parent > 0).then_some(parent)],
        )?;
    }
    tx.commit()?;
    Ok(id)
}
pub fn change(db: &Connection, a: &Value) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    let id = n(a, "id");
    let f = item(&tx, id)?;
    let op = s(a, "op");
    let owner = f["account_id"].as_i64();
    ensure!(
        owner.unwrap_or(0) == n(a, "account_id") && s(&f, "kind") == "custom",
        "Bitte einen eigenen Ordner dieses Postfachs auswählen."
    );
    let sep = separator(&tx, &f)?;
    let old = path(&f);
    let arg = s(a, "name").trim();
    if op == "cancel" {
        ensure!(
            f["pending_op"].is_string() && n(&f, "started") == 0,
            "Dieser Auftrag wurde bereits an den Server übergeben."
        );
        if s(&f, "pending_op") == "create" {
            ensure!(
                members(&tx, &f, &sep)?.len() == 1
                    && !tx.query_row(
                        "SELECT EXISTS(SELECT 1 FROM messages WHERE folder_id=?)",
                        [id],
                        |r| r.get::<_, bool>(0)
                    )?,
                "Der Ordner enthält Nachrichten oder Unterordner. Bitte zuerst verschieben."
            );
            tx.execute("DELETE FROM folders WHERE id=?", [id])?;
        } else {
            tx.execute("DELETE FROM folder_jobs WHERE folder_id=?", [id])?;
        }
        tx.commit()?;
        return Ok(());
    }
    ensure!(
        f["pending_op"].is_null(),
        "Für diesen Ordner besteht bereits ein Auftrag."
    );
    protect_branch(&tx, owner, id, &old, &sep)?;
    let tree = members(&tx, &f, &sep)?;
    ensure!(
        tree.iter().all(|m| s(m, "kind") == "custom"),
        "Der Zweig enthält einen Standardordner."
    );
    let parent_id = n(a, "parent_id");
    let target = match op {
        "move" => {
            ensure!(
                f["trash_root"].is_null(),
                "Bitte den Ordner zuerst wiederherstellen."
            );
            let parent = if parent_id > 0 {
                let p = item(&tx, parent_id)?;
                ensure!(p["account_id"].as_i64()==owner && p["trash_root"].is_null() && !matches!(s(&p,"kind"),"trash"|"junk"),"Der Zielordner gehört nicht zu diesem Postfach oder liegt im Papierkorb bzw. Spam.");
                ensure!(
                    p["pending_op"].is_null(),
                    "Der Zielordner wartet noch auf einen Abgleich."
                );
                let target = path(&p);
                ensure!(!in_tree(&old,&target,&sep),"Ein Ordner kann nicht in sich selbst oder einen seiner Unterordner verschoben werden.");
                protect_branch(&tx, owner, id, &target, &sep)?;
                target
            } else {
                String::new()
            };
            child(&parent, &sep, leaf(&old, &sep))?
        }
        "rename" => {
            ensure!(
                f["trash_root"].is_null(),
                "Bitte den Ordner zuerst wiederherstellen."
            );
            validate(arg, &sep)?;
            sibling(&old, &sep, arg)
        }
        "trash" => {
            ensure!(
                f["trash_root"].is_null(),
                "Dieser Ordner liegt bereits im Papierkorb."
            );
            let all = rows(&tx, "SELECT * FROM folders WHERE account_id IS ?", [owner])?;
            unique_trash_path("Papierkorb", &sep, &old, |candidate| {
                all.iter().any(|r| path(r).eq_ignore_ascii_case(candidate))
            })?
        }
        "restore" => {
            ensure!(
                n(&f, "trash_root") == id,
                "Bitte den gelöschten Hauptordner auswählen."
            );
            previous(&tx, id)?
        }
        _ => bail!("Unbekannte Ordneraktion."),
    };
    unique(&tx, owner, &target, id)?;
    for m in &tree {
        unique(
            &tx,
            owner,
            &format!("{}{}", target, &path(m)[old.len()..]),
            n(m, "id"),
        )?;
    }
    if target == old && matches!(op, "rename" | "move") {
        tx.commit()?;
        return Ok(());
    }
    if owner.is_some() && f["remote_name"].is_string() {
        tx.execute(
            "INSERT INTO folder_jobs(folder_id,op,argument,parent_id) VALUES(?,?,?,?)",
            params![
                id,
                op,
                arg,
                (op == "move" && parent_id > 0).then_some(parent_id)
            ],
        )?;
    } else {
        change_local(&tx, &f, op, &target, &sep, false)?;
    }
    tx.commit()?;
    Ok(())
}

fn validity<S: Read + Write>(c: &mut Session<S>, wire: &str) -> Result<String> {
    ensure!(
        !wire.chars().any(char::is_control),
        "Ungültiger IMAP-Ordnername."
    );
    let escaped = wire.replace('\\', "\\\\").replace('"', "\\\"");
    let response =
        c.run_command_and_read_response(format!("STATUS \"{escaped}\" (UIDVALIDITY)"))?;
    let mut rest = &response[..];
    while !rest.is_empty() {
        let (next, reply) = imap_proto::parse_response(rest)
            .map_err(|_| anyhow::anyhow!("Ungültige STATUS-Antwort."))?;
        if let imap_proto::Response::MailboxData(imap_proto::MailboxDatum::Status {
            mailbox,
            status,
        }) = reply
        {
            if mailbox == wire || mailbox == escaped {
                for attr in status {
                    if let imap_proto::StatusAttribute::UidValidity(v) = attr {
                        return Ok(v.to_string());
                    }
                }
            }
        }
        rest = next;
    }
    bail!("Der Anbieter meldet keine Identität für diesen Ordner.")
}
fn apply_remote<S: Read + Write>(db: &Connection, c: &mut Session<S>, job: &Value) -> Result<()> {
    let id = n(job, "folder_id");
    let f = item(db, id)?;
    let owner = f["account_id"].as_i64();
    let op = s(job, "op");
    let arg = s(job, "argument");
    let listing = c.list(Some(""), Some("*"))?;
    let exists = |wire: &str| listing.iter().any(|v| v.name() == wire);
    let mut parent = job["parent_id"]
        .as_i64()
        .filter(|id| *id > 0)
        .map(|pid| item(db, pid))
        .transpose()?;
    if let Some(p) = parent.as_mut() {
        if p["remote_name"].is_null() && s(p, "kind") != "custom" {
            if let Some(remote) = listing.iter().find(|e| {
                crate::network::kind(&decode_folder(e.name()), e.attributes(), e.delimiter())
                    == s(p, "kind")
            }) {
                db.execute("UPDATE folders SET remote_name=?,delimiter=? WHERE id=? AND account_id IS ? AND remote_name IS NULL",params![remote.name(),remote.delimiter().unwrap_or(""),n(p,"id"),owner])?;
                *p = item(db, n(p, "id"))?;
            }
        }
    }
    let source = f["remote_name"].as_str().unwrap_or("");
    let hierarchy_source = parent
        .as_ref()
        .and_then(|p| p["remote_name"].as_str())
        .unwrap_or(source);
    let sep = listing
        .iter()
        .find(|r| r.name() == hierarchy_source)
        .or_else(|| {
            listing
                .iter()
                .find(|r| r.name().eq_ignore_ascii_case("INBOX"))
        })
        .map(|r| r.delimiter().unwrap_or("").to_owned())
        .unwrap_or(separator(db, &f)?);
    let old = decode_folder(source);
    let started = n(job, "started") != 0;
    let dest = if started {
        s(job, "target").to_owned()
    } else {
        let name = match op {
            "create" => {
                let parent_path =
                    if let Some(p) = &parent {
                        decode_folder(p["remote_name"].as_str().context(
                            "Übergeordneter Ordner ist noch nicht beim Anbieter angelegt.",
                        )?)
                    } else {
                        String::new()
                    };
                if job["parent_id"].as_i64() != Some(0) {
                    validate(arg, &sep)?;
                }
                child(&parent_path, &sep, arg)?
            }
            "move" => {
                let parent_path = if let Some(p) = &parent {
                    decode_folder(
                        p["remote_name"]
                            .as_str()
                            .context("Der Zielordner ist noch nicht beim Anbieter angelegt.")?,
                    )
                } else {
                    String::new()
                };
                child(&parent_path, &sep, leaf(&old, &sep))?
            }
            "rename" => {
                validate(arg, &sep)?;
                sibling(&old, &sep, arg)
            }
            "restore" => previous(db, id)?,
            "trash" => {
                let trash = listing
                    .iter()
                    .find(|e| {
                        crate::network::kind(
                            &decode_folder(e.name()),
                            e.attributes(),
                            e.delimiter(),
                        ) == "trash"
                    })
                    .map(|e| decode_folder(e.name()))
                    .unwrap_or_else(|| "Trash".to_owned());
                if !sep.is_empty() && !exists(&encode_folder(&trash)) {
                    c.create(encode_folder(&trash))
                        .context("Papierkorb beim Anbieter anlegen")?;
                }
                unique_trash_path(&trash, &sep, &old, |name| exists(&encode_folder(name)))?
            }
            _ => bail!("Unbekannter Ordnerauftrag."),
        };
        unique(db, owner, &name, id)?;
        let wire = encode_folder(&name);
        ensure!(
            op == "create" || !exists(&wire),
            "Der Zielordner existiert beim Anbieter bereits."
        );
        wire
    };
    if !started {
        let valid = if op == "create" {
            String::new()
        } else {
            ensure!(
                exists(source),
                "Der ursprüngliche Ordner fehlt beim Anbieter."
            );
            let v = validity(c, source)?;
            ensure!(
                s(&f, "uidvalidity").is_empty() || s(&f, "uidvalidity") == v,
                "Der Serverordner hat seine Identität geändert. Bitte zuerst abgleichen."
            );
            v
        };
        ensure!(db.execute("UPDATE folder_jobs SET started=1,source=?,target=?,validity=?,error='' WHERE folder_id=? AND op=? AND started=0",params![source,dest,valid,id,op])?==1,"Der Auftrag wurde inzwischen geändert.");
    }
    let recovered = exists(&dest) && (op == "create" || (started && !exists(s(job, "source"))));
    if recovered && op != "create" {
        let uid = validity(c, &dest)?;
        ensure!(
            uid == s(job, "validity"),
            "Die Identität des Zielordners ist unklar. Es wurde kein weiterer Ordner umbenannt."
        );
    }
    if !recovered {
        if started && op != "create" {
            let uid = validity(c, source)?;
            ensure!(
                uid == s(job, "validity"),
                "Der ursprüngliche Ordner wurde inzwischen ersetzt."
            );
        }
        let reply = if op == "create" {
            c.create(&dest)
        } else {
            c.rename(source, &dest)
        };
        if let Err(e) = reply {
            if matches!(e, imap::Error::No(_) | imap::Error::Bad(_)) {
                db.execute("UPDATE folder_jobs SET started=0 WHERE folder_id=?", [id])?;
            }
            return Err(e.into());
        }
    }
    let tx = db.unchecked_transaction()?;
    if op == "create" {
        tx.execute(
            "UPDATE folders SET name=?,remote_name=?,delimiter=? WHERE id=?",
            params![decode_folder(&dest), dest, sep, id],
        )?;
    } else {
        change_local(&tx, &f, op, &decode_folder(&dest), &sep, true)?;
    }
    tx.execute("DELETE FROM folder_jobs WHERE folder_id=?", [id])?;
    tx.commit()?;
    Ok(())
}
pub fn flush<S: Read + Write>(
    db: &Connection,
    c: &mut Session<S>,
    owner: i64,
    stop: &AtomicBool,
    issues: &mut Vec<String>,
) -> Result<()> {
    for job in rows(db,"SELECT j.* FROM folder_jobs j JOIN folders f ON f.id=j.folder_id WHERE f.account_id=? ORDER BY j.folder_id",[owner])?{
        if stop.load(Ordering::Relaxed){break}
        if let Err(e)=apply_remote(db,c,&job){
            db.execute("UPDATE folder_jobs SET error=? WHERE folder_id=?",params![format!("{e:#}"),n(&job,"folder_id")])?;
            if issues.len()<8{issues.push(format!("Ordner: {e:#}"));}
        }
    }
    Ok(())
}

pub fn mark_read(db: &Connection, a: &Value, c: &AtomicBool) -> Result<Vec<i64>> {
    ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
    let tx = db.unchecked_transaction()?;
    let folder = item(&tx, n(a, "id"))?;
    ensure!(
        n(&folder, "account_id") == n(a, "account_id"),
        "Ordner gehört zu einem anderen Postfach."
    );
    let ids = if crate::store::on(&a["subfolders"]) {
        members(&tx, &folder, &separator(&tx, &folder)?)?
            .iter()
            .map(|f| n(f, "id"))
            .collect::<Vec<_>>()
    } else {
        vec![n(a, "id")]
    };
    let explicit_all = crate::store::on(&a["include_unopened"]);
    let selected = tx.prepare("SELECT id FROM messages WHERE unread=1 AND folder_id IN (SELECT value FROM json_each(?1))
        AND (?2 OR (opened_at IS NOT NULL AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=messages.id))) ORDER BY id")?
        .query_map(params![serde_json::to_string(&ids)?,explicit_all], |r| r.get::<_,i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut changed = crate::store::mark_batch_read(&tx, &selected, "folder_action", c)?;
    changed.sort_unstable();
    tx.commit()?;
    Ok(changed)
}
pub fn storage(db: &Connection) -> Result<Value> {
    let mut folders=rows(db,"SELECT f.id,f.account_id,f.name,f.remote_name,f.kind,coalesce(m.total,0) AS total,coalesce(m.unread,0) AS unread,coalesce(m.bytes,0) AS bytes,coalesce(m.loaded,0) AS loaded,coalesce(m.loaded_bytes,0) AS loaded_bytes FROM folders f LEFT JOIN (SELECT folder_id,count(*) AS total,sum(unread) AS unread,sum(max(size,0)) AS bytes,sum(body_state='full' AND raw_path!='') AS loaded,sum(CASE WHEN body_state='full' AND raw_path!='' THEN max(size,0) ELSE 0 END) AS loaded_bytes FROM messages GROUP BY folder_id) m ON m.folder_id=f.id ORDER BY f.account_id,f.name",[])?;
    for f in &mut folders {
        f["path"] = path(f).into();
    }
    Ok(
        json!({"accounts":rows(db,"SELECT id,email FROM accounts ORDER BY id",[])?,"folders":folders}),
    )
}
