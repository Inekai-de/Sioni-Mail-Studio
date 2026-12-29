//! Per-account delegated Microsoft 365 access. No arbitrary Graph URL, token or
//! refresh credential is exposed through the WebView bridge.
use crate::{inbox_focus,oauth,profile,store::{self,n,on,s,Store}};
use anyhow::{anyhow,bail,ensure,Context,Result};
use rusqlite::Connection;
use serde_json::{json,Value};
use std::{io::Read,sync::{Arc,Mutex,atomic::{AtomicBool,Ordering}},time::Duration};
use url::Url;
const FEATURES:[&str;18]=["edit18","rooms18","away17","rules17","recovery17","todo134","notesRead133","presence133","share133","notes132","report132","sharedSend","directory","tips","files","recall","delegates","chat"];
const NO_AUTH:&str="Bitte diese Funktion erneut mit Microsoft verbinden.";
const WRONG:&str="Das angemeldete Microsoft-Konto passt nicht zum ausgewählten Postfach.";
const INVALID:&str="Ungültige Microsoft-Adresse.";
static GRANT_LOCK:Mutex<()>=Mutex::new(());
fn key(id:i64,feature:&str)->String{format!("graph-work:{id}:{feature}")}
fn mailbox(db:&Connection,id:i64)->Result<String>{
    ensure!(id>0,"Bitte ein aktives Postfach wählen.");
    let account=store::account(db,id)?;
    let pending=db.query_row("SELECT EXISTS(SELECT 1 FROM settings r, json_each(r.value,'$.pending_accounts') p WHERE r.key='last_restore' AND json_extract(p.value,'$.id')=? AND json_extract(p.value,'$.email')=? COLLATE NOCASE)",rusqlite::params![id,s(&account,"email")],|r|r.get::<_,bool>(0))?;
    ensure!(!pending && !crate::shared_accounts::linked(db,id)? && on(&account["enabled"]) && oauth::provider(&account)==Some("Microsoft") && !s(&account,"email").is_empty(),WRONG);
    Ok(s(&account,"email").trim().to_ascii_lowercase())
}
fn check_login(mail:&str,identity:&Value,known:&str)->Result<()> {
    ensure!(!mail.is_empty()&&!s(identity,"id").is_empty()&&(known.is_empty()||known==s(identity,"id")) &&
      ["mail","userPrincipalName"].iter().any(|k|mail.eq_ignore_ascii_case(s(identity,k).trim())),WRONG);
    Ok(())
}
pub(super) fn ensure_online(store:&Store,db:&Connection,c:&AtomicBool)->Result<()> {
    ensure!(!store.access.status().locked,"Die App ist gesperrt.");
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    inbox_focus::require_online(db)?;
    ensure!(!on(&store::setting(db,"demo_mode",json!(false))?),"Demoprofil ist offline.");
    Ok(())
}
fn grant_for(store:&Store,id:i64,mail:&str,feature:&str)->Result<Option<Value>>{
    let Some(raw)=profile::secret(&store.root,&key(id,feature))? else {return Ok(None)};
    let data:Value=serde_json::from_str(&raw).context(NO_AUTH)?;
    let v=&data["registration"];
    Ok((s(v,"provider")=="MicrosoftWork" && s(v,"feature")==feature && s(&data,"email").eq_ignore_ascii_case(mail)
        && !s(&data,"subject_id").is_empty()).then_some(data))
}
fn defaults(store:&Store,id:i64)->Result<Value>{
    for k in [format!("oauth:{id}"),"oauth-app:Microsoft".into(),"oauth-app:MicrosoftCalendar".into()] {
        if let Some(raw)=profile::secret(&store.root,&k)?{
            let v:Value=serde_json::from_str(&raw)?;
            let cfg=if v["registration"].is_object(){&v["registration"]}else{&v};
            if matches!(s(cfg,"provider"),"MicrosoftCalendar"|"Microsoft") && uuid::Uuid::parse_str(s(cfg,"client_id")).is_ok(){
                let tenant=s(cfg,"tenant");
                return Ok(json!({"clientId":cfg["client_id"],"tenant":if uuid::Uuid::parse_str(tenant).is_ok(){tenant}else{""}}));
            }
        }
    }
    Ok(json!({"clientId":"","tenant":""}))
}
pub fn remove_account(store:&Store,id:i64)->Result<()>{
    let _g=GRANT_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let keys=FEATURES.map(|f|key(id,f));
    let entries=keys.iter().map(|k|(k.as_str(),None)).collect::<Vec<_>>();
    profile::save_secrets(&store.root,&entries)
}
pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let id=n(a,"account");
    let feature=s(a,"feature");
    ensure!(FEATURES.contains(&feature)&&id>0,"Ungültige Auswahl.");
    let secret=key(id,feature);
    if s(a,"op")=="disconnect" {
        let _g=GRANT_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        profile::save_secret(&store.root,&secret,None)?;
        return Ok(json!({"connected":false}))
    }
    let email=mailbox(db,id)?;
    if s(a,"op")=="status" {
        let saved=grant_for(store,id,&email,feature)?;
        let mut v=defaults(store,id)?;
        if let Some(data)=&saved{
            v["clientId"]=data["registration"]["client_id"].clone();
            let t=s(&data["registration"],"tenant");
            if t!="organizations"{v["tenant"]=t.into();}
        }
        v["connected"]=saved.is_some().into();v["email"]=email.into();
        return Ok(v)
    }
    ensure!(s(a,"op")=="connect" && a["confirmed"]==true,"Ungültige Auswahl.");
    ensure_online(store,db,c)?;
    let tenant=s(a,"tenant").trim();
    ensure!(!tenant.eq_ignore_ascii_case("9188040d-6c67-4c5b-b112-36a304b66dad"),WRONG);
    let cfg=json!({"provider":"MicrosoftWork","feature":feature,
        "client_id":s(a,"clientId").trim(),"tenant":if tenant.is_empty(){"organizations"}else{tenant}});
    let mut grant=oauth::authorize_registered(store,"MicrosoftWork",&email,&cfg,c)?;
    ensure_online(store,db,c)?;
    let identity=who(s(&grant,"access_token"))?;
    check_login(&email,&identity,"")?;
    grant["subject_id"]=identity["id"].clone();
    let _g=GRANT_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    ensure!(mailbox(db,id)?==email,WRONG);
    ensure_online(store,db,c)?;
    profile::save_secret(&store.root,&secret,Some(&grant.to_string()))?;
    Ok(json!({"connected":true,"email":email}))
}
// Every path is assembled by Rust. Also bind the method and token to one
// feature, including any continuation page returned by Microsoft.
fn target(feature:&str,method:&str,path:&str)->Result<Url>{
    ensure!(!path.is_empty() && path.len()<=32768 && !path.contains(['#','\\','\r','\n']) && !path.starts_with('/'),INVALID);
    let parts=path.split('?').next().unwrap().split('/').collect::<Vec<_>>();
    ensure!(parts.iter().all(|p|!p.is_empty() && !matches!(p.to_ascii_lowercase().as_str(),"."|".."|"%2e"|"%2e%2e"|".%2e"|"%2e.")),INVALID);
    let allowed=match (feature,method,parts.as_slice()) {
        ("away17","GET",["me","mailboxSettings","automaticRepliesSetting"])|("away17","PATCH",["me","mailboxSettings"])=>true,
        ("edit18","GET",["me","mailFolders","inbox"|"archive"|"deleteditems"|"junkemail"|"drafts"])=>true,
        ("edit18","GET"|"PATCH",["me","mailFolders","inbox","messageRules",_])|
        ("edit18","GET"|"POST",["me","mailFolders","inbox","messageRules"])|
        ("rooms18","GET",["places","microsoft.graph.room"])|
        ("rooms18","POST",["me","calendar","getSchedule"])=>true,
        ("rules17","GET",["me","mailFolders","inbox","messageRules"])=>true,
        ("recovery17","GET",["me","mailFolders","archive"|"inbox"|"drafts"|"sentitems","messages",_])=>true,
        ("recovery17","GET",["me","mailFolders","recoverableitemsdeletions","messages"]|["me","mailFolders","recoverableitemsdeletions","messages",_])=>true,
        ("recovery17","POST",["me","mailFolders","recoverableitemsdeletions","messages",_,"move"])=>true,
        ("identity","GET",["me"])=>true,
        ("todo134","GET",["me","todo","lists"])=>true,
        ("todo134","GET"|"POST",["me","todo","lists",_,"tasks"])=>true,
        ("todo134","GET"|"PATCH",["me","todo","lists",_,"tasks",_,"checklistItems",_])=>true,
        ("todo134","GET"|"POST",["me","todo","lists",_,"tasks",_,"checklistItems"])=>true,
        ("todo134","GET"|"PATCH"|"DELETE",["me","todo","lists",_,"tasks",_])=>true,
        ("notesRead133","GET",["me","onenote","pages"]|["me","onenote","pages",_,"content"])=>true,
        ("presence133","GET",["users",_]|["users",_,"presence"])=>true,
        ("share133","GET",["me","chats"])=>true,
        ("share133","POST",["chats",_,"messages"])=>true,
        ("notes132","POST",["me","onenote","pages"])=>true,
        ("report132","GET",["me","messages"])=>true,
        ("report132","POST",["me","messages",_,"reportMessage"])=>true,
        ("chat","GET",["me","onlineMeetings"])=>true,
        ("delegates","GET"|"POST",["me","calendar","calendarPermissions"])=>true,
        ("delegates","PATCH"|"DELETE",["me","calendar","calendarPermissions",_])=>true,
        ("directory","GET",["me"|"users"|"groups"]|["groups"|"users",_]|["groups",_,"owners"|"members"])=>true,
        ("files","POST",["me","drive","items",_,"createLink"])|
        ("files","GET",["me","drive","items",_,"permissions"])|
        ("files","DELETE",["me","drive","items",_,"permissions",_])=>true,
        ("files","GET",["shares",_,"driveItem"]|["drives",_,"items",_,"permissions"])=>true,
        ("files","POST",["drives",_,"items",_,"invite"])=>true,
        ("tips","POST",["me","getMailTips"])=>true,
        ("recall","GET",["me","mailFolders","sentitems","messages"])=>true,
        ("recall","POST",["me","mailFolders","sentitems","messages",_,"recall"])=>true,
        _=>false
    };
    ensure!(allowed,INVALID);
    let api=if feature=="recall" && method=="POST" {"beta"}else{"v1.0"};
    let url=Url::parse(&format!("https://graph.microsoft.com/{api}/{path}"))?;
    ensure!(url.host_str()==Some("graph.microsoft.com")&&url.path().starts_with(&format!("/{api}/")),INVALID);
    Ok(url)
}
fn execute(token:&str,method:&str,url:&Url,body:&Value)->Result<Value>{
    let agent=ureq::AgentBuilder::new().tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .redirects(0).timeout(Duration::from_secs(30)).build();
    let mut req=agent.request(method,url.as_str()).set("Authorization",&format!("Bearer {token}")).set("Accept","application/json");
    if url.path().starts_with("/v1.0/users") || url.path().starts_with("/v1.0/groups"){req=req.set("ConsistencyLevel","eventual");}
    if url.path().ends_with("/content"){req=req.set("Accept","text/html");}
    let result=if body.is_null(){req.call()}else if url.path().ends_with("/onenote/pages"){
        if body.is_object(){let (boundary,bytes)=crate::note134::multipart(body)?;req.set("Content-Type",&format!("multipart/form-data; boundary={boundary}")).send_bytes(&bytes)}else{req.set("Content-Type","text/html; charset=utf-8").send_string(body.as_str().context(INVALID)?)}
    }else{req.send_json(body)};
    let r=match result{
        Ok(r) if (200..300).contains(&r.status()) =>r,
        Err(ureq::Error::Status(401|403,_))=>bail!("Microsoft hat den Zugriff abgelehnt. Bitte die Freigabe und die Anmeldung prüfen."),
        Err(ureq::Error::Status(429,_))=>bail!("Microsoft begrenzt gerade die Anfragen. Bitte später erneut abgleichen."),
        Err(ureq::Error::Status(code,_))=>bail!("Microsoft Graph (HTTP {code})."),
        _ if method!="GET"=>bail!("Keine eindeutige Serverantwort. Prüfe den Stand vor einem erneuten Versuch."),
        _=>bail!("Microsoft Graph ist derzeit nicht erreichbar.")
    };
    if url.path().ends_with("/recall"){
        ensure!(r.status()==202,"Keine eindeutige Serverantwort. Prüfe den Stand vor einem erneuten Versuch.");
        return Ok(json!({"accepted":true,"status":202}))
    }
    if method=="POST" && (url.path().ends_with("/onenote/pages")||url.path().ends_with("/messages")){ensure!(r.status()==201,"Keine eindeutige Serverantwort.");}
    if url.path().ends_with("/reportMessage"){ensure!(r.status()==200,"Keine eindeutige Serverantwort.");}
    if r.status()==204{return Ok(Value::Null)}
    let mut bytes=Vec::new();
    r.into_reader().take(16*1024*1024+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len()<=16*1024*1024,"Die Serverantwort ist zu groß.");
    if url.path().ends_with("/content"){return Ok(Value::String(String::from_utf8(bytes)?))}
    serde_json::from_slice(&bytes).map_err(|_|anyhow!("Unvollständige Microsoft-Antwort."))
}
fn who(token:&str)->Result<Value>{
    execute(token,"GET",&target("identity","GET","me?$select=id,mail,userPrincipalName")?,&Value::Null)
}
pub fn request(store:&Store,a:&Value,c:&AtomicBool,feature:&str,method:&str,path:&str,body:&Value)->Result<Value>{
    ensure!(FEATURES.contains(&feature),"Ungültige Auswahl.");
    let url=target(feature,method,path)?;
    let token=authenticated(store,n(a,"account"),feature,method,c)?;
    execute(&token,method,&url,body)
}
// This isolated grant is never exposed to JavaScript or the generic Graph
// resource router. Only /me/sendMail consumes it, after verifying the actor.
pub(crate) fn shared_send_grant(store:&Store,id:i64)->Result<zeroize::Zeroizing<String>>{
    authenticated(store,id,"sharedSend","POST",&AtomicBool::new(false))
}
pub(super) fn authenticated(store:&Store,id:i64,feature:&str,method:&str,c:&AtomicBool)->Result<zeroize::Zeroizing<String>>{
    let db=store.db()?;
    ensure_online(store,&db,c)?;
    let mail=mailbox(&db,id)?;
    let token={
        let _g=GRANT_LOCK.lock().unwrap_or_else(|e|e.into_inner());
        let grant=grant_for(store,id,&mail,feature)?.context(NO_AUTH)?;
        let fresh=grant["expires"].as_f64().unwrap_or(0.)<=chrono::Utc::now().timestamp() as f64+90.;
        let token=oauth::cached_access(store,&key(id,feature),&grant)?;
        if fresh || method!="GET"{
            let user=who(&token)?;
            if check_login(&mail,&user,s(&grant,"subject_id")).is_err(){
                profile::save_secret(&store.root,&key(id,feature),None)?;
                bail!(WRONG)
            }
        }
        zeroize::Zeroizing::new(token)
    };
    ensure_online(store,&db,c)?;
    ensure!(mailbox(&db,id)?==mail,WRONG);
    Ok(token)
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{io::{Write,BufRead,BufReader},net::TcpListener};
    #[test]
    fn identity_check_and_mailbox_isolation()->Result<()>{
        let d=tempfile::tempdir()?;
        let root=Store::open(d.path())?;
        let db=root.db()?;
        db.execute("INSERT INTO accounts(id,email,name,enabled,imap_host,smtp_host) VALUES(91,'Admin@example.test','A',1,'outlook.office365.com','smtp.office365.com')",[])?;
        let email=mailbox(&db,91)?;
        let profile=json!({"mail":"ADMIN@example.test","id":"sub","userPrincipalName":"admin@tenant.test"});
        check_login(&email,&profile,"sub")?;
        assert!(check_login(&email,&profile,"different").is_err());
        assert!(check_login("else@example.test",&profile,"").is_err());
        assert!(check_login("",&profile,"").is_err());
        assert_ne!(key(1,"files"),key(2,"files"));
        assert_ne!(key(1,"tips"),key(1,"directory"));
        let c=AtomicBool::new(false);
        let mut args=json!({"op":"status","feature":"tips","account":91});
        let state=command(&root,&db,&args,&c)?;
        assert_eq!(state["connected"],false);
        assert!(state.get("access_token").is_none());
        args["feature"]="unknown".into();
        assert!(command(&root,&db,&args,&c).is_err());
        store::set(&db,"work_offline",&json!(true))?;
        assert!(request(&root,&args,&c,"tips","POST","me/getMailTips",&json!({})).unwrap_err().to_string().contains("offline"));
        db.execute("UPDATE accounts SET enabled=0 WHERE id=91",[])?;
        assert!(mailbox(&db,91).is_err());
        Ok(())
    }
    #[test]
    fn explicit_resource_and_method_boundary()->Result<()>{
        for method in ["GET","DELETE","PATCH"]{target("todo134",method,"me/todo/lists/A/tasks/B")?;}
        target("todo134","GET","me/todo/lists/A/tasks/B/checklistItems")?;
        target("todo134","POST","me/todo/lists/A/tasks/B/checklistItems")?;for method in ["PATCH","DELETE"]{assert!(target("todo134",method,"me/todo/lists/A/tasks/B/checklistItems").is_err());}
        target("todo134","POST","me/todo/lists/A/tasks")?;
        assert!(target("todo134","DELETE","me/todo/lists/A").is_err());
        assert!(target("todo134","GET","me/messages").is_err());
        assert!(target("files","GET","me/todo/lists").is_err());
        for (feature,method,path) in [
            ("directory","GET","users?$filter=startswith(displayName,'M')"),
            ("directory","GET","users/a?$select=id"),("directory","GET","groups/a/members"),
            ("files","GET","shares/u!xyz/driveItem?$select=id"),("files","POST","drives/a/items/b/invite"),
            ("tips","POST","me/getMailTips"),("recall","GET","me/mailFolders/sentitems/messages?%24top=2"),
            ("recall","POST","me/mailFolders/sentitems/messages/a%2Fb/recall")]{
            let u=target(feature,method,path)?;
            assert_eq!(u.host_str(),Some("graph.microsoft.com"));
            assert_eq!(u.path().starts_with("/beta/"),path.ends_with("/recall"));
        }
        for path in ["https://example.test/","//example.test/","users/..","users/%2e%2e","users/a#page","users\\bar","users/","groups/a/owners/abc","me/getMailTips"]{
            assert!(target("directory","GET",path).is_err(),"{}",path);
        }
        for op in ["PATCH","DELETE"] {
            target("delegates",op,"me/calendar/calendarPermissions/abc%3D")?;
            assert!(target("delegates",op,"me/calendar/calendarPermissions").is_err());
            assert!(target("delegates",op,"me/calendar/events/abc").is_err());
            assert!(target("chat",op,"me/calendar/calendarPermissions/abc").is_err());
        }
        target("delegates","POST","me/calendar/calendarPermissions")?;
        target("chat","GET","me/onlineMeetings?$filter=x")?;
        assert!(target("chat","POST","me/onlineMeetings").is_err());
        assert!(target("sharedSend","POST","me/sendMail").is_err());
        assert!(target("recall","POST","me/sendMail").is_err());
        assert!(target("tips","GET","me/getMailTips").is_err());
        assert!(target("directory","POST","groups/id/members").is_err());
        Ok(())
    }
    fn fixture(code:u16,body:&str,payload:Value)->Result<Value>{
        let path=if payload.is_null(){"recall"}else if payload.is_string(){"me/onenote/pages"}else if payload.get("ReportAction").is_some(){"me/messages/id/reportMessage"}else{"invite"};
        transport(code,body,payload,"POST",path)
    }
    fn transport(code:u16,body:&str,payload:Value,method:&str,path:&str)->Result<Value>{
        let listener=TcpListener::bind("127.0.0.1:0")?;
        let addr=listener.local_addr()?;
        let reply=format!("HTTP/1.1 {code} simulated\r\nConnection: close\r\nLocation: http://127.0.0.1:1/\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",body.len(),body);
        let thread=std::thread::spawn(move||{
            let (mut client,_)=listener.accept().unwrap();
            client.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            let mut reader=BufReader::new(client.try_clone().unwrap());
            let mut headers=String::new();
            while !headers.ends_with("\r\n\r\n"){assert!(reader.read_line(&mut headers).unwrap()>0);}
            let headers=headers.to_ascii_lowercase();
            assert!(headers.contains("authorization: bearer test-only"));
            let count=headers.lines().find_map(|x|x.strip_prefix("content-length: ")).unwrap_or("0").parse().unwrap();
            let mut b=vec![0;count];
            reader.read_exact(&mut b).unwrap();
            client.write_all(reply.as_bytes()).unwrap();
            b
        });
        let result=execute("test-only",method,&Url::parse(&format!("http://{addr}/{path}"))?,&payload);
        let actual=thread.join().unwrap();
        if payload.is_null(){assert!(actual.is_empty())}else if let Some(text)=payload.as_str(){assert_eq!(actual,text.as_bytes())}else{assert_eq!(serde_json::from_slice::<Value>(&actual)?,payload)}
        result
    }
    #[test]
    fn planning_graph_transport()->Result<()>{
        for (f,m,p) in [("notesRead133","GET","me/onenote/pages/p/content"),("presence133","GET","users/id/presence"),("share133","GET","me/chats"),("share133","POST","chats/id/messages")] {
            assert!(target(f,m,p).is_ok());
            assert!(target(f,"DELETE",p).is_err());
            assert!(target("files",m,p).is_err());
        }
        let chat=json!({"body":{"contentType":"text","content":"Vorschau"}});
        assert!(transport(200,"{}",chat.clone(),"POST","chats/id/messages").is_err());
        assert_eq!(transport(201,r#"{"id":"sent"}"#,chat,"POST","chats/id/messages")?["id"],"sent");
        assert_eq!(transport(200,"<p>Notiz</p>",Value::Null,"GET","me/onenote/pages/p/content")?,"<p>Notiz</p>");
        assert_eq!(transport(200,r#"{"availability":"Away"}"#,Value::Null,"GET","users/id/presence")?["availability"],"Away");
        Ok(())
    }
    #[test]
    fn daily_graph_transport()->Result<()>{
        assert!(target("notes132","POST","me/onenote/pages").is_ok());
        assert!(target("report132","POST","me/messages/id/reportMessage").is_ok());
        assert!(target("notes132","POST","me/messages/id/reportMessage").is_err());
        assert!(target("report132","POST","me/onenote/pages").is_err());
        let html=json!("<html><body>Termin &amp; Gäste</body></html>");
        let report=json!({"ReportAction":"phish","IsMessageMoveRequested":false});
        let body=r#"{"id":"123"}"#;
        assert_eq!(fixture(201,body,html.clone())?["id"],"123");
        assert_eq!(fixture(200,body,report.clone())?["id"],"123");
        assert!(fixture(200,body,html).is_err());
        assert!(fixture(201,body,report).is_err());
        Ok(())
    }
    #[test]
    fn recall_only_accepts_202_and_preserves_partial_invites()->Result<()>{
        assert_eq!(fixture(202,"accepted",Value::Null)?,json!({"accepted":true,"status":202}));
        for code in [200,302,403,429,503]{
            let err=fixture(code,"example response",Value::Null).unwrap_err().to_string();
            assert!(!err.contains("test-only")&&!err.contains("example response"));
        }
        let batch=json!({"value":[{"error":{"code":"denied"}}]});
        assert_eq!(fixture(207,&batch.to_string(),json!({"roles":["read"]}))?,batch);
        Ok(())
    }
}

#[test]
fn permissions18()->Result<()>{
 target("edit18","PATCH","me/mailFolders/inbox/messageRules/abc")?;
 target("rooms18","GET","places/microsoft.graph.room?$top=100")?;
 target("rooms18","POST","me/calendar/getSchedule")?;
 target("files","POST","me/drive/items/doc/createLink")?;
 target("files","DELETE","me/drive/items/doc/permissions/link")?;
 target("recovery17","GET","me/mailFolders/archive/messages/abc?$select=id")?;
 assert!(target("rules17","PATCH","me/mailFolders/inbox/messageRules/abc").is_err());
 assert!(target("edit18","DELETE","me/mailFolders/inbox/messageRules/abc").is_err());
 assert!(target("rooms18","POST","me/mailFolders/inbox/messageRules").is_err());
 assert!(target("files","DELETE","me/drive/items/doc").is_err());Ok(())
}
