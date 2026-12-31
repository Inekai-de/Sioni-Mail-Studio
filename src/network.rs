use crate::{
    mime, oauth, profile,
    store::{self, folder, n, now, on, one, rows, s, setting, Store},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD_NO_PAD, Engine};
use imap::{
    types::{Flag, NameAttribute},
    Client, Session,
};
use lettre::{
    transport::smtp::authentication::{Credentials, Mechanism},
    SmtpTransport,
};
use native_tls::{TlsConnector, TlsStream};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::{
    collections::HashMap,
    net::{TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
pub type MailSession = Session<TlsStream<TcpStream>>;
struct Xoauth(String);
impl imap::Authenticator for Xoauth {
    type Response = Vec<u8>;
    fn process(&self, challenge: &[u8]) -> Vec<u8> {
        if challenge.is_empty() {
            self.0.as_bytes().to_vec()
        } else {
            vec![]
        }
    }
}
fn smtp_identity(a:&Value)->Value {
    let mut identity=a.clone();
    if s(a,"protocol")=="pop3" || !s(a,"imap_secret_key").is_empty() {
        match s(a,"smtp_host").to_ascii_lowercase().as_str() {
            "smtp.gmail.com"|"smtp.googlemail.com"=>identity["imap_host"]="imap.gmail.com".into(),
            "smtp.office365.com"|"smtp-mail.outlook.com"=>identity["imap_host"]="outlook.office365.com".into(),
            _=>()
        }
    }
    identity
}
pub fn credential(store: &Store, a: &Value) -> Result<String> {
    // Shared credentials are never valid for a standard SMTP dispatch,
    // including automated messages without an approved delegation.
    if n(a,"id")>0 {
        ensure!(!crate::shared_accounts::linked(&store.db()?,n(a,"id"))?,crate::shared_send::DENIED);
    }
    if s(a, "auth_type") == "oauth2" {
        oauth::access(store, &smtp_identity(a))
    } else {
        profile::secret(&store.root, &n(a, "id").to_string())?
            .context("Bitte das Kontopasswort in den Einstellungen eingeben.")
    }
}
pub(crate) fn receive_credential(store: &Store, a: &Value) -> Result<String> {
    if n(a,"id")>0 && s(a,"auth_type")=="oauth2" {
        if let Some(owner)=crate::shared_accounts::parent(&store.db()?,a)? {
            return oauth::access(store,&owner);
        }
    }
    let key=s(a,"imap_secret_key");
    if key.is_empty() { return credential(store,a); }
    crate::switch_access::incoming_password(store,a)
}
pub(crate) fn connect_saved(store:&Store,a:&Value) -> Result<MailSession> {
    if n(a,"id")>0 && s(a,"auth_type")=="oauth2" {
        let db=store.db()?;
        if let Some(owner)=crate::shared_accounts::parent(&db,a)? {
            return crate::shared_accounts::connect(store,&db,a,&owner);
        }
    }
    let secret=zeroize::Zeroizing::new(receive_credential(store,a)?);
    connect(a,&secret)
}
pub(crate) fn imap_socket(a: &Value) -> Result<(TcpStream, TlsConnector)> {
    ensure!(s(a, "protocol") != "pop3", "Dieses Postfach verwendet POP3.");
    let host = s(a, "imap_host");
    let port = u16::try_from(n(a, "imap_port"))?;
    let addrs = (host, port).to_socket_addrs()?;
    let mut stream = None;
    for addr in addrs.take(4) {
        if let Ok(sock) = TcpStream::connect_timeout(&addr, Duration::from_secs(6)) {
            stream = Some(sock);
            break;
        }
    }
    let sock = stream.context("IMAP-Server antwortet nicht.")?;
    sock.set_read_timeout(Some(Duration::from_secs(18)))?;
    sock.set_write_timeout(Some(Duration::from_secs(18)))?;
    let tls = TlsConnector::builder()
        .min_protocol_version(Some(native_tls::Protocol::Tlsv12))
        .build()?;
    Ok((sock, tls))
}
pub fn connect(a: &Value, secret: &str) -> Result<MailSession> {
    let (sock, tls) = imap_socket(a)?;
    let host = s(a, "imap_host");
    let client = match s(a, "imap_security") {
        "ssl" => {
            let mut c = Client::new(
                tls.connect(host, sock)
                    .map_err(|e| anyhow!("IMAP-TLS: {e}"))?,
            );
            c.read_greeting()?;
            c
        }
        "starttls" => {
            let mut plain = Client::new(sock);
            plain.read_greeting()?;
            plain.secure(host, &tls)?
        }
        _ => bail!("Ungesicherte IMAP-Verbindung abgelehnt."),
    };
    authenticate_imap(client, a, secret)
}
pub(crate) fn authenticate_imap<T: Read + Write>(
    client: Client<T>, a: &Value, secret: &str,
) -> Result<Session<T>> {
    if s(a, "auth_type") == "oauth2" && s(a,"imap_secret_key").is_empty() {
        ensure!(oauth::provider(a).is_some(), "OAuth-Server stimmt nicht.");
        let sasl = Xoauth(format!(
            "user={}\x01auth=Bearer {secret}\x01\x01",
            s(a, "email")
        ));
        client
            .authenticate("XOAUTH2", &sasl)
            .map_err(|(err,_)| match err {
                imap::error::Error::No(_)=>crate::shared_accounts::Denied.into(),
                _=>anyhow!("IMAP-Browseranmeldung wurde abgelehnt.")
            })
    } else {
        client.login(crate::switch_access::login(a,"imap"), secret).map_err(|_| {
            anyhow!("IMAP-Anmeldung wurde abgelehnt. Bitte Benutzername und Passwort prüfen.")
        })
    }
}
pub fn smtp(a: &Value, secret: &str) -> Result<SmtpTransport> {
    let host = s(a, "smtp_host");
    let builder = match s(a, "smtp_security") {
        "ssl" => SmtpTransport::relay(host)?,
        "starttls" => SmtpTransport::starttls_relay(host)?,
        _ => bail!("Ungesicherter Versand ist deaktiviert."),
    };
    let oauth = s(a, "auth_type") == "oauth2";
    if oauth {
        ensure!(oauth::provider(&smtp_identity(a)).is_some(), "OAuth-Server stimmt nicht.")
    }
    let mut b = builder
        .port(n(a, "smtp_port").try_into()?)
        .timeout(Some(Duration::from_secs(25)))
        .credentials(Credentials::new(
            s(a, if oauth { "email" } else { "username" }).to_owned(),
            secret.to_owned(),
        ));
    if oauth {
        b = b.authentication(vec![Mechanism::Xoauth2])
    }
    Ok(b.build())
}
pub fn verify(a: &Value, secret: &str) -> Result<()> {
    if s(a, "protocol") == "pop3" {
        crate::pop3::verify(a, secret)?;
    } else {
        let mut session = connect(a, secret)?;
        session.logout()?;
    }
    let smtp_ok = smtp(a, secret)?.test_connection().map_err(|e| {
        if s(a, "auth_type") == "oauth2" && oauth::provider(a) == Some("Microsoft")
            && matches!(e.status().map(u16::from), Some(530 | 534 | 535))
        {
            anyhow!("Der Posteingang ist erreichbar. Microsoft hat die Anmeldung am Postausgang abgelehnt. Bei einem Firmenkonto kann die IT den authentifizierten SMTP-Versand für das Postfach prüfen.")
        } else { e.into() }
    })?;
    ensure!(smtp_ok, "SMTP-Verbindung fehlgeschlagen.");
    Ok(())
}
#[derive(Default)]
struct ServerHint {
    side: String,
    host: String,
    port: u16,
    security: String,
    user: String,
}
pub(crate) fn apply_ispdb(config: &mut Value, xml: &str, email: &str) -> Result<()> {
    use quick_xml::{events::Event, Reader};
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut hint: Option<ServerHint> = None;
    let mut servers = HashMap::<String, ServerHint>::new();
    loop {
        match reader.read_event()? {
            Event::Start(e)
                if matches!(e.name().as_ref(), b"incomingServer" | b"outgoingServer") =>
            {
                let incoming = e.name().as_ref() == b"incomingServer";
                let side = e
                    .attributes()
                    .flatten()
                    .find(|a| a.key.as_ref() == b"type")
                    .and_then(|a| String::from_utf8(a.value.to_vec()).ok())
                    .unwrap_or_default();
                hint = ((incoming && matches!(side.as_str(), "imap" | "pop3"))
                    || (!incoming && side == "smtp"))
                    .then(|| ServerHint {
                        side,
                        ..Default::default()
                    });
            }
            Event::Start(e)
                if hint.is_some()
                    && matches!(
                        e.name().as_ref(),
                        b"hostname" | b"port" | b"socketType" | b"username"
                    ) =>
            {
                let h = hint.as_mut().unwrap();
                let value = reader.read_text(e.name())?;
                match e.name().as_ref() {
                    b"hostname" => h.host = value.to_ascii_lowercase(),
                    b"port" => h.port = value.parse().unwrap_or(0),
                    b"socketType" => {
                        h.security = match value.as_ref() {
                            "SSL" => "ssl",
                            "STARTTLS" => "starttls",
                            _ => "",
                        }
                        .into()
                    }
                    b"username" => h.user = value.into_owned(),
                    _ => (),
                }
            }
            Event::End(e) if matches!(e.name().as_ref(), b"incomingServer" | b"outgoingServer") => {
                if let Some(h) = hint.take() {
                    if h.port > 0 && !h.security.is_empty() && valid_domain(&h.host) {
                        servers.entry(h.side.clone()).or_insert(h);
                    }
                }
            }
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(
        servers.contains_key("imap") && servers.contains_key("smtp"),
        "Keine passenden Server in der Konfiguration."
    );
    for (side, h) in servers {
        config[format!("{side}_host")] = h.host.into();
        config[format!("{side}_port")] = h.port.into();
        config[format!("{side}_security")] = h.security.into();
        if side == "imap" && h.user == "%EMAILLOCALPART%" {
            config["username"] = email.split('@').next().unwrap_or(email).into();
        }
    }
    Ok(())
}
fn valid_domain(v: &str) -> bool {
    v.len() <= 253
        && v.contains('.')
        && v.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
}

pub fn discovery(email: &str, preferred: &str) -> Value {
    let d = email
        .split('@')
        .next_back()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let personal_microsoft = matches!(d.as_str(),
        "outlook.com" | "outlook.de" | "outlook.fr" | "outlook.es" | "outlook.it"
        | "hotmail.com" | "hotmail.de" | "hotmail.fr" | "hotmail.it" | "hotmail.es" | "hotmail.co.uk"
        | "live.com" | "live.de" | "live.fr" | "live.it" | "live.co.uk" | "msn.com");
    let (ih, sh, p, port, security) = match (preferred, d.as_str()) {
        ("Microsoft", _) | ("", _) if preferred == "Microsoft" || personal_microsoft => {
            let smtp = if personal_microsoft { "smtp-mail.outlook.com" } else { "smtp.office365.com" };
            ("outlook.office365.com", smtp, "Microsoft", 587, "starttls")
        }
        ("Google", _) | ("", "gmail.com" | "googlemail.com") => {
            ("imap.gmail.com", "smtp.gmail.com", "Google", 465, "ssl")
        }
        (_, "freenet.de") => ("mx.freenet.de", "mx.freenet.de", "", 465, "ssl"),
        (_, "gmx.de" | "gmx.net" | "gmx.at" | "gmx.ch") => {
            ("imap.gmx.net", "mail.gmx.net", "", 587, "starttls")
        }
        (_, "web.de") => ("imap.web.de", "smtp.web.de", "", 587, "starttls"),
        (_, "t-online.de" | "magenta.de") => (
            "secureimap.t-online.de",
            "securesmtp.t-online.de",
            "",
            465,
            "ssl",
        ),
        (_, "icloud.com" | "me.com" | "mac.com") => {
            ("imap.mail.me.com", "smtp.mail.me.com", "", 587, "starttls")
        }
        (_, "yahoo.de" | "yahoo.com") => {
            ("imap.mail.yahoo.com", "smtp.mail.yahoo.com", "", 465, "ssl")
        }
        _ => ("", "", "", 587, "starttls"),
    };
    let mut config = json!({"email":email,"name":email,"username":email,"enabled":1,"imap_host":ih,"smtp_host":sh,"imap_port":993,"smtp_port":port,"imap_security":"ssl","smtp_security":security,"auth_type":if p.is_empty(){"password"}else{"oauth2"},"provider":p});
    if d == "freenet.de" {
        config["pop3_host"] = "mx.freenet.de".into();
        config["pop3_port"] = 995.into();
        config["pop3_security"] = "ssl".into();
    }
    if ih.is_empty() && valid_domain(&d) {
        let attempt = (|| -> Result<()> {
            let agent = crate::images::agent()?;
            let res = agent
                .get(&format!("https://autoconfig.thunderbird.net/v1.1/{d}"))
                .call()?;
            ensure!(res.status() == 200, "Keine Anbieterkonfiguration.");
            let mut xml = String::new();
            res.into_reader().take(524289).read_to_string(&mut xml)?;
            ensure!(xml.len() <= 524288, "Anbieterkonfiguration zu groß.");
            apply_ispdb(&mut config, &xml, email)
        })();
        if attempt.is_ok() {
            if let Some(provider) = oauth::provider(&config) {
                config["provider"] = provider.into();
                config["auth_type"] = "oauth2".into();
            }
        }
    }
    config
}
pub(crate) fn decode_folder(wire: &str) -> String {
    let mut rest = wire;
    let mut out = String::new();
    while let Some((l, r)) = rest.split_once('&') {
        out.push_str(l);
        if let Some((seq, tail)) = r.split_once('-') {
            if seq.is_empty() {
                out.push('&')
            } else if let Ok(bytes) = STANDARD_NO_PAD.decode(seq.replace(',', "/")) {
                let words: Vec<_> = bytes
                    .chunks_exact(2)
                    .map(|p| u16::from_be_bytes([p[0], p[1]]))
                    .collect();
                out.push_str(&String::from_utf16_lossy(&words))
            } else {
                out.push_str(seq)
            }
            rest = tail;
        } else {
            out.push('&');
            rest = r;
            break;
        }
    }
    out.push_str(rest);
    out
}
pub(crate) fn encode_folder(name: &str) -> String {
    let mut out = String::new();
    let mut run = Vec::new();
    let flush = |s: &mut String, buf: &mut Vec<u8>| {
        if !buf.is_empty() {
            s.push('&');
            s.push_str(&STANDARD_NO_PAD.encode(&*buf).replace('/', ","));
            s.push('-');
            buf.clear();
        }
    };
    for c in name.chars() {
        if c.is_ascii() && !c.is_ascii_control() {
            flush(&mut out, &mut run);
            if c == '&' {
                out.push_str("&-")
            } else {
                out.push(c)
            }
        } else {
            for x in c.encode_utf16(&mut [0; 2]) {
                run.extend_from_slice(&x.to_be_bytes())
            }
        }
    }
    flush(&mut out, &mut run);
    out
}
pub(crate) fn kind(name: &str, attrs: &[NameAttribute<'_>], sep: Option<&str>) -> &'static str {
    let attrs = format!("{attrs:?}").to_lowercase();
    let full = name.to_lowercase();
    let scoped = sep
        .filter(|s| !s.is_empty())
        .and_then(|d| full.split_once(d));
    let leaf = match scoped {
        Some(("inbox" | "[gmail]" | "[google mail]", rest)) => rest,
        Some(_) => "",
        None => &full,
    };
    for (needle, words, k) in [
        ("\\inbox", &["inbox", "posteingang"][..], "inbox"),
        (
            "\\sent",
            &["sent", "sent items", "gesendet", "gesendete objekte"],
            "sent",
        ),
        ("\\drafts", &["drafts", "entwürfe"], "drafts"),
        ("\\junk", &["spam", "junk", "junk e-mail"], "junk"),
        (
            "\\trash",
            &["trash", "papierkorb", "deleted items", "gelöschte objekte"],
            "trash",
        ),
        ("\\archive", &["archive", "archiv", "all mail"], "archive"),
    ] {
        if attrs.contains(needle) || words.contains(&leaf) {
            return k;
        }
    }
    // Some providers omit SPECIAL-USE on e.g. INBOX.spamverdacht.
    // Only the root or a recognised provider namespace may use this fallback.
    match leaf {
        "spamverdacht" | "spam-verdacht" | "junk-e-mail" | "junk mail" | "junk e-mails"
        | "junk email" | "bulk mail" => "junk",
        _ => "custom",
    }
}
// Upgrade existing provider mappings before the first offline view. Keep the
// physical folder, UID bindings and every message intact, including read state.
pub(crate) fn recognize_cached_junk(db: &Connection) -> Result<()> {
    let mut folders = db.prepare(
        "SELECT f.id,f.remote_name,f.delimiter FROM folders f JOIN accounts a ON a.id=f.account_id
         WHERE a.protocol='imap' AND f.kind='custom' AND f.trash_root IS NULL
           AND f.remote_name<>'' AND f.id NOT IN (
              SELECT folder_id FROM folder_jobs UNION ALL SELECT folder FROM import_server_folders
              UNION ALL SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders
           )",
    )?;
    let mut ids = Vec::new();
    let mut cursor = folders.query([])?;
    while let Some(row) = cursor.next()? {
        let wire: String = row.get(1)?;
        let delimiter: Option<String> = row.get(2)?;
        let sep = delimiter.as_deref().or_else(|| {
            // Older profiles may lack the hierarchy delimiter. A reported
            // empty delimiter, on the other hand, means a flat namespace.
            let name = wire.to_ascii_lowercase();
            if name.starts_with("inbox.") { Some(".") }
            else if name.starts_with("inbox/") { Some("/") }
            else { None }
        });
        if kind(&decode_folder(&wire), &[], sep) == "junk" {
            ids.push(row.get::<_, i64>(0)?);
        }
    }
    drop(cursor);
    for id in ids {
        db.execute("UPDATE folders SET kind='junk' WHERE id=?", [id])?;
    }
    Ok(())
}

fn flags(f: &imap::types::Fetch) -> (bool, bool) {
    (
        !f.flags().contains(&Flag::Seen),
        f.flags().contains(&Flag::Flagged),
    )
}
fn junk_keyword(flags: &[Flag<'_>]) -> i64 {
    let has=|name:&str| flags.iter().any(|f|matches!(f,Flag::Custom(k) if k.eq_ignore_ascii_case(name)));
    if has("$NotJunk") || has("NonJunk") { -1 } else if has("$Junk") || has("Junk") { 1 } else { 0 }
}
pub(crate) fn fetch_body<S: Read + Write>(
    client: &mut Session<S>,
    uid: u32,
    size: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>> {
    ensure!(size <= mime::MAX_MAIL, "Mail ist größer als 64 MiB.");
    let mut data = Vec::with_capacity(size.min(1024 * 1024));
    let chunk = 256 * 1024;
    loop {
        ensure!(!cancel.load(Ordering::Relaxed), "Abgebrochen.");
        let limit = (mime::MAX_MAIL + 1 - data.len()).min(chunk);
        let reply = client.uid_fetch(
            uid.to_string(),
            format!("(UID BODY.PEEK[]<{}.{limit}>)", data.len()),
        )?;
        let b = reply
            .iter()
            .find(|f| f.uid == Some(uid))
            .and_then(|f| f.body())
            .context("Nachrichteninhalt fehlt auf dem Server.")?;
        ensure!(
            b.len() <= limit && data.len() + b.len() <= mime::MAX_MAIL,
            "Unzulässige Nachrichtengröße."
        );
        data.extend_from_slice(b);
        if b.len() < limit || size > 0 && data.len() == size {
            break;
        }
    }
    ensure!(
        size == 0 || data.len() == size,
        "Unvollständige Nachricht. Bitte später erneut öffnen."
    );
    Ok(data)
}
pub(crate) fn select_source<S: Read + Write>(
    db: &Connection,
    c: &mut Session<S>,
    folder_id: i64,
    valid: &str,
    edit: bool,
) -> Result<()> {
    let name: String = db.query_row(
        "SELECT remote_name FROM folders WHERE id=?",
        [folder_id],
        |r| r.get(0),
    )?;
    let boxinfo = if edit {
        c.select(&name)?
    } else {
        c.examine(&name)?
    };
    ensure!(
        boxinfo.uid_validity.is_some() && boxinfo.uid_validity.unwrap().to_string() == valid,
        "Der Ordner wurde auf dem Server erneuert. Bitte synchronisieren."
    );
    Ok(())
}
pub fn original_header(store: &Store, db: &Connection, m: &Value, stop: &AtomicBool) -> Result<Vec<u8>> {
    crate::inbox_focus::require_online(db)?;
    let _use = crate::protocol_switch::using(store,n(m,"account_id"))?;
    let a = store::account(db, n(m,"account_id"))?;
    ensure!(on(&a["enabled"]), "Der Original-Header liegt noch auf dem Server. Das Postfach ist offline.");
    if s(&a,"protocol") == "pop3" { return crate::pop3::original_header(store, db, &a, m, stop); }
    let uid: u32 = s(m,"uid").parse().context("Die Nachricht hat noch keine Serverkennung. Bitte das Postfach abgleichen.")?;
    let mut conn = connect_saved(store,&a)?;
    select_source(db,&mut conn,m["remote_folder_id"].as_i64().unwrap_or(n(m,"folder_id")),s(m,"uidvalidity"),false)?;
    let raw = fetch_header(&mut conn,uid,stop)?;
    let _ = conn.logout();
    Ok(raw)
}
pub(crate) fn fetch_header<S: Read + Write>(c: &mut Session<S>, uid: u32, stop: &AtomicBool) -> Result<Vec<u8>> {
    const CHUNK: usize = 32768;
    let mut data = Vec::new();
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "Abruf des Original-Headers abgebrochen.");
        let offset = data.len();
        let part = c.uid_fetch(uid.to_string(), format!("(UID BODY.PEEK[HEADER]<{offset}.{CHUNK}>)"))?;
        let bytes = part.iter().find(|row|row.uid==Some(uid)).and_then(|row|row.header()).context("Der Original-Header ist auf dem Server nicht verfügbar.")?;
        ensure!(offset + bytes.len() <= mime::MAX_MAIL, "Der Original-Header übersteigt das Nachrichtenlimit.");
        data.extend_from_slice(bytes);
        // A separator can straddle two chunks.
        if mime::header_end(&data[offset.saturating_sub(3)..]).is_some() && mime::header_end(&data).is_some() { return Ok(data); }
        ensure!(bytes.len() == CHUNK, "Der Server hat einen unvollständigen Header geliefert.");
    }
}
pub fn body(store: &Store, id: i64, cancel: &AtomicBool) -> Result<()> {
    let db = store.db()?;
    let m = store::message(&db, id)?;
    match s(&m, "body_state") {
        "full" => return Ok(()),
        "headers" => (),
        _ => bail!("Der Inhalt ist blockiert oder auf dem Server nicht mehr verfügbar."),
    }
    crate::inbox_focus::require_online(&db)?;
    let _use = crate::protocol_switch::using(store, n(&m, "account_id"))?;
    if db.query_row("SELECT body_state='full' FROM messages WHERE id=?",[id],|r| r.get::<_,bool>(0))? {return Ok(());}
    let a = store::account(&db, n(&m, "account_id"))?;
    if s(&a, "protocol") == "pop3" {
        return crate::pop3::body(store, &a, &m, cancel);
    }
    let mut c = connect_saved(store,&a)?;
    select_source(
        &db,
        &mut c,
        m["remote_folder_id"].as_i64().unwrap_or(n(&m, "folder_id")),
        s(&m, "uidvalidity"),
        false,
    )?;
    let buf = fetch_body(
        &mut c,
        s(&m, "uid").parse()?,
        n(&m, "size") as usize,
        cancel,
    )?;
    mime::store_raw(
        store,
        &db,
        &buf,
        n(&m, "folder_id"),
        Some(n(&a, "id")),
        Some(id),
        None,
    )?;
    if s(&m, "folder_kind") == "inbox" || crate::rules::pending(&m) {
        crate::rules::incoming(&db, &[id], true)?;
    }
    let _ = c.logout();
    Ok(())
}
fn flush_flags_and_deletes<S: Read + Write>(
    db: &Connection,
    c: &mut Session<S>,
    ops: &[Value],
    can_delete: bool,
    cancel: &AtomicBool,
    issues: &mut Vec<String>,
) -> Result<()> {
    let mut batches =
        std::collections::BTreeMap::<(i64, String, String, String), Vec<&Value>>::new();
    for op in ops
        .iter()
        .filter(|o| matches!(s(o, "operation"), "flag_unread" | "flag_starred" | "delete"))
    {
        batches
            .entry((
                n(op, "source_folder_id"),
                s(op, "uidvalidity").into(),
                s(op, "operation").into(),
                s(op, "payload").into(),
            ))
            .or_default()
            .push(op);
    }
    for ((folder, valid, operation, payload), batch) in batches {
        for chunk in batch.chunks(200) {
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let result = (|| -> Result<()> {
                let values: Value = serde_json::from_str(&payload)?;
                let uids = chunk
                    .iter()
                    .map(|o| s(o, "uid").parse::<u32>())
                    .collect::<std::result::Result<Vec<_>, _>>()?;
                ensure!(uids.iter().all(|u| *u > 0), "Ungültige Nachrichtenkennung.");
                select_source(db, c, folder, &valid, true)?;
                let set = csv_uids(&uids);
                if operation == "delete" {
                    ensure!(can_delete, "Gezieltes Löschen benötigt IMAP UIDPLUS oder IMAP4rev2.");
                    c.uid_store(&set, "+FLAGS.SILENT (\\Deleted)")?;
                    c.uid_expunge(&set)?;
                } else {
                    let unread = operation == "flag_unread";
                    let active = on(&values["value"]) ^ unread;
                    let sign = if active { "+" } else { "-" };
                    let flag = if unread { "\\Seen" } else { "\\Flagged" };
                    c.uid_store(&set, format!("{sign}FLAGS.SILENT ({flag})"))?;
                }
                let tx = db.unchecked_transaction()?;
                for op in chunk {
                    tx.execute(
                        "DELETE FROM remote_operations WHERE id=? AND payload=?",
                        params![n(op, "id"), payload],
                    )?;
                    tx.execute("UPDATE messages SET sync_state='synced' WHERE id=? AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id)",[n(op,"message_id")])?;
                }
                tx.commit()?;
                Ok(())
            })();
            if let Err(e) = result {
                for op in chunk {
                    db.execute(
                        "UPDATE remote_operations SET error=? WHERE id=? AND payload=?",
                        params![e.to_string(), n(op, "id"), payload],
                    )?;
                }
                if issues.len() < 8 {
                    issues.push(e.to_string())
                }
            }
        }
    }
    Ok(())
}
pub(crate) fn flush<S: Read + Write>(
    db: &Connection,
    c: &mut Session<S>,
    aid: i64,
    cancel: &AtomicBool,
    issues: &mut Vec<String>,
    selected: Option<&str>,
) -> Result<()> {
    let caps = c.capabilities()?;
    let can_move = caps.has_str("MOVE") || caps.has_str("IMAP4rev2");
    let can_delete = caps.has_str("UIDPLUS") || caps.has_str("IMAP4rev2");
    let ops=rows(db,"SELECT * FROM remote_operations o WHERE account_id=?1 AND NOT EXISTS(SELECT 1 FROM messages waiting WHERE waiting.id=o.message_id AND waiting.uid IS NULL AND waiting.sync_state='awaiting-uid') AND (?2 IS NULL OR message_id IN (SELECT value FROM json_each(?2))) ORDER BY operation NOT LIKE 'flag_%',id",params![aid,selected])?;
    flush_flags_and_deletes(db, c, &ops, can_delete, cancel, issues)?;
    for op in ops
        .into_iter()
        .filter(|o| !matches!(s(o, "operation"), "flag_unread" | "flag_starred" | "delete"))
    {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let result = (|| -> Result<()> {
            let current: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE id=? AND payload=? AND source_folder_id=? AND uidvalidity=? AND uid=?)",
                params![n(&op,"id"),s(&op,"payload"),n(&op,"source_folder_id"),s(&op,"uidvalidity"),s(&op,"uid")], |r|r.get(0))?;
            if !current { return Ok(()); }
            let uid = s(&op, "uid").parse::<u32>()?;
            let payload: Value = serde_json::from_str(s(&op, "payload"))?;
            if s(&op, "operation") == "move"
                && n(&payload, "folder_id") == n(&op, "source_folder_id")
            {
                let tx = db.unchecked_transaction()?;
                tx.execute(
                    "DELETE FROM remote_operations WHERE id=? AND payload=?",
                    params![n(&op, "id"), s(&op, "payload")],
                )?;
                tx.execute("UPDATE messages SET sync_state='synced' WHERE id=? AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id)",[n(&op,"message_id")])?;
                tx.commit()?;
                return Ok(());
            }
            select_source(
                db,
                c,
                n(&op, "source_folder_id"),
                s(&op, "uidvalidity"),
                true,
            )?;
            let mid = n(&op, "message_id");
            let mut rebind = None;
            let mut identity = Value::Null;
            match s(&op, "operation") {
                "flag_unread" | "flag_starred" => {
                    let unread = s(&op, "operation") == "flag_unread";
                    let active = on(&payload["value"]) ^ unread;
                    c.uid_store(
                        uid.to_string(),
                        format!(
                            "{}FLAGS.SILENT ({})",
                            if active { "+" } else { "-" },
                            if unread { "\\Seen" } else { "\\Flagged" }
                        ),
                    )?;
                }
                "move" => {
                    ensure!(can_move, "Der Server unterstützt IMAP MOVE nicht.");
                    let dest = n(&payload, "folder_id");
                    let f = one(
                        db,
                        "SELECT * FROM folders WHERE id=? AND account_id=?",
                        params![dest, aid],
                    )?;
                    let mut name = s(&f, "remote_name").to_owned();
                    if name.is_empty() {
                        name = match s(&f, "kind") {
                            "archive" => "Archive",
                            "trash" => "Trash",
                            "junk" => "Junk",
                            "drafts" => "Drafts",
                            "sent" => "Sent",
                            "inbox" => "INBOX",
                            _ => s(&f, "name"),
                        }
                        .into();
                        name = encode_folder(&name);
                        // IMAP INBOX exists even before its first local folder mapping.
                        if s(&f, "kind") != "inbox" {
                            c.create(&name)?;
                        }
                        db.execute(
                            "UPDATE folders SET remote_name=? WHERE id=?",
                            params![name, dest],
                        )?;
                    }
                    if mid > 0 {
                        let mut m = one(
                            db,
                            "SELECT message_id,size,raw_path,move_digest,body_state FROM messages WHERE id=?",
                            [mid],
                        )?;
                        if s(&m, "raw_path").is_empty() && s(&m, "move_digest").is_empty() {
                            ensure!(s(&m,"body_state")=="headers","Blockierte Mail kann ohne bekannte Serveridentität nicht verschoben werden.");
                            // The same bounded header, Message-ID and size are used when
                            // rebinding a MOVE without COPYUID. Attachments are not needed.
                            let response = c.uid_fetch(uid.to_string(), "(UID BODY.PEEK[HEADER]<0.16384>)")?;
                            let header = response.iter().find(|row| row.uid == Some(uid))
                                .and_then(|row| row.header()).context("Kopfzeile nicht verfügbar.")?;
                            let hash = format!("header:{}", mime::digest(header));
                            db.execute(
                                "UPDATE messages SET move_digest=? WHERE id=?",
                                params![hash, mid],
                            )?;
                            m["move_digest"] = hash.into();
                        }
                        identity = m;
                    }
                    let wire = name.replace('\\', "\\\\").replace('"', "\\\"");
                    ensure!(
                        !wire.chars().any(char::is_control),
                        "Ungültiger Zielordner."
                    );
                    let resp =
                        c.run_command_and_read_response(format!("UID MOVE {uid} \"{wire}\""))?;
                    let resp = String::from_utf8_lossy(&resp);
                    let copy = resp
                        .split_once("[COPYUID ")
                        .and_then(|(_, b)| b.split_once(']'))
                        .and_then(|(v, _)| {
                            let v: Vec<_> = v.split_whitespace().collect();
                            (v.len() == 3
                                && v[1] == uid.to_string()
                                && v[0].parse::<u32>().is_ok()
                                && v[2].parse::<u32>().is_ok())
                            .then(|| (v[0].to_owned(), v[2].to_owned()))
                        });
                    rebind = Some((dest, copy));
                }
                _ => bail!("Unbekannte vorgemerkte Serveraktion."),
            }
            let tx = db.unchecked_transaction()?;
            if let Some((dest, copy)) = rebind {
                let (v, u) = copy
                    .map(|(v, u)| (Some(v), Some(u)))
                    .unwrap_or((None, None));
                let remaining = tx.execute("UPDATE messages SET remote_folder_id=?,uidvalidity=?,uid=?,sync_state=CASE WHEN ? IS NULL THEN 'awaiting-uid' ELSE 'synced' END WHERE id=?",params![dest,v,u,u,mid])?;
                if u.is_some() {
                    tx.execute("UPDATE remote_operations SET source_folder_id=?,uidvalidity=?,uid=? WHERE message_id=?",params![dest,v,u,mid])?;
                } else if remaining > 0 {
                    // The previous UID is spent. The local folder holds the latest filing intent.
                    // Rebinding the new UID queues any compensating move, including a concurrent undo.
                    tx.execute("DELETE FROM remote_operations WHERE message_id=? AND operation='move' AND source_folder_id=? AND uidvalidity=? AND uid=?",
                        params![mid,n(&op,"source_folder_id"),s(&op,"uidvalidity"),s(&op,"uid")])?;
                } else if mid > 0 {
                    let purged = tx.execute("DELETE FROM remote_operations WHERE message_id=? AND operation='delete'", [mid])?;
                    if purged > 0 {
                        tx.execute("INSERT OR REPLACE INTO purge_identity(id,account_id,folder_id,message_id,size,raw_path,move_digest) VALUES(?,?,?,?,?,?,?)",
                            params![mid,aid,dest,s(&identity,"message_id"),n(&identity,"size"),s(&identity,"raw_path"),s(&identity,"move_digest")])?;
                    }
                }
            }
            tx.execute(
                "DELETE FROM remote_operations WHERE id=? AND payload=?",
                params![n(&op, "id"), s(&op, "payload")],
            )?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(e) = result {
            db.execute(
                "UPDATE remote_operations SET error=? WHERE id=?",
                params![e.to_string(), n(&op, "id")],
            )?;
            if issues.len() < 8 {
                issues.push(e.to_string())
            }
        }
    }
    Ok(())
}
pub fn sync_marked(
    store: &Store,
    ids: &[i64],
    cancel: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    let db = store.db()?;
    let selected = serde_json::to_string(ids)?;
    let accounts=rows(&db,"SELECT a.* FROM accounts a WHERE enabled=1 AND id IN(SELECT account_id FROM remote_operations WHERE message_id IN(SELECT value FROM json_each(?))) ORDER BY id",[&selected])?;
    let mut issues = vec![];
    for a in accounts {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        progress(json!({"label":format!("Nachrichtenstatus abgleichen · {}",s(&a,"email"))}));
        let result = (|| -> Result<()> {
            let _use = crate::protocol_switch::using(store, n(&a, "id"))?;
            let a = store::account(&db, n(&a, "id"))?;
            if s(&a, "protocol") == "pop3" { return Ok(()); }
            let mut client = connect_saved(store,&a)?;
            flush(
                &db,
                &mut client,
                n(&a, "id"),
                cancel,
                &mut issues,
                Some(&selected),
            )?;
            let _ = client.logout();
            Ok(())
        })();
        if let Err(e) = result {
            issues.push(format!("{}: {e}", s(&a, "email")));
        }
    }
    Ok(json!({"issues":issues,"cancelled":cancel.load(Ordering::Relaxed)}))
}
pub fn sync(
    store: &Store,
    a: &Value,
    cancel: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    let _use = crate::protocol_switch::using(store, n(a, "id"))?;
    let current = store::account(&store.db()?, n(a, "id"))?;
    let a = &current;
    if s(a, "protocol") == "pop3" {
        let c = crate::pop3::connect(a, &crate::pop3::credential(store, a)?)?;
        return crate::pop3::sync_session(store, a, c, cancel, progress);
    }
    let c = connect_saved(store,a)?;
    sync_session(store, a, c, cancel, progress)
}
pub(crate) fn sync_session<S: Read + Write>(
    store: &Store,
    a: &Value,
    c: Session<S>,
    cancel: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    imap_inventory(store, a, c, cancel, progress, false)
}
pub(crate) fn imap_inventory<S: Read + Write>(
    store: &Store,
    a: &Value,
    mut c: Session<S>,
    cancel: &AtomicBool,
    progress: &dyn Fn(Value),
    before_pop: bool,
) -> Result<Value> {
    let db = store.db()?;
    let aid = n(a, "id");
    let local_read_status:bool=db.query_row("SELECT local_read_status FROM accounts WHERE id=?", [aid], |row| row.get(0))?;
    let merged_account=db.query_row("SELECT EXISTS(SELECT 1 FROM import_folder_merges g JOIN folders f ON f.id=g.source WHERE f.account_id=?)",[aid],|r|r.get::<_,bool>(0))?;
    let mut issues = Vec::new();
    let mut upload_issues=Vec::new();
    if !before_pop {
        crate::mailboxes::flush(&db, &mut c, aid, cancel, &mut issues)?;
        let queued = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM import_server_folders q JOIN folders f ON f.id=q.folder WHERE f.account_id=? AND q.paused=0)",
            [aid], |r| r.get::<_, bool>(0),
        )?;
        if queued {
            progress(json!({"label":"Importordner auf dem IMAP-Server anlegen", "importUploadAccount":aid}));
        }
        if let Err(e) = crate::import_sync::folders(&db, &mut c, aid, cancel) {
            upload_issues.push(format!("Importordner · {e}"));
        }
        flush(&db, &mut c, aid, cancel, &mut issues, None)?;
    }
    // An interrupted RENAME must reconcile the same local folder IDs before importing the new paths.
    let uncertain=rows(&db,"SELECT j.source,j.target FROM folder_jobs j JOIN folders f ON f.id=j.folder_id WHERE f.account_id=? AND j.started=1",[aid])?;
    let deleted=rows(&db,"SELECT id,remote_name FROM folders WHERE account_id=? AND trash_root=id AND remote_name IS NOT NULL",[aid])?;
    let names = c.list(None, Some("*"))?;
    let mut boxes = Vec::new();
    if before_pop {
        for e in names.iter().filter(|e| e.attributes().contains(&NameAttribute::NoSelect)) {
            let wire = e.name();
            let name = decode_folder(wire);
            let id = folder(&db, Some(aid), &name, "custom", Some(wire))?;
            db.execute("UPDATE folders SET delimiter=? WHERE id=?",params![e.delimiter().unwrap_or(""), id])?;
        }
    }
    for e in names
        .iter()
        .filter(|e| !e.attributes().contains(&NameAttribute::NoSelect))
    {
        let wire = e.name().to_owned();
        let sep = e.delimiter().unwrap_or("");
        if !before_pop && uncertain.iter().any(|j| {
            ["source", "target"]
                .iter()
                .map(|key| s(j, key))
                .any(|p| !p.is_empty() && crate::mailboxes::in_tree(p, &wire, sep))
        }) {
            continue;
        }

        let name = decode_folder(&wire);
        let k = kind(&name, e.attributes(), e.delimiter());
        boxes.push((wire, name, k, e.delimiter().unwrap_or("").to_owned()));
    }
    if before_pop && !boxes.iter().any(|(wire,_,_,_)| wire.eq_ignore_ascii_case("INBOX")) {
        boxes.push(("INBOX".into(),"INBOX".into(),"inbox","/".into()));
    }
    boxes.sort_by_key(|(_, _, k, _)| match *k {
        "inbox" => 0,
        "sent" => 1,
        "junk" | "trash" => 3,
        _ => 2,
    });
    let mut imported = 0;
    let mut last = Instant::now() - Duration::from_secs(1);
    let mut downloaded = 0usize;
    let mut arrival_ids = Vec::new();
    let mut offline_budget = 12;
    let local_engine = crate::mail_scanner::enabled(&db)?;
    let mut guard_budget = 2;
    let body_filters = crate::rules::body_filters(&db, aid)?;
    let offline = on(&setting(&db, "offline_bodies", json!(false))?) && !crate::offline_mail::configured(&db,aid)?;
    let mut legacy_headers = 80usize;
    let mut structure_budget = 120usize;
    let mut ask_structure = true;
    let total_folders = boxes.len();
    for (index, (wire, name, k, delimiter)) in boxes.into_iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let folder_result = (|| -> Result<()> {
            let display = store::FOLDERS
                .iter()
                .find(|(_, v)| *v == k)
                .map(|x| x.0)
                .unwrap_or(&name);
            let fid = folder(&db, Some(aid), display, k, Some(&wire))?;
            db.execute(
                "UPDATE folders SET delimiter=?1 WHERE id=?2 AND delimiter IS NOT ?1",
                params![delimiter, fid],
            )?;
            if k == "custom" {
                if let Some(root) = deleted
                    .iter()
                    .find(|f| crate::mailboxes::in_tree(s(f, "remote_name"), &wire, &delimiter))
                {
                    db.execute(
                        "UPDATE folders SET trash_root=?1 WHERE id=?2 AND trash_root IS NOT ?1",
                        params![n(root, "id"), fid],
                    )?;
                }
            }
            if before_pop {
                progress(json!({"label":format!("IMAP-Ordner lesen · {name}"), "current":index, "total":total_folders}));
            }
            let info = c.examine(&wire)?;
            let valid = info.uid_validity.context("UIDVALIDITY fehlt")?.to_string();
            let previous_uid: Option<u32> = if k=="inbox" && !before_pop {
                use rusqlite::OptionalExtension;
                db.query_row("SELECT last_uid FROM folders WHERE id=? AND uidvalidity=?", params![fid,valid], |r|r.get(0)).optional()?
            } else { None };
            let server = c.uid_search("ALL")?;
            let logical=crate::import_sync::logical_folder(&db,fid)?;
            let has_imports=logical!=fid || db.query_row("SELECT EXISTS(SELECT 1 FROM imported_imap_mail) AND (EXISTS(SELECT 1 FROM messages m JOIN imported_imap_mail q ON q.message=m.id WHERE m.folder_id=?1) OR EXISTS(SELECT 1 FROM imported_imap_mail WHERE attempt_folder=?2))",params![logical,fid],|r|r.get::<_,bool>(0))?;
            let received=crate::store::received_kind(k);
            let known:HashMap<u32,Value>=rows(&db,"SELECT id,uid,starred,EXISTS(SELECT 1 FROM protocol_local_stars WHERE message=messages.id) AS keep_star,(body_state='headers' AND attachment_checked=0) AS needs_structure FROM messages WHERE COALESCE(remote_folder_id,folder_id)=? AND uidvalidity=? AND uid IS NOT NULL",params![fid,valid])?.into_iter().filter_map(|v|Some((s(&v,"uid").parse().ok()?,v))).collect();
            let deleted = rows(&db,"SELECT uid FROM remote_operations WHERE account_id=?1 AND source_folder_id=?2 AND uidvalidity=?3 AND operation='delete' UNION SELECT uid FROM import_merged_uids WHERE folder=?2 AND validity=?3",params![aid,fid,valid])?
                .iter().filter_map(|v|s(v,"uid").parse::<u32>().ok()).collect::<std::collections::HashSet<_>>();
            let calendar_box=if k=="inbox" {"INBOX"} else {wire.as_str()};
            let hidden = crate::calendar_transport::hidden(&db,aid,calendar_box,&valid)?;
            let mut uids: Vec<_> = server
                .iter()
                .filter(|uid| !known.contains_key(uid) && !deleted.contains(uid) && !hidden.contains(uid))
                .copied()
                .collect();
            uids.sort_unstable_by(|a, b| b.cmp(a));
            let awaiting=rows(&db,"SELECT id,message_id,size,raw_path,move_digest FROM messages WHERE remote_folder_id=? AND uid IS NULL AND sync_state='awaiting-uid' UNION ALL SELECT id,message_id,size,raw_path,move_digest FROM purge_identity WHERE folder_id=?",[fid,fid])?;
            let mut matched = std::collections::HashSet::new();
            let mut cur = 0;
            for batch in uids.chunks(40) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let ids = csv_uids(batch);
                let basic = "(UID FLAGS RFC822.SIZE INTERNALDATE BODY.PEEK[HEADER]<0.16384>)";
                let result = if ask_structure {
                    match c.uid_fetch(&ids, "(UID FLAGS RFC822.SIZE INTERNALDATE BODYSTRUCTURE BODY.PEEK[HEADER]<0.16384>)") {
                        Ok(result) => result,
                        Err(_) => { ask_structure=false; c.uid_fetch(&ids, basic)? }
                    }
                } else { c.uid_fetch(&ids, basic)? };
                if before_pop && batch.iter().any(|uid| !result.iter().any(|m| m.uid==Some(*uid) && m.header().is_some())) {
                    let remaining=c.uid_search("ALL")?;
                    ensure!(batch.iter().all(|uid| !remaining.contains(uid) || result.iter().any(|m| m.uid==Some(*uid) && m.header().is_some())), "Der Server lieferte unvollständige Kopfzeilen. Bitte erneut versuchen.");
                }
                let mut rebind = HashMap::new();
                if !awaiting.is_empty() {
                    for f in result.iter() {
                        let (Some(uid), Some(bytes), Some(size)) = (f.uid, f.header(), f.size)
                        else {
                            continue;
                        };
                        if !batch.contains(&uid) {
                            continue;
                        }
                        let header = mime::headers(bytes)?;
                        let candidates: Vec<_> = awaiting
                            .iter()
                            .filter(|v| {
                                !matched.contains(&n(v, "id"))
                                    && s(v, "message_id") == s(&header, "message_id")
                                    && n(v, "size") == i64::from(size)
                            })
                            .collect();
                        if candidates.is_empty() {
                            continue;
                        }
                        let header_hash = format!("header:{}", mime::digest(bytes));
                        let needs_full = candidates
                            .iter()
                            .any(|m| !s(m, "move_digest").starts_with("header:"));
                        let body_hash = if needs_full {
                            mime::digest(&fetch_body(&mut c, uid, size as usize, cancel)?)
                        } else {
                            String::new()
                        };
                        let mut exact = candidates.into_iter().filter(|v| {
                            let saved = s(v, "move_digest");
                            if saved.starts_with("header:") {
                                return saved == header_hash;
                            }
                            !body_hash.is_empty()
                                && (saved == body_hash
                                    || std::path::Path::new(s(v, "raw_path"))
                                        .file_stem()
                                        .and_then(|p| p.to_str())
                                        == Some(body_hash.as_str()))
                        });
                        if let Some(m) = exact.next() {
                            if exact.next().is_none() {
                                let id = n(m, "id");
                                rebind.insert(uid, id);
                                matched.insert(id);
                            }
                        }
                    }
                }
                let mut controls = std::collections::HashSet::new();
                {
                    for f in result.iter() {
                        if let (Some(uid),Some(bytes),Some(size))=(f.uid,f.header(),f.size) {
                            if batch.contains(&uid) && on(&mime::headers(bytes)?["calendar_wire"])
                                && crate::calendar_transport::handle_imap(&db,a,&mut c,calendar_box,&valid,uid,size,cancel)? {
                                controls.insert(uid);
                            }
                        }
                    }
                }
                let tx = db.unchecked_transaction()?;
                let mut inserted = vec![];
                let mut batch_arrivals = Vec::new();
                let mut requests = Vec::new();
                for f in result.iter() {
                    let (Some(uid), Some(h)) = (f.uid, f.header()) else {
                        continue;
                    };
                    if !batch.contains(&uid) || controls.contains(&uid) {
                        continue;
                    }
                    let pending_delete: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM remote_operations WHERE source_folder_id=? AND uidvalidity=? AND uid=? AND operation='delete')",params![fid,valid,uid.to_string()],|r|r.get(0))?;
                    if pending_delete { continue; }
                    let header_bytes = h;
                    let mut h = mime::headers(h)?;
                    if s(&h,"date").is_empty() {
                        if let Some(received) = f.internal_date() { h["date"] = received.to_rfc3339().into(); }
                    }
                    let attached = f.bodystructure().map(mime::structure_attachment);
                    let has_attachments = attached.unwrap_or_else(|| on(&h["has_attachments"]));
                    let checked = attached.is_some() || on(&h["attachment_known"]);
                    let (server_unread, starred) = flags(f);
                    // The server cannot attest that this user opened this message in Sioni.
                    let unread = received || server_unread;
                    let origin = if received && local_read_status { "imap_local" } else if received { "imap_arrival" } else { "imap" };
                    let source = format!("imap-header:{aid}:{fid}:{valid}:{uid}");
                    let size = f.size.unwrap_or(0);
                    if let Some(id) = rebind.get(&uid) {
                        if tx.execute("DELETE FROM purge_identity WHERE id=? AND account_id=? AND folder_id=?",params![id,aid,fid])? > 0 {
                            tx.execute("INSERT INTO remote_operations(account_id,message_id,source_folder_id,uid,uidvalidity,operation,created) VALUES(?,?,?,?,?,'delete',?)",params![aid,id,fid,uid.to_string(),valid,now()])?;
                            continue;
                        }
                        tx.execute("UPDATE messages SET uid=?,uidvalidity=?,sync_state='synced',
                            has_attachments=CASE WHEN body_state='headers' AND ?3 THEN ?4 ELSE has_attachments END,
                            attachment_checked=CASE WHEN body_state='headers' AND ?3 THEN 1 ELSE attachment_checked END WHERE id=?5",params![uid.to_string(),valid,checked,has_attachments,id])?;
                        tx.execute("UPDATE remote_operations SET source_folder_id=?,uidvalidity=?,uid=? WHERE message_id=?",params![fid,valid,uid.to_string(),id])?;
                        let local = one(&tx, "SELECT id,folder_id,account_id,remote_folder_id,uid,uidvalidity FROM messages WHERE id=?", [id])?;
                        if n(&local,"folder_id") != logical {
                            store::queue(&tx,&local,"move",json!({"folder_id":n(&local,"folder_id")}))?;
                        }
                        continue;
                    }
                    if has_imports && !s(&h,"import_marker").is_empty() && crate::import_sync::reconcile_marker(&tx,fid,&valid,uid,&h)?{continue;}
                    if (merged_account || logical!=fid) && crate::import_sync::merged_header(&tx,fid,logical,&valid,uid,&h)?{continue;}
                    if has_imports && crate::import_sync::reconcile(&tx,fid,&valid,uid,&h)?{continue;}
                    let added=tx.execute("INSERT OR IGNORE INTO messages(account_id,folder_id,remote_folder_id,uid,uidvalidity,message_id,subject,sender,sender_name,recipient,cc,date,source_key,size,unread,hold_unread,read_origin,read_origin_at,starred,has_attachments,attachment_checked,body_state,sync_state,created) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,unixepoch(),?,?,?,'headers','synced',?)",
                    params![aid,fid,fid,uid.to_string(),valid,s(&h,"message_id"),s(&h,"subject"),s(&h,"sender"),s(&h,"sender_name"),s(&h,"recipient"),s(&h,"cc"),s(&h,"date"),source,size,unread,received,origin,starred,has_attachments,checked,now()])?;
                    if added > 0 {
                        if !s(&h,"bcc").is_empty(){tx.execute("UPDATE messages SET bcc=? WHERE source_key=?",params![s(&h,"bcc"),source])?;}
                        imported += 1;
                        let mid = tx.last_insert_rowid();
                        if let Some(time)=f.internal_date(){tx.execute("INSERT OR REPLACE INTO received_times14(mid,stamp) VALUES(?,?)",params![mid,time.to_rfc3339()])?;}
                        mime::cache_complete_header(&tx, mid, header_bytes)?;
                        crate::comfort28::index(&tx,mid,&h)?;
                        if k=="inbox" && previous_uid.is_some_and(|last|uid>last) {
                            if let Some(info)=crate::mail_receipts::arrival(&h){requests.push(info);}
                        }
                        crate::conversations::index(&tx, mid, aid, &h, true)?;
                        let protected=k=="inbox" && crate::protection::register_header(&tx,mid,&h,junk_keyword(f.flags()))?;
                        if !protected && k == "inbox"
                            && crate::rules::sender_status(&tx, aid, s(&h, "sender"))? == Some(true)
                        {
                            store::action(&tx, mid, "junk", &Value::Null)?;
                        } else if !protected {
                            inserted.push(mid);
                            if previous_uid.is_some_and(|last|uid>last) {batch_arrivals.push(mid);}
                        }
                    }
                }
                if k == "inbox" {
                    crate::rules::incoming_batch(&tx, &inserted, false, &batch_arrivals)?;
                }
                tx.commit()?;
                if !requests.is_empty(){progress(json!({"receiptNotices":requests}));}
                arrival_ids.extend(batch_arrivals);
                cur += batch.len();
                if last.elapsed() >= Duration::from_millis(280) || cur == uids.len() {
                    progress(
                        json!({"label":format!("{} · {display} · Kopfzeilen",s(a,"email")),"current":cur,"total":uids.len(),"imported":imported}),
                    );
                    last = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(18));
            }
            if before_pop {
                downloaded += crate::protocol_switch::cache_folder(store, &db, &mut c, fid, &valid, &name, cancel, progress)?;
                return Ok(());
            }
            // Upgrade header-only mail in small metadata batches, with one budget per account.
            if ask_structure && structure_budget > 0 && !cancel.load(Ordering::Relaxed) {
                let mut pending: Vec<_> = known.iter().filter_map(|(&uid,m)|
                    (on(&m["needs_structure"]) && server.contains(&uid)).then_some(uid)).collect();
                pending.sort_unstable_by(|a,b| b.cmp(a));
                pending.truncate(structure_budget.min(40));
                if !pending.is_empty() {
                    structure_budget -= pending.len();
                    if let Ok(parts) = c.uid_fetch(csv_uids(&pending), "(UID BODYSTRUCTURE)") {
                        let tx = db.unchecked_transaction()?;
                        for part in parts.iter() {
                            if let (Some(uid),Some(body)) = (part.uid,part.bodystructure()) {
                                if let Some(m) = known.get(&uid).filter(|_| pending.contains(&uid)) {
                                    tx.execute("UPDATE messages SET has_attachments=?,attachment_checked=1 WHERE id=? AND body_state='headers' AND attachment_checked=0",
                                        params![mime::structure_attachment(body),n(m,"id")])?;
                                }
                            }
                        }
                        tx.commit()?;
                    } else { ask_structure = false; }
                }
            }
            if legacy_headers > 0 && !cancel.load(Ordering::Relaxed) {
                let old = rows(&db,"SELECT m.id,m.uid FROM messages m LEFT JOIN thread_members t ON t.message_id=m.id
                    WHERE COALESCE(m.remote_folder_id,m.folder_id)=? AND m.uidvalidity=? AND m.uid IS NOT NULL
                    AND m.body_state='headers' AND COALESCE(t.complete,0)=0 LIMIT ?",params![fid,valid,legacy_headers])?;
                let wanted: HashMap<u32, i64> = old
                    .iter()
                    .filter_map(|v| Some((s(v, "uid").parse().ok()?, n(v, "id"))))
                    .collect();
                if !wanted.is_empty() {
                    let ids: Vec<u32> = wanted.keys().copied().collect();
                    let result = c.uid_fetch(csv_uids(&ids), "(UID BODY.PEEK[HEADER]<0.16384>)")?;
                    let tx = db.unchecked_transaction()?;
                    for item in result.iter() {
                        if let (Some(id), Some(header)) =
                            (item.uid.and_then(|u| wanted.get(&u)), item.header())
                        {
                            crate::conversations::index(
                                &tx,
                                *id,
                                aid,
                                &mime::headers(header)?,
                                true,
                            )?;
                        }
                    }
                    tx.commit()?;
                    legacy_headers -= wanted.len();
                }
            }
            let existing: Vec<u32> = server
                .iter()
                .filter(|v| known.contains_key(v))
                .copied()
                .collect();
            for chunk in existing.chunks(450) {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(());
                }
                let batch = c.uid_fetch(csv_uids(chunk), "(UID FLAGS)")?;
                let tx = db.unchecked_transaction()?;
                for f in batch.iter() {
                    if let Some(m) = f.uid.and_then(|u| known.get(&u)) {
                        let (_, starred) = flags(f);
                        if on(&m["keep_star"]) && starred {
                            tx.execute("DELETE FROM protocol_local_stars WHERE message=?", [n(m,"id")])?;
                        }
                        if starred != on(&m["starred"]) {
                            tx.execute("UPDATE messages SET starred=?1
                                WHERE id=?2 AND coalesce(remote_folder_id,folder_id)=?3 AND uidvalidity=?4 AND uid=?5
                                AND NOT EXISTS(SELECT 1 FROM protocol_local_stars WHERE message=messages.id)
                                AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id)",
                                params![starred,n(m,"id"),fid,valid,s(m,"uid")])?;
                        }
                    }
                }
                tx.commit()?;
                std::thread::sleep(Duration::from_millis(8));
            }
            if cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let tx = db.unchecked_transaction()?;
            let candidates=rows(&tx,"SELECT id,uid,uidvalidity,body_state FROM messages WHERE COALESCE(remote_folder_id,folder_id)=? AND uid IS NOT NULL AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id)",[fid])?;
            for m in candidates {
                if s(&m, "uidvalidity") != valid
                    || !server.contains(&s(&m, "uid").parse::<u32>().unwrap_or(0))
                {
                    if s(&m, "body_state") == "headers" {
                        tx.execute("DELETE FROM messages WHERE id=?", [n(&m, "id")])?;
                    } else {
                        tx.execute("UPDATE messages SET uid=NULL,uidvalidity=NULL,remote_folder_id=NULL,sync_state='local' WHERE id=?",[n(&m,"id")])?;
                    }
                }
            }
            tx.execute(
                "UPDATE folders SET uidvalidity=?,last_uid=? WHERE id=?",
                params![valid, server.iter().max().copied().unwrap_or(0), fid],
            )?;
            tx.commit()?;
            if k=="inbox" && guard_budget>0 {
                let pending=rows(&db,"SELECT m.id,m.uid,m.size FROM messages m JOIN mail_screening s ON s.message=m.id WHERE m.folder_id=? AND m.remote_folder_id=? AND m.uidvalidity=? AND m.body_state='headers' AND m.size BETWEEN 1 AND 524288 AND s.inbound=1 AND s.reviewed=0 AND s.server_mark>=0 AND (s.flags & 1 != 0 OR ?) ORDER BY m.date DESC,m.id DESC LIMIT ?",params![fid,fid,valid,local_engine,guard_budget])?;
                for m in pending {
                    if cancel.load(Ordering::Relaxed){break;}
                    let id=n(&m,"id");let data=fetch_body(&mut c,s(&m,"uid").parse()?,n(&m,"size") as usize,cancel)?;
                    mime::store_raw(store,&db,&data,fid,Some(aid),Some(id),None)?;
                    crate::rules::incoming(&db,&[id],true)?;
                    guard_budget-=1;
                }
            }
            if offline_budget > 0 {
                let pending = rows(&db, "SELECT m.id,m.uid,m.size,m.folder_id FROM forward_rule_pending p
                    JOIN messages m ON m.id=p.message WHERE m.remote_folder_id=? AND m.uidvalidity=?
                    AND m.uid IS NOT NULL AND m.body_state='headers' ORDER BY p.message LIMIT ?",
                    params![fid,valid,offline_budget])?;
                for m in pending {
                    if cancel.load(Ordering::Relaxed) { break; }
                    let id = n(&m, "id");
                    let size = n(&m, "size") as usize;
                    if size > mime::MAX_MAIL {
                        crate::rule_forward::too_large(&db, id, &mut issues)?;
                        continue;
                    }
                    let body = fetch_body(&mut c,s(&m,"uid").parse()?,size,cancel)?;
                    mime::store_raw(store,&db,&body,n(&m,"folder_id"),Some(aid),Some(id),None)?;
                    crate::rules::incoming(&db,&[id],true)?;
                    offline_budget -= 1;
                }
            }
            if offline_budget > 0 && !matches!(k, "junk" | "trash")
                && (offline || body_filters.content_rules || body_filters.trained_spam) {
                let inbox = k == "inbox";
                let candidates = rows(&db,
                    "SELECT m.id,m.folder_id,m.uid,m.size,m.rule_queue,f.kind FROM messages m
                     JOIN folders f ON f.id=m.folder_id
                     WHERE m.remote_folder_id=?1 AND m.uidvalidity=?2 AND m.body_state='headers'
                       AND m.uid IS NOT NULL AND m.account_id=?3
                       AND ((?4 AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash'))
                         OR (m.size<4194304 AND ((m.folder_id=?1 AND ((m.rule_queue='' AND ?5) OR (m.rule_hit=0 AND ?6)))
                            OR m.rule_queue NOT IN ('','[]','done'))))
                     ORDER BY m.date DESC,m.id DESC LIMIT ?7",
                    params![fid,valid,aid,offline,inbox && body_filters.content_rules,inbox && body_filters.trained_spam,offline_budget])?;
                for m in candidates {
                    if cancel.load(Ordering::Relaxed) || (offline && !on(&setting(&db,"offline_bodies",json!(false))?)) { break; }
                    let id=n(&m,"id");
                    let body=fetch_body(&mut c,s(&m,"uid").parse()?,n(&m,"size").max(0) as usize,cancel)?;
                    if cancel.load(Ordering::Relaxed) {break;}
                    mime::store_raw(store,&db,&body,n(&m,"folder_id"),Some(aid),Some(id),None)?;
                    if s(&m,"kind")=="inbox" || crate::rules::pending(&m) { crate::rules::incoming(&db,&[id],true)?; }
                    offline_budget -= 1;
                }
            }
            if has_imports {
                if let Err(error)=crate::import_sync::publish(store,&db,&mut c,fid,&wire,&valid,cancel,progress){
                    if before_pop{return Err(error);}
                    if upload_issues.len()<8{upload_issues.push(format!("IMAP-Import · {name} · {error}"));}
                }
            }
            Ok(())
        })();
        if let Err(e) = folder_result {
            if before_pop {
                return Err(e.context(format!("IMAP-Ordner „{name}“")));
            }
            if issues.len() < 8 {
                issues.push(format!("{name}: {e}"))
            }
        }
    }
    if !before_pop && !cancel.load(Ordering::Relaxed) {
        let mut pending = db.prepare_cached("SELECT DISTINCT message_id FROM remote_operations
            WHERE account_id=? AND operation='move' AND error='' AND message_id>0")?;
        let ids = pending.query_map([aid], |row| row.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if !ids.is_empty() {
            flush(&db, &mut c, aid, cancel, &mut issues, Some(&serde_json::to_string(&ids)?))?;
        }
    }
    if !before_pop && !cancel.load(Ordering::Relaxed) {
        match crate::offline_mail::automatic(store,&db,aid,cancel,progress,|job|job.imap(&mut c)){
            Ok(notices)=>issues.extend(notices),
            Err(error)=>issues.push(error.to_string()),
        }
    }
    let _ = c.logout();
    let combined:Vec<_>=issues.iter().chain(&upload_issues).collect();
    let arrivals = crate::desktop_settings::Arrival::from_messages(&db,&arrival_ids)?;
    Ok(json!({"arrivals":arrivals,"imported":imported,"downloaded":downloaded,"issues":combined,"receive_issues":issues,"upload_issues":upload_issues,"cancelled":cancel.load(Ordering::Relaxed)}))
}
fn csv_uids(v: &[u32]) -> String {
    v.iter().map(u32::to_string).collect::<Vec<_>>().join(",")
}
pub fn sent_copy(
    store: &Store,
    a: &Value,
    secret: &str,
    raw: &[u8],
    mid: i64,
    msg_id: &str,
) -> Result<()> {
    let db = store.db()?;
    let _use = crate::protocol_switch::using(store, n(a, "id"))?;
    let current = store::account(&db, n(a, "id"))?;
    if s(&current, "protocol") == "pop3" {
        return Ok(());
    }
    let mut c = if s(&current,"imap_secret_key").is_empty() && current==*a {connect(a,secret)?} else {connect_saved(store,&current)?};
    let aid = n(a, "id");
    let listed = c.list(None, Some("*"))?;
    let sent = listed
        .iter()
        .find(|e| kind(&decode_folder(e.name()), e.attributes(), e.delimiter()) == "sent")
        .map(|v| v.name().to_owned());
    let remote = if let Some(s) = sent {
        s
    } else {
        c.create("Sent")?;
        "Sent".into()
    };
    let info = c.select(&remote)?;
    let valid = info.uid_validity.context("UIDVALIDITY fehlt")?;
    let find = format!(
        "HEADER Message-ID \"{}\"",
        msg_id.replace(['"', '\\', '\r', '\n'], "")
    );
    let mut hits = c.uid_search(&find)?;
    if hits.is_empty() {
        c.append_with_flags(&remote, raw, &[Flag::Seen])?;
        hits = c.uid_search(&find)?
    }
    let fid = folder(&db, Some(aid), "Gesendet", "sent", Some(&remote))?;
    let uid = hits.iter().max().map(|v| v.to_string());
    db.execute(
        "UPDATE messages SET remote_folder_id=?,uid=?,uidvalidity=?,sync_state=? WHERE id=?",
        params![
            fid,
            uid,
            valid.to_string(),
            if uid.is_some() {
                "synced"
            } else {
                "awaiting-uid"
            },
            mid
        ],
    )?;
    let _ = c.logout();
    Ok(())
}
