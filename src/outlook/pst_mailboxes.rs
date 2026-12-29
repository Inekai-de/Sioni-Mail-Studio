//! Make independently verifiable mailbox copies. No network sync or mutations of the source.
use super::{controlled_stream, inspect_pst};
use crate::{
    backup,
    favorite_transfer::Mark,
    mime,
    store::{self, n, on, rows, s, Store},
    transfer::{self, Progress},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

#[cfg(test)]
mod tests;

pub(crate) fn available() -> bool {
    #[cfg(windows)]
    {
        super::classic_outlook_available()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

pub(crate) fn inventory(db: &Connection, owner: i64) -> Result<Value> {
    let owner = (owner != 0).then_some(owner);
    Ok(db.query_row("SELECT count(*),coalesce(sum(size),0),
        count(*) FILTER(WHERE body_state='headers'),
        count(*) FILTER(WHERE body_state NOT IN ('full','headers') OR (body_state='full' AND raw_path=''))
        FROM messages WHERE account_id IS ?", [owner], |r| Ok(json!({
            "count":r.get::<_,i64>(0)?, "bytes":r.get::<_,i64>(1)?,
            "headers":r.get::<_,i64>(2)?, "unavailable":r.get::<_,i64>(3)?
        })))?)
}

fn next_file(directory: &Path, account: &str, suffix: usize) -> PathBuf {
    let safe = mime::clean_name(&account.replace(['/', '\\'], "_"));
    let name = if suffix == 1 {
        safe
    } else {
        format!("{safe} ({suffix})")
    };
    directory.join(format!("{name}.pst"))
}

fn publish(work: &Path, directory: &Path, account: &str, stop: &AtomicBool) -> Result<PathBuf> {
    // Outlook may hold its file briefly after RemoveStore. Never close the user's Outlook.
    let mut temp = tempfile::TempPath::try_from_path(work)?;
    let mut suffix = 1;
    let mut retries = 0;
    loop {
        transfer::check(stop)?;
        let target = next_file(directory, account, suffix);
        match temp.persist_noclobber(&target) {
            Ok(()) => return Ok(target),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                suffix += 1;
                temp = e.path;
            }
            Err(e) if matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) && retries < 50 => {
                temp = e.path;
                retries += 1;
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(e) => {
                return Err(e.error).with_context(|| {
                    format!(
                        "Postfachdatei konnte nicht gespeichert werden: {}",
                        target.display()
                    )
                })
            }
        }
    }
}

pub(super) fn office_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    s.strip_prefix(r"\\?\").unwrap_or(&s).to_owned()
}

