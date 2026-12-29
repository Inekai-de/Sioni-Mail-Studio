use crate::{
    import_sync, mime, network, pop3, profile, protocol_switch,
    store::{self, n, on, s, Store},
    switch_access,
};
use anyhow::{ensure, Context, Result};
use imap::{types::NameAttribute, Session};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Read, Write},
    path::PathBuf,
    sync::{atomic::AtomicBool, LazyLock, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, Eq, PartialEq)]
struct Folder {
    wire: String,
    kind: String,
    sep: String,
    parts: Vec<String>,
    valid: String,
    uids: String,
    last: u32,
    count: usize,
}
#[derive(Debug)]
struct Remote {
    folder: usize,
    uid: u32,
    mid: String,
    sender: String,
    subject: String,
    date: String,
    size: i64,
}

fn parts(name: &str, sep: &str) -> Vec<String> {
    if sep.is_empty() {
        vec![name.into()]
    } else {
        name.split(sep).map(str::to_owned).collect()
    }
}
type Progress<'a> = &'a dyn Fn(Value);
fn inventory<S: Read + Write>(
    session: &mut Session<S>,
    headers: bool,
    stop: &AtomicBool,
    show: Progress<'_>,
) -> Result<(Vec<Folder>, Vec<Remote>)> {
    let listed = session.list(None, Some("*"))?;
    let mut entries: Vec<_> = listed
        .iter()
        .map(|f| {
            (
                f.name().to_owned(),
                f.delimiter().unwrap_or("").to_owned(),
                network::kind(
                    &network::decode_folder(f.name()),
                    f.attributes(),
                    f.delimiter(),
                )
                .to_owned(),
                f.attributes().contains(&NameAttribute::NoSelect),
            )
        })
        .collect();
    if !entries
        .iter()
        .any(|(name, _, _, skip)| name.eq_ignore_ascii_case("INBOX") && !skip)
    {
        entries.push(("INBOX".into(), "/".into(), "inbox".into(), false));
    }
    entries.sort();
    entries.dedup();
    let mut boxes = Vec::new();
    let mut messages = Vec::new();
    for (i, (wire, sep, kind, no_select)) in entries.iter().enumerate() {
        protocol_switch::check_stop(stop)?;
        let decoded = parts(wire, sep)
            .iter()
            .map(|v| network::decode_folder(v))
            .collect::<Vec<_>>();
        let mut folder = Folder {
            wire: wire.clone(),
            kind: kind.clone(),
            sep: sep.clone(),
            parts: decoded,
            valid: String::new(),
            uids: String::new(),
            last: 0,
            count: 0,
        };
        show(
            json!({"label":network::decode_folder(wire),"literalLabel":true,"current":i,"total":entries.len()}),
        );
        if !no_select {
            let meta = session.examine(wire)?;
            folder.valid = meta
                .uid_validity
                .context("Der Server meldet keine UIDVALIDITY.")?
                .to_string();
            let mut ids: Vec<_> = session.uid_search("ALL")?.into_iter().collect();
            ids.sort_unstable();
            folder.count = ids.len();
            folder.last = ids.last().copied().unwrap_or(0);
            let ids_bytes: Vec<_> = ids.iter().flat_map(|id| id.to_be_bytes()).collect();
            folder.uids = mime::digest(&ids_bytes);
            if headers {
                for chunk in ids.chunks(100) {
                    protocol_switch::check_stop(stop)?;
                    let set = chunk
                        .iter()
                        .map(u32::to_string)
                        .collect::<Vec<_>>()
                        .join(",");
                    let fetched =
                        session.uid_fetch(set, "(UID RFC822.SIZE BODY.PEEK[HEADER]<0.65536>)")?;
                    let mut seen = HashSet::new();
                    for v in fetched.iter() {
                        let Some(uid) = v.uid.filter(|id| chunk.binary_search(id).is_ok()) else {
                            continue;
                        };
                        let h=mime::headers(v.header().context("Der Server lieferte unvollständige Kopfzeilen. Bitte die Vorschau erneut öffnen.")?)?;
                        if !seen.insert(uid) {
                            continue;
                        }
                        messages.push(Remote {
                            folder: i,
                            uid,
                            mid: s(&h, "message_id").trim().into(),
                            sender: s(&h, "sender").to_lowercase(),
                            subject: s(&h, "subject").into(),
                            date: s(&h, "date").into(),
                            size: i64::from(v.size.unwrap_or(0)),
                        });
                    }
                    ensure!(
                        seen.len() == chunk.len(),
                        "Der Serverbestand hat sich geändert. Bitte die Vorschau aktualisieren."
                    );
                }
            }
        }
        boxes.push(folder);
    }
    Ok((boxes, messages))
}

