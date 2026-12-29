//! Shared IMAP mailboxes exposed by LIST, plus direct folder grants (RFC 4314).
use crate::{
    network,
    store::{self, n, on, s, Store},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    sync::atomic::{AtomicBool, Ordering},
};

type Rights = BTreeMap<String, String>;

fn quote(text: &str) -> Result<String> {
    ensure!(!text.is_empty() && !text.chars().any(char::is_control), "Ungültiger IMAP-Name.");
    Ok(format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\"")))
}

// imap 2.4 cannot parse the untagged ACL extension. Keep a dedicated short-lived
// TLS connection, reusing the normal app login, credentials and TLS policy.
fn line(input: &mut impl BufRead) -> Result<String> {
    let mut text = String::new();
    input.take(65536).read_line(&mut text)?;
    ensure!(text.ends_with("\r\n"), "Unvollständige IMAP-Antwort.");
    text.truncate(text.len()-2);
    Ok(text)
}

fn exchange<T: Read + Write>(io: &mut BufReader<T>, tag: &str, cmd: &str) -> Result<Option<String>> {
    write!(io.get_mut(), "{tag} {cmd}\r\n")?;
    io.get_mut().flush()?;
    let mut acl = None;
    for _ in 0..64 {
        let response = line(io)?;
        let mut words = response.splitn(3, ' ');
        let first = words.next().unwrap_or_default();
        let kind = words.next().unwrap_or_default();
        if first == tag {
            ensure!(kind.eq_ignore_ascii_case("OK"), "Der IMAP-Server hat die Anfrage abgelehnt.");
            return Ok(acl);
        }
        ensure!(first == "*" && !kind.eq_ignore_ascii_case("BYE"), "IMAP-Verbindung beendet.");
        if kind.eq_ignore_ascii_case("ACL") {
            ensure!(acl.is_none() && cmd.starts_with("GETACL "), "Unerwartete ACL-Antwort.");
            acl = Some(words.next().unwrap_or_default().to_owned());
        } else {
            ensure!(kind.eq_ignore_ascii_case("OK"), "Unerwartete IMAP-Antwort.");
        }
    }
    bail!("Zu viele IMAP-Antworten.")
}

fn acl_connection(store: &Store, account: &Value) -> Result<BufReader<native_tls::TlsStream<std::net::TcpStream>>> {
    let secret = zeroize::Zeroizing::new(network::receive_credential(store, account)?);
    let (mut socket, tls) = network::imap_socket(account)?;
    let security = s(account, "imap_security");
    if security == "starttls" {
        let mut stream = BufReader::new(&mut socket);
        let greeting = line(&mut stream)?;
        ensure!(greeting.split_whitespace().take(2).eq(["*", "OK"]), "IMAP-Begrüßung fehlt.");
        exchange(&mut stream,"S0","STARTTLS")?;
        ensure!(stream.buffer().is_empty(), "Ungültige STARTTLS-Antwort.");
    } else {
        ensure!(security == "ssl", "Ungesicherte IMAP-Verbindung abgelehnt.");
    }
    let mut stream = tls.connect(s(account,"imap_host"),socket)
        .map_err(|e| anyhow!("IMAP-TLS: {e}"))?;
    {
        let mut client = imap::Client::new(&mut stream);
        if security == "ssl" {client.read_greeting()?;}
        let mut imap = network::authenticate_imap(client, account, &secret)?;
        ensure!(imap.capabilities()?.has_str("ACL"), "Dieser Server unterstützt keine IMAP-Ordnerfreigaben (ACL).");
    }
    Ok(BufReader::new(stream))
}

