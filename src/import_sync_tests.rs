use crate::{import_sync, mime, store::{self,Store}};
use anyhow::Result;
use std::{cell::RefCell,collections::VecDeque,io::{Read,Write},rc::Rc,sync::atomic::AtomicBool};

#[derive(Default)]
struct TestMailbox{
    commands:Vec<String>,messages:Vec<Vec<u8>>,drop_after_append:bool,folders:Vec<String>,
}
struct Wire{
    mailbox:Rc<RefCell<TestMailbox>>,input:VecDeque<u8>,written:Vec<u8>,literal:Option<(usize,String)>,
}
impl Wire{
    fn reply(&mut self,text:&str){self.input.extend(text.bytes());}
    fn command(&mut self,line:&str){
        let (tag,cmd)=line.split_once(' ').unwrap();
        let mut box_=self.mailbox.borrow_mut();box_.commands.push(cmd.to_string());
        let mut answer=String::new();
        if cmd.starts_with("APPEND "){
            let size=cmd.rsplit('{').next().unwrap().trim_end_matches('}').parse().unwrap();self.literal=Some((size,tag.into()));
            drop(box_);self.reply("+ send literal\r\n");return;
        }else if cmd.starts_with("UID SEARCH "){
            let marker=cmd.split('"').nth(1).unwrap_or("");
            if cmd.contains("X-Sioni-Import-ID") && box_.messages.iter().any(|m|m.starts_with(format!("X-Sioni-Import-ID: {marker}\r\n").as_bytes())){answer+="* SEARCH 44\r\n";}else{answer+="* SEARCH\r\n";}
        }else if cmd.starts_with("LIST "){
            for name in &box_.folders{answer+=&format!("* LIST () \".\" \"{name}\"\r\n");}
        }else if cmd.starts_with("CREATE "){
            box_.folders.push(cmd.trim_start_matches("CREATE ").trim_matches('"').to_string());
        }else if !cmd.starts_with("LOGIN "){panic!("unexpected command: {cmd}");}
        drop(box_);answer+=&format!("{tag} OK done\r\n");self.reply(&answer);
    }
}
impl Write for Wire{
    fn write(&mut self,data:&[u8])->std::io::Result<usize>{
        self.written.extend_from_slice(data);
        loop{
            if let Some((len,tag))=self.literal.clone(){
                if self.written.len()<len+2{break;}
                let raw:Vec<_>=self.written.drain(..len).collect();assert_eq!(self.written.drain(..2).collect::<Vec<_>>(),b"\r\n");
                self.literal=None;let mut state=self.mailbox.borrow_mut();state.messages.push(raw);
                let drop_reply=std::mem::take(&mut state.drop_after_append);drop(state);
                if !drop_reply{self.reply(&format!("{tag} OK done\r\n"));}continue;
            }
            let Some(i)=self.written.windows(2).position(|s|s==b"\r\n")else{break};
            let line:Vec<_>=self.written.drain(..i+2).collect();self.command(std::str::from_utf8(&line[..i]).unwrap());
        }Ok(data.len())
    }
    fn flush(&mut self)->std::io::Result<()>{Ok(())}
}
impl Read for Wire{
    fn read(&mut self,out:&mut [u8])->std::io::Result<usize>{
        let n=out.len().min(self.input.len());for b in &mut out[..n]{*b=self.input.pop_front().unwrap();}Ok(n)
    }
}
fn connect(state:&Rc<RefCell<TestMailbox>>)->imap::Session<Wire>{
    let mut c=imap::Client::new(Wire{mailbox:state.clone(),input:b"* OK test\r\n".iter().copied().collect(),written:Vec::new(),literal:None});
    c.read_greeting().unwrap();c.login("test","fixture").map_err(|e|e.0).unwrap()
}
#[test]
fn imap_publication_requires_opt_in_and_recovers_after_lost_append_reply()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(5,'imap@example.test','imap')",[])?;
    let f=store::folder(&db,Some(5),"Posteingang","inbox",Some("INBOX"))?;
    let data=b"Date: Mon, 16 Nov 2026 10:15:00 +0100\r\nFrom: old@example.test\r\nMessage-ID: <original@example.test>\r\nSubject: Original\r\n\r\nText\r\n";
    let id=mime::store_raw(&store,&db,data,f,Some(5),None,None)?;
    db.execute("UPDATE messages SET unread=0,starred=1 WHERE id=?",[id])?;
    let server=Rc::new(RefCell::new(TestMailbox{drop_after_append:true,..Default::default()}));let cancel=AtomicBool::new(false);
    let publish=||import_sync::publish(&store,&db,&mut connect(&server),f,"INBOX","123",&cancel,&|_|{});
    import_sync::remember(&db,id,None)?;publish()?;assert!(server.borrow().messages.is_empty());
    import_sync::remember(&db,id,Some(0))?;assert!(publish().is_err());
    assert_eq!(db.query_row("SELECT attempt_folder FROM imported_imap_mail WHERE message=?",[id],|r|r.get::<_,i64>(0))?,f);
    publish()?;publish()?;let state=server.borrow();
    assert_eq!(state.messages.len(),1);assert!(state.messages[0].ends_with(data));
    assert_eq!(state.commands.iter().filter(|c|c.starts_with("APPEND")).count(),1);
    let append=state.commands.iter().find(|c|c.starts_with("APPEND")).unwrap();assert!(append.contains("\\Seen") && append.contains("\\Flagged") && append.contains("16-Nov-2026"),"{append}");
    let row=store::one(&db,"SELECT * FROM messages WHERE id=?",[id])?;assert_eq!(row["uid"],"44");assert_eq!(row["uidvalidity"],"123");
    assert_eq!(mime::bytes(&store,&row)?,data);assert_eq!(db.query_row("SELECT count(*) FROM imported_imap_mail",[],|r|r.get::<_,i64>(0))?,0);Ok(())
}
#[test]
fn imap_folder_creation_uses_parent_and_encoded_components_and_reconciles_existing_mail()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(6,'imap2@example.test')",[])?;
    let f=store::folder(&db,Some(6),"Posteingang","inbox",Some("INBOX"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[f])?;
    let custom=store::folder(&db,Some(6),"INBOX.NASA","custom",None)?;
    let nested=store::folder(&db,Some(6),"INBOX.NASA.II．a","custom",None)?;
    import_sync::request_folder(&db,custom,Some(f),"NASA")?;import_sync::request_folder(&db,nested,Some(custom),"II.a")?;
    let server=Rc::new(RefCell::new(TestMailbox{folders:vec!["INBOX".into(),"INBOX.NASA".into()],..Default::default()}));
    let cancel=AtomicBool::new(false);import_sync::folders(&db,&mut connect(&server),6,&cancel)?;
    let wire=crate::network::encode_folder("INBOX.NASA.II．a");
    assert_eq!(db.query_row("SELECT remote_name FROM folders WHERE id=?",[nested],|r|r.get::<_,String>(0))?,wire);
    assert_eq!(server.borrow().commands.iter().filter(|c|c.starts_with("CREATE ")).count(),1);
    let raw=b"From: a@b.test\r\nMessage-ID: <existing@b.test>\r\n\r\nHello\r\n";
    let id=mime::store_raw(&store,&db,raw,nested,Some(6),None,None)?;import_sync::remember(&db,id,Some(0))?;
    assert!(!import_sync::reconcile(&db,f,"42",1,&mime::headers(raw)?)?);
    assert!(import_sync::reconcile(&db,nested,"42",1,&mime::headers(raw)?)?);
    import_sync::publish(&store,&db,&mut connect(&server),nested,&wire,"42",&cancel,&|_|{})?;
    assert!(server.borrow().messages.is_empty());Ok(())
}


