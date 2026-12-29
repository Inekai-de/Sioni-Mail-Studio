use crate::{
    profile,
    store::{s, Store},
};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::{rngs::OsRng, RngCore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use url::Url;
static REFRESH: Mutex<()> = Mutex::new(());
pub fn provider(a: &Value) -> Option<&'static str> {
    match (
        s(a, "imap_host").to_lowercase().as_str(),
        s(a, "smtp_host").to_lowercase().as_str(),
    ) {
        ("imap.gmail.com" | "imap.googlemail.com", "smtp.gmail.com" | "smtp.googlemail.com") => {
            Some("Google")
        }
        (
            "outlook.office365.com" | "imap-mail.outlook.com",
            "smtp.office365.com" | "smtp-mail.outlook.com",
        ) => Some("Microsoft"),
        _ => None,
    }
}
fn endpoints(r: &Value) -> Result<(String, String, &'static str)> {
    ensure!(
        !s(r, "client_id").is_empty(),
        "Die registrierte Desktop-Client-ID des Anbieters fehlt."
    );
    match s(r, "provider") {
        "Google" => {
            ensure!(
                s(r, "client_id").ends_with(".apps.googleusercontent.com"),
                "Ungültige Google-Client-ID."
            );
            Ok((
                "https://accounts.google.com/o/oauth2/v2/auth".into(),
                "https://oauth2.googleapis.com/token".into(),
                "https://mail.google.com/",
            ))
        }
        "Microsoft" | "MicrosoftCalendar" | "MicrosoftWork" => {
            uuid::Uuid::parse_str(s(r, "client_id"))
                .context("Ungültige Microsoft-Anwendungs-ID")?;
            let t = r["tenant"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("common");
            ensure!(
                matches!(t, "common" | "organizations" | "consumers")
                    || uuid::Uuid::parse_str(t).is_ok(),
                "Ungültiger Mandant."
            );
            let base = format!("https://login.microsoftonline.com/{t}/oauth2/v2.0");
            let scope = if s(r,"provider")=="Microsoft" {
                "offline_access https://outlook.office.com/IMAP.AccessAsUser.All https://outlook.office.com/SMTP.Send"
            } else {
                if s(r,"provider")=="MicrosoftWork" {
                    ensure!(t=="organizations"||uuid::Uuid::parse_str(t).is_ok(),"Ungültiger Mandant.");
                    match s(r,"feature") {
                        "sharedSend"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Mail.Send.Shared",
                        "delegates"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Calendars.ReadWrite",
                        "chat"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/OnlineMeetings.Read",
                        "directory"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/User.ReadBasic.All https://graph.microsoft.com/GroupMember.Read.All",
                        "files"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Files.ReadWrite",
                        "notesRead133"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Notes.Read",
                        "edit18"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/MailboxSettings.ReadWrite",
                        "rooms18"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Place.Read.All https://graph.microsoft.com/Calendars.ReadBasic",
                        "away17"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/MailboxSettings.ReadWrite",
                        "rules17"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/MailboxSettings.Read",
                        "recovery17"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Mail.ReadWrite",
                        "todo134"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Tasks.ReadWrite",
                        "presence133"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Presence.Read.All https://graph.microsoft.com/User.ReadBasic.All",
                        "share133"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Chat.Read https://graph.microsoft.com/ChatMessage.Send",
                        "notes132"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Notes.Create",
                        "report132"|"recall"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/Mail.ReadWrite",
                        "tips"=>"offline_access https://graph.microsoft.com/User.Read https://graph.microsoft.com/MailTips.ReadBasic.Shared",
                        _=>bail!("Ungültige Auswahl.")
                    }
                } else if r["group"]==true {
                    ensure!(t!="consumers" && !t.eq_ignore_ascii_case("9188040d-6c67-4c5b-b112-36a304b66dad"),"Ungültige Auswahl.");
                    if r["write"]==true {
                        ensure!(r["group_write_confirmed"]==true,"Ungültige Auswahl.");
                        "offline_access https://graph.microsoft.com/Calendars.ReadBasic https://graph.microsoft.com/Group.ReadWrite.All"
                    } else {
                        "offline_access https://graph.microsoft.com/Calendars.ReadBasic https://graph.microsoft.com/Group.Read.All"
                    }
                } else {match (t=="consumers",r["write"]==true) {
                    (false,true)=>"offline_access https://graph.microsoft.com/Calendars.ReadWrite.Shared https://graph.microsoft.com/Calendars.ReadBasic",
                    (false,false)=>"offline_access https://graph.microsoft.com/Calendars.Read.Shared https://graph.microsoft.com/Calendars.ReadBasic",
                    (true,true)=>"offline_access https://graph.microsoft.com/Calendars.ReadWrite",
                    (true,false)=>"offline_access https://graph.microsoft.com/Calendars.Read"
                }}
            };
            Ok((format!("{base}/authorize"),format!("{base}/token"),scope))
        }
        _ => bail!("Unbekannter Anbieter."),
    }
}
fn check_group_scope(reg:&Value,response:&Value)->Result<()> {
    if reg["group"]==true && reg["write"]==true && response.get("scope").is_some(){
        ensure!(s(response,"scope").split_ascii_whitespace().any(|scope|
            matches!(scope,"Group.ReadWrite.All"|"https://graph.microsoft.com/Group.ReadWrite.All")
        ),"Microsoft hat den Zugriff abgelehnt. Bitte die Freigabe und die Anmeldung prüfen.");
    }
    Ok(())
}
fn token<'a>(
    reg: &'a Value,
    email: &str,
    mut fields: Vec<(&'a str, &'a str)>,
    old: &Value,
) -> Result<Value> {
    let (_, ep, _) = endpoints(reg)?;
    fields.push(("client_id", s(reg, "client_id")));
    if s(reg, "provider") == "Google" && !s(reg, "client_secret").is_empty() {
        fields.push(("client_secret", s(reg, "client_secret")))
    }
    let agent = ureq::AgentBuilder::new()
        .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .redirects(0)
        .timeout(Duration::from_secs(25))
        .build();
    let resp = agent
        .post(&ep)
        .send_form(&fields)
        .map_err(|_| anyhow!("Der Anbieter hat die Anmeldung oder Erneuerung abgelehnt."))?;
    let v: Value = resp.into_json()?;
    check_group_scope(reg,&v)?;
    let access = s(&v, "access_token");
    let refresh = v["refresh_token"]
        .as_str()
        .or_else(|| old["refresh_token"].as_str())
        .unwrap_or("");
    ensure!(
        !access.is_empty()
            && !access.bytes().any(|c| !(33..127).contains(&c))
            && !refresh.is_empty()
            && s(&v, "token_type").eq_ignore_ascii_case("bearer"),
        "Unvollständige Anbieterfreigabe."
    );
    let seconds = v["expires_in"].as_i64().unwrap_or(3600).clamp(1, 2678400);
    Ok(
        json!({"registration":reg,"email":email,"access_token":access,"refresh_token":refresh,"expires":chrono::Utc::now().timestamp()+seconds}),
    )
}
pub fn access(store: &Store, a: &Value) -> Result<String> {
    let key = format!("oauth:{}", a["id"]);
    let _g = REFRESH.lock().unwrap();
    let v: Value = serde_json::from_str(
        &profile::secret(&store.root, &key)?.context("Bitte das Konto im Browser anmelden.")?,
    )?;
    ensure!(
        provider(a) == v["registration"]["provider"].as_str()
            && s(&v, "email").eq_ignore_ascii_case(s(a, "email")),
        "Der Zugang passt nicht zu diesem Anbieter oder Konto."
    );
    cached_access(store,&key,&v)
}
fn graph_record(store:&Store,grant_id:&str)->Result<(String, Value)> {
    let key=format!("ms-calendar:{}",uuid::Uuid::parse_str(grant_id)?);
    let grant:Value=serde_json::from_str(&profile::secret(&store.root,&key)?.context("Bitte erneut mit Microsoft anmelden.")?)?;
    ensure!(s(&grant["registration"],"provider")=="MicrosoftCalendar","Bitte erneut mit Microsoft anmelden.");
    Ok((key,grant))
}
pub(crate) fn graph_work_account(store:&Store,grant_id:&str)->Result<bool> {
    let (_,grant)=graph_record(store,grant_id)?;
    let tenant=s(&grant["registration"],"tenant");
    // The Microsoft consumer tenant can also be specified by its directory ID.
    Ok(tenant=="organizations" || (uuid::Uuid::parse_str(tenant).is_ok()
        && !tenant.eq_ignore_ascii_case("9188040d-6c67-4c5b-b112-36a304b66dad")))
}
pub fn graph_access(store:&Store,grant_id:&str)->Result<String> {
    let _guard=REFRESH.lock().unwrap_or_else(|e|e.into_inner());
    let (key,grant)=graph_record(store,grant_id)?;
    cached_access(store,&key,&grant)
}
pub(super) fn cached_access(store:&Store,key:&str,v:&Value)->Result<String> {
    if v["expires"].as_f64().unwrap_or(0.) > chrono::Utc::now().timestamp() as f64 + 90. {
        return Ok(s(&v, "access_token").into());
    }
    let mut fresh = token(
        &v["registration"],
        s(v, "email"),
        vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", s(&v, "refresh_token")),
        ],
        &v,
    )?;
    if v["subject_id"].is_string(){ fresh["subject_id"]=v["subject_id"].clone(); }
    profile::save_secret(&store.root, &key, Some(&fresh.to_string()))?;
    Ok(s(&fresh, "access_token").into())
}
fn mail_registration(store: &Store, provider: &str) -> Result<Value> {
    if let Some(data) = profile::secret(&store.root, &format!("oauth-app:{provider}"))? {
        let mut saved: Value = serde_json::from_str(&data)?;
        // Desktop registrations already authorized before 0.1.76 used the numeric redirect.
        if provider == "Microsoft" && saved.get("loopback_host").is_none() {
            saved["loopback_host"] = "127.0.0.1".into();
        }
        return Ok(saved);
    }
    let bundled: Value = serde_json::from_str(include_str!("../assets/oauth_clients.json"))?;
    Ok(bundled[provider].clone())
}

