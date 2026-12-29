use super::{digest_stream, profile, Connection, File, Path, Result, WrittenFile, WrittenFiles};
use anyhow::{ensure, Context};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet}, fs, io, io::Write, sync::atomic::AtomicBool};
use zeroize::{Zeroize, Zeroizing};

pub(crate) const ENTRY: &str = "credentials.mail.json";
pub(crate) const LIMIT: u64 = 16 * 1024 * 1024;
const LOCAL: &str = "credentials.dpapi.json";

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MailLogins {
    mail: BTreeMap<String, String>,
    windows: BTreeMap<String, String>,
}

impl Drop for MailLogins {
    fn drop(&mut self) {
        for value in self.mail.values_mut() { value.zeroize(); }
    }
}

fn keys(db: &Connection) -> Result<BTreeSet<String>> {
    let mut q = db.prepare("SELECT CAST(id AS TEXT) FROM accounts UNION SELECT 'oauth:'||id FROM accounts
        UNION SELECT imap_secret_key FROM accounts WHERE imap_secret_key<>'' UNION SELECT pop_secret_key FROM accounts WHERE pop_secret_key<>''
        UNION SELECT secret_key FROM protocol_endpoints WHERE secret_key<>''")?;
    let values = q.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(values)
}

fn mailbox_key(key: &str) -> bool {
    let id = |v: &str| v.parse::<i64>().is_ok_and(|n| n>0 && n.to_string()==v);
    let mut parts = key.split(':');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(n), None, None, None) | (Some("oauth"), Some(n), None, None) => id(n),
        (Some("imap"|"pop3"), Some(n), Some(token), None) => id(n) && uuid::Uuid::parse_str(token).is_ok(),
        _ => false,
    }
}

pub(super) fn pack(root: &Path, db: &Connection) -> Result<(Zeroizing<Vec<u8>>, BTreeSet<String>)> {
    let windows = serde_json::from_value(profile::read_json(&root.join(LOCAL))?)?;
    let mut logins = MailLogins { windows, mail: BTreeMap::new() };
    let mut names = BTreeSet::new();
    for key in keys(db)? {
        if !mailbox_key(&key) { continue; }
        if let Some(clear) = logins.windows.get(&key)
            .and_then(|s| STANDARD.decode(s).ok())
            .and_then(|b| profile::crypt(&b,true).ok())
            .map(Zeroizing::new)
        {
            let value = std::str::from_utf8(&clear).context("Postfachanmeldung ist ungültig.")?;
            if !value.is_empty() {
                logins.mail.insert(key.clone(),value.to_owned());
                logins.windows.remove(&key);
                names.insert(key);
            }
        }
    }
    let data = Zeroizing::new(serde_json::to_vec(&logins)?);
    ensure!((data.len() as u64)<=LIMIT, "Anmeldedaten sind zu groß.");
    Ok((data,names))
}

pub(crate) fn protect(bytes: &[u8], mut out: impl Write) -> Result<()> {
    let mut logins: MailLogins = serde_json::from_slice(bytes).map_err(|_|anyhow::anyhow!("Ungültige Postfachanmeldungen in der Sicherung."))?;
    for (key,value) in &logins.mail {
        ensure!(mailbox_key(key) && !logins.windows.contains_key(key), "Ungültige Postfachzuordnung.");
        logins.windows.insert(key.clone(), STANDARD.encode(profile::crypt(value.as_bytes(),false)?));
    }
    serde_json::to_writer(&mut out,&logins.windows)?;
    Ok(())
}

pub(super) fn finish(dir: &Path, m: &mut Value, files: &mut WrittenFiles, stop: &AtomicBool) -> Result<()> {
    // Extraction hashed the original archive entry and persisted only its destination-protected form.
    let path = dir.join(LOCAL);
    fs::rename(dir.join(ENTRY), &path)?;
    let hash = digest_stream(File::open(&path)?, io::sink(), stop)?;
    files.remove(ENTRY);
    files.insert(LOCAL.into(), WrittenFile::new(&path,hash.clone())?);
    let sums = m["files"].as_object_mut().context("Prüfsummen fehlen.")?;
    sums.remove(ENTRY);
    sums.insert(LOCAL.into(),hash.into());
    m["version"]=3.into();
    m["credentials"]="windows".into();
    profile::write_json(&dir.join("manifest.json"),m)
}