struct Plan {
    folders: BTreeMap<i64, Vec<String>>,
    ids: Vec<(i64, i64)>,
    bytes: u64,
}
impl Plan {
    fn read(db: &Connection, owner: i64, name: &str) -> Result<Self> {
        let stats = inventory(db, owner)?;
        ensure!(n(&stats,"headers")==0, "{} Nachrichten sind nur als Kopfzeile vorhanden. Lade die vollständigen Nachrichten über die Offline-Einstellungen und versuche es erneut.", n(&stats,"headers"));
        ensure!(n(&stats,"unavailable")==0, "{} Nachrichten haben kein verfügbares Original. Öffne die betroffenen Nachrichten und prüfe ihren Status.", n(&stats,"unavailable"));
        let owners = HashMap::from([(owner, name.to_owned())]);
        let mut folders = transfer::mapped_folders(db, &owners)?;
        let mut used = HashSet::new();
        for (id, path) in &mut folders {
            ensure!(
                path.len() > 1 && path.len() <= 176,
                "Leerer oder zu tiefer Ordnerpfad ({id})."
            );
            path.remove(0);
            ensure!(
                path.iter().all(|part| !part.trim().is_empty()),
                "Leerer Ordnername ({id})."
            );
            ensure!(
                used.insert(path.iter().map(|s| s.to_lowercase()).collect::<Vec<_>>()),
                "Uneindeutiger Outlook-Ordnerpfad: {}",
                path.join(" / ")
            );
        }
        let mut query = db.prepare(
            "SELECT id,folder_id FROM messages WHERE account_id IS ? ORDER BY folder_id,id",
        )?;
        let ids = query
            .query_map([(owner != 0).then_some(owner)], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (_, folder) in &ids {
            ensure!(
                folders.contains_key(folder),
                "Ordnerzuordnung fehlt ({folder})."
            );
        }
        Ok(Self {
            folders,
            ids,
            bytes: n(&stats, "bytes").max(0) as u64,
        })
    }
    fn write(&self, work: &Path) -> Result<()> {
        let folders: Vec<_> = self
            .folders
            .iter()
            .map(|(id, path)| json!({"id":id.to_string(),"path":path}))
            .collect();
        let mut writer = BufWriter::new(File::create_new(work.join("pst-plan.json"))?);
        serde_json::to_writer(
            &mut writer,
            &json!({
                "folders":folders,"total":self.ids.len(),"bytes":self.bytes,"parentPid":std::process::id()
            }),
        )?;
        writer.flush()?;
        Ok(())
    }
}

// Keep at most two small batches in the private work directory. Large bodies are never
// accumulated for the whole mailbox. Original mail and attachments are read in place.
struct Pages<'a> {
    store: &'a Store,
    db: &'a Connection,
    plan: &'a Plan,
    work: &'a Path,
    next: usize,
    sequence: usize,
    original_bytes: u64,
    proof: BufWriter<File>,
}
impl Pages<'_> {
    fn fill(&mut self, stop: &AtomicBool) -> Result<()> {
        for _ in 0..2 {
            if self.next == self.plan.ids.len() {
                break;
            }
            if self.sequence >= 2
                && self
                    .work
                    .join(format!("page-{:08}.jsonl", self.sequence - 2))
                    .exists()
            {
                break;
            }
            let mut page = tempfile::NamedTempFile::new_in(self.work)?;
            let mut writer = BufWriter::new(page.as_file_mut());
            let mut size = 0;
            let end = self.plan.ids.len().min(self.next + 96);
            while self.next < end && size < 4 * 1024 * 1024 {
                transfer::check(stop)?;
                let (id, folder) = self.plan.ids[self.next];
                let (data, proof) = self.record(id, folder).with_context(|| {
                    format!(
                        "{} · Nachricht {id}",
                        self.plan.folders[&folder].join(" / ")
                    )
                })?;
                self.original_bytes += proof["bytes"]
                    .as_u64()
                    .context("Größe des Originals fehlt.")?;
                size += s(&data, "body").len() + 4096;
                serde_json::to_writer(&mut writer, &data)?;
                writer.write_all(b"\n")?;
                serde_json::to_writer(&mut self.proof, &proof)?;
                self.proof.write_all(b"\n")?;
                self.next += 1;
            }
            writer.flush()?;
            drop(writer);
            self.proof.flush()?;
            page.persist_noclobber(self.work.join(format!("page-{:08}.jsonl", self.sequence)))?;
            self.sequence += 1;
        }
        Ok(())
    }
    fn record(&self, id: i64, folder: i64) -> Result<(Value, Value)> {
        let m=store::one(self.db,"SELECT m.id,m.raw_path,m.body_text,m.body_html,m.subject,m.sender,m.sender_name,
          m.recipient,m.cc,m.bcc,m.date,m.message_id,m.unread,m.category,m.size,m.favorite_starred AS starred,
          (f.kind IN ('drafts','outbox')) AS draft,
          m.favorite_sender,fl.name AS favorite_name,fl.color AS favorite_color
          FROM mail_with_favorites m JOIN folders f ON f.id=m.folder_id LEFT JOIN favorite_labels fl ON fl.id=m.favorite_id WHERE m.id=?",[id])?;
        let rel = s(&m, "raw_path");
        let path = self.store.local_file(rel, "raw")?;
        let orig = rel
            .strip_prefix("raw/")
            .and_then(|s| s.strip_suffix(".eml"))
            .unwrap_or("");
        let sha = if orig.len() == 64 && orig.bytes().all(|b| b.is_ascii_hexdigit()) {
            orig.to_ascii_lowercase()
        } else {
            format!("{:x}", hash_file(&path)?)
        };
        let blocked = self
            .db
            .prepare_cached("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)")?
            .query_row([&sha], |r| r.get::<_, bool>(0))?;
        ensure!(!blocked, "Der Dateischutz hat das Original gesperrt.");
        let bytes = path.metadata()?.len();
        ensure!(
            bytes > 0 && bytes <= mime::MAX_MAIL as u64,
            "Das Original ist leer oder zu groß."
        );
        let mut attachments=rows(self.db,"SELECT filename,content_id,content_type,is_attachment,path,size FROM attachments WHERE message_id=? ORDER BY id",[id])?;
        let mut part_proofs = Vec::with_capacity(attachments.len());
        for a in &mut attachments {
            let path = self.store.local_file(s(a, "path"), "attachments")?;
            ensure!(
                path.metadata()?.len() == n(a, "size") as u64,
                "Anhang fehlt oder seine Größe hat sich geändert: {}",
                s(a, "filename")
            );
            part_proofs.push(json!({"filename":a["filename"],"cid":a["content_id"],"size":a["size"],"sha":format!("{:x}",hash_file(&path)?)}));
            a["path"] = office_path(&path).into();
        }
        let favorite = serde_json::to_value(Mark::from_message(&m))?;
        let html = !s(&m, "body_html").is_empty();
        let item = json!({"id":id.to_string(),"folder":folder.to_string(),"raw":office_path(&path),"sha":sha,"bytes":bytes,
            "subject":m["subject"],"sender":m["sender"],"senderName":m["sender_name"],"to":m["recipient"],"cc":m["cc"],"bcc":m["bcc"],
            "date":m["date"],"mid":m["message_id"],"draft":on(&m["draft"]),"unread":on(&m["unread"]),"category":m["category"],
            "favorite":favorite,"html":html,"body":if html {&m["body_html"]} else {&m["body_text"]},"attachments":attachments});
        let proof = json!({"id":item["id"],"folder":item["folder"],"sha":sha,"bytes":bytes,"subject":item["subject"],
            "unread":item["unread"],"draft":item["draft"],"favorite":item["favorite"],"category":item["category"],"parts":part_proofs});
        Ok((item, proof))
    }
}