pub(crate) fn registration_ready(store: &Store, provider: &str) -> Result<bool> {
    let cfg = mail_registration(store, provider)?;
    Ok(s(&cfg, "provider") == provider && endpoints(&cfg).is_ok())
}

pub fn authorize(store: &Store, a: &Value, reg: &Value, cancel: &AtomicBool) -> Result<Value> {
    let p = provider(a).context("OAuth benötigt die Server von Google oder Microsoft.")?;
    let cfg = if s(reg, "client_id").is_empty() {
        mail_registration(store, p)?
    } else {
        reg.clone()
    };
    if p == "Microsoft" && s(&cfg, "client_id").is_empty() {
        bail!("Diese Version unterstützt keine Microsoft-Postfächer (Live, Hotmail, Outlook.com und Microsoft 365).");
    }
    ensure!(
        s(&cfg, "provider") == p,
        "Bitte die Desktop-App für {p} registrieren und deren Client-ID eingeben."
    );
    authorize_registered(store,p,s(a,"email"),&cfg,cancel)
}
pub fn graph_grant(store:&Store,a:&Value,cancel:&AtomicBool)->Result<Value>{
    let mut client=s(a,"client_id").trim().to_owned();
    if client.is_empty() {
        for p in ["MicrosoftCalendar","Microsoft"] {
            if let Some(data)=profile::secret(&store.root,&format!("oauth-app:{p}"))? {
                let saved:Value=serde_json::from_str(&data)?;client=s(&saved,"client_id").to_string();
                if !client.is_empty() {break;}
            }
        }
        if client.is_empty() {
            let built:Value=serde_json::from_str(include_str!("../assets/oauth_clients.json"))?;
            client=s(&built["Microsoft"],"client_id").to_owned();
        }
    }
    let tenant=s(a,"tenant").trim();
    ensure!(!tenant.is_empty() && (matches!(tenant,"organizations"|"consumers") || uuid::Uuid::parse_str(tenant).is_ok()),"Ungültiger Mandant.");
    let search=a["group_search"]==true;
    let group=search || !s(a,"group_id").trim().is_empty();
    let write=a["write"]==true;
    if search {ensure!(!write,"Ungültige Auswahl.");}
    else if group {uuid::Uuid::parse_str(s(a,"group_id").trim()).context("Ungültige Auswahl.")?;}
    ensure!(!group || !write || a["group_write_confirmed"]==true,"Ungültige Auswahl.");
    let cfg=json!({"provider":"MicrosoftCalendar","client_id":client,"tenant":tenant,"write":write,"group":group,"group_write_confirmed":group&&write});
    authorize_registered(store,"MicrosoftCalendar","",&cfg,cancel)
}
// On Windows an accepted stream can inherit the listener's nonblocking mode.
// The listener stays cancellable while the browser gets time to finish its headers.
fn browser_return_url(stream: &std::net::TcpStream, authority: &str, redirect: &str) -> Result<Option<Url>> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    let mut lines = BufReader::new(stream.take(12_000)).lines();
    let line = lines.next().and_then(Result::ok).unwrap_or_default();
    let fields = line.split_ascii_whitespace().collect::<Vec<_>>();
    let valid_host = lines
        .map_while(Result::ok)
        .take_while(|l| !l.is_empty())
        .any(|l| {
            l.split_once(':')
                .is_some_and(|(k, v)| k.eq_ignore_ascii_case("host") && v.trim() == authority)
        });
    let ret = fields
        .get(1)
        .and_then(|x| x.strip_prefix("/?"))
        .and_then(|query| Url::parse(&format!("{redirect}/?{query}")).ok());
    Ok(ret.filter(|_| valid_host && fields.first() == Some(&"GET")))
}
fn loopback_host(provider: &str, cfg: &Value) -> &'static str {
    if provider == "Google" || (provider == "Microsoft" && s(cfg, "loopback_host") == "127.0.0.1") {
        "127.0.0.1"
    } else {
        "localhost"
    }
}

