//! Delegated submission uses the verified business user's Mail.Send.Shared
//! grant and the original MIME message. Exchange, not a local role switch,
//! determines the effective sender. A delegation never falls back to SMTP.
use crate::{store::{self,Store,n,s,on},shared_accounts};
use anyhow::{bail,ensure,Context,Result};
use base64::{engine::general_purpose::STANDARD,Engine};
use lettre::address::Envelope;
use mailparse::{MailAddr,MailHeaderMap};
use rusqlite::{Connection,OptionalExtension};
use serde_json::{json,Value};
use std::{collections::BTreeSet,io::{self,Read},sync::Arc,time::Duration};

pub(crate) const DENIED:&str="Versand aus diesem Gemeinschaftspostfach ist nicht freigegeben.";
const STALE:&str="Die Versandrolle oder das Hauptkonto hat sich geändert. Bitte den Entwurf erneut prüfen.";
const INVALID:&str="Die Absender- oder Empfängerangaben passen nicht zum bestätigten Versand.";
const UNCERTAIN:&str="Versandstatus unklar. Vor einem neuen Versuch den Ordner „Gesendet“ des Hauptkontos prüfen.";
const ENDPOINT:&str="https://graph.microsoft.com/v1.0/me/sendMail";

fn selection(db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    if id<=0{return Ok(Value::Null);}
    let Some((parent,actor,mode,revoked,revision))=db.query_row("SELECT parent,actor,send_mode,revoked,revision FROM shared_accounts WHERE account=?",
        [id],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,bool>(3)?,r.get::<_,i64>(4)?))).optional()? else{return Ok(Value::Null)};
    Ok(json!({"account":id,"parent":parent,"actor":actor,"mode":mode,"email":s(a,"email"),"revoked":revoked,"revision":revision}))
}
// Drafts may be saved offline and while access is suspended. Never convert a
// previously saved delegated message into an ordinary SMTP message.
pub(crate) fn route(db:&Connection,a:&Value,form:&Value,draft:bool)->Result<Value>{
    let route=selection(db,a)?;
    let saved=&form["shared_send"];
    if route.is_null(){
        ensure!(saved.is_null(),STALE);
        return Ok(Value::Null)
    }
    if draft{return Ok(route);}
    ensure!(form["shared_confirmed"]==true&&saved==&route,STALE);
    ensure!(route["revoked"]==false&&matches!(s(&route,"mode"),"as"|"behalf")&&on(&a["enabled"]),DENIED);
    let primary=shared_accounts::parent(db,a)?.context(DENIED)?;
    ensure!(n(&primary,"id")==n(&route,"parent")&&on(&primary["enabled"])&&
        s(&primary,"email").eq_ignore_ascii_case(s(&route,"actor"))&&
        !s(a,"email").eq_ignore_ascii_case(s(&primary,"email")),STALE);
    Ok(route)
}
pub(crate) fn sender(db:&Connection,a:&Value)->Result<Option<lettre::message::Mailbox>>{
    let route=selection(db,a)?;
    if s(&route,"mode")=="behalf"{
        return Ok(Some(lettre::message::Mailbox::new(None,s(&route,"actor").parse()?)));
    }
    Ok(None)
}
fn addresses(headers:&[mailparse::MailHeader<'_>],field:&str)->Result<Vec<String>>{
    let mut list=Vec::new();
    for h in headers.get_all_headers(field){
        let sent=mailparse::addrparse_header(h)?;
        for address in sent.iter(){
            let MailAddr::Single(one)=address else{bail!(INVALID)};
            list.push(one.addr.to_ascii_lowercase());
        }
    }
    Ok(list)
}
// Lettre deliberately removes Bcc from outgoing raw MIME. Graph has no
// separate SMTP envelope. Restore only blind envelope recipients for the
// Graph request, without modifying the locally stored, signed or queued copy.
fn blind_header(route:&Value,envelope:&Envelope,raw:&[u8])->Result<Vec<u8>>{
    let headers=mailparse::parse_headers(raw)?.0;
    ensure!(addresses(&headers,"From")?==[s(route,"email").to_ascii_lowercase()],INVALID);
    let sender=addresses(&headers,"Sender")?;
    ensure!(match s(route,"mode"){
        "as"=>sender.is_empty(),
        "behalf"=>sender==[s(route,"actor").to_ascii_lowercase()],
        _=>false
    },INVALID);
    ensure!(headers.get_first_header("Bcc").is_none()&&!headers.iter().any(|h|h.get_key().to_ascii_lowercase().starts_with("resent-")),INVALID);
    let mut blind=envelope.to().iter().map(|addr|addr.to_string().to_ascii_lowercase()).collect::<BTreeSet<_>>();
    ensure!(!blind.is_empty(),INVALID);
    let visible=addresses(&headers,"To")?.into_iter().chain(addresses(&headers,"Cc")?).collect::<BTreeSet<_>>();
    for addr in visible{ensure!(blind.remove(&addr),INVALID);}
    if blind.is_empty(){return Ok(Vec::new());}
    for addr in &blind{
        ensure!(addr.len()<=980 && !addr.contains(['\n','\r','\0',',',';','<','>']),INVALID);
    }
    Ok(format!("Bcc: {}\r\n",blind.into_iter().collect::<Vec<_>>().join(",\r\n ")).into_bytes())
}

// Stream MIME as continuous base64, including when a chunk crosses the
// in-memory Bcc prefix. No second encoded copy of large images is retained.
struct Encoded<R:Read>{input:R,chunk:Vec<u8>,next:usize}
impl<R:Read> Encoded<R>{
    fn new(input:R)->Self{Self{input,chunk:Vec::new(),next:0}}
}
impl<R:Read> Read for Encoded<R>{
    fn read(&mut self,out:&mut[u8])->io::Result<usize>{
        if out.is_empty(){return Ok(0);}
        if self.next==self.chunk.len(){
            let mut plain=[0u8;3*4096];
            let mut size=0;
            while size<plain.len(){
                let n=self.input.read(&mut plain[size..])?;
                if n==0{break;}
                size+=n;
            }
            if size==0{return Ok(0);}
            self.chunk.resize(size.div_ceil(3)*4,0);
            STANDARD.encode_slice(&plain[..size],&mut self.chunk).map_err(io::Error::other)?;
            self.next=0;
        }
        let count=(self.chunk.len()-self.next).min(out.len());
        out[..count].copy_from_slice(&self.chunk[self.next..self.next+count]);
        self.next+=count;Ok(count)
    }
}
fn submit(url:&str,token:&str,prefix:&[u8],raw:&[u8],uncertain:&mut bool)->Result<()>{
    let client=ureq::AgentBuilder::new().tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .redirects(0).timeout(Duration::from_secs(120)).build();
    let length=prefix.len().checked_add(raw.len()).and_then(|len|len.div_ceil(3).checked_mul(4)).context(INVALID)?;
    let request=client.post(url).set("Authorization",&format!("Bearer {token}"))
        .set("Content-Type","text/plain").set("Content-Length",&length.to_string());
    let response=request.send(Encoded::new(prefix.chain(raw)));
    match response{
        Ok(r) if r.status()==202=>Ok(()),
        Err(ureq::Error::Status(401|403,_))=>bail!("Microsoft hat den Versand abgelehnt. Bitte Anmeldung und Exchange-Versandrechte prüfen."),
        Err(ureq::Error::Status(413,_))=>bail!("Microsoft hat die Nachricht wegen ihrer Größe abgelehnt."),
        Err(ureq::Error::Status(429,_))=>bail!("Microsoft begrenzt gerade die Anfragen. Bitte später erneut versuchen."),
        Err(ureq::Error::Status(code,_)) if (400..500).contains(&code)&&code!=408=>bail!("Microsoft Graph (HTTP {code})."),
        _=>{*uncertain=true;bail!(UNCERTAIN)}
    }
}
pub(crate) fn deliver(store:&Store,db:&Connection,route:&Value,envelope:&Envelope,raw:&[u8],
    uncertain:&mut bool,final_check:impl FnOnce()->Result<()>)->Result<()>{
    let prefix=blind_header(route,envelope,raw)?;
    let token=crate::work_graph::shared_send_grant(store,n(route,"parent"))?;
    let account=store::account(db,n(route,"account"))?;
    ensure!(self::route(db,&account,&json!({"shared_send":route,"shared_confirmed":true}),false)?==*route,STALE);
    final_check()?;
    crate::inbox_focus::require_online(db)?;
    ensure!(!store.access.status().locked,"Die App ist gesperrt.");
    submit(ENDPOINT,&token,&prefix,raw,uncertain)
}

#[cfg(test)]
mod tests{
    use super::*;
    use std::{io::{Write,BufReader,BufRead},net::TcpListener};

    fn seed()->Result<(tempfile::TempDir, Store, Connection)>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,name,enabled,auth_type,protocol,imap_host,imap_port,imap_security,smtp_host,smtp_port,smtp_security) VALUES
          (81,'owner@example.test','Owner',1,'oauth2','imap','outlook.office365.com',993,'ssl','smtp.office365.com',587,'starttls'),
          (82,'team@example.test','Team',1,'oauth2','imap','outlook.office365.com',993,'ssl','smtp.office365.com',587,'starttls');
          INSERT INTO shared_accounts(account,parent,actor,target,send_mode) VALUES(82,81,'owner@example.test','team@example.test','as');")?;
        Ok((dir,store,db))
    }

    #[test]
    fn delegated_identity_draft_and_envelope()->Result<()>{
        let (_dir,store,db)=seed()?;
        let a=store::account(&db,82)?;
        let parent=store::account(&db,81)?;
        assert!(crate::network::credential(&store,&a).is_err());
        assert!(crate::work_graph::command(&store,&db,&json!({"op":"status","account":82,"feature":"sharedSend"}),
            &std::sync::atomic::AtomicBool::new(false)).is_err());
        assert!(route(&db,&a,&json!({}),false).is_err());
        assert!(route(&db,&parent,&json!({}),false)?.is_null());
        for mode in ["as","behalf"]{
            db.execute("UPDATE shared_accounts SET send_mode=?, revision=revision+1",[mode])?;
            let role=selection(&db,&a)?;
            let mut form=json!({"account_id":82,"shared_send":role,"to":"one@example.test","cc":"two@example.test",
                "bcc":"blind@example.test","subject":"Project","text":"Hello","files":[]});
            assert!(route(&db,&a,&form,false).is_err());
            let saved=crate::compose::deliver(&store,&form,true)?;
            let draft=store::message(&db,n(&saved,"id"))?;
            assert_eq!(draft["extra"]["shared_send"],role);
            assert_eq!(draft["sender"],"team@example.test");
            assert!(route(&db,&a,&draft["extra"],false).is_err());
            form["shared_confirmed"]=json!(true);
            assert_eq!(route(&db,&a,&form,false)?,role);
            assert!(route(&db,&parent,&form,false).is_err());
            let (msg,_)=crate::compose::build(&store,&db,&form,&a,false)?;
            let raw=msg.formatted();
            let headers=mailparse::parse_headers(&raw)?.0;
            assert_eq!(addresses(&headers,"Sender")?,if mode=="as"{vec![]}else{vec!["owner@example.test".to_owned()]});
            assert!(headers.get_first_header("Bcc").is_none());
            assert_eq!(blind_header(&role,msg.envelope(),&raw)?,b"Bcc: blind@example.test\r\n");
            let mut wrong=role.clone();
            wrong["email"]=json!("other@example.test");
            assert!(blind_header(&wrong,msg.envelope(),&raw).is_err());
            assert!(blind_header(&role,msg.envelope(),&[b"Bcc: unwanted@example.test\r\n".as_slice(),&raw].concat()).is_err());
        }
        Ok(())
    }

    #[test]
    fn queued_delegation_stops_on_revision_change_without_smtp()->Result<()>{
        let (_dir,store,db)=seed()?;
        let a=store::account(&db,82)?;
        let role=selection(&db,&a)?;
        let form=json!({"account_id":82,"shared_send":role,"shared_confirmed":true,
            "to":"one@example.test","subject":"Scheduled","text":"Hello","files":[],
            "token":uuid::Uuid::new_v4().to_string(),"due":chrono::Utc::now().timestamp()});
        let queued=crate::outbox::enqueue(&store,&form)?;
        let stored=store::message(&db,n(&queued,"id"))?;
        assert_eq!(stored["extra"]["shared_send"],role);
        assert!(route(&db,&a,&stored["extra"],false)?.is_object());
        db.execute("UPDATE shared_accounts SET revision=revision+1",[])?;
        let result=crate::outbox::dispatch_with_credentials(&store,|_|panic!("unexpected SMTP"))?;
        assert!(s(&result,"error").contains(STALE),"{result}");
        db.execute("UPDATE shared_accounts SET send_mode='none'",[])?;
        assert!(route(&db,&a,&json!({"shared_confirmed":true,"shared_send":selection(&db,&a)?}),false).is_err());
        db.execute("UPDATE shared_accounts SET send_mode='as',revoked=1",[])?;
        assert!(route(&db,&a,&json!({"shared_confirmed":true,"shared_send":selection(&db,&a)?}),false).is_err());
        Ok(())
    }

    #[test]
    fn local_graph_mime_request_and_rejections()->Result<()>{
        let raw=vec![0xA5;65539];
        let prefix=b"Bcc: contact@example.test\r\n";
        for status in [202,403,413,503]{
            let socket=TcpListener::bind("127.0.0.1:0")?;
            let url=format!("http://{}/v1.0/me/sendMail",socket.local_addr()?);
            let worker=std::thread::spawn(move||->Result<Vec<u8>>{
                let (mut stream,_)=socket.accept()?;
                stream.set_read_timeout(Some(Duration::from_secs(8)))?;
                let mut reader=BufReader::new(&stream);
                let mut headers=String::new();
                while !headers.ends_with("\r\n\r\n"){ensure!(reader.read_line(&mut headers)?>0);}
                let headers=headers.to_ascii_lowercase();
                assert!(headers.starts_with("post /v1.0/me/sendmail "));
                assert!(headers.contains("authorization: bearer demo\r\n"));
                assert!(headers.contains("content-type: text/plain\r\n"));
                let length=headers.lines().find_map(|s|s.strip_prefix("content-length: ")).unwrap().parse::<usize>()?;
                let mut body=vec![0;length];
                reader.read_exact(&mut body)?;
                write!(stream,"HTTP/1.1 {status} Status\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                Ok(STANDARD.decode(&body)?)
            });
            let mut unknown=false;
            let response=submit(&url,"demo",prefix,&raw,&mut unknown);
            assert_eq!(worker.join().unwrap()?,[prefix.as_slice(),&raw].concat());
            assert_eq!(response.is_ok(),status==202,"{response:?}");
            assert_eq!(unknown,status==503);
        }
        Ok(())
    }
}