struct Local {
    folders: Vec<Value>,
    mail: Vec<Value>,
}
impl Local {
    fn read(db: &Connection, id: i64) -> Result<Self> {
        let folders=store::rows(db,"SELECT id,name,kind,delimiter,remote_name, trash_root IS NOT NULL
            OR id IN(SELECT id FROM local_outlook_outbox_tree UNION ALL SELECT source FROM import_folder_merges
            UNION ALL SELECT folder FROM hidden_outlook_folders) AS reserved FROM folders WHERE account_id=? ORDER BY id",[id])?;
        let mail=store::rows(db,"SELECT m.id,m.folder_id,m.message_id,m.sender,m.subject,m.date,m.size,m.body_state,
            EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) AS scheduled FROM messages m WHERE m.account_id=? ORDER BY m.id",[id])?;
        Ok(Self { folders, mail })
    }
    fn fingerprint(&self) -> Result<String> {
        Ok(mime::digest(&serde_json::to_vec(&(
            &self.folders,
            &self.mail,
        ))?))
    }
}

#[derive(PartialEq)]
enum Disposition {
    Found(usize, u32),
    Missing,
    Uncertain,
    Local,
}
struct MapFolder {
    id: i64,
    name: String,
    path: Vec<String>,
    server_path: Vec<String>,
    display: String,
    sep: String,
    remote: Option<usize>,
    eligible: bool,
    writable: bool,
    matched: usize,
    missing: usize,
    uncertain: usize,
    local: usize,
}
struct Plan {
    folders: Vec<MapFolder>,
    mail: BTreeMap<i64, (i64, Disposition)>,
    cache: Vec<i64>,
    header_count: usize,
}
fn folder_map(local: &Local, remote: &[Folder]) -> Vec<MapFolder> {
    let mut result: Vec<MapFolder> = Vec::new();
    let mut ordered: Vec<_> = local
        .folders
        .iter()
        .map(|f| {
            (
                parts(s(f, "name"), f["delimiter"].as_str().unwrap_or("/")),
                f,
            )
        })
        .collect();
    ordered.sort_by_key(|(path, f)| (path.len(), n(f, "id")));
    let mut used = HashSet::new();
    let mut paths: HashMap<Vec<String>, usize> = HashMap::new();
    let by_path: HashMap<_, _> = remote
        .iter()
        .enumerate()
        .map(|(i, r)| (r.parts.clone(), i))
        .collect();
    for (path, f) in ordered {
        let parent = (1..path.len())
            .rev()
            .find_map(|len| paths.get(&path[..len]).copied());
        let eligible = !on(&f["reserved"]) && parent.is_none_or(|i| result[i].eligible);
        let kind = s(f, "kind");
        let sep = f["delimiter"].as_str().unwrap_or("/");
        let (translated, display) = if let Some(i) = parent {
            let parent = &result[i];
            let suffix = &path[parent.path.len()..];
            let mut translated = parent.server_path.clone();
            translated.extend_from_slice(suffix);
            (
                translated,
                format!("{}{}{}", parent.display, sep, suffix.join(sep)),
            )
        } else {
            (path.clone(), path.join(sep))
        };
        let exact = by_path
            .get(&translated)
            .copied()
            .filter(|i| !used.contains(i));
        let role = || {
            remote
                .iter()
                .enumerate()
                .filter(|(i, r)| r.kind == kind && !r.valid.is_empty() && !used.contains(i))
                .min_by_key(|(_, r)| (r.parts.len(), &r.wire))
                .map(|(i, _)| i)
        };
        let matched = if !eligible {
            None
        } else if kind == "custom" {
            exact
        } else {
            exact
                .filter(|i| remote[*i].kind == kind)
                .or_else(role)
                .or(exact)
        };
        if let Some(i) = matched {
            used.insert(i);
        }
        let writable = eligible && matched.is_none_or(|i| !remote[i].valid.is_empty());
        let display = matched
            .map(|i| network::decode_folder(&remote[i].wire))
            .unwrap_or(display);
        let server_path = matched
            .map(|i| remote[i].parts.clone())
            .unwrap_or(translated);
        paths.insert(path.clone(), result.len());
        result.push(MapFolder {
            id: n(f, "id"),
            name: s(f, "name").into(),
            path,
            server_path,
            display,
            sep: sep.to_owned(),
            remote: matched,
            eligible,
            writable,
            matched: 0,
            missing: 0,
            uncertain: 0,
            local: 0,
        });
    }
    result
}

fn plan(local: &Local, boxes: &[Folder], remote: &[Remote]) -> Plan {
    let mut folders = folder_map(local, boxes);
    let local_boxes: HashMap<_, _> = folders.iter().enumerate().map(|(i, f)| (f.id, i)).collect();
    let mut by_mid: HashMap<&str, Vec<&Remote>> = HashMap::new();
    let mut by_envelope: HashSet<(&str, &str)> = HashSet::new();
    for m in remote {
        by_mid.entry(&m.mid).or_default().push(m);
        by_envelope.insert((&m.sender, &m.subject));
    }
    let mut proposed = BTreeMap::new();
    let mut claims = HashMap::new();
    let mut missing_ids = HashMap::new();
    for m in &local.mail {
        let id = n(m, "id");
        let folder = n(m, "folder_id");
        let f = &folders[local_boxes[&folder]];
        let mid = s(m, "message_id").trim();
        let subject = s(m, "subject");
        let sender = s(m, "sender").to_lowercase();
        let candidates = by_mid.get(mid).map(Vec::as_slice).unwrap_or_default();
        let disposition = if !f.eligible || on(&m["scheduled"]) || s(m, "body_state") == "blocked" {
            Disposition::Local
        } else if !mime::valid_message_id(mid) {
            if by_envelope.contains(&(sender.as_str(), subject))
                || sender.is_empty()
                || subject.is_empty()
            {
                Disposition::Uncertain
            } else {
                Disposition::Missing
            }
        } else if candidates.is_empty() {
            *missing_ids.entry((folder, mid)).or_insert(0usize) += 1;
            Disposition::Missing
        } else {
            let same: Vec<_> = candidates
                .iter()
                .copied()
                .filter(|r| {
                    r.sender == sender
                        && r.subject == subject
                        && ((!r.date.is_empty() && r.date == s(m, "date"))
                            || (r.size > 0 && r.size == n(m, "size")))
                })
                .collect();
            let in_folder: Vec<_> = same
                .iter()
                .copied()
                .filter(|r| Some(r.folder) == f.remote)
                .collect();
            let target = if in_folder.len() == 1 {
                Some(in_folder[0])
            } else if candidates.len() == 1 && same.len() == 1 {
                Some(same[0])
            } else {
                None
            };
            if let Some(r) = target {
                *claims.entry((r.folder, r.uid)).or_insert(0usize) += 1;
                Disposition::Found(r.folder, r.uid)
            } else {
                Disposition::Uncertain
            }
        };
        proposed.insert(id, (folder, disposition));
    }
    let mut cache = Vec::new();
    let mut header_count = 0;
    for m in &local.mail {
        let id = n(m, "id");
        let (folder, status) = proposed.get_mut(&id).unwrap();
        let f = &mut folders[local_boxes[folder]];
        if *status == Disposition::Missing
            && missing_ids
                .get(&(*folder, s(m, "message_id").trim()))
                .is_some_and(|count| *count > 1)
        {
            *status = Disposition::Uncertain;
        }
        if let Disposition::Found(i, u) = status {
            if claims[&(*i, *u)] != 1 {
                *status = Disposition::Uncertain;
            }
        }
        match status {
            Disposition::Found(_, _) => f.matched += 1,
            Disposition::Missing => f.missing += 1,
            Disposition::Uncertain => f.uncertain += 1,
            Disposition::Local => f.local += 1,
        }
        if s(m, "body_state") == "headers" {
            header_count += 1;
            if !matches!(status, Disposition::Found(..)) {
                cache.push(id);
            }
        }
    }
    Plan {
        folders,
        mail: proposed,
        cache,
        header_count,
    }
}

impl Plan {
    fn summary(&self, remote: &[Folder], token: &str) -> Value {
        let matched: usize = self.folders.iter().map(|f| f.matched).sum();
        let mut remaining: Vec<_> = remote.iter().map(|f| f.count).collect();
        for (_, action) in self.mail.values() {
            if let Disposition::Found(folder, _) = action {
                remaining[*folder] = remaining[*folder].saturating_sub(1);
            }
        }
        let linked: HashSet<_> = self.folders.iter().filter_map(|f| f.remote).collect();
        let server_folders: Vec<_> = remote
            .iter()
            .enumerate()
            .filter(|(i, _)| !linked.contains(i))
            .map(|(i, f)| json!({"name":network::decode_folder(&f.wire),"count":remaining[i]}))
            .collect();
        let folders:Vec<_>=self.folders.iter().map(|f|json!({"id":f.id,"name":f.name,"matched":f.matched,
            "missing":f.missing,"uncertain":f.uncertain,"local":f.local,"serverFolder":f.remote.is_some(),
            "serverOther":f.remote.map(|i|remaining[i]).unwrap_or(0),
            "selectable":f.writable && (f.missing>0 || f.remote.is_none())})).collect();
        json!({"token":token,"folders":folders,"matched":matched,"missing":self.folders.iter().map(|f|f.missing).sum::<usize>(),
            "uncertain":self.folders.iter().map(|f|f.uncertain).sum::<usize>(),"cache":self.cache.len(),"headers":self.header_count,
            "serverOnly":remaining.iter().sum::<usize>(),"serverFolders":server_folders})
    }
}

struct Review {
    token: String,
    time: Instant,
    account: Value,
    settings: Value,
    local_hash: String,
    boxes: Vec<Folder>,
    plan: Plan,
}
type Key = (PathBuf, i64);
static REVIEWS: LazyLock<Mutex<HashMap<Key, Review>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn endpoint(args: &Value) -> Value {
    json!({"host":s(args,"host").trim().to_lowercase(),"port":n(args,"port"),"security":s(args,"security"),"username":s(args,"username").trim()})
}
fn checked_target(old: &Value, args: &Value, oauth: bool) -> Result<Value> {
    let ep = endpoint(args);
    ensure!(
        !s(&ep, "host").is_empty()
            && s(&ep, "host").len() < 254
            && !s(&ep, "host")
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "/@?#".contains(c))
            && (1..=65535).contains(&n(&ep, "port"))
            && matches!(s(&ep, "security"), "ssl" | "starttls")
            && !s(&ep, "username").is_empty()
            && s(&ep, "username").len() < 512
            && !s(&ep, "username").chars().any(char::is_control),
        "Bitte IMAP-Server, Verschlüsselung und Benutzername prüfen."
    );
    let mut a = old.clone();
    a["protocol"] = "imap".into();
    a["imap_host"] = ep["host"].clone();
    a["imap_port"] = ep["port"].clone();
    a["imap_security"] = ep["security"].clone();
    a["imap_username"] = ep["username"].clone();
    // The non-empty placeholder selects password authentication only for this candidate.
    a["imap_secret_key"] = if oauth { "" } else { "pending" }.into();
    Ok(a)
}