pub(super) fn authorize_registered(store:&Store,p:&str,email:&str,cfg:&Value,cancel:&AtomicBool)->Result<Value>{
    let (auth, _, scope) = endpoints(cfg)?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let host = loopback_host(p, cfg);
    let authority = format!("{host}:{port}");
    let redirect = format!("http://{authority}");
    let random = || {
        let mut v = [0; 48];
        OsRng.fill_bytes(&mut v);
        URL_SAFE_NO_PAD.encode(v)
    };
    let state = random();
    let verifier = random();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let mut url = Url::parse(&auth)?;
    {
        let mut q = url.query_pairs_mut();
        q.extend_pairs([
            ("client_id", s(&cfg, "client_id")),
            ("response_type", "code"),
            ("redirect_uri", &redirect),
            ("scope", scope),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
            ("state", &state),
        ]);
        if !email.is_empty(){q.append_pair("login_hint",email);} else {q.append_pair("prompt","select_account");}
        if p == "Google" {
            q.append_pair("access_type", "offline")
                .append_pair("prompt", "consent");
        }
    }
    listener.set_nonblocking(true)?;
    profile::external(url.as_str())?;
    let deadline = Instant::now() + Duration::from_secs(300);
    while Instant::now() < deadline && !cancel.load(Ordering::Relaxed) {
        let (mut stream, _) = match listener.accept() {
            Ok(v) => v,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let Some(back) = browser_return_url(&stream,&authority,&redirect)? else {
            let _ = stream.write_all(b"HTTP/1.0 400 Bad Request\r\n\r\n");
            continue;
        };
        let data = back.query_pairs().collect::<Vec<_>>();
        if data.iter().filter(|(k, _)| k == "state").count() != 1
            || !data.iter().any(|(k, v)| k == "state" && v == &state)
        {
            let _ = stream.write_all(b"HTTP/1.0 403 Forbidden\r\n\r\n");
            continue;
        }
        let _=stream.write_all(b"HTTP/1.0 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nCache-Control: no-store\r\n\r\nDu kannst dieses Fenster jetzt schliessen und zu Sioni Mail Studio wechseln.");
        let code = data
            .iter()
            .find(|(k, _)| k == "code")
            .context("Anmeldung abgebrochen oder vom Anbieter abgelehnt.")?
            .1
            .as_ref();
        let grant = token(
            &cfg,
            email,
            vec![
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &redirect),
                ("code_verifier", &verifier),
            ],
            &Value::Null,
        )?;
        if p=="MicrosoftWork" {return Ok(grant);}
        let mut registration = cfg.clone();
        if p == "Microsoft" {
            registration["loopback_host"] = host.into();
        }
        profile::save_secret(
            &store.root,
            &format!("oauth-app:{p}"),
            Some(&registration.to_string()),
        )?;
        return Ok(grant);
    }
    bail!("Browseranmeldung beendet.")
}