fn tokens(value: &str) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut input = value.chars().peekable();
    while let Some(c) = input.next() {
        if c == ' ' { continue; }
        let mut text = String::new();
        if c == '"' {
            loop {
                match input.next() {
                    Some('"') => break,
                    Some('\\') => match input.next() {
                        Some(c @ ('"' | '\\')) => text.push(c),
                        _ => bail!("Ungültige ACL-Antwort."),
                    },
                    Some(c) => text.push(c),
                    None => bail!("Unvollständige ACL-Antwort."),
                }
            }
            ensure!(matches!(input.peek().copied(), None | Some(' ')), "Ungültige ACL-Antwort.");
        } else {
            text.push(c);
            text.extend(input.by_ref().take_while(|c| *c != ' '));
            ensure!(!text.contains(['{','}','"','\\']), "Dieses ACL-Format wird nicht unterstützt.");
        }
        ensure!(!text.chars().any(char::is_control), "Ungültige ACL-Antwort.");
        out.push(text);
    }
    Ok(out)
}

fn read_acl<T: Read + Write>(io: &mut BufReader<T>, tag: &str, wire: &str) -> Result<Rights> {
    let answer = exchange(io,tag,&format!("GETACL {}",quote(wire)?))?
        .context("Der Server liefert keine Berechtigungen.")?;
    let words = tokens(&answer)?;
    ensure!(words.len()%2 == 1 && (words[0] == wire ||
        (wire.eq_ignore_ascii_case("INBOX") && words[0].eq_ignore_ascii_case("INBOX"))),
        "ACL-Antwort passt nicht zum Ordner.");
    let mut map = Rights::new();
    for pair in words[1..].chunks_exact(2) {
        ensure!(!pair[0].is_empty() && map.insert(pair[0].clone(),pair[1].clone()).is_none(),
            "Mehrdeutige ACL-Antwort.");
    }
    Ok(map)
}

fn recipient(account: &Value, user: &str) -> bool {
    let login = crate::switch_access::login(account,"imap");
    user.len() <= 254 && user.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && user.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
        && user.matches('@').count() <= 1 && !user.ends_with('@')
        && !["anyone","anonymous","authenticated","all","owner","admin","administrators",
            s(account,"email"),s(account,"username"),&login].iter().any(|id|
            id.eq_ignore_ascii_case(user) || id.split('@').next().is_some_and(|v| v.eq_ignore_ascii_case(user)))
}

fn preset(rights: &str) -> Option<&'static str> {
    ["lr","lrswi"].into_iter().find(|r| r.len()==rights.len() && r.chars().all(|c|rights.contains(c)))
}

fn apply<T: Read + Write>(io: &mut BufReader<T>, account: &Value, a:&Value, current:&Rights) -> Result<()> {
    let user = s(a,"user");
    let wire = s(a,"wire");
    let new = s(a,"rights");
    ensure!(a["confirmed"] == true && recipient(account,user), "Ungültige oder unbestätigte Freigabe.");
    let original = current.get(user);
    ensure!(original.map(String::as_str) == a["previous"].as_str()
        && !current.keys().any(|k| k != user && k.eq_ignore_ascii_case(user)),
        "Berechtigungen haben sich geändert. Bitte erneut öffnen.");
    if let Some(old) = original {
        ensure!(preset(old).is_some(), "Bestehende Sonderrechte bleiben unverändert.");
    }
    let target = format!("{} {}",quote(wire)?,quote(user)?);
    let request = match new {
        "" if original.is_some() && a["rights"] == "" => format!("DELETEACL {target}"),
        "lr" | "lrswi" => format!("SETACL {target} {}",quote(new)?),
        _ => bail!("Ungültige Rechte."),
    };
    exchange(io,"S2",&request).context("Änderung nicht bestätigt. Bitte die Freigabe erneut prüfen.")?;
    let verified = read_acl(io,"S3",wire).context("Änderung gesendet. Bitte die Freigabe erneut prüfen.")?;
    ensure!(match verified.get(user) {
        Some(grant) => preset(grant) == Some(new),
        None => new.is_empty(),
    },"Der Server meldet abweichende Rechte. Bitte die Freigabe erneut prüfen.");
    Ok(())
}

