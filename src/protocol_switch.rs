use crate::{
    mime, network, pop3, profile,
    store::{self, n, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io::{Read, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        LazyLock, Mutex,
    },
    time::Duration,
};

// A profile is opened by one process. Readers of other accounts can proceed during a switch.
type Key = (PathBuf, i64);
#[derive(Default)]
struct Activity {
    readers: usize,
    switching: bool,
}
static ACTIVITY: LazyLock<Mutex<HashMap<Key, Activity>>> = LazyLock::new(Default::default);
pub struct Access {
    key: Key,
    exclusive: bool,
}
impl Drop for Access {
    fn drop(&mut self) {
        let mut map = ACTIVITY.lock().unwrap();
        if let Some(entry) = map.get_mut(&self.key) {
            if self.exclusive {
                entry.switching = false;
            } else {
                entry.readers -= 1;
            }
            if entry.readers == 0 && !entry.switching {
                map.remove(&self.key);
            }
        }
    }
}
pub fn using(store: &Store, id: i64) -> Result<Access> {
    let key = (store.root.clone(), id);
    let mut map = ACTIVITY.lock().unwrap();
    let entry = map.entry(key.clone()).or_default();
    ensure!(
        !entry.switching,
        "Die Postfacheinstellungen werden gerade geändert."
    );
    entry.readers += 1;
    Ok(Access {
        key,
        exclusive: false,
    })
}
pub(crate) fn exclusive(store: &Store, id: i64, stop: &AtomicBool) -> Result<Access> {
    let key = (store.root.clone(), id);
    {
        let mut map = ACTIVITY.lock().unwrap();
        let entry = map.entry(key.clone()).or_default();
        ensure!(
            !entry.switching,
            "Für dieses Postfach läuft bereits eine Änderung."
        );
        entry.switching = true;
    }
    let guard = Access {
        key,
        exclusive: true,
    };
    while ACTIVITY.lock().unwrap()[&guard.key].readers > 0 {
        check_stop(stop)?;
        std::thread::sleep(Duration::from_millis(80));
    }
    check_stop(stop)?;
    Ok(guard)
}
pub(crate) fn check_stop(stop: &AtomicBool) -> Result<()> {
    ensure!(!stop.load(Ordering::Acquire), "Abgebrochen.");
    Ok(())
}

pub fn preview(db: &Connection, id: i64) -> Result<Value> {
    crate::shared_accounts::check_switch(db,id)?;
    let a = store::account(db, id)?;
    ensure!(
        s(&a, "protocol") == "imap" || !s(&a, "pop_secret_key").is_empty(),
        "Bitte ein IMAP-Postfach auswählen."
    );
    store::one(db,"SELECT (SELECT count(*) FROM folders WHERE account_id=?1 AND id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)) folders,
    count(*) messages,coalesce(sum(body_state='headers'),0) headers,coalesce(sum(body_state='blocked'),0) blocked,
    (SELECT count(*) FROM imported_imap_mail i JOIN messages m ON m.id=i.message WHERE m.account_id=?1 AND i.publish<>0) +
    (SELECT count(*) FROM import_server_folders i JOIN folders f ON f.id=i.folder WHERE f.account_id=?1) uploads,
    (SELECT count(*) FROM remote_operations WHERE account_id=?1) + (SELECT count(*) FROM folder_jobs j JOIN folders f ON f.id=j.folder_id WHERE f.account_id=?1) pending
    FROM messages WHERE account_id=?1",[id])
}

pub(crate) fn cache_folder<S: Read + Write>(
    store: &Store,
    db: &Connection,
    session: &mut imap::Session<S>,
    folder: i64,
    valid: &str,
    name: &str,
    stop: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<usize> {
    let condition=" FROM messages WHERE coalesce(remote_folder_id,folder_id)=?1 AND uidvalidity=?2 AND body_state='headers'";
    let total: usize = db.query_row(
        &format!("SELECT count(*){condition}"),
        params![folder, valid],
        |r| r.get(0),
    )?;
    let mut last = 0;
    let mut done = 0;
    let mut last_progress = std::time::Instant::now();
    let query=format!("SELECT id,account_id,folder_id,uid,size,subject{condition} AND id>?3 ORDER BY id LIMIT 100");
    while done < total {
        let batch = store::rows(db, &query, params![folder, valid, last])?;
        if batch.is_empty() {
            break;
        }
        for m in batch {
            check_stop(stop)?;
            last = n(&m, "id");
            if done == 0 || last_progress.elapsed() >= Duration::from_millis(240) {
                progress(
                    json!({"label":format!("Inhalte lokal sichern · {name}"),"current":done,"total":total}),
                );
                last_progress = std::time::Instant::now();
            }
            let uid = s(&m, "uid").parse().context("IMAP-Kennung fehlt.")?;
            let bytes = network::fetch_body(session, uid, n(&m, "size").max(0) as usize, stop)
                .with_context(|| {
                    format!(
                        "„{}“ (UID {uid}) konnte nicht vollständig geladen werden",
                        s(&m, "subject")
                    )
                })?;
            check_stop(stop)?;
            mime::store_raw(
                store,
                db,
                &bytes,
                n(&m, "folder_id"),
                Some(n(&m, "account_id")),
                Some(last),
                None,
            )?;
            done += 1;
        }
    }
    if total > 0 {
        progress(
            json!({"label":format!("Inhalte lokal gesichert · {name}"),"current":done,"total":total}),
        );
    }
    Ok(done)
}

fn check_files(
    store: &Store,
    db: &Connection,
    account: i64,
    stop: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<()> {
    let total: i64 = db.query_row("SELECT (SELECT count(*) FROM messages WHERE account_id=?1 AND body_state='full' AND raw_path<>'') +
        (SELECT count(*) FROM attachments a JOIN messages m ON m.id=a.message_id WHERE m.account_id=?1 AND m.body_state='full')",[account],|r|r.get(0))?;
    let mut last = std::time::Instant::now();
    let mut count = 0;
    let mut verified = HashSet::new();
    let mut protected = HashSet::new();
    let mut cursor = 0_i64;
    progress(json!({"label":"Lokale Originale und Anhänge prüfen","current":0,"total":total}));
    loop {
        check_stop(stop)?;
        let end: Option<i64> = db.query_row("SELECT max(id) FROM (SELECT id FROM messages WHERE account_id=?1 AND body_state='full' AND id>?2 ORDER BY id LIMIT 256)",params![account,cursor],|r|r.get(0))?;
        let Some(end)=end else {break;};
        let mut stmt=db.prepare_cached("SELECT m.id,m.subject,m.raw_path,m.raw_path,NULL FROM messages m
            WHERE m.account_id=?1 AND m.id>?2 AND m.id<=?3 AND m.body_state='full' AND m.raw_path<>''
            UNION ALL SELECT m.id,m.subject,m.raw_path,a.path,a.size FROM messages m JOIN attachments a ON a.message_id=m.id
            WHERE m.account_id=?1 AND m.id>?2 AND m.id<=?3 AND m.body_state='full'")?;
        let items=stmt.query_map(params![account,cursor,end],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,Option<i64>>(4)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        cursor=end;
        for (id,subject,raw,path,attachment_size) in items {
            check_stop(stop)?;
            count+=1;
            if protected.contains(&raw) {continue;}
            let group=if attachment_size.is_some() {"attachments"} else {"raw"};
            let result=(|| -> Result<()> {
                if group=="raw" && verified.contains(&raw) {return Ok(());}
                let file=store.local_file(&path,group)?;
                if let Some(size)=attachment_size {
                    ensure!(size<0 || file.metadata()?.len()==size as u64,
                        "Der lokale Anhang in „{subject}“ ist unvollständig. Bitte den Datenordner prüfen.");
                } else if let Some(hash)=crate::switch_file::hash(&raw) {
                    let actual=crate::backup::digest_stream(std::fs::File::open(file)?,std::io::sink(),stop)?;
                    ensure!(hash.eq_ignore_ascii_case(&actual),"Das lokale Original von „{subject}“ hat sich verändert. Bitte die Nachricht im IMAP-Postfach prüfen.");
                    verified.insert(raw.clone());
                }
                Ok(())
            })();
            if let Err(error)=result {
                if let Some(os)=crate::switch_file::os_error(&error) {
                    if crate::switch_file::virus(os) && crate::switch_file::hash(&raw).is_some() {
                        let _files=mime::MAIL_FILES.lock().unwrap_or_else(|e|e.into_inner());
                        crate::switch_file::block(db,id,&raw,crate::switch_file::REMOVED)?;
                        protected.insert(raw);
                    } else if let Some(issue)=crate::switch_file::isolated(store,id,&raw,&path,&error,false) {
                        return Err(error.context(issue));
                    } else {
                        return Err(error.context(format!("{subject} · {path}")).context("Die Nachrichtendateien sind gerade nicht erreichbar."));
                    }
                } else {return Err(error);}
            }
            if count==total || last.elapsed()>=Duration::from_millis(350) {
                progress(json!({"label":"Lokale Originale und Anhänge prüfen","current":count,"total":total}));
                last=std::time::Instant::now();
            }
        }
    }
    Ok(())
}

fn local_folders(db: &Connection, account: i64) -> Result<()> {
    let folders=store::rows(db,"SELECT f.id,f.remote_name,f.name,f.kind,f.delimiter,t.previous_name,EXISTS(SELECT 1 FROM import_folder_merges g WHERE g.source=f.id) alias FROM folders f LEFT JOIN trashed_folders t ON t.folder_id=f.id WHERE f.account_id=? ORDER BY alias, f.remote_name IS NULL,f.id",[account])?;
    let preferred = folders
        .iter()
        .find(|f| s(f, "kind") == "inbox")
        .map(|f| s(f, "delimiter"))
        .filter(|s| !s.is_empty())
        .unwrap_or("/");
    let mut all = Vec::with_capacity(folders.len());
    for f in &folders {
        let delim = f["delimiter"].as_str().unwrap_or(preferred);
        let wire = f["remote_name"].as_str();
        let path = wire.unwrap_or(s(f, "name"));
        let parts = if delim.is_empty() {
            vec![path]
        } else {
            path.split(delim).collect()
        };
        let decoded: Vec<String> = parts
            .into_iter()
            .map(|part| {
                if wire.is_some() {
                    network::decode_folder(part)
                } else {
                    part.to_owned()
                }
            })
            .collect();
        all.push(decoded);
    }
    let mut separator = preferred.to_owned();
    while all.iter().flatten().any(|p| p.contains(&separator)) {
        separator.push('/');
    }
    let mut paths = HashSet::new();
    let mut roles = HashSet::new();
    let nonce = uuid::Uuid::new_v4();
    // Stage every old unique key, then install local names without transient collisions.
    db.execute(
        "UPDATE folders SET remote_name=?1||id WHERE account_id=?2",
        params![format!("sioni-local-{nonce}-"), account],
    )?;
    for (f, parts) in folders.iter().zip(all) {
        let id = n(f, "id");
        let mut name = parts.join(&separator);
        let mut kind = s(f, "kind");
        if !paths.insert(name.clone()) {
            ensure!(store::on(&f["alias"]),"Der Ordner „{name}“ ist zweimal vorhanden. Bitte die Ordner zuerst unter Daten → Importordner zusammenführen zuordnen.");
            name = format!("Importzuordnung {nonce}-{id}");
        }
        if kind != "custom" && !roles.insert(kind) {
            kind = "custom";
        }
        db.execute("UPDATE folders SET name=?,remote_name=NULL,delimiter=?,uidvalidity='',last_uid=0,kind=? WHERE id=?",params![name,separator,kind,id])?;
        if let Some(prior) = f["previous_name"].as_str() {
            let old = f["delimiter"].as_str().unwrap_or(preferred);
            if !old.is_empty() && old != separator {
                db.execute(
                    "UPDATE trashed_folders SET previous_name=? WHERE folder_id=?",
                    params![prior.split(old).collect::<Vec<_>>().join(&separator), id],
                )?;
            }
        }
    }
    Ok(())
}

fn localize(db: &Connection, id: i64) -> Result<()> {
    let missing:Option<(String,String)>=db.query_row("SELECT m.subject,f.name FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id=? AND m.body_state='headers' LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    if let Some((subject, folder)) = missing {
        bail!("„{subject}“ in „{folder}“ liegt nur als Kopfzeile vor. Das Konto bleibt bei IMAP. Bitte die Nachricht im alten Postfach prüfen und den Wechsel erneut starten.");
    }
    db.execute("INSERT OR IGNORE INTO pop_converted_mail SELECT id FROM messages WHERE account_id=? AND body_state IN ('full','blocked') AND (uid IS NOT NULL OR source_key GLOB 'imap*:*')",[id])?;
    local_folders(db, id)?;
    for table in [
        "import_server_folders",
        "pending_folder_creates",
        "folder_jobs",
        "import_merged_uids",
        "import_merged_markers",
    ] {
        let fk = if matches!(table, "folder_jobs" | "pending_folder_creates") {
            "folder_id"
        } else {
            "folder"
        };
        db.execute(
            &format!(
                "DELETE FROM {table} WHERE {fk} IN(SELECT id FROM folders WHERE account_id=?)"
            ),
            [id],
        )?;
    }
    db.execute("DELETE FROM imported_imap_mail WHERE message IN(SELECT id FROM messages WHERE account_id=?)",[id])?;
    db.execute("DELETE FROM remote_operations WHERE account_id=?", [id])?;
    db.execute("DELETE FROM purge_identity WHERE account_id=?", [id])?;
    db.execute("UPDATE messages SET uid=NULL,uidvalidity=NULL,remote_folder_id=NULL,sync_state='local',move_digest='' WHERE account_id=?",[id])?;
    for table in ["calendar_imap_seen", "calendar_imap_cursor"] {
        db.execute(&format!("DELETE FROM {table} WHERE account=?"), [id])?;
    }
    db.execute("INSERT INTO import_upload_control(account,generation) VALUES(?,1) ON CONFLICT(account) DO UPDATE SET generation=generation+1",[id])?;
    Ok(())
}

pub(crate) fn destination(old: &Value, args: &Value) -> Result<Value> {
    let host = s(args, "host").trim();
    let port = n(args, "port");
    let login = s(args, "username").trim();
    let tls = s(args, "security");
    ensure!(
        !host.is_empty()
            && host.len() < 254
            && !host
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "/@?#".contains(c)),
        "Bitte einen gültigen POP3-Server eintragen."
    );
    ensure!(
        (1..=65535).contains(&port) && matches!(tls, "ssl" | "starttls"),
        "Bitte POP3-Port und Verschlüsselung prüfen."
    );
    ensure!(
        !login.is_empty() && login.len() < 512 && !login.chars().any(char::is_control),
        "Bitte den POP3-Benutzernamen eintragen."
    );
    let mut dest = old.clone();
    dest["protocol"] = "pop3".into();
    dest["imap_host"] = host.into();
    dest["imap_port"] = port.into();
    dest["imap_security"] = tls.into();
    dest["pop_username"] = login.into();
    Ok(dest)
}

fn finish(
    db: &mut Connection,
    old: &Value,
    dest: &Value,
    key: &str,
    stop: &AtomicBool,
) -> Result<Value> {
    let id = n(old, "id");
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    check_stop(stop)?;
    let current = store::account(&tx, id)?;
    ensure!(
        current == *old,
        "Die Kontoeinstellungen haben sich geändert. Bitte die Vorschau erneut öffnen."
    );
    if s(old, "protocol") == "imap" {
        crate::switch_access::remember(&tx,old)?;
        localize(&tx, id)?;
        // UIDLs belong to one server and login. An older POP session on another host has a different namespace.
        let different:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM protocol_endpoints WHERE account=? AND protocol='pop3' AND (host<>? COLLATE NOCASE OR username<>?))",
            params![id,s(dest,"imap_host"),s(dest,"pop_username")],|r|r.get(0))?;
        if different{
            tx.execute("DELETE FROM pop_downloads WHERE account=?",[id])?;
            tx.execute("UPDATE messages SET source_key='switch-local:'||account_id||':'||id WHERE account_id=? AND source_key GLOB 'pop:*'",[id])?;
        }
    }
    tx.execute("UPDATE accounts SET protocol='pop3',imap_username='',imap_secret_key='',imap_host=?,imap_port=?,imap_security=?,pop_username=?,pop_secret_key=? WHERE id=?",params![s(dest,"imap_host"),n(dest,"imap_port"),s(dest,"imap_security"),s(dest,"pop_username"),key,id])?;
    crate::switch_access::remember(&tx,&store::account(&tx,id)?)?;
    let result = preview(&tx, id)?;
    check_stop(stop)?;
    tx.commit()?;
    Ok(result)
}

pub fn run(
    store: &Store,
    args: &Value,
    stop: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    let id = n(args, "account");
    ensure!(id > 0, "Bitte ein Postfach auswählen.");
    progress(json!({"label":"Laufenden Postfachzugriff abschließen"}));
    let _access = exclusive(store, id, stop)?;
    let mut db = store.db()?;
    crate::shared_accounts::check_switch(&db,id)?;
    let old = store::account(&db, id)?;
    ensure!(
        s(args, "email").eq_ignore_ascii_case(s(&old, "email")),
        "Die Adresse dieses Postfachs hat sich geändert. Bitte die Vorschau erneut öffnen."
    );
    let converting = s(&old, "protocol") == "imap";
    ensure!(
        s(args, "from") == s(&old, "protocol")
            && (converting || !s(&old, "pop_secret_key").is_empty()),
        "Das Abrufverfahren hat sich geändert. Bitte das Postfach erneut öffnen."
    );
    let dest = destination(&old, args)?;
    let (password,_) = crate::switch_access::password(store,&old,args,"pop3")?;
    check_stop(stop)?;
    progress(json!({"label":"POP3-Anmeldung und Nachrichtenkennungen prüfen"}));
    pop3::check_uidl(&dest, &password, stop).context("POP3-Anmeldung und Nachrichtenkennungen prüfen")?;
    check_stop(stop)?;
    if converting {
        progress(json!({"label":"IMAP-Ordner für die lokale Übernahme lesen"}));
        let token=s(args,"confirmedFile");
        if !token.is_empty() {crate::switch_file::confirm(store,&db,id,token)?;}
        let session=network::connect_saved(store,&old).context("IMAP-Anmeldung prüfen")?;
        let local=(|| -> Result<()> {
            let result=network::imap_inventory(store,&old,session,stop,progress,true)?;
            ensure!(!store::on(&result["cancelled"]), "Abgebrochen.");
            check_files(store,&db,id,stop,progress)
        })();
        if let Err(error)=local {
            if let Some(issue)=error.downcast_ref::<crate::switch_file::FileIssue>() {
                return crate::switch_file::review(store,&db,id,issue);
            }
            return Err(error);
        }
    }
    check_stop(stop)?;
    progress(json!({"label":"Lokale Ordner und POP3-Zugang übernehmen"}));
    let prior = s(&old, "pop_secret_key");
    let shared = crate::switch_access::uses_primary(store,&old,&password)?;
    let replace = !shared && (prior.is_empty() || !s(args, "password").is_empty());
    let key = if shared {
        id.to_string()
    } else if replace {
        format!("pop3:{id}:{}", uuid::Uuid::new_v4())
    } else {
        prior.into()
    };
    // The account references the new protected entry only after the database commit.
    if replace {
        profile::save_secret(&store.root, &key, Some(&password)).context("POP3-Zugang speichern")?;
    }
    let result = finish(&mut db, &old, &dest, &key, stop);
    if result.is_err() && replace {
        let _ = profile::save_secret(&store.root, &key, None);
    }
    if result.is_ok() && key != prior && !prior.is_empty() {
        let _ = profile::prune_pop_credentials(&store.root,&db);
    }
    result
}

#[cfg(test)]
#[path = "protocol_switch_tests.rs"]
mod tests;