#[cfg(test)]
mod browser_return_tests {
    use super::*;
    #[test]
    fn microsoft_mail_selects_the_documented_servers_and_browser_for_each_mailbox() {
        for address in ["family@outlook.com", "family@HOTMAIL.DE", "family@live.de"] {
            let a = crate::network::discovery(address, "");
            assert_eq!(provider(&a), Some("Microsoft"));
            assert_eq!(a["imap_host"], "outlook.office365.com");
            assert_eq!(a["imap_port"], 993);
            assert_eq!(a["smtp_host"], "smtp-mail.outlook.com");
            assert_eq!(a["smtp_port"], 587);
            assert_eq!(a["smtp_security"], "starttls");
            assert_eq!(a["auth_type"], "oauth2");
        }
        let work = crate::network::discovery("first@firma.example", "Microsoft");
        assert_eq!(work["smtp_host"], "smtp.office365.com");
        assert_eq!(work["provider"], "Microsoft");
        assert_eq!(crate::network::discovery("first@outlook.de", "Google")["provider"], "Google");
        let reg = json!({"provider":"Microsoft","client_id":uuid::Uuid::new_v4().to_string(),"tenant":"common"});
        let (sign_in, _, scopes) = endpoints(&reg).unwrap();
        assert_eq!(sign_in, "https://login.microsoftonline.com/common/oauth2/v2.0/authorize");
        assert!(scopes.contains("IMAP.AccessAsUser.All") && scopes.contains("SMTP.Send") && scopes.contains("offline_access"));
        assert_eq!(loopback_host("Microsoft", &reg), "localhost");
        assert_eq!(loopback_host("Microsoft", &json!({"loopback_host":"127.0.0.1"})), "127.0.0.1");
        assert_eq!(loopback_host("Microsoft", &json!({"loopback_host":"example.test"})), "localhost");
        assert_eq!(loopback_host("Google", &Value::Null), "127.0.0.1");
    }

