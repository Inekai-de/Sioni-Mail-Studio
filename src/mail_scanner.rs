//! Optional loopback-only spamd client; mail transfer requires an explicit local opt-in.
use crate::store::{self, n, on, s, setting, Store};
use anyhow::{anyhow, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream},
    sync::Mutex,
    time::{Duration, Instant},
};

pub const MAX_BYTES: usize = 512 * 1024;
static WORK: Mutex<()> = Mutex::new(());
fn device_consent(create: bool) -> Result<Option<String>> {
    let path = crate::profile::preferences_path()?.with_file_name("scanner-device.json");
    if create && !path.exists() {
        let parent = path.parent().context("Benutzerprofil fehlt.")?;
        std::fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer(&mut tmp, &uuid::Uuid::new_v4().to_string())?;
        tmp.flush()?;
        match tmp.persist_noclobber(&path) {
            Ok(_) => (),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(crate::profile::read_json(&path)?
        .as_str()
        .map(str::to_owned))
}
pub fn enabled(db: &Connection) -> Result<bool> {
    let cfg = setting(db, "scanner_local", json!({}))?;
    if !on(&cfg["enabled"]) {
        return Ok(false);
    }
    Ok(cfg["device"].as_str().is_some_and(|v| !v.is_empty())
        && cfg["device"].as_str() == device_consent(false).ok().flatten().as_deref())
}
fn port(db: &Connection) -> Result<u16> {
    Ok(setting(db, "scanner_local", json!({}))?["port"]
        .as_u64()
        .and_then(|n| u16::try_from(n).ok())
        .filter(|p| *p > 0)
        .unwrap_or(783))
}
fn connect(port: u16) -> Result<TcpStream> {
    for addr in [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ] {
        if let Ok(s) =
            TcpStream::connect_timeout(&SocketAddr::new(addr, port), Duration::from_millis(250))
        {
            s.set_write_timeout(Some(Duration::from_secs(2)))?;
            s.set_read_timeout(Some(Duration::from_secs(2)))?;
            return Ok(s);
        }
    }
    Err(anyhow!("Kein lokaler Filter antwortet auf Port {port}."))
}
fn exchange(port: u16, mail: Option<&[u8]>) -> Result<bool> {
    let mut stream = connect(port)?;
    match mail {
        Some(raw) => {
            ensure!(raw.len() <= MAX_BYTES, "Nachricht zu groß.");
            write!(
                stream,
                "CHECK SPAMC/1.5\r\nContent-length: {}\r\n\r\n",
                raw.len()
            )?;
            stream.write_all(raw)?;
        }
        None => stream.write_all(b"PING SPAMC/1.5\r\n\r\n")?,
    }
    stream.shutdown(Shutdown::Write)?;
    // Cap both the total elapsed time and response size, including slow partial lines.
    let mut response = Vec::new();
    let mut chunk = [0u8; 512];
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        stream.set_read_timeout(Some(
            deadline
                .checked_duration_since(Instant::now())
                .filter(|t| !t.is_zero())
                .context("Zeitlimit des Zusatzfilters erreicht.")?,
        ))?;
        let got = stream.read(&mut chunk)?;
        if got == 0 {
            break;
        }
        response.extend_from_slice(&chunk[..got]);
        ensure!(response.len() <= 8192, "Antwort des Zusatzfilters zu groß.");
        if mail.is_none() && response.contains(&b'\n')
            || response.windows(4).any(|e| e == b"\r\n\r\n")
        {
            break;
        }
    }
    let mut lines = BufReader::new(response.as_slice()).lines();
    let status = lines.next().context("Zusatzfilter ohne Antwort.")??;
    let parts: Vec<_> = status.split_ascii_whitespace().collect();
    ensure!(
        parts.len() == 3
            && parts[0]
                .strip_prefix("SPAMD/1.")
                .is_some_and(|v| !v.is_empty() && v.bytes().all(|x| x.is_ascii_digit()))
            && parts[1] == "0"
            && parts[2] == if mail.is_none() { "PONG" } else { "EX_OK" },
        "Keine gültige Antwort eines spamd-Filters."
    );
    if mail.is_none() {
        return Ok(false);
    }
    for line in lines {
        let line = line?;
        if line.is_empty() {
            break;
        }
        if let Some((key, value)) = line.split_once(':') {
            if key.eq_ignore_ascii_case("Spam") {
                let verdict = value.split(';').next().unwrap_or("").trim();
                if verdict.eq_ignore_ascii_case("true") || verdict.eq_ignore_ascii_case("yes") {
                    return Ok(true);
                }
                if verdict.eq_ignore_ascii_case("false") || verdict.eq_ignore_ascii_case("no") {
                    return Ok(false);
                }
            }
        }
    }
    Err(anyhow!(
        "Der Zusatzfilter lieferte kein verwertbares Urteil."
    ))
}
pub fn probe(number: u16) -> bool {
    number > 0 && exchange(number, None).is_ok()
}
pub fn configure(db: &Connection, a: &Value) -> Result<()> {
    let number = u16::try_from(n(a, "port"))?;
    ensure!(number > 0, "Bitte einen Port von 1 bis 65535 wählen.");
    let active = on(&a["enabled"]);
    if active {
        ensure!(
            probe(number),
            "Kein kompatibler lokaler Spamfilter an diesem Port erreichbar."
        );
    }
    let device = if active { device_consent(true)? } else { None };
    let tx = db.unchecked_transaction()?;
    let prev = setting(&tx, "scanner_local", json!({}))?;
    let rev = n(&prev, "revision").saturating_add(1);
    store::set(
        &tx,
        "scanner_local",
        &json!({"enabled":active,"port":number,"revision":rev,"device":device}),
    )?;
    if !active {
        tx.execute(
            "UPDATE mail_screening SET engine='',retry_at=0 WHERE engine='pending'",
            [],
        )?;
    }
    store::set(&tx, "scanner_state", &Value::Null)?;
    tx.commit()?;
    Ok(())
}
pub fn status(db: &Connection) -> Result<Value> {
    let p = port(db)?;
    Ok(
        json!({"port":p,"enabled":enabled(db)?,"available":probe(p),"last":setting(db,"scanner_state",Value::Null)?}),
    )
}
pub fn tick(store: &Store, db: &Connection) -> Result<usize> {
    let Ok(_guard) = WORK.try_lock() else {
        return Ok(0);
    };
    if !enabled(db)? {
        return Ok(0);
    }
    let config = setting(db, "scanner_local", json!({}))?;
    let now = chrono::Utc::now().timestamp();
    let last = setting(db, "scanner_state", Value::Null)?;
    if s(&last, "result") == "error" && n(&last, "at") + 180 > now {
        return Ok(0);
    }
    let rows=store::rows(db,"SELECT m.id,m.raw_path FROM mail_screening s JOIN messages m ON m.id=s.message JOIN folders f ON f.id=m.folder_id
        WHERE s.engine='pending' AND s.retry_at<=? AND s.reviewed=0 AND f.kind='inbox' AND s.inbound=1 AND m.body_state='full' ORDER BY s.retry_at,s.message LIMIT 3",[now])?;
    let mut moved = 0;
    for m in rows {
        let id = n(&m, "id");
        if setting(db, "scanner_local", json!({}))? != config {
            break;
        }
        let bytes = store.local_file(s(&m, "raw_path"), "raw").and_then(|p| {
            let mut b = Vec::new();
            File::open(p)?
                .take(MAX_BYTES as u64 + 1)
                .read_to_end(&mut b)?;
            Ok(b)
        });
        let verdict = match bytes {
            Ok(b) if b.len() <= MAX_BYTES => exchange(u16::try_from(n(&config, "port"))?, Some(&b)),
            _ => {
                db.execute("UPDATE mail_screening SET engine='skipped' WHERE message=? AND engine='pending'",[id])?;
                continue;
            }
        };
        let tx = db.unchecked_transaction()?;
        if setting(&tx, "scanner_local", json!({}))? != config {
            break;
        }
        match verdict {
            Ok(spam) => {
                let outcome = if spam { "spam" } else { "ham" };
                let changed=tx.execute("UPDATE mail_screening SET engine=? WHERE message=? AND reviewed=0 AND engine='pending'",params![outcome,id])?;
                if spam && changed > 0 && crate::protection::engine_spam(&tx, id)? {
                    moved += 1;
                }
                store::set(&tx, "scanner_state", &json!({"result":outcome,"at":now}))?;
            }
            Err(_) => {
                tx.execute(
                    "UPDATE mail_screening SET retry_at=? WHERE message=?",
                    params![now + 180, id],
                )?;
                store::set(&tx, "scanner_state", &json!({"result":"error","at":now}))?;
                tx.commit()?;
                break;
            }
        }
        tx.commit()?;
    }
    Ok(moved)
}