#[test]
fn upgrade_holds_legacy_uploads_cancel_is_persistent_and_can_interrupt_an_active_batch()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email)VALUES(6,'one@example.test'),(7,'two@example.test')",[])?;
    let a=store::folder(&db,Some(6),"Posteingang","inbox",Some("INBOX"))?;
    let b=store::folder(&db,Some(7),"Posteingang","inbox",Some("INBOX"))?;
    let f=store::folder(&db,Some(6),"NASA","custom",None)?;
    let raw=b"From: a@example.test\r\nMessage-ID: <one@example.test>\r\nSubject: Beispiel\r\n\r\nText";
    let x=mime::store_raw(&store,&db,raw,a,Some(6),None,None)?;let y=mime::store_raw(&store,&db,raw,b,Some(7),None,None)?;
    for id in [x,y]{import_sync::remember(&db,id,Some(0))?;}
    import_sync::request_folder(&db,f,None,"NASA")?;
    db.execute("DELETE FROM settings WHERE key='import_upload_migration_28'",[])?;
    drop(db);drop(store);
    let store=Store::open(dir.path())?;let mut db=store.db()?;
    let server=Rc::new(RefCell::new(TestMailbox::default()));let stop=AtomicBool::new(false);
    import_sync::folders(&db,&mut connect(&server),6,&stop)?;
    import_sync::publish(&store,&db,&mut connect(&server),a,"INBOX","42",&stop,&|_|{})?;
    assert_eq!(import_sync::status(&db)?[0]["held"],1);
    assert!(!server.borrow().commands.iter().any(|c|c.starts_with("APPEND")||c.starts_with("CREATE")));
    import_sync::change(&mut db,&serde_json::json!({"account":6,"action":"resume"}))?;
    let action=|_:serde_json::Value|{
        let mut quick=store.db().unwrap();import_sync::change(&mut quick,&serde_json::json!({"account":6,"action":"cancel"})).unwrap();
    };
    import_sync::publish(&store,&db,&mut connect(&server),a,"INBOX","42",&stop,&action)?;
    import_sync::folders(&db,&mut connect(&server),6,&stop)?;
    assert!(server.borrow().messages.is_empty());
    assert!(!server.borrow().commands.iter().any(|c|c.starts_with("APPEND")||c.starts_with("CREATE")));
    assert_eq!(import_sync::status(&db)?.as_array().unwrap().len(),1);assert_eq!(import_sync::status(&db)?[0]["id"],7);
    import_sync::remember(&db,x,Some(0))?;
    assert_eq!(store::one(&db,"SELECT publish FROM imported_imap_mail WHERE message=?",[x])?["publish"],0);
    drop(db);drop(store);let store=Store::open(dir.path())?;let mut db=store.db()?;
    import_sync::publish(&store,&db,&mut connect(&server),a,"INBOX","42",&stop,&|_|{})?;
    assert!(server.borrow().messages.is_empty());assert_eq!(mime::bytes(&store,&store::one(&db,"SELECT * FROM messages WHERE id=?",[x])?)?,raw);
    import_sync::change(&mut db,&serde_json::json!({"account":0,"action":"cancel"}))?;
    assert!(import_sync::status(&db)?.as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn abort_after_lost_append_confirmation_reconciles_the_server_copy_without_another_upload()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let mut db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(6,'abort@example.test')",[])?;
    let f=store::folder(&db,Some(6),"Posteingang","inbox",Some("INBOX"))?;
    let raw=b"From: a@example.test\r\nSubject: Keine Message-ID\r\n\r\nInhalt";
    let id=mime::store_raw(&store,&db,raw,f,Some(6),None,None)?;
    let server=Rc::new(RefCell::new(TestMailbox{drop_after_append:true,..Default::default()}));
    let stop=AtomicBool::new(false);
    import_sync::remember(&db,id,Some(0))?;
    assert!(import_sync::publish(&store,&db,&mut connect(&server),f,"INBOX","34",&stop,&|_|{}).is_err());
    import_sync::change(&mut db,&serde_json::json!({"account":6,"action":"cancel"}))?;
    drop(db);drop(store);
    let store=Store::open(dir.path())?;let db=store.db()?;
    import_sync::publish(&store,&db,&mut connect(&server),f,"INBOX","34",&stop,&|_|{})?;
    let state=server.borrow();assert_eq!(state.messages.len(),1);
    assert_eq!(state.commands.iter().filter(|c|c.starts_with("APPEND")).count(),1);
    assert!(import_sync::reconcile_marker(&db,f,"34",44,&mime::headers(&state.messages[0])?)?);
    assert_eq!(db.query_row("SELECT uid FROM messages WHERE id=?",[id],|r|r.get::<_,String>(0))?,"44");
    assert!(import_sync::status(&db)?.as_array().unwrap().is_empty());
    Ok(())
}

#[test]
fn read_status_upload_in_local_mode_omits_seen_only() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email,local_read_status) VALUES(1,'local@example.test',1)",[])?;
    let folder=store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
    let raw=b"From: a@example.test\r\nMessage-ID: <local@example.test>\r\nSubject: Ungelesen auf dem Server\r\n\r\nMail\r\n";
    let id=mime::store_raw(&store,&db,raw,folder,Some(1),None,None)?;
    db.execute("UPDATE messages SET unread=0,starred=1 WHERE id=?",[id])?;
    import_sync::remember(&db,id,Some(0))?;
    let server=Rc::new(RefCell::new(TestMailbox::default()));
    import_sync::publish(&store,&db,&mut connect(&server),folder,"INBOX","73",&AtomicBool::new(false),&|_|{})?;
    let mailbox=server.borrow();
    let cmd=mailbox.commands.iter().find(|cmd|cmd.starts_with("APPEND")).unwrap();
    assert!(cmd.contains(r"\Flagged") && !cmd.contains(r"\Seen"));
    assert_eq!(db.query_row("SELECT unread FROM messages WHERE id=?",[id],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}