    #[test]
    fn delayed_browser_request_completes_on_an_inherited_nonblocking_socket() {
        let listener=TcpListener::bind(("127.0.0.1",0)).unwrap();
        let socket=listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut client=std::net::TcpStream::connect(socket).unwrap();
        let (server,_)=listener.accept().unwrap();
        // Make the Windows inheritance behaviour deterministic on every test platform.
        server.set_nonblocking(true).unwrap();
        let authority=socket.to_string();
        let message=format!("GET /?state=fixture&code=test HTTP/1.1\r\nHost: {authority}\r\n\r\n");
        let writer=std::thread::spawn(move||{
            std::thread::sleep(Duration::from_millis(80));
            client.write_all(message.as_bytes()).unwrap();
        });
        let url=browser_return_url(&server,&authority,&format!("http://{authority}")).unwrap().unwrap();
        assert_eq!(url.query(),Some("state=fixture&code=test"));
        writer.join().unwrap();
    }
}

#[cfg(test)]
mod collaboration_scopes {
    use super::*;
    #[test]
    fn separate_delegations_and_read_only_groups()->Result<()> {
        for (f,permission) in [("sharedSend","Mail.Send.Shared"),("delegates","Calendars.ReadWrite"),("chat","OnlineMeetings.Read"),("tips","MailTips.ReadBasic.Shared"),("recall","Mail.ReadWrite"),("files","Files.ReadWrite"),("directory","GroupMember.Read.All")] {
            let cfg=json!({"provider":"MicrosoftWork","feature":f,"client_id":uuid::Uuid::new_v4().to_string(),"tenant":"organizations"});
            let (auth,token,scope)=endpoints(&cfg)?;
            assert!(auth.contains("/organizations/")&&token.ends_with("/token"));
            assert!(scope.contains(permission)&&scope.contains("/User.Read"));
            assert_eq!(scope.contains("Mail.Send"),f=="sharedSend");
            assert!(!scope.contains("IMAP."));
            assert_eq!(scope.contains("Calendars."),f=="delegates");
            assert_eq!(scope.contains("OnlineMeetings.Read"),f=="chat");
            assert_eq!(scope.contains("Mail.ReadWrite"),f=="recall");
            assert_eq!(scope.contains("Files.ReadWrite"),f=="files");
        }
        let mut group=json!({"provider":"MicrosoftCalendar","group":true,"client_id":uuid::Uuid::new_v4().to_string(),"tenant":"organizations"});
        let scopes=endpoints(&group)?.2;
        assert!(scopes.contains("Group.Read.All")&&!scopes.contains("Write"));
        group["write"]=true.into();
        assert!(endpoints(&group).is_err());
        group["group_write_confirmed"]=true.into();
        assert!(endpoints(&group)?.2.contains("Group.ReadWrite.All"));
        assert!(check_group_scope(&group,&json!({"scope":"Group.Read.All Group.ReadWrite.All.fake"})).is_err());
        check_group_scope(&group,&json!({"scope":"Group.ReadWrite.All Calendars.ReadBasic"}))?;
        check_group_scope(&group,&json!({"scope":"https://graph.microsoft.com/Group.ReadWrite.All"}))?;
        group["tenant"]="consumers".into();
        assert!(endpoints(&group).is_err());
        Ok(())
    }
}
