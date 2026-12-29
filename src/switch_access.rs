use crate::{
    network, oauth, pop3, profile,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use zeroize::Zeroizing;

pub(crate) fn login(account: &Value, protocol: &str) -> String {
    let key = if protocol == "imap" {
        "imap_username"
    } else {
        "pop_username"
    };
    account[key]
        .as_str()
        .filter(|v| !v.is_empty())
        .unwrap_or(s(account, "username"))
        .to_owned()
}

pub(crate) fn receive_key(a: &Value) -> String {
    let key = if s(a,"protocol")=="pop3" {s(a,"pop_secret_key")} else {s(a,"imap_secret_key")};
    if !key.is_empty() { return key.to_owned(); }
    let id = n(a,"id");
    if s(a,"auth_type")=="oauth2" {format!("oauth:{id}")} else {id.to_string()}
}

// A common login may follow the same mailbox across its customary IMAP/POP server names.
// Never forward it to an arbitrary host or to a changed username.
fn paired_hosts(current: &str, target: &str) -> bool {
    if current.eq_ignore_ascii_case(target) {return true;}
    let first=current.to_ascii_lowercase();
    let second=target.to_ascii_lowercase();
    let stem = |label: &str| match label {
        "imap" | "secureimap" => Some("imap"),
        "pop" | "pop3" | "securepop" | "securepop3" => Some("pop3"),
        _ => None,
    };
    let (Some((a,ad)),Some((b,bd)))=(first.split_once('.'),second.split_once('.')) else {return false;};
    ad==bd && ad.contains('.') && matches!((stem(a),stem(b)),(Some("imap"),Some("pop3"))|(Some("pop3"),Some("imap")))
}

fn history(db: &Connection, a: &Value, protocol: &str) -> Result<Option<Value>> {
    Ok(store::rows(
        db,
        "SELECT host,port,security,username,secret_key,auth FROM protocol_endpoints
        WHERE account=? AND protocol=? AND email=? COLLATE NOCASE",
        params![n(a, "id"), protocol, s(a, "email")],
    )?
    .pop())
}

pub(crate) fn remember(db: &Connection, a: &Value) -> Result<()> {
    let protocol = s(a, "protocol");
    let key = s(
        a,
        if protocol == "imap" {
            "imap_secret_key"
        } else {
            "pop_secret_key"
        },
    );
    let auth = if protocol == "imap" && key.is_empty() {
        s(a, "auth_type")
    } else {
        "password"
    };
    db.execute("INSERT OR REPLACE INTO protocol_endpoints(account,protocol,email,host,port,security,username,secret_key,auth)
        VALUES(?,?,?,?,?,?,?,?,?)", params![n(a,"id"),protocol,s(a,"email"),s(a,"imap_host"),n(a,"imap_port"),
        s(a,"imap_security"),login(a,protocol),key,auth])?;
    Ok(())
}

pub(crate) fn common_identity(a: &Value) -> bool {
    if s(a,"auth_type")=="oauth2" || login(a,s(a,"protocol"))!=s(a,"username") {return false;}
    let incoming=s(a,"imap_host").to_ascii_lowercase();
    let outgoing=s(a,"smtp_host").to_ascii_lowercase();
    if incoming==outgoing && !incoming.is_empty() {return true;}
    match (incoming.split_once('.'), outgoing.split_once('.')) {
        (Some((i,domain)),Some((o,other))) => domain==other && domain.contains('.') &&
            matches!(i,"imap"|"pop"|"pop3"|"mail"|"mx"|"secureimap"|"securepop"|"securepop3") &&
            matches!(o,"smtp"|"mail"|"mx"|"securesmtp"),
        _ => false
    }
}

pub(crate) fn incoming_password(store:&Store, a:&Value) -> Result<String> {
    let key=receive_key(a);
    if let Some(secret)=profile::secret(&store.root,&key)? { return Ok(secret); }
    if key!=n(a,"id").to_string() && common_identity(a) {
        if let Some(secret)=profile::secret(&store.root,&n(a,"id").to_string())? {return Ok(secret);}
    }
    anyhow::bail!("Für dieses Postfach fehlt eine gespeicherte Anmeldung.")
}