// Fill gaps in folder trees only when a selected upload needs that path.
fn prepare_upload_folders(
    db: &Connection,
    owner: i64,
    review: &Review,
    selected: &HashSet<i64>,
    server_ids: &[i64],
) -> Result<()> {
    let folders = &review.plan.folders;
    let mut local: HashMap<_, _> = folders
        .iter()
        .map(|f| {
            (
                f.path.clone(),
                (f.id, f.remote.is_some(), f.display.clone()),
            )
        })
        .collect();
    let translated: HashMap<_, _> = folders.iter().map(|f| (f.id, &f.server_path)).collect();
    let remote: HashMap<_, _> = review
        .boxes
        .iter()
        .enumerate()
        .map(|(i, r)| {
            (
                r.parts.clone(),
                (server_ids[i], network::decode_folder(&r.wire)),
            )
        })
        .collect();
    for folder in folders
        .iter()
        .filter(|f| selected.contains(&f.id) && f.remote.is_none())
    {
        let mut parent = None;
        let mut display = String::new();
        let mut prefix = Vec::new();
        for (depth, leaf) in folder.path.iter().enumerate() {
            let path = &folder.path[..=depth];
            prefix.push(leaf.clone());
            let (id, exists, name) = if let Some(existing) = local.get(path) {
                let info = existing.clone();
                if let Some(path) = translated.get(&info.0) {
                    prefix.clone_from(path);
                }
                info
            } else if let Some((id, name)) = remote.get(&prefix) {
                (*id, true, name.clone())
            } else {
                let name = if parent.is_none() {
                    leaf.clone()
                } else {
                    format!("{display}{}{leaf}", folder.sep)
                };
                let id = store::folder(db, Some(owner), &name, "custom", None)?;
                db.execute(
                    "UPDATE folders SET delimiter=? WHERE id=? AND remote_name IS NULL",
                    params![folder.sep, id],
                )?;
                (id, false, name)
            };
            if !exists {
                import_sync::request_folder(db, id, parent, leaf)?;
            }
            local
                .entry(path.to_vec())
                .or_insert_with(|| (id, exists, name.clone()));
            parent = Some(id);
            display = name;
        }
    }
    Ok(())
}

