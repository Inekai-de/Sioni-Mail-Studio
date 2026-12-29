use crate::{move_rules, rules, sidebar_order, store::{self,Store}, transfer};
use anyhow::Result;
use serde_json::{json,Value};
use rusqlite::{params,Connection};
use std::{fs,path::Path,sync::atomic::AtomicBool};

fn profile()->Result<(tempfile::TempDir,Store)>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;Ok((dir,store))
}
fn raw(subject:&str)->String {format!("From: NASA <nasa@example.test>\r\nTo: me@example.test\r\nSubject: {subject}\r\nDate: Wed, 18 Nov 2026 09:00:00 +0000\r\nX-Mozilla-Status: 0001\r\nContent-Type: multipart/mixed; boundary=\"TESTDELIM\"\r\n\r\n--TESTDELIM\r\nContent-Type: text/plain\r\n\r\nMission im Archiv\r\n--TESTDELIM\r\nContent-Type: text/plain; name=\"plan.txt\"\r\nContent-Disposition: attachment; filename=\"plan.txt\"\r\n\r\nFunkplan\r\n--TESTDELIM--\r\n")}
fn folder(db:&Connection,path:&str)->Result<i64>{Ok(db.query_row("SELECT id FROM folders WHERE name=? AND account_id IS NULL",[path],|r|r.get(0))?)}
fn archived(store:&Store,p:&Path,name:&str)->Result<Value> {transfer::load_archive(store,p,name,None,&AtomicBool::new(false),&|_|{})}
#[test]
fn thunderbird_pop_hierarchy_empty_folders_mbox_and_offline_attachments()->Result<()>{
    let (data,store)=profile()?;let src=tempfile::tempdir()?;
    let acc=src.path().join("Mail/pop.example.test");
    fs::create_dir_all(acc.join("NASA.sbd/Missionen.sbd/Leer.sbd"))?;
    fs::write(src.path().join("prefs.js"),"")?;
    fs::write(acc.join("NASA"),"")?;fs::write(acc.join("NASA.sbd/Missionen"),"")?;
    let mail=raw("Artemis II");let mbox=format!("From nasa@example.test Wed Nov 18 09:00:00 2026\r\n{mail}");
    fs::write(acc.join("NASA.sbd/Missionen.sbd/Aktuell"),mbox.as_bytes())?;
    fs::write(acc.join("NurIndex.msf"),"index")?;
    fs::create_dir_all(src.path().join("ImapMail/imap.example.test"))?;
    let copy=archived(&store,src.path(),"Chris Archiv")?;
    assert_eq!(copy["count"],1);assert_eq!(copy["issueCount"],1);
    assert_eq!(archived(&store,src.path(),"Chris Archiv")?["duplicates"],1);
    assert_eq!(fs::read(acc.join("NASA.sbd/Missionen.sbd/Aktuell"))?,mbox.as_bytes());
    drop(store);drop(src);
    let store=Store::open(data.path())?;let db=store.db()?;
    for path in ["Chris Archiv","Chris Archiv/pop.example.test/NASA","Chris Archiv/pop.example.test/NASA/Missionen","Chris Archiv/pop.example.test/NASA/Missionen/Leer","Chris Archiv/pop.example.test/NurIndex","Chris Archiv/imap.example.test"] {folder(&db,path)?;}
    let dest=folder(&db,"Chris Archiv/pop.example.test/NASA/Missionen/Aktuell")?;
    let id:i64=db.query_row("SELECT id FROM messages WHERE folder_id=? AND unread=0 AND opened_at IS NULL",[dest],|r|r.get(0))?;
    let found=store::list(&db,&json!({"query":"Artemis","kind":"all","local_only":true}))?;
    assert_eq!(found.len(),1);let m=store::message(&db,id)?;
    assert_eq!(m["attachments"][0]["filename"],"plan.txt");assert_eq!(crate::mime::bytes(&store,&m)?,mail.as_bytes());
    assert_eq!(db.query_row("SELECT count(*) FROM accounts",[],|r|r.get::<_,i64>(0))?,0);Ok(())
}
#[test]
fn maildir_eml_and_pop3_copy_keep_independent_folders_and_flags()->Result<()>{
    let (_data,store)=profile()?;let tmp=tempfile::tempdir()?;let c=AtomicBool::new(false);
    for path in ["cur","new","tmp",".NASA.Missionen/cur",".NASA.Missionen/new",".NASA.Missionen/tmp"] {fs::create_dir_all(tmp.path().join(path))?;}
    fs::write(tmp.path().join(".NASA.Missionen/cur/mail!2,SF"),raw("Maildir"))?;
    fs::write(tmp.path().join("tmp/unfinished"),raw("Unfertig"))?;
    let result=archived(&store,tmp.path(),"Maildir")?;assert_eq!(result["count"],1);
    let db=store.db()?;let dest=folder(&db,"Maildir/NASA/Missionen")?;
    assert_eq!(db.query_row("SELECT unread+starred*10 FROM messages WHERE folder_id=?",[dest],|r|r.get::<_,i64>(0))?,10);
    let eml=tempfile::tempdir()?;fs::create_dir_all(eml.path().join("Archiv/Leer"))?;fs::write(eml.path().join("Archiv/a.eml"),raw("EML"))?;
    assert_eq!(archived(&store,eml.path(),"EML-Sammlung")?["count"],1);
    folder(&db,"EML-Sammlung/Archiv/Leer")?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'pop@example.test','pop3')",[])?;
    let original=store::folder(&db,Some(1),"NASA/Missionen","custom",None)?;
    store::folder(&db,Some(1),"Leer","custom",None)?;
    let id=crate::mime::store_raw(&store,&db,raw("POP3 offline").as_bytes(),original,Some(1),None,None)?;
    db.execute("UPDATE messages SET unread=0,starred=1,opened_at=unixepoch() WHERE id=?",[id])?;
    let a=transfer::copy_pop3(&store,1,"POP-Kopie",&c,&|_|{})?;assert_eq!(a["count"],1);
    assert_eq!(transfer::copy_pop3(&store,1,"POP-Kopie",&c,&|_|{})?["duplicates"],1);
    folder(&db,"POP-Kopie/Leer")?;let to=folder(&db,"POP-Kopie/NASA/Missionen")?;
    db.execute("DELETE FROM accounts WHERE id=1",[])?;
    let backup=db.query_row("SELECT id FROM messages WHERE account_id IS NULL AND folder_id=? AND unread=0 AND starred=1",[to],|r|r.get(0))?;
    assert_eq!(crate::mime::bytes(&store,&store::message(&db,backup)?)?,raw("POP3 offline").as_bytes());
    Ok(())
}
#[test]
fn move_rule_is_scoped_previewed_idempotent_and_receives_future_headers()->Result<()>{
    let (_temp,store)=profile()?;let mut db=store.db()?;
    for owner in [1,2]{db.execute("INSERT INTO accounts(id,email) VALUES(?,?)",params![owner,format!("{owner}@example.test")])?;}
    let inbox=store::folder(&db,Some(1),"Inbox","inbox",None)?;let junk=store::folder(&db,Some(1),"Spam","junk",None)?;
    let archive=store::folder(&db,Some(1),"Archiv","archive",None)?;let second=store::folder(&db,Some(2),"Inbox","inbox",None)?;
    let to=store::folder(&db,Some(1),"NASA","custom",None)?;
    let add=|db:&Connection,id:i64,owner:i64,folder:i64,subject:&str,sender:&str|->Result<()> {
        db.execute("INSERT INTO messages(id,folder_id,account_id,subject,sender,source_key) VALUES(?,?,?,?,?,?)",params![id,folder,owner,subject,sender,id.to_string()])?;Ok(())
    };
    for (id,owner,f,from) in [(1,1,inbox,"NASA Team <NASA@example.test>"),(2,1,archive,"nasa@example.test"),(3,1,junk,"nasa@example.test"),(4,2,second,"nasa@example.test"),(5,1,inbox,"NASA <other@example.test>"),(6,1,inbox,"nasa@example.test")] {add(&db,id,owner,f,"Neue FlÜge",from)?;}
    let seed=move_rules::seed(&db,&json!({"ids":[1]}))?;assert_eq!(seed["senders"],json!(["nasa@example.test"]));
    let mut a=json!({"ids":[1],"folder":to,"field":"sender","value":"nasa@example.test"});
    a["reviewed"]=move_rules::preview(&db,&a)?["ids"].clone();assert_eq!(a["reviewed"],json!([2,6]));
    db.execute("UPDATE messages SET folder_id=? WHERE id=6",[junk])?;
    add(&db,7,1,inbox,"Neu","nasa@example.test")?;
    let r=move_rules::apply(&mut db,&a)?;assert_eq!(r["ids"],json!([2,1]));
    assert_eq!(move_rules::apply(&mut db,&a)?["ids"],json!([]));assert_eq!(rules::list(&db)?.len(),1);
    rules::incoming(&db,&[7],false)?;assert_eq!(store::message(&db,7)?["folder_id"],to);
    assert_eq!(store::message(&db,3)?["folder_id"],junk);assert_eq!(store::message(&db,4)?["folder_id"],second);assert_eq!(store::message(&db,5)?["folder_id"],inbox);
    let mut b=json!({"ids":[5],"folder":to,"field":"subject","value":"FLÜGE","reviewed":[]});
    add(&db,8,1,inbox,"Alte Flüge","unknown@example.test")?;
    assert_eq!(move_rules::preview(&db,&b)?["ids"],json!([8]));
    move_rules::apply(&mut db,&b)?;assert_eq!(store::message(&db,8)?["folder_id"],inbox);
    add(&db,9,1,inbox,"Flüge im Januar","third@example.test")?;rules::incoming(&db,&[9],false)?;assert_eq!(store::message(&db,9)?["folder_id"],to);
    b["value"]=json!(" ");assert!(move_rules::apply(&mut db,&b).is_err());
    Ok(())
}
#[test]
fn sidebar_order_persists_for_three_independent_groups()->Result<()> {
    let (temp,store)=profile()?;let mut db=store.db()?;
    for id in [1,2] {db.execute("INSERT INTO accounts(id,email) VALUES(?,?)",params![id,format!("{id}@example.test")])?;}
    let left=store::folder(&db,None,"Ablage","custom",None)?;let right=store::folder(&db,None,"Berichte","custom",None)?;
    for id in [left,right] {crate::folder_navigation::favorite(&db,&json!({"id":id,"op":"add"}))?;}
    for (group,id,target,side) in [("mailboxes",2,1,"before"),("folders",right,left,"before"),("labels",1,0,"before")] {
        let saved=sidebar_order::move_item(&mut db,&json!({"group":group,"id":id,"target":target,"side":side}))?;
        let v=saved[group].as_array().unwrap();assert_eq!(v.iter().position(|x|x==&id).unwrap()+1,v.iter().position(|x|x==&target).unwrap());
    }
    assert!(sidebar_order::move_item(&mut db,&json!({"group":"labels","id":50000,"target":0,"side":"after"})).is_err());
    drop(db);drop(store);let db=Store::open(temp.path())?.db()?;let v=store::setting(&db,"sidebar_order",Value::Null)?;
    assert_eq!(v["mailboxes"],json!([2,1,0]));assert_eq!(v["labels"][0],1);assert_eq!(v["revision"],3);Ok(())
}