fn checked_account(db:&Connection,a:&Value) -> Result<Value> {
    let account = store::account(db, n(a,"account"))?;
    ensure!(!on(&store::setting(db,"demo_mode",json!(false))?) && on(&account["enabled"])
        && s(&account,"protocol")=="imap" && s(&account,"email")==s(a,"email")
        && s(&account,"imap_host")==s(a,"host"), "Aktives IMAP-Konto erforderlich.");
    Ok(account)
}

fn checked_folder(db:&Connection,a:&Value) -> Result<()> {
    let f = store::one(db,"SELECT f.remote_name FROM folders f WHERE f.id=? AND f.account_id=?
        AND f.trash_root IS NULL AND f.remote_name IS NOT NULL AND NOT EXISTS
        (SELECT 1 FROM folder_jobs j WHERE j.folder_id=f.id)",params![n(a,"id"),n(a,"account")])?;
    ensure!(s(&f,"remote_name")==s(a,"wire"), "Ordner hat sich geändert. Bitte erneut öffnen.");
    quote(s(a,"wire"))?;
    Ok(())
}

pub fn command(store:&Store,db:&Connection,cmd:&str,a:&Value,stop:&AtomicBool) -> Result<Value> {
    let account = checked_account(db,a)?;
    match cmd {
        "sharedFolders" | "openSharedFolder" => {
            let mut session = network::connect_saved(store,&account)?;
            let list = session.list(None,Some("*"))?;
            let folders: Vec<Value> = list.iter().filter(|e| !e.attributes().contains(&imap::types::NameAttribute::NoSelect)
                && quote(e.name()).is_ok()).map(|e| json!({"wire":e.name(),"name":network::decode_folder(e.name())})).collect();
            let result = if cmd == "openSharedFolder" {
                let wire = s(a,"wire");
                ensure!(folders.iter().any(|f|s(f,"wire")==wire),"Der Ordner ist nicht mehr verfügbar.");
                let mailbox = session.examine(wire)?;
                json!({"messages":mailbox.exists})
            } else {Value::Array(folders)};
            let _ = session.logout();
            Ok(result)
        }
        "sharedRights" | "changeSharedRights" => {
            checked_folder(db,a)?;
            let mut io = acl_connection(store,&account)?;
            let rights = read_acl(&mut io,"S1",s(a,"wire"))?;
            if cmd == "changeSharedRights" {
                ensure!(!stop.load(Ordering::Relaxed) && !store.access.status().locked
                    && checked_account(db,a)? == account, "Freigabe abgebrochen.");
                checked_folder(db,a)?;
                apply(&mut io,&account,a,&rights)?;
                Ok(json!(true))
            } else {
                Ok(Value::Array(rights.into_iter().map(|(user,grant)|json!({
                    "user":user, "rights":grant, "preset":if recipient(&account,&user) {preset(&grant)} else {None}
                })).collect()))
            }
        }
        _ => bail!("Unbekannte Postfachaktion."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{self, Cursor};

    struct Transcript(Cursor<Vec<u8>>, Vec<u8>);
    impl Read for Transcript {
        fn read(&mut self, data:&mut [u8]) -> io::Result<usize> {self.0.read(data)}
    }
    impl Write for Transcript {
        fn write(&mut self, data:&[u8]) -> io::Result<usize> {self.1.write(data)}
        fn flush(&mut self) -> io::Result<()> {Ok(())}
    }
    fn script(input:&str) -> BufReader<Transcript> {
        BufReader::new(Transcript(Cursor::new(input.as_bytes().to_vec()),vec![]))
    }
    fn request() -> Value {
        json!({"user":"leo@test.example","wire":"Team A","rights":"lr","previous":null,"confirmed":true})
    }
    #[test]
    fn grant_and_revoke_verify_server_response() -> Result<()> {
        let owner=json!({"email":"me@test.example"});
        let mut io=script(concat!(
            "* ACL \"Team A\" me lrswipkxtecdan\r\nS1 OK acl\r\n",
            "S2 OK updated\r\n* ACL \"Team A\" me lrswipkxtecdan \"leo@test.example\" \"rl\"\r\nS3 OK acl\r\n"));
        let mut change=request();
        let rights=read_acl(&mut io,"S1","Team A")?;
        apply(&mut io,&owner,&change,&rights)?;
        assert_eq!(io.get_ref().1,b"S1 GETACL \"Team A\"\r\nS2 SETACL \"Team A\" \"leo@test.example\" \"lr\"\r\nS3 GETACL \"Team A\"\r\n");
        let mut io=script("* ACL \"Team A\" me lrswipkxtecdan leo@test.example rl\r\nS1 OK\r\nS2 OK\r\n* ACL \"Team A\" me lrswipkxtecdan\r\nS3 OK\r\n");
        let rights=read_acl(&mut io,"S1","Team A")?;
        change["previous"]=json!("rl");
        change["rights"]=json!("");
        apply(&mut io,&owner,&change,&rights)?;
        assert!(String::from_utf8_lossy(&io.get_ref().1).contains("S2 DELETEACL \"Team A\" \"leo@test.example\"\r\n"));
        Ok(())
    }
    #[test]
    fn no_write_for_unconfirmed_self_public_privileged_or_stale_grants() {
        let owner=json!({"email":"me@test.example","username":"boss","imap_username":"separate"});
        let mut io=script("");
        for id in ["me","ME@test.example","boss","separate","anyone","anonymous","-leo","group:staff","leo\r\nS2 NOOP"] {
            let mut a=request(); a["user"]=json!(id);
            assert!(apply(&mut io,&owner,&a,&Rights::new()).is_err());
        }
        for (k,v) in [("confirmed",json!(false)),("wire",json!("a\nb")),("rights",json!("admin")),
            ("previous",json!("lr")),("rights",json!(""))] {
            let mut a=request(); a[k]=v;
            assert!(apply(&mut io,&owner,&a,&Rights::new()).is_err());
        }
        let current=Rights::from([("leo@test.example".into(),"lrswia".into())]);
        let mut a=request();
        assert!(apply(&mut io,&owner,&a,&current).is_err());
        a["previous"]=json!("lrswia");
        assert!(apply(&mut io,&owner,&a,&current).is_err());
        assert!(io.get_ref().1.is_empty());
    }
    #[test]
    fn acl_denial_ambiguity_and_missing_verification_never_report_success() {
        for data in ["S1 NO denied\r\n","* ACL wrong me lr\r\nS1 OK\r\n",
            "* ACL A user lr user lrswi\r\nS1 OK\r\n","* ACL A user\r\nS1 OK\r\n",
            "* ACL \"A user lr\r\nS1 OK\r\n","* ACL A user {2}\r\nlr\r\nS1 OK\r\n"] {
            assert!(read_acl(&mut script(data),"S1","A").is_err());
        }
        let mut io=script("S2 OK\r\n* ACL \"Team A\" me lrswipkxtecdan\r\nS3 OK\r\n");
        assert!(apply(&mut io,&json!({}),&request(),&Rights::new()).is_err());
    }
    #[test]
    fn acl_binds_account_folder_wire_and_pending_state() -> Result<()> {
        let db=Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE folders(id,account_id,remote_name,trash_root);
            CREATE TABLE folder_jobs(folder_id); INSERT INTO folders VALUES(2,7,'Team A',NULL);")?;
        let mut args=json!({"id":2,"account":7,"wire":"Team A"});
        checked_folder(&db,&args)?;
        args["account"]=json!(8);
        assert!(checked_folder(&db,&args).is_err());
        args["account"]=json!(7);
        args["wire"]=json!("Team B");
        assert!(checked_folder(&db,&args).is_err());
        args["wire"]=json!("Team A");
        db.execute("INSERT INTO folder_jobs VALUES(2)",[])?;
        assert!(checked_folder(&db,&args).is_err());
        Ok(())
    }
}
