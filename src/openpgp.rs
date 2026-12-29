use crate::{
    mime,
    store::{self, n, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use lettre::Message;
use mailparse::ParsedMail;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

static KEYRING: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Response {
    ok: bool,
    bytes: Vec<u8>,
    status: String,
}
impl Response {
    fn entries<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a str> {
        self.status
            .lines()
            .filter_map(|l| l.trim_end_matches('\r').strip_prefix("[GNUPG:] "))
            .filter_map(move |l| {
                let (c, v) = l.split_once(' ').unwrap_or((l, ""));
                (c == code).then_some(v)
            })
    }
    fn checked(self) -> Result<Self> {
        if !self.ok {
            let detail = self
                .status
                .lines()
                .filter(|s| !s.starts_with("[GNUPG:]"))
                .take(5)
                .collect::<Vec<_>>()
                .join(" ");
            bail!(
                "OpenPGP konnte den Vorgang nicht abschließen. {}",
                detail.chars().take(450).collect::<String>()
            );
        }
        Ok(self)
    }
}
fn home(_store: &Store) -> Result<PathBuf> {
    let local=crate::profile::keyring_path(&_store.root);
    let dir=if local.is_dir() || _store.root.join("portable.flag").is_file() {
        local
    } else {
        #[cfg(test)]
        let default=_store.root.join("test-openpgp");
        #[cfg(not(test))]
        let default=dirs::data_dir().context("Benutzerprofil fehlt.")?.join("Sioni/MailStudio/OpenPGP");
        default
    };
    fs::create_dir_all(&dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(windows)]
    {
        // GnuPG appends slash-separated filenames and requires conventional Win32 paths.
        if let Some(v) = dir.to_str() {
            if let Some(unc) = v.strip_prefix(r"\\?\UNC\") {
                return Ok(PathBuf::from(format!(r"\\{unc}")));
            }
            if let Some(drive) = v.strip_prefix(r"\\?\") {
                return Ok(PathBuf::from(drive));
            }
        }
    }
    Ok(dir)
}
fn engine() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        Ok(std::env::current_exe()?
            .parent()
            .context("Programmordner fehlt.")?
            .join("OpenPGP/bin/gpg.exe"))
    }
    #[cfg(not(windows))]
    {
        Ok(PathBuf::from("/usr/bin/gpg"))
    }
}
fn read_limited(mut input: impl Read, limit: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    (&mut input)
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "OpenPGP-Daten überschreiten das Größenlimit."
    );
    Ok(bytes)
}
fn run(store: &Store, args: &[&str], data: &[u8], limit: usize) -> Result<Response> {
    let _guard = KEYRING.lock().unwrap_or_else(|e| e.into_inner());
    let mut cmd = Command::new(engine()?);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.arg("--no-options")
        .arg("--homedir")
        .arg(home(store)?)
        .args([
            "--batch",
            "--yes",
            "--no-tty",
            "--status-fd",
            "2",
            "--auto-key-locate",
            "clear",
            "--no-auto-key-retrieve",
            "--no-auto-key-import",
            "--display-charset",
            "utf-8",
            "--utf8-strings",
        ])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .context("Die mitgelieferte OpenPGP-Komponente konnte nicht gestartet werden.")?;
    let mut stdin = child.stdin.take().unwrap();
    let out = child.stdout.take().unwrap();
    let err = child.stderr.take().unwrap();
    std::thread::scope(|t| -> Result<Response> {
        let w = t.spawn(move || stdin.write_all(data));
        let stdout = t.spawn(move || read_limited(out, limit));
        let log = t.spawn(move || read_limited(err, 2 * 1024 * 1024));
        let status = child.wait()?;
        let bytes = stdout.join().unwrap()?;
        let stderr = log.join().unwrap()?;
        if let Err(e) = w.join().unwrap() {
            if status.success() {
                return Err(e.into());
            }
        }
        Ok(Response {
            ok: status.success(),
            bytes,
            status: String::from_utf8_lossy(&stderr).into_owned(),
        })
    })
}
fn fingerprint(v: &str) -> Result<String> {
    ensure!(
        matches!(v.len(), 40 | 64) && v.bytes().all(|b| b.is_ascii_hexdigit()),
        "Ungültiger Fingerabdruck."
    );
    Ok(v.to_ascii_uppercase())
}
fn colon_text(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b.get(i..i + 2) == Some(b"\\x") {
            if let Some(v) = b
                .get(i + 2..i + 4)
                .and_then(|b| std::str::from_utf8(b).ok())
                .and_then(|v| u8::from_str_radix(v, 16).ok())
            {
                out.push(v);
                i += 4;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn inventory(store: &Store, secret: bool) -> Result<Vec<Value>> {
    let mode = if secret {
        "--list-secret-keys"
    } else {
        "--list-keys"
    };
    let out = run(
        store,
        &[
            "--with-colons",
            "--fixed-list-mode",
            "--with-fingerprint",
            mode,
        ],
        &[],
        4 * 1024 * 1024,
    )?
    .checked()?;
    let mut keys = Vec::<Value>::new();
    let mut primary = false;
    for l in String::from_utf8_lossy(&out.bytes).lines() {
        let v: Vec<_> = l.split(':').collect();
        let f = |i| v.get(i).copied().unwrap_or("");
        match f(0) {
            "sec" | "pub" => {
                primary = true;
                keys.push(json!({"fingerprint":"","emails":[],"usable":!matches!(f(1),"r"|"e"|"d"|"i")&&!f(11).contains('D'),"can_sign":f(11).contains('S'),"can_encrypt":f(11).contains('E')}));
            }
            "sub" | "ssb" => primary = false,
            "fpr" if primary => {
                if let Some(k) = keys.last_mut() {
                    k["fingerprint"] = fingerprint(f(9))?.into()
                }
                primary = false;
            }
            "uid" if !matches!(f(1), "r" | "e" | "d" | "i") => {
                let address = mime::address(&colon_text(f(9))).0.to_lowercase();
                if store::valid_email(&address) {
                    if let Some(k) = keys.last_mut() {
                        let a = k["emails"].as_array_mut().unwrap();
                        if !a.iter().any(|e| e == &address) {
                            a.push(address.into());
                        }
                    }
                }
            }
            _ => (),
        }
    }
    Ok(keys)
}
pub fn keyring(store: &Store, db: &Connection, account: i64) -> Result<Value> {
    let mut keys = inventory(store, false)?;
    let private = inventory(store, true)?;
    for k in &mut keys {
        k["secret"] = private
            .iter()
            .any(|p| p["fingerprint"] == k["fingerprint"])
            .into();
    }
    let pins = store::rows(
        db,
        "SELECT address,fingerprint FROM pgp_bindings WHERE account=? ORDER BY address",
        [account],
    )?;
    Ok(json!({"keys":keys,"pins":pins}))
}
fn pin(db: &Connection, account: i64, email: &str) -> Result<Option<String>> {
    Ok(db
        .query_row(
            "SELECT fingerprint FROM pgp_bindings WHERE account=? AND address=? COLLATE NOCASE",
            params![account, email],
            |r| r.get(0),
        )
        .optional()?)
}
pub fn bind(store: &Store, db: &Connection, a: &Value) -> Result<()> {
    let acct = n(a, "account");
    let _ = store::account(db, acct)?;
    let address = s(a, "address").trim().to_lowercase();
    ensure!(
        store::valid_email(&address),
        "Bitte die genaue E-Mail-Adresse angeben."
    );
    let key = s(a, "fingerprint");
    if key.is_empty() {
        db.execute(
            "DELETE FROM pgp_bindings WHERE account=? AND address=?",
            params![acct, address],
        )?;
        return Ok(());
    }
    let fpr = fingerprint(key)?;
    let keys = inventory(store, false)?;
    ensure!(
        keys.iter().any(|k| k["fingerprint"] == fpr
            && store::on(&k["usable"])
            && k["emails"]
                .as_array()
                .is_some_and(|l| l.iter().any(|m| m == &address))),
        "Schlüssel und E-Mail-Adresse passen nicht zusammen oder der Schlüssel ist abgelaufen."
    );
    db.execute("INSERT INTO pgp_bindings(account,address,fingerprint) VALUES(?,?,?) ON CONFLICT(account,address) DO UPDATE SET fingerprint=excluded.fingerprint",params![acct,address,fpr])?;
    Ok(())
}
pub fn create(store: &Store, db: &Connection, a: &Value) -> Result<String> {
    let acct = store::account(db, n(a, "account"))?;
    let email = s(&acct, "email");
    ensure!(
        store::valid_email(email),
        "Für ein eingerichtetes Postfach einen Schlüssel erstellen."
    );
    let pass = s(a, "passphrase");
    ensure!(
        !pass.is_empty() && !pass.contains(['\r', '\n', '\0']),
        "Bitte ein Schlüsselpasswort ohne Zeilenumbruch eingeben."
    );
    let label = s(&acct, "name").replace(['<', '>', '\n', '\r', '\0'], " ");
    let user = format!("{label} <{email}>");
    let out = run(
        store,
        &[
            "--pinentry-mode",
            "loopback",
            "--passphrase-fd",
            "0",
            "--quick-generate-key",
            &user,
            "default",
            "default",
            "2y",
        ],
        pass.as_bytes(),
        1024,
    )?
    .checked()?;
    let fpr = fingerprint(
        out.entries("KEY_CREATED")
            .next()
            .and_then(|s| s.split_whitespace().nth(1))
            .context("Schlüssel wurde nicht bestätigt.")?,
    )?;
    bind(
        store,
        db,
        &json!({"account":n(a,"account"),"address":email,"fingerprint":fpr}),
    )?;
    Ok(fpr)
}
pub fn import(store: &Store, path: &Path) -> Result<()> {
    let data = read_limited(fs::File::open(path)?, 4 * 1024 * 1024)?;
    let out = run(store, &["--import"], &data, 4096)?.checked()?;
    ensure!(
        out.entries("IMPORT_RES").next().is_some(),
        "Keine Schlüssel in der Datei."
    );
    Ok(())
}
pub fn write_file(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("Zielordner fehlt.")?)?;
    tmp.write_all(data)?;
    tmp.flush()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn export(store: &Store, a: &Value) -> Result<()> {
    let f = fingerprint(s(a, "fingerprint"))?;
    let secret = store::on(&a["secret"]);
    let o = run(
        store,
        &[
            "--armor",
            if secret {
                "--export-secret-keys"
            } else {
                "--export"
            },
            &f,
        ],
        &[],
        4 * 1024 * 1024,
    )?
    .checked()?;
    ensure!(!o.bytes.is_empty(), "Kein passender Schlüssel gefunden.");
    write_file(Path::new(s(a, "path")), &o.bytes)
}
fn mode(v: &Value) -> Result<&str> {
    let m = v["pgp"].as_str().unwrap_or("");
    ensure!(
        matches!(m, "" | "sign" | "encrypt" | "both"),
        "Unbekannter OpenPGP-Modus."
    );
    Ok(m)
}
pub(crate) fn mail_parts(raw: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
    let p = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .context("Ungültige MIME-Nachricht.")?;
    let mut outer = Vec::new();
    let mut inner = Vec::new();
    let mut content = false;
    for l in raw[..p].split(|&v| v == b'\n') {
        let l = l.strip_suffix(b"\r").unwrap_or(l);
        if !matches!(l.first(), Some(b' ' | b'\t')) {
            content = l
                .get(..8)
                .is_some_and(|s| s.eq_ignore_ascii_case(b"Content-"))
        }
        let dest = if content { &mut inner } else { &mut outer };
        dest.extend_from_slice(l);
        dest.extend_from_slice(b"\r\n");
    }
    inner.extend_from_slice(b"\r\n");
    inner.extend_from_slice(&raw[p + 4..]);
    Ok((outer, inner))
}
fn crlf(v: &[u8]) -> Vec<u8> {
    let mut b = Vec::with_capacity(v.len());
    for &c in v {
        if c == b'\n' && b.last() != Some(&b'\r') {
            b.push(b'\r')
        }
        b.push(c)
    }
    b
}
fn matched(keys: &[Value], f: &str, email: &str, cap: &str) -> bool {
    keys.iter().any(|k| {
        k["fingerprint"] == f
            && store::on(&k["usable"])
            && store::on(&k[cap])
            && k["emails"].as_array().is_some_and(|a| {
                a.iter()
                    .any(|v| v.as_str().is_some_and(|v| v.eq_ignore_ascii_case(email)))
            })
    })
}
pub fn outgoing(
    store: &Store,
    db: &Connection,
    mail: &Message,
    form: &Value,
    acct: &Value,
    draft: bool,
) -> Result<Vec<u8>> {
    let m = mode(form)?;
    let raw = mail.formatted();
    if m.is_empty() || (draft && m == "sign") {
        return Ok(raw);
    }
    let (mut outer, inner) = mail_parts(&raw)?;
    let account = n(form, "account_id");
    let email = s(acct, "email");
    let keys = inventory(store, false)?;
    let own=pin(db,account,email)?.context("Für das Absenderkonto fehlt der bestätigte eigene Schlüssel unter Einstellungen → OpenPGP.")?;
    let encrypt = m != "sign";
    let sign = !draft && m != "encrypt";
    let own_secrets = inventory(store, true)?;
    ensure!(
        matched(
            &own_secrets,
            &own,
            email,
            if sign { "can_sign" } else { "can_encrypt" }
        ),
        "Der passende eigene private Schlüssel fehlt oder ist nicht verwendbar."
    );
    let mut args = vec!["--armor".to_owned(), "--output".into(), "-".into()];
    if sign {
        args.extend([
            "--local-user".into(),
            own.clone(),
            "--digest-algo".into(),
            "SHA256".into(),
        ]);
    }
    if encrypt {
        let mut addresses: BTreeSet<String> = BTreeSet::new();
        addresses.insert(email.to_lowercase());
        if !draft {
            addresses.extend(
                mail.envelope()
                    .to()
                    .iter()
                    .map(|e| e.to_string().to_lowercase()),
            );
        }
        args.extend(["--trust-model".into(), "always".into()]);
        if !draft && !s(form, "bcc").trim().is_empty() {
            args.push("--throw-keyids".into());
        }
        for e in addresses {
            let f = pin(db, account, &e)?
                .with_context(|| format!("Für {e} fehlt ein bestätigter OpenPGP-Schlüssel."))?;
            ensure!(
                matched(&keys, &f, &e, "can_encrypt"),
                "Der Schlüssel für {e} kann nicht zum Verschlüsseln verwendet werden."
            );
            args.extend(["--recipient".into(), f]);
        }
        if sign {
            args.push("--sign".into());
        }
        args.push("--encrypt".into());
    } else {
        args.push("--detach-sign".into());
    }
    let op = run(
        store,
        &args.iter().map(String::as_str).collect::<Vec<_>>(),
        &inner,
        mime::MAX_MAIL,
    )?
    .checked()?;
    ensure!(
        if encrypt {
            op.entries("END_ENCRYPTION").next().is_some()
        } else {
            op.entries("SIG_CREATED").next().is_some()
        },
        "OpenPGP-Vorgang nicht bestätigt."
    );
    let bound = format!("sioni-{}", uuid::Uuid::new_v4());
    if encrypt {
        write!(outer,"Content-Type: multipart/encrypted; protocol=\"application/pgp-encrypted\";\r\n boundary=\"{bound}\"\r\n\r\n--{bound}\r\nContent-Type: application/pgp-encrypted\r\n\r\nVersion: 1\r\n\r\n--{bound}\r\nContent-Type: application/octet-stream; name=\"encrypted.asc\"\r\n\r\n")?;
    } else {
        write!(outer,"Content-Type: multipart/signed; protocol=\"application/pgp-signature\";\r\n micalg=pgp-sha256; boundary=\"{bound}\"\r\n\r\n--{bound}\r\n")?;
        outer.extend_from_slice(&inner);
        write!(outer,"\r\n--{bound}\r\nContent-Type: application/pgp-signature; name=\"signature.asc\"\r\n\r\n")?;
    }
    outer.extend(crlf(&op.bytes));
    write!(outer, "\r\n--{bound}--\r\n")?;
    ensure!(
        outer.len() <= mime::MAX_MAIL,
        "Die geschützte Nachricht überschreitet 64 MiB."
    );
    Ok(outer)
}
pub fn kind(ctype: &mailparse::ParsedContentType) -> &'static str {
    let protocol = ctype
        .params
        .get("protocol")
        .map(|s| s.as_str())
        .unwrap_or("");
    match ctype.mimetype.to_ascii_lowercase().as_str() {
        "multipart/encrypted" if protocol.eq_ignore_ascii_case("application/pgp-encrypted") => {
            "encrypt"
        }
        "multipart/signed" if protocol.eq_ignore_ascii_case("application/pgp-signature") => "sign",
        _ => "",
    }
}
fn verdict(db: &Connection, m: &Value, r: &Response, signature_expected: bool) -> Result<Value> {
    let sigs: Vec<_> = r.entries("VALIDSIG").collect();
    let bad = [
        "BADSIG",
        "ERRSIG",
        "REVKEYSIG",
        "EXPKEYSIG",
        "EXPSIG",
        "KEYREVOKED",
        "SIGEXPIRED",
        "KEYEXPIRED",
    ]
    .iter()
    .any(|c| r.entries(c).next().is_some());
    if sigs.is_empty() && !bad {
        return Ok(json!({"state":if signature_expected {"invalid"} else {"unsigned"}}));
    }
    if bad || sigs.len() != 1 || r.entries("GOODSIG").count() != 1 {
        return Ok(
            json!({"state":if r.entries("NO_PUBKEY").next().is_some(){"unknown"}else{"invalid"}}),
        );
    }
    let fields: Vec<_> = sigs[0].split_whitespace().collect();
    if !matches!(
        fields.get(7),
        Some(&"8" | &"9" | &"10" | &"11" | &"12" | &"14")
    ) {
        return Ok(json!({"state":"invalid"}));
    }
    let f = fingerprint(fields.get(9).or(fields.first()).copied().unwrap_or(""))?;
    let p = pin(db, n(m, "account_id"), s(m, "sender"))?;
    Ok(
        json!({"state":match p {Some(v) if v==f=>"trusted",Some(_)=>"mismatch",None=>"unconfirmed"},"fingerprint":f}),
    )
}
fn decrypt(store: &Store, mail: &ParsedMail) -> Result<Response> {
    ensure!(
        kind(&mail.ctype) == "encrypt"
            && mail.subparts.len() == 2
            && mail.subparts[0]
                .ctype
                .mimetype
                .eq_ignore_ascii_case("application/pgp-encrypted")
            && mail.subparts[1]
                .ctype
                .mimetype
                .eq_ignore_ascii_case("application/octet-stream"),
        "Ungültiger PGP/MIME-Umschlag."
    );
    let check = mail.subparts[0].get_body()?;
    ensure!(
        check
            .lines()
            .any(|v| v.trim().eq_ignore_ascii_case("Version: 1")),
        "Unbekannte PGP/MIME-Version."
    );
    let out = run(
        store,
        &["--max-output", &mime::MAX_MAIL.to_string(), "--decrypt"],
        &mail.subparts[1].get_body_raw()?,
        mime::MAX_MAIL,
    )?;
    let secure = out.entries("GOODMDC").next().is_some()
        || out.entries("DECRYPTION_INFO").any(|s| {
            s.split_whitespace()
                .nth(2)
                .is_some_and(|n| n.parse::<u32>().is_ok_and(|v| v > 0))
        });
    ensure!(secure&&out.entries("DECRYPTION_OKAY").count()==1&&out.entries("BADMDC").next().is_none()&&out.entries("DECRYPTION_FAILED").next().is_none(),"Die Nachricht ließ sich nicht mit Integritätsschutz entschlüsseln. Schlüssel und Schlüsselpasswort prüfen.");
    Ok(out)
}
fn verify(store: &Store, mail: &ParsedMail) -> Result<Response> {
    ensure!(
        kind(&mail.ctype) == "sign"
            && mail.subparts.len() == 2
            && mail.subparts[1]
                .ctype
                .mimetype
                .eq_ignore_ascii_case("application/pgp-signature"),
        "Ungültige PGP/MIME-Signatur."
    );
    let sig = mail.subparts[1].get_body_raw()?;
    ensure!(sig.len() <= 512 * 1024, "Signatur zu groß.");
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("signature.pgp");
    fs::write(&path, sig)?;
    let data = crlf(mail.subparts[0].raw_bytes);
    run(
        store,
        &[
            "--verify",
            path.to_str().context("Signaturpfad ungültig.")?,
            "-",
        ],
        &data,
        4096,
    )
}
pub fn read(store: &Store, db: &Connection, id: i64) -> Result<Value> {
    let m = store::message(db, id)?;
    let raw = mime::bytes(store, &m)?;
    let mail = mailparse::parse_mail(&raw)?;
    if kind(&mail.ctype) == "sign" {
        let result = verify(store, &mail)?;
        return Ok(json!({"signature":verdict(db,&m,&result,true)?}));
    }
    let out = decrypt(store, &mail)?;
    let inner = mailparse::parse_mail(&out.bytes)?;
    let (content, sig) = if kind(&inner.ctype) == "sign" {
        let r = verify(store, &inner)?;
        (&inner.subparts[0], verdict(db, &m, &r, true)?)
    } else {
        (&inner, verdict(db, &m, &out, false)?)
    };
    let mut v = mime::private_view(db,content, id)?;
    v["signature"] = sig;
    v["screening"] = crate::protection::private_screening(db,id,&m,&v)?;
    v["auto_images"] = (!store::on(&v["screening"]["warn"]) && crate::images::automatic(db, &m)?).into();
    Ok(v)
}
pub fn attachment(
    store: &Store,
    db: &Connection,
    id: i64,
    index: i64,
) -> Result<(String, Vec<u8>)> {
    let m = store::message(db, id)?;
    let raw = mime::bytes(store, &m)?;
    let mail = mailparse::parse_mail(&raw)?;
    if !crate::smime::kind(&mail.ctype).is_empty(){return crate::smime::attachment(store,db,&m,&raw,index);}
    let out = decrypt(store, &mail)?;
    let inner = mailparse::parse_mail(&out.bytes)?;
    let content = if kind(&inner.ctype) == "sign" {
        inner.subparts.first().context("Signierter Inhalt fehlt.")?
    } else {
        &inner
    };
    mime::private_file(content, index)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Mit der ausgelieferten Windows-OpenPGP-Engine in isoliertem Profil"]
    fn protected_message_round_trip_and_tampering() -> Result<()> {
        let d = tempfile::tempdir()?;
        let p = Store::open(d.path())?;
        let db = p.db()?;
        db.execute(
            "INSERT INTO accounts(id,email,name) VALUES(1,'sender@example.test','Sender')",
            [],
        )?;
        let email = "sender@example.test";
        // The test key has no passphrase so real signing and decryption can run unattended.
        let generated = run(
            &p,
            &[
                "--pinentry-mode",
                "loopback",
                "--passphrase-fd",
                "0",
                "--quick-generate-key",
                "Sender <sender@example.test>",
                "default",
                "default",
                "1y",
            ],
            b"\n",
            4096,
        )?
        .checked()?;
        let key = generated
            .entries("KEY_CREATED")
            .next()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap();
        bind(
            &p,
            &db,
            &json!({"account":1,"address":email,"fingerprint":key}),
        )?;
        let fixture = std::env::var_os("SIONI_PGP_FIXTURES").map(PathBuf::from);
        if let Some(dir) = &fixture {
            for (secret, name) in [(false, "public.asc"), (true, "secret.asc")] {
                export(
                    &p,
                    &json!({"fingerprint":key,"secret":secret,"path":dir.join(name)}),
                )?;
            }
        }
        let acct = store::account(&db, 1)?;
        let f = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
        let attachment_path = d.path().join("Projekt.txt");
        fs::write(&attachment_path, b"Echter Dateiinhalt")?;
        for pgp in ["sign", "encrypt", "both"] {
            let form = json!({"account_id":1,"to":email,"subject":"Probe","text":"Vertraulicher Nachrichtentext","files":[{"path":attachment_path}],"pgp":pgp});
            let (msg, _) = crate::compose::build(&p, &db, &form, &acct, false)?;
            let data = outgoing(&p, &db, &msg, &form, &acct, false)?;
            if let Some(dir) = &fixture {
                let mail = mailparse::parse_mail(&data)?;
                if pgp == "sign" {
                    fs::write(dir.join("detached.asc"), mail.subparts[1].get_body_raw()?)?;
                    fs::write(dir.join("signed.bin"), crlf(mail.subparts[0].raw_bytes))?;
                } else {
                    fs::write(
                        dir.join(format!("{pgp}.asc")),
                        mail.subparts[1].get_body_raw()?,
                    )?;
                }
            }
            let id = mime::store_raw(&p, &db, &data, f, Some(1), None, None)?;
            let result = read(&p, &db, id)?;
            if pgp != "encrypt" {
                assert_eq!(result["signature"]["state"], "trusted", "{result}");
            }
            if pgp != "sign" {
                assert!(!String::from_utf8_lossy(&data).contains("Vertraulicher Nachrichtentext"));
                assert_eq!(mime::details(&p, &db, id)?["body_text"], "");
                assert!(s(&result, "body_text").contains("Vertraulicher Nachrichtentext"));
                assert_eq!(attachment(&p, &db, id, 0)?.1, b"Echter Dateiinhalt");
            } else {
                let bad = String::from_utf8(data)?.replace(
                    "Vertraulicher Nachrichtentext",
                    "Manipulierter Nachrichtentext",
                );
                let other = mime::store_raw(&p, &db, bad.as_bytes(), f, Some(1), None, None)?;
                assert_eq!(read(&p, &db, other)?["signature"]["state"], "invalid");
            }
        }
        let form =
            json!({"account_id":1,"to":"fremd@example.test","pgp":"encrypt","text":"Nicht senden"});
        let (msg, _) = crate::compose::build(&p, &db, &form, &acct, false)?;
        assert!(outgoing(&p, &db, &msg, &form, &acct, false).is_err());
        let mut draft = json!({"account_id":1,"to":"noch-offen@example.test","text":"Entwurf","files":[{"path":attachment_path}],"pgp":"both"});
        for _ in 0..3 {
            let saved = crate::compose::deliver(&p, &draft, true)?;
            let id = n(&saved, "id");
            let refs = &saved["file_refs"];
            assert_eq!(refs[0]["secure_message"], id);
            assert!(s(&read(&p, &db, id)?, "body_text").contains("Entwurf"));
            assert_eq!(
                attachment(&p, &db, id, n(&refs[0], "secure_part"))?.1,
                b"Echter Dateiinhalt"
            );
            draft["draft_id"] = id.into();
            draft["files"] = refs.clone();
        }
        let event = crate::organizer::save(
            &db,
            "events",
            &json!({"title":"Geschützte Besprechung","start":"2030-03-10T10:00","end":"2030-03-10T11:00"}),
        )?;
        let invite = json!({"account_id":1,"to":email,"pgp":"both","calendar":{"method":"REQUEST","event":event}});
        let (mail, _) = crate::compose::build(&p, &db, &invite, &acct, false)?;
        let raw = outgoing(&p, &db, &mail, &invite, &acct, false)?;
        let id = mime::store_raw(&p, &db, &raw, f, Some(1), None, None)?;
        let view = read(&p, &db, id)?;
        let file = crate::invitations::CalendarFile::from_args(&view["attachments"][0], "id");
        let invitation = crate::invitations::preview(&p, &db, file)?;
        assert_eq!(invitation["method"], "REQUEST");
        assert_eq!(invitation["title"], "Geschützte Besprechung");
        let reply = json!({"account_id":1,"to":email,"calendar":{"method":"REPLY","secure_message":id,"secure_part":0,"status":"ACCEPTED"}});
        assert!(crate::invitations::build(&p, &db, &reply, &acct)?
            .unwrap()
            .1
            .contains("PARTSTAT=ACCEPTED"));
        // Test the same protected key creation and binding that the settings dialog uses.
        db.execute(
            "INSERT INTO accounts(id,email,name) VALUES(2,'owner@example.test','Owner')",
            [],
        )?;
        let own = create(
            &p,
            &db,
            &json!({"account":2,"passphrase":"Test-Passwort 019"}),
        )?;
        assert_eq!(pin(&db, 2, "owner@example.test")?, Some(own.clone()));
        let path = d.path().join("public.asc");
        export(&p, &json!({"fingerprint":own,"secret":false,"path":path}))?;
        assert!(fs::read_to_string(&path)?.contains("PUBLIC KEY BLOCK"));
        import(&p, &path)?;

        // The transferred keyring must actually decrypt existing PGP/MIME mail.
        let archive = d.path().join("device.sionimail");
        let stop = std::sync::atomic::AtomicBool::new(false);
        crate::backup::export_profile(
            &p,
            &archive,
            "key-transfer-test-password",
            false,
            &stop,
            &|_| {},
        )?;
        let fresh = Store::open(&d.path().join("restored-profile"))?;
        crate::backup::stage(&fresh, &archive, "key-transfer-test-password", &stop)?;
        crate::backup::at_start(&fresh.root)?;
        let fresh = Store::open(&fresh.root)?;
        let decoded = read(&fresh, &fresh.db()?, id)?;
        assert_eq!(decoded["signature"]["state"], "trusted");
        assert!(!decoded["attachments"].as_array().unwrap().is_empty());
        assert_eq!(pin(&fresh.db()?, 2, "owner@example.test")?, Some(own));
        Ok(())
    }
}

// Only key material and trust databases are portable. Never import executable
// gpg options, agent sockets, locks, or caches from a profile archive.
pub fn portable_key_file(name: &str) -> bool {
    if matches!(
        name,
        "pubring.kbx" | "pubring.gpg" | "trustdb.gpg" | "tofu.db"
    ) {
        return true;
    }
    for (prefix, suffix) in [
        ("private-keys-v1.d/", ".key"),
        ("openpgp-revocs.d/", ".rev"),
    ] {
        if let Some(v) = name
            .strip_prefix(prefix)
            .and_then(|v| v.strip_suffix(suffix))
        {
            return v.len() == 40 && v.bytes().all(|b| b.is_ascii_hexdigit());
        }
    }
    false
}
pub fn copy_keyring(store: &Store, destination: &Path) -> Result<usize> {
    fs::create_dir_all(destination)?;
    visit_keyring(store, |relative,path| {
        let target=destination.join(relative);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(path,target)?;Ok(())
    })
}
pub(crate) fn visit_keyring(store:&Store, mut visit:impl FnMut(&str,&Path)->Result<()>)->Result<usize>{
    let _guard=KEYRING.lock().unwrap_or_else(|e| e.into_inner());
    let source=home(store)?;
    let mut count = 0;
    for directory in ["", "private-keys-v1.d", "openpgp-revocs.d"] {
        let dir = source.join(directory);
        if !dir.exists() {
            continue;
        }
        ensure!(!dir.is_symlink(), "Verknüpfung im OpenPGP-Schlüsselbund.");
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            let relative = entry
                .path()
                .strip_prefix(&source)?
                .to_string_lossy()
                .replace('\\', "/");
            if !portable_key_file(&relative) {
                continue;
            }
            ensure!(
                entry.file_type()?.is_file(),
                "Ungültige OpenPGP-Schlüsseldatei."
            );
            visit(&relative,&entry.path())?;
            count += 1;
        }
    }
    Ok(count)
}