pub(crate) fn uses_primary(store:&Store,a:&Value,password:&str) -> Result<bool> {
    if s(a,"auth_type")=="oauth2" {return Ok(false);}
    let primary=profile::secret(&store.root,&n(a,"id").to_string())?.map(Zeroizing::new);
    Ok(primary.as_ref().is_some_and(|value|value.as_str()==password))
}

fn matches_login(settings: &Value, host: &str, user: &str) -> bool {
    s(settings, "host").eq_ignore_ascii_case(host) && s(settings, "username") == user
}

fn oauth_target(a: &Value, host: &str, user: &str, target: &str) -> bool {
    if target != "imap"
        || s(a, "auth_type") != "oauth2"
        || !s(a, "email").eq_ignore_ascii_case(user)
    {
        return false;
    }
    let mut config = a.clone();
    config["imap_host"] = host.into();
    oauth::provider(&config).is_some()
}

pub(crate) fn defaults(store: &Store, id: i64) -> Result<Value> {
    let db = store.db()?;
    let a = store::account(&db, id)?;
    let current = s(&a, "protocol");
    let target = if current == "imap" { "pop3" } else { "imap" };
    let saved = history(&db, &a, target)?;
    let mut result = if let Some(item) = saved.as_ref() {
        json!({"host":item["host"],"port":item["port"],"security":item["security"],"username":item["username"]})
    } else {
        let hints = network::discovery(s(&a, "email"), "");
        let host = hints[format!("{target}_host")]
            .as_str()
            .filter(|v| !v.is_empty());
        let old_host = s(&a, "imap_host");
        let guessed = match (target, old_host.split_once('.')) {
            ("imap", Some(("pop" | "pop3", rest))) => format!("imap.{rest}"),
            ("pop3", Some(("imap", rest))) => format!("pop.{rest}"),
            _ => old_host.to_owned(),
        };
        json!({"host":host.unwrap_or(&guessed), "port":hints[format!("{target}_port")].as_i64().unwrap_or(if target=="pop3"{995}else{993}),
            "security":hints[format!("{target}_security")].as_str().unwrap_or("ssl"),
            "username":login(&a,current)})
    };
    let host = s(&result, "host");
    let user = s(&result, "username");
    let shared = paired_hosts(s(&a, "imap_host"),host)
        && login(&a, current) == user
        && (current == "pop3"
            || !s(&a, "imap_secret_key").is_empty()
            || s(&a, "auth_type") != "oauth2");
    result["reuse"] = (saved.is_some() || shared || oauth_target(&a, host, user, target)).into();
    result["from"] = current.into();
    Ok(result)
}

pub(crate) fn password(
    store: &Store,
    old: &Value,
    args: &Value,
    target: &str,
) -> Result<(Zeroizing<String>, bool)> {
    let host = s(args, "host").trim();
    let user = s(args, "username").trim();
    let typed = s(args, "password");
    if !typed.is_empty() {
        return Ok((Zeroizing::new(typed.to_owned()), false));
    }
    let db = store.db()?;
    if let Some(saved) = history(&db, old, target)?
        .filter(|v| s(old, "protocol") != target && matches_login(v, host, user))
    {
        if s(&saved, "auth") == "oauth2" {
            let mut a = old.clone();
            a["imap_host"] = host.into();
            return Ok((Zeroizing::new(oauth::access(store, &a)?), true));
        }
        let key = s(&saved, "secret_key");
        let key = if key.is_empty() {
            n(old, "id").to_string()
        } else {
            key.to_owned()
        };
        if let Some(pw) = profile::secret(&store.root, &key)? { return Ok((Zeroizing::new(pw), false)); }
    }
    if oauth_target(old, host, user, target) {
        let mut a = old.clone();
        a["imap_host"] = host.into();
        return Ok((Zeroizing::new(oauth::access(store, &a)?), true));
    }
    let current = s(old, "protocol");
    ensure!(
        paired_hosts(s(old,"imap_host"),host) && user == login(old, current),
        "Bitte das Passwort oder App-Passwort für diesen Server eingeben."
    );
    let secret = if current == "pop3" {
        pop3::credential(store, old)?
    } else {
        ensure!(
            s(old, "auth_type") != "oauth2" || !s(old, "imap_secret_key").is_empty(),
            "Für POP3 wird ein Passwort oder App-Passwort benötigt."
        );
        network::receive_credential(store, old)?
    };
    Ok((Zeroizing::new(secret), false))
}