fn apply(
    db: &Connection,
    old: &Value,
    dest: &Value,
    secret_key: &str,
    review: &Review,
    selected: &HashSet<i64>,
    stop: &AtomicBool,
) -> Result<Value> {
    let id = n(old, "id");
    ensure!(
        selected.iter().all(|id| review
            .plan
            .folders
            .iter()
            .any(|f| f.id == *id && f.writable && (f.missing > 0 || f.remote.is_none()))),
        "Die Ordnerauswahl hat sich geändert."
    );
    switch_access::remember(db, old)?;
    db.execute("UPDATE accounts SET protocol='imap',imap_host=?,imap_port=?,imap_security=?,imap_username=?,imap_secret_key=?,
        pop_username='',pop_secret_key='' WHERE id=?",params![s(dest,"imap_host"),n(dest,"imap_port"),s(dest,"imap_security"),s(dest,"imap_username"),secret_key,id])?;
    switch_access::remember(db, &store::account(db, id)?)?;
    // A previous, cancelled upload is never revived by an account change.
    db.execute("DELETE FROM imported_imap_mail WHERE message IN (SELECT id FROM messages WHERE account_id=?)",[id])?;
    db.execute("DELETE FROM import_server_folders WHERE folder IN (SELECT id FROM folders WHERE account_id=?)",[id])?;
    db.execute("DELETE FROM pending_folder_creates WHERE folder_id IN (SELECT id FROM folders WHERE account_id=?)",[id])?;
    db.execute(
        "DELETE FROM folder_jobs WHERE folder_id IN (SELECT id FROM folders WHERE account_id=?)",
        [id],
    )?;
    db.execute("DELETE FROM remote_operations WHERE account_id=?", [id])?;
    db.execute("DELETE FROM protocol_local_stars WHERE message IN (SELECT id FROM messages WHERE account_id=?)",[id])?;
    db.execute("UPDATE messages SET uid=NULL,uidvalidity=NULL,remote_folder_id=NULL,sync_state='local',source_key=CASE
        WHEN source_key GLOB 'imap-header:*' THEN 'switch-local:'||account_id||':'||id ELSE source_key END WHERE account_id=?",[id])?;
    let mut server_ids = vec![0_i64; review.boxes.len()];
    let nonce = Uuid::new_v4();
    // Release the old unique keys while remapping translated standard folder names.
    for f in &review.plan.folders {
        if f.remote.is_some() || (f.eligible && f.name != f.display) {
            db.execute(
                "UPDATE folders SET remote_name=? WHERE id=?",
                params![format!("sioni-switch-{nonce}-{}", f.id), f.id],
            )?;
        }
    }
    for f in &review.plan.folders {
        protocol_switch::check_stop(stop)?;
        if let Some(i) = f.remote {
            let r = &review.boxes[i];
            db.execute(
                "UPDATE folders SET remote_name=?,delimiter=?,uidvalidity=?,last_uid=? WHERE id=?",
                params![r.wire, r.sep, r.valid, r.last, f.id],
            )?;
            server_ids[i] = f.id;
        } else if f.eligible && f.name != f.display {
            db.execute(
                "UPDATE folders SET name=?,remote_name=NULL WHERE id=?",
                params![f.display, f.id],
            )?;
        }
    }
    for (i, r) in review.boxes.iter().enumerate() {
        if server_ids[i] != 0 {
            continue;
        }
        let display = store::FOLDERS
            .iter()
            .find(|(_, k)| *k == r.kind)
            .map(|(name, _)| (*name).to_owned())
            .unwrap_or_else(|| network::decode_folder(&r.wire));
        // Never recycle a distinct local folder (for example a protected Outbox) for a remote mailbox.
        db.execute(
            "INSERT INTO folders(account_id,name,kind,remote_name,delimiter,uidvalidity,last_uid)
            VALUES(?,?,?,?,?,?,?)",
            params![id, display, r.kind, r.wire, r.sep, r.valid, r.last],
        )?;
        server_ids[i] = db.last_insert_rowid();
    }
    prepare_upload_folders(db, id, review, selected, &server_ids)?;
    let generation = import_sync::generation(db, id)?;
    let mut queued = 0;
    let blocked:usize=db.query_row("SELECT count(*) FROM messages WHERE account_id=? AND body_state='blocked'",[id],|r|r.get(0))?;
    for (mid, (folder, action)) in &review.plan.mail {
        protocol_switch::check_stop(stop)?;
        match action {
            Disposition::Found(i, uid) => {
                db.execute("INSERT OR IGNORE INTO protocol_local_stars SELECT id FROM messages WHERE id=? AND starred<>0",[mid])?;
                db.execute("UPDATE messages SET uid=?,uidvalidity=?,remote_folder_id=?,sync_state='synced' WHERE id=?",
                    params![uid.to_string(),review.boxes[*i].valid,server_ids[*i],mid])?;
            }
            Disposition::Missing if selected.contains(folder) => {
                let state:String=db.query_row("SELECT body_state FROM messages WHERE id=?",[mid],|r|r.get(0))?;
                if state=="blocked" {continue;}
                ensure!(state=="full","Ein Nachrichteninhalt konnte nicht vollständig gesichert werden.");
                import_sync::remember(db, *mid, Some(generation))?;
                queued += 1;
            }
            _ => (),
        }
    }
    protocol_switch::check_stop(stop)?;
    Ok(
        json!({"queued":queued,"blocked":blocked,"messages":review.plan.mail.len(),"folders":review.plan.folders.len()}),
    )
}

pub fn run(
    store: &Store,
    args: &Value,
    stop: &AtomicBool,
    show: Progress<'_>,
    preview: bool,
) -> Result<Value> {
    let id = n(args, "account");
    ensure!(id > 0, "Bitte ein POP3-Postfach auswählen.");
    let _guard = protocol_switch::exclusive(store, id, stop)?;
    let mut db = store.db()?;
    let old = store::account(&db, id)?;
    ensure!(
        s(&old, "protocol") == "pop3" && s(&old, "email").eq_ignore_ascii_case(s(args, "email")),
        "Dieses Postfach verwendet kein POP3 mehr."
    );
    let (password, oauth) = switch_access::password(store, &old, args, "imap")?;
    let target = checked_target(&old, args, oauth)?;
    let mut session = network::connect(&target, &password)?;
    let (boxes, messages) = inventory(&mut session, preview, stop, show)?;
    let _ = session.logout();
    protocol_switch::check_stop(stop)?;
    let key = (store.root.clone(), id);
    let timeout = Duration::from_secs(15 * 60);
    if preview {
        let tx = db.transaction()?;
        let local = Local::read(&tx, id)?;
        let result = plan(&local, &boxes, &messages);
        let token = Uuid::new_v4().to_string();
        let summary = result.summary(&boxes, &token);
        let review = Review {
            token,
            time: Instant::now(),
            account: old,
            settings: endpoint(args),
            local_hash: local.fingerprint()?,
            boxes,
            plan: result,
        };
        tx.commit()?;
        let mut pending = REVIEWS.lock().unwrap();
        pending.retain(|_, r| r.time.elapsed() < timeout);
        pending.insert(key, review);
        return Ok(summary);
    }
    let review = {
        let mut pending = REVIEWS.lock().unwrap();
        ensure!(
            pending
                .get(&key)
                .is_some_and(|r| r.token == s(args, "token") && r.time.elapsed() < timeout),
            "Bitte die Vorschau aktualisieren."
        );
        pending.remove(&key).unwrap()
    };
    ensure!(
        review.account == old && review.settings == endpoint(args) && review.boxes == boxes,
        "Das Postfach hat sich geändert. Bitte die Vorschau aktualisieren."
    );
    let selected = args["folders"]
        .as_array()
        .context("Die Ordnerauswahl fehlt.")?
        .iter()
        .map(|v| v.as_i64().context("Ungültige Ordnerauswahl."))
        .collect::<Result<HashSet<_>>>()?;
    let before = Local::read(&db, id)?;
    ensure!(
        before.fingerprint()? == review.local_hash,
        "Der lokale Bestand hat sich geändert. Bitte die Vorschau aktualisieren."
    );
    pop3::cache_for_switch(store, &old, &review.plan.cache, stop, show)?;
    // Validate again under the write lock. Downloading a body may update its size and parsed fields.
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let local = Local::read(&tx, id)?;
    ensure!(
        store::account(&tx, id)? == old
            && local.folders == before.folders
            && local.mail.len() == before.mail.len(),
        "Der lokale Bestand hat sich geändert. Bitte die Vorschau aktualisieren."
    );
    let hydrated: HashSet<_> = review.plan.cache.iter().copied().collect();
    for (a, b) in before.mail.iter().zip(&local.mail) {
        if a == b {
            continue;
        }
        ensure!(
            a["id"] == b["id"]
                && hydrated.contains(&n(a, "id"))
                && s(a, "body_state") == "headers"
                && matches!(s(b,"body_state"),"full"|"blocked")
                && ["folder_id", "scheduled", "message_id", "sender", "subject"]
                    .iter()
                    .all(|k| a[*k] == b[*k]),
            "Der lokale Bestand hat sich geändert. Bitte die Vorschau aktualisieren."
        );
    }
    let shared=!oauth && crate::switch_access::uses_primary(store,&old,&password)?;
    let secret_key = if oauth {
        String::new()
    } else if shared {
        id.to_string()
    } else {
        format!("imap:{id}:{}", Uuid::new_v4())
    };
    let result = apply(&tx, &old, &target, &secret_key, &review, &selected, stop)?;
    if !oauth && !shared {
        profile::save_secret(&store.root, &secret_key, Some(&password))?;
    }
    if let Err(error) = protocol_switch::check_stop(stop).and_then(|_| Ok(tx.commit()?)) {
        if !oauth && !shared {
            let _ = profile::save_secret(&store.root, &secret_key, None);
        }
        return Err(error);
    }
    Ok(result)
}

#[cfg(test)]
#[path = "imap_switch_tests.rs"]
mod tests;
