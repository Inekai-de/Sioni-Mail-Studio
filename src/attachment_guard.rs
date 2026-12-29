use crate::{
    mime,
    security_providers::{self, Scan},
    store,
};
use anyhow::{bail, Result};
use rusqlite::{params, Connection};
use serde_json::json;
use std::{
    fmt,
    io::{Cursor, Read},
};

const ARCHIVE_BYTES: u64 = 32 * 1024 * 1024;
const ARCHIVE_FILES: usize = 256;
const ARCHIVE_DEPTH: usize = 3;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum Verdict {
    Clear,
    Unavailable,
    Incomplete,
    Encrypted,
    Blocked,
}

impl Verdict {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Clear => "",
            Self::Blocked => "Vom Virenschutz gesperrt",
            Self::Encrypted => "Inhalt verschlüsselt · Prüfung offen",
            Self::Incomplete => "Archivinhalt nicht vollständig prüfbar",
            Self::Unavailable => "Virenscanner hat kein Ergebnis geliefert",
        }
    }
}

#[derive(Debug)]
pub(crate) struct Blocked(pub String);
impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(Verdict::Blocked.label())?;
        if self.0.is_empty() {
            Ok(())
        } else {
            write!(f, " · {}", self.0)
        }
    }
}
impl std::error::Error for Blocked {}

pub(crate) fn read_file(path: &std::path::Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(mime::MAX_MAIL as u64 + 1)
        .read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= mime::MAX_MAIL,
        "Nachricht überschreitet das Größenlimit von 64 MiB."
    );
    Ok(bytes)
}
pub(crate) fn enabled(db: &Connection) -> Result<bool> {
    Ok(store::on(&store::setting(
        db,
        "guard_attachments",
        json!(true),
    )?))
}

pub(crate) fn inspect(name: &str, data: &[u8]) -> Verdict {
    #[cfg(test)]
    if let Some(result) = TEST_PROVIDER.with(|v| v.get()) {
        return inspect_with(name, data, result);
    }
    inspect_with(name, data, security_providers::scan_attachment)
}

#[cfg(test)]
thread_local! { pub(crate) static TEST_PROVIDER: std::cell::Cell<Option<fn(&[u8], &str)->Scan>> = const { std::cell::Cell::new(None) }; }

fn inspect_with(name: &str, data: &[u8], scan: fn(&[u8], &str) -> Scan) -> Verdict {
    let mut budget = (ARCHIVE_BYTES, ARCHIVE_FILES);
    inspect_part(name, data, scan, 0, &mut budget)
}

fn inspect_part(
    name: &str,
    data: &[u8],
    scan: fn(&[u8], &str) -> Scan,
    depth: usize,
    budget: &mut (u64, usize),
) -> Verdict {
    if data.is_empty() {
        return Verdict::Clear;
    }
    let mut verdict = match scan(data, name) {
        Scan::Blocked => return Verdict::Blocked,
        Scan::Checked => Verdict::Clear,
        Scan::Unavailable => Verdict::Unavailable,
    };
    // Arc contents are inspected in memory. The entry name is never used as a filesystem path.
    let zip = data.starts_with(b"PK\x03\x04")
        || data.starts_with(b"PK\x05\x06")
        || name.to_ascii_lowercase().ends_with(".zip");
    if !zip {
        if data.starts_with(b"7z\xbc\xaf\x27\x1c")
            || data.starts_with(b"Rar!\x1a\x07")
            || data.starts_with(b"\x1f\x8b")
            || data.get(257..262) == Some(b"ustar")
        {
            return Verdict::Incomplete;
        }
        return verdict;
    }
    if depth >= ARCHIVE_DEPTH {
        return Verdict::Incomplete;
    }
    let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(data)) else {
        return Verdict::Incomplete;
    };
    for index in 0..archive.len() {
        if budget.1 == 0 {
            return verdict.max(Verdict::Incomplete);
        }
        budget.1 -= 1;
        let Ok(info) = archive.by_index_raw(index) else {
            return verdict.max(Verdict::Incomplete);
        };
        if info.is_dir() {
            continue;
        }
        if info.encrypted() {
            verdict = verdict.max(Verdict::Encrypted);
            continue;
        }
        let size = info.size();
        if size > budget.0 {
            verdict = verdict.max(Verdict::Incomplete);
            continue;
        }
        let member = mime::clean_name(info.name());
        drop(info);
        let Ok(file) = archive.by_index(index) else {
            verdict = verdict.max(Verdict::Incomplete);
            continue;
        };
        budget.0 -= size;
        let mut decoded = Vec::new();
        if file.take(size + 1).read_to_end(&mut decoded).is_err() || decoded.len() as u64 != size {
            verdict = verdict.max(Verdict::Incomplete);
            continue;
        }
        verdict = verdict.max(inspect_part(&member, &decoded, scan, depth + 1, budget));
        if verdict == Verdict::Blocked {
            break;
        }
    }
    verdict
}

pub(crate) fn record(db: &Connection, id: i64, name: &str, verdict: Verdict) -> Result<()> {
    if id <= 0 {
        return Ok(());
    }
    if verdict == Verdict::Clear {
        db.execute("DELETE FROM mail_file_notices WHERE message=? AND filename=? AND reason<>'Vom Virenschutz gesperrt'",params![id,name])?;
    } else {
        db.execute(
            "INSERT INTO mail_file_notices(message,filename,reason) VALUES(?,?,?)
                    ON CONFLICT(message,filename) DO UPDATE SET reason=excluded.reason
                    WHERE reason<>'Vom Virenschutz gesperrt' AND reason<>excluded.reason",
            params![id, name, verdict.label()],
        )?;
    }
    Ok(())
}

pub(crate) fn for_action(db: &Connection, id: i64, name: &str, data: &[u8]) -> Result<Verdict> {
    check_action(db, id, name, data, false)
}
pub(crate) fn private_action(db: &Connection, id: i64, name: &str, data: &[u8]) -> Result<Verdict> {
    check_action(db, id, name, data, true)
}
fn check_action(
    db: &Connection,
    id: i64,
    name: &str,
    data: &[u8],
    private: bool,
) -> Result<Verdict> {
    // A positive on decrypted content is kept as a message-level flag without a plaintext filename.
    let key = if private { "" } else { name };
    let known:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM mail_file_notices WHERE message=? AND filename=? AND reason='Vom Virenschutz gesperrt')",
        params![id,key],|row|row.get(0))?;
    if known {
        bail!(Blocked(name.into()));
    }
    if !enabled(db)? {
        return Ok(Verdict::Clear);
    }
    let verdict = inspect(name, data);
    if !private || verdict == Verdict::Blocked {
        record(db, id, key, verdict)?;
    }
    if verdict == Verdict::Blocked {
        bail!(Blocked(name.into()));
    }
    Ok(verdict)
}