fn hash_file(path: &Path) -> Result<sha2::digest::Output<sha2::Sha256>> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    std::io::copy(&mut File::open(path)?, &mut hash)?;
    Ok(hash.finalize())
}

#[cfg(windows)]
fn check_space(directory: &Path, original_bytes: u64) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<_> = directory.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut free = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if ok != 0 {
        ensure!(
            free >= original_bytes,
            "Zu wenig freier Speicher im Ziel. Originale: {} MiB. Frei: {} MiB.",
            original_bytes.div_ceil(1048576),
            free / 1048576
        );
    }
    Ok(())
}

fn copy_one(
    store: &Store,
    owner: i64,
    name: &str,
    directory: &Path,
    c: &AtomicBool,
    show: Progress,
) -> Result<Value> {
    let mut db = store.db()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let plan = Plan::read(&tx, owner, name)?;
    #[cfg(windows)]
    check_space(directory, plan.bytes)?;
    let work = tempfile::Builder::new()
        .prefix(".sioni-pst-")
        .suffix(".partial")
        .tempdir_in(directory)?;
    let path = work.path().join("Postfach.pst");
    plan.write(work.path())?;
    let proof = BufWriter::new(File::create_new(work.path().join("expected.jsonl"))?);
    let mut pages = Pages {
        store,
        db: &tx,
        plan: &plan,
        work: work.path(),
        next: 0,
        sequence: 0,
        original_bytes: 0,
        proof,
    };
    pages.fill(c)?;
    let mut fill = |event: Option<&Value>| {
        if let Some(event) = event {
            show(event.clone());
        }
        pages.fill(c)
    };
    controlled_stream(
        "WriteMailbox",
        &path,
        work.path(),
        Some((c, show)),
        Some(&mut fill),
    )?;
    ensure!(
        pages.next == plan.ids.len(),
        "Outlook hat die Übernahme vorzeitig beendet."
    );
    pages.proof.flush()?;
    let original_bytes = pages.original_bytes;
    drop(pages);
    tx.commit()?;
    transfer::check(c)?;
    inspect_pst(&path)?;
    // A new adapter invocation attaches the closed PST again. Verify actual saved content.
    controlled_stream("VerifyMailbox", &path, work.path(), Some((c, show)), None)?;
    let verified: Value = serde_json::from_slice(&fs::read(work.path().join("verified.json"))?)?;
    ensure!(
        verified["messages"] == json!(plan.ids.len())
            && verified["folders"] == json!(plan.folders.len())
            && verified["bytes"] == json!(original_bytes),
        "Outlook meldet einen unvollständigen Vergleich."
    );
    let saved = publish(&path, directory, name, c)?;
    Ok(json!({"name":name,"path":saved,"count":plan.ids.len(),"folders":plan.folders.len()}))
}

pub(crate) fn export(
    store: &Store,
    owners: &[(i64, String)],
    directory: &Path,
    c: &AtomicBool,
    show: Progress,
) -> Result<Value> {
    ensure!(
        available(),
        "Für Outlook-PST-Kopien wird klassisches Outlook für Windows benötigt."
    );
    ensure!(directory.is_dir(), "Wähle einen vorhandenen Zielordner.");
    let _retain = backup::Retain::new(store)?;
    let mut saved = Vec::new();
    let mut issues = Vec::new();
    let mut count = 0;
    for (index, (owner, name)) in owners.iter().enumerate() {
        if c.load(Ordering::Acquire) {
            break;
        }
        let report = |mut event: Value| {
            event["sourceName"] = name.as_str().into();
            event["sourceIndex"] = (index + 1).into();
            event["sourceCount"] = owners.len().into();
            show(event);
        };
        report(json!({"phase":"pst-plan","label":"Postfach vorbereiten"}));
        match copy_one(store, *owner, name, directory, c, &report) {
            Ok(value) => {
                count += n(&value, "count");
                saved.push(value);
            }
            Err(_) if c.load(Ordering::Acquire) => break,
            Err(error) => issues.push(format!("{name} · {error:#}")),
        }
    }
    Ok(
        json!({"path":directory,"count":count,"files":saved,"issues":issues,"cancelled":c.load(Ordering::Acquire)}),
    )
}
