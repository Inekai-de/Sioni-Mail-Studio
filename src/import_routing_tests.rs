use crate::{service,store::{self,Store}};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::{json,Value};
use std::{fs,io::Write,path::Path,sync::atomic::AtomicBool};

fn run(store:&Store,cmd:&str,args:Value)->Result<Value>{
    service::run(store,cmd,&args,&AtomicBool::new(false),&|_|{})
}
fn accounts(db:&Connection)->Result<(i64,i64)>{
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(13,'office@example.test','imap'),(21,'home@example.test','pop3')",[])?;
    let first=store::folder(db,Some(13),"INBOX","inbox",Some("INBOX"))?;
    let second=store::folder(db,Some(21),"Posteingang","inbox",None)?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[first])?;
    Ok((first,second))
}
fn raw(title:&str,id:&str)->Vec<u8>{
    format!("From: Space <nasa@example.test>\r\nSubject: {title}\r\nMessage-ID: <{id}@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nText\r\n--x\r\nContent-Type: application/octet-stream; name=\"sample.bin\"\r\nContent-Disposition: attachment; filename=\"sample.bin\"\r\n\r\nABC\r\n--x--\r\n").into_bytes()
}
fn write(directory:&Path,relative:&str,bytes:&[u8])->Result<()>{
    let file=directory.join(relative);fs::create_dir_all(file.parent().unwrap())?;fs::write(file,bytes)?;Ok(())
}

#[test]
fn account_choice_requires_an_unambiguous_address_and_target()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;accounts(&db)?;
    let sources=json!([
        {"key":"work","name":"Outlook Datendatei","addresses":["OFFICE@example.test"]},
        {"key":"home","name":"Postfach - home@example.test (PC)"},
        {"key":"amb","name":"home@example.test","addresses":["other@example.test","home@example.test"]},
        {"key":"bad","name":"office@example.test.evil"},
        {"key":"alias","name":"office@example.test","addresses":["unknown@example.test"]}]);
    assert_eq!(run(&store,"mailImportTargets",json!({"sources":sources}))?,json!({"work":13,"home":21,"amb":null,"bad":null,"alias":null}));
    let src=tempfile::tempdir()?;write(src.path(),"mail.eml",&raw("Eine Mail","unique"))?;
    for targets in [json!({}),json!({"single":800}),json!({"single":null}),json!({"single":13,"extra":21})]{
        assert!(run(&store,"import",json!({"path":src.path(),"archive":"test","targets":targets})).is_err());
    }
    assert_eq!(db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(run(&store,"import",json!({"path":src.path(),"archive":"Meine Sicherung","targets":{"single":0}}))?["count"],1);
    assert_eq!(db.query_row("SELECT f.name FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id IS NULL",[],|r|r.get::<_,String>(0))?,"Meine Sicherung");Ok(())
}

#[test]
fn imap_and_pop_destination_folder_hierarchies_and_duplicate_policies()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;
    let (inbox,_)=accounts(&db)?;
    let sent=store::folder(&db,Some(13),"Erledigt","sent",Some("INBOX.Versandt"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[sent])?;
    let dir=tempfile::tempdir()?;let src=dir.path();
    write(src,"Gesendete Objekte/a.eml",&raw("Original","first"))?;
    write(src,"Posteingang/NASA/Artemis/space.eml",&raw("Space","space"))?;
    fs::create_dir_all(src.join("Posteingang/NASA/Mission.II"))?;
    let import=|id:i64,policy:&str|run(&store,"import",json!({"path":src,"archive":"Mailimport","targets":{"single":id},"duplicatePolicy":policy}));
    assert_eq!(import(13,"skip")?["count"],2);
    assert_eq!(import(21,"skip")?["count"],2);
    assert_eq!(db.query_row("SELECT folder_id FROM messages WHERE account_id=13 AND subject='Original'",[],|r|r.get::<_,i64>(0))?,sent);
    assert_eq!(db.query_row("SELECT f.name FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.account_id=13 AND m.subject='Space'",[],|r|r.get::<_,String>(0))?,"INBOX.NASA.Artemis");
    assert_eq!(db.query_row("SELECT COUNT(*) FROM folders WHERE name='INBOX.NASA.Mission．II' AND account_id=13",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id IS NULL AND name='Mailimport'",[],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(db.query_row("SELECT count(*) FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id IS NOT f.account_id",[],|r|r.get::<_,i64>(0))?,0);
    write(src,"Gesendete Objekte/a.eml",&raw("Aktualisiert","first"))?;
    assert_eq!(import(13,"skip")?["duplicates"],2);assert_eq!(import(13,"replace")?["replaced"],2);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id=21 AND subject='Original'",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM imported_imap_mail WHERE publish=1",[],|r|r.get::<_,i64>(0))?,0);
    assert!(inbox>0);Ok(())
}

#[test]
fn previous_archive_moves_in_place_and_keeps_target_duplicates_in_source()->Result<()>{
    let p=tempfile::tempdir()?;let src=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;
    let (inbox,_)=accounts(&db)?;
    write(src.path(),"office@example.test/Posteingang/a.eml",&raw("Original","office"))?;
    write(src.path(),"office@example.test/Posteingang/dupe.eml",&raw("Vorhanden","dupe"))?;
    write(src.path(),"home@example.test/Gesendet/b.eml",&raw("Privat","home"))?;
    fs::create_dir_all(src.path().join("office@example.test/NASA/Leer"))?;
    assert_eq!(run(&store,"import",json!({"path":src.path(),"archive":"Outlook-Archiv"}))?["count"],3);
    let prior=store::one(&db,"SELECT m.id,m.raw_path,a.path FROM messages m JOIN attachments a ON a.message_id=m.id WHERE subject='Original'",[])?;
    db.execute("UPDATE messages SET unread=0,starred=1,category='Arbeit' WHERE id=?",[store::n(&prior,"id")])?;
    let dup=src.path().join("office@example.test/Posteingang/dupe.eml");
    assert_eq!(run(&store,"import",json!({"path":dup,"archive":"Mailimport","targets":{"single":13}}))?["count"],1);
    let roots=run(&store,"localImportArchives",json!({}))?;
    let root=roots[0]["id"].as_i64().unwrap();
    let view=run(&store,"localImportPreview",json!({"root":root}))?;
    assert_eq!(view["split"],true);
    let cfg=|email:&str,owner:i64|{
        let key=view["parts"].as_array().unwrap().iter().find(|v|v["name"]==email).unwrap()["key"].as_str().unwrap();
        json!({"root":root,"split":true,"mailboxes":[key],"targets":{(key):owner}})
    };
    let one=cfg("office@example.test",13);
    let r=run(&store,"assignLocalArchive",one.clone())?;assert_eq!(r["issueCount"],0);assert_eq!(r["count"],1);assert_eq!(r["duplicates"],1);
    let stored=store::one(&db,"SELECT m.*,a.path FROM messages m JOIN attachments a ON m.id=a.message_id WHERE m.id=?",[store::n(&prior,"id")])?;
    assert_eq!(stored["account_id"],13);assert_eq!(stored["folder_id"],inbox);assert_eq!(stored["starred"],1);
    assert_eq!(stored["category"],"Arbeit");assert_eq!(stored["raw_path"],prior["raw_path"]);assert_eq!(stored["path"],prior["path"]);
    assert_eq!(run(&store,"assignLocalArchive",one)?["count"],0);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id IS NULL AND subject IN ('Privat','Vorhanden')",[],|r|r.get::<_,i64>(0))?,2);
    assert_eq!(run(&store,"assignLocalArchive",cfg("home@example.test",21))?["count"],1);
    assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE name='NASA.Leer' AND account_id=13",[],|r|r.get::<_,i64>(0))?,1);
    assert!(db.prepare("PRAGMA foreign_key_check")?.query([])?.next()?.is_none());Ok(())
}

#[test]
fn thunderbird_directory_and_zip_find_identity_independently_of_server_name()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;accounts(&db)?;
    let src=tempfile::tempdir()?;let prefs=b"user_pref(\"mail.account.account4.server\", \"server3\");\nuser_pref(\"mail.account.account4.identities\", \"id1\");\nuser_pref(\"mail.server.server3.directory-rel\", \"[ProfD]Mail/provider\");\nuser_pref(\"mail.identity.id1.useremail\", \"home@example.test\");";
    let inbox=b"From - Mon Nov 16 12:00:00 2026\nFrom: a@example.test\nSubject: Thunderbird\nMessage-ID: <1@example.test>\n\nTB\n";
    write(src.path(),"prefs.js",prefs)?;write(src.path(),"Mail/provider/Inbox",inbox)?;
    let z=tempfile::tempdir()?;let file=z.path().join("profile.zip");let mut zip=zip::ZipWriter::new(fs::File::create(&file)?);
    for (name,data) in [("Saved/prefs.js",&prefs[..]),("Saved/Mail/provider/Inbox",&inbox[..])]{zip.start_file(name,zip::write::SimpleFileOptions::default())?;zip.write_all(data)?;}zip.finish()?;
    for path in [src.path(),file.as_path()]{
        let found=run(&store,"mailImportSources",json!({"path":path}))?["mailboxes"].clone();
        assert_eq!(found[0]["addresses"],json!(["home@example.test"]));
        let key=found[0]["key"].as_str().unwrap();
        assert_eq!(run(&store,"mailImportTargets",json!({"sources":found}))?[key],21);
        let r=run(&store,"import",json!({"path":path,"archive":"TB","mailboxes":[key],"targets":{(key):21}}))?;
        assert_eq!(r["issueCount"],0);assert_eq!(r["count"].as_i64().unwrap()+r["duplicates"].as_i64().unwrap(),1);
    }
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id=21 AND subject='Thunderbird'",[],|r|r.get::<_,i64>(0))?,1);Ok(())
}


#[test]
fn archive_envelope_merges_into_imap_and_pop_without_spurious_folders()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let (imap,pop)=accounts(&db)?;
    crate::folder_navigation::initialize(&db)?;
    let src=tempfile::tempdir()?;
    write(src.path(),"Archiv/Posteingang/online.eml",&raw("Vorhandene Mail","online"))?;
    write(src.path(),"Archiv/Posteingang - office@example.test/again.eml",&raw("Gleiche Mail","online"))?;
    write(src.path(),"Archiv/Gesendete Elemente/s.eml",&raw("Gesendet","sent"))?;
    write(src.path(),"Archiv/NASA/Missionen/m.eml",&raw("Mission","nasa"))?;
    write(src.path(),"Archiv/archiviert.eml",&raw("Archivierte Mail","saved"))?;
    fs::create_dir_all(src.path().join("Archiv/NASA/Leer"))?;
    fs::create_dir_all(src.path().join("Verein/Posteingang"))?;
    for (owner,inbox,sep) in [(13,imap,"."),(21,pop,"/")]{
        db.execute("INSERT INTO messages(account_id,folder_id,message_id,source_key,body_state,unread,starred)VALUES(?,?,'<online@example.test>',?,'headers',0,1)",rusqlite::params![owner,inbox,format!("network:{owner}")])?;
        let req=json!({"path":src.path(),"archive":"Mailimport","targets":{"single":owner},"duplicatePolicy":"skip"});
        let out=run(&store,"import",req.clone())?;
        assert_eq!(out["issueCount"],0,"{out}");
        assert_eq!(out["duplicates"],2);assert_eq!(out["count"],3);
        let filled=store::one(&db,"SELECT id,folder_id,raw_path,unread,starred FROM messages WHERE source_key=?",[format!("network:{owner}")])?;
        assert_eq!(filled["folder_id"],inbox);assert_eq!(filled["unread"],0);assert_eq!(filled["starred"],1);
        assert!(!store::s(&filled,"raw_path").is_empty());
        assert_eq!(db.query_row("SELECT count(*) FROM attachments WHERE message_id=?",[store::n(&filled,"id")],|r|r.get::<_,i64>(0))?,1);
        for (subject,kind) in [("Gesendet","sent"),("Archivierte Mail","archive")]{
            let row=store::one(&db,"SELECT f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.account_id=? AND m.subject=?",rusqlite::params![owner,subject])?;assert_eq!(row["kind"],kind);
        }
        assert_eq!(db.query_row("SELECT name FROM folders WHERE account_id=? AND name=?",rusqlite::params![owner,format!("NASA{sep}Leer")],|r|r.get::<_,String>(0))?,format!("NASA{sep}Leer"));
        assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id=? AND kind='custom' AND (name LIKE 'Archiv.%' OR name LIKE 'Archiv/%' OR name='Mailimport')",[owner],|r|r.get::<_,i64>(0))?,0);
        assert_eq!(run(&store,"import",req)?["count"],0);
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id=?",[owner],|r|r.get::<_,i64>(0))?,4);
    }
    Ok(())
}

#[test]
fn previous_account_archive_merges_real_uids_attachments_and_new_arrivals_without_upload()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    let (inbox,_)=accounts(&db)?;crate::folder_navigation::initialize(&db)?;
    let archive=store::folder(&db,Some(13),"Archiv","archive",Some("Archive"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[archive])?;
    let legacy=store::folder(&db,Some(13),"Archive.Posteingang - office@example．test","custom",Some("Archive.Posteingang - office@example．test"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[legacy])?;
    let custom=store::folder(&db,Some(13),"Archive.NASA","custom",None)?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[custom])?;
    let unique=crate::mime::store_raw(&store,&db,&raw("Einmalig","unique"),legacy,Some(13),None,None)?;
    db.execute("UPDATE messages SET uid='17',uidvalidity='7',remote_folder_id=?,starred=1 WHERE id=?",rusqlite::params![legacy,unique])?;
    let copy=crate::mime::store_raw(&store,&db,&raw("Dublette","already"),legacy,Some(13),None,None)?;
    db.execute("UPDATE messages SET uid='18',uidvalidity='7',remote_folder_id=? WHERE id=?",rusqlite::params![legacy,copy])?;
    db.execute("INSERT INTO messages(account_id,folder_id,remote_folder_id,message_id,source_key,uid,uidvalidity,body_state) VALUES(13,?1,?1,'<already@example.test>','native','11','4','headers')",[inbox])?;
    let before=db.query_row("SELECT count(*) FROM folders",[],|r|r.get::<_,i64>(0))?;
    let preview=run(&store,"mailboxMergePreview",json!({"account":13}))?;
    assert_eq!(preview.as_array().unwrap().len(),2,"{preview}");assert_eq!(db.query_row("SELECT count(*) FROM folders",[],|r|r.get::<_,i64>(0))?,before);
    let result=run(&store,"mergeMailboxFolders",json!({"account":13,"folders":preview,"duplicatePolicy":"skip"}))?;
    assert_eq!(result["count"],1);assert_eq!(result["duplicates"],1);
    assert_eq!(store::one(&db,"SELECT folder_id,remote_folder_id,uid,starred FROM messages WHERE id=?",[unique])?,json!({"folder_id":inbox,"remote_folder_id":legacy,"uid":"17","starred":1}));
    let kept=store::one(&db,"SELECT body_state,uid,remote_folder_id,id FROM messages WHERE source_key='native'",[])?;
    assert_eq!(kept["body_state"],"full");assert_eq!(kept["uid"],"11");assert_eq!(kept["remote_folder_id"],inbox);
    assert_eq!(db.query_row("SELECT count(*) FROM attachments WHERE message_id=?",[store::n(&kept,"id")],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT uid FROM import_merged_uids WHERE folder=? AND validity='7'",[legacy],|r|r.get::<_,String>(0))?,"18");
    let later=crate::mime::store_raw(&store,&db,&raw("Nachträglich","later"),legacy,Some(13),None,None)?;
    assert_eq!(store::one(&db,"SELECT folder_id FROM messages WHERE id=?",[later])?["folder_id"],inbox);
    let header=crate::mime::headers(&raw("Dublette im echten Eingang","unique"))?;
    assert!(crate::import_sync::merged_header(&db,inbox,inbox,"4",55,&header)?);
    assert_eq!(store::one(&db,"SELECT uid,remote_folder_id FROM messages WHERE id=?",[unique])?,json!({"uid":"55","remote_folder_id":inbox}));
    assert!(crate::import_sync::merged_header(&db,legacy,inbox,"7",19,&header)?);
    assert_eq!(db.query_row("SELECT count(*) FROM import_merged_uids WHERE folder=? AND uid IN ('17','19')",[legacy],|r|r.get::<_,i64>(0))?,2);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    drop(db);let reopened=Store::open(dir.path())?;assert!(run(&reopened,"mailboxMergePreview",json!({"account":13}))?.as_array().unwrap().is_empty());
    let snap=run(&reopened,"snapshot",json!({}))?;
    assert!(!snap["folders"].as_array().unwrap().iter().any(|f|[legacy,custom].contains(&store::n(f,"id"))));
    Ok(())
}

#[test]
fn archive_with_only_custom_children_keeps_its_hierarchy_unless_explicitly_unwrapped()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
    accounts(&db)?;
    let source=tempfile::tempdir()?;
    write(source.path(),"Archiv/Verein/Belege/bericht.eml",&raw("Bericht","custom-only"))?;
    let req=json!({"path":source.path(),"archive":"Alte Sammlung","targets":{"single":21}});
    run(&store,"import",req)?;
    assert_eq!(store::one(&db,"SELECT f.name FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.account_id=21",[])?["name"],"Archiv/Verein/Belege");
    assert_eq!(run(&store,"mailboxMergePreview",json!({"account":21}))?,json!([]));
    let selected=run(&store,"mailboxMergePreview",json!({"account":21,"outerArchive":true}))?;
    assert_eq!(selected.as_array().unwrap().len(),2,"{selected}");
    run(&store,"mergeMailboxFolders",json!({"account":21,"folders":selected,"outerArchive":true,"duplicatePolicy":"skip"}))?;
    assert_eq!(store::one(&db,"SELECT f.name FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.account_id=21",[])?["name"],"Verein/Belege");
    Ok(())
}

#[test]
fn review_is_scoped_reversible_and_protects_folders_with_mail_or_children()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;accounts(&db)?;
    let f=|owner,name|store::folder(&db,Some(owner),name,"custom",None);
    let calendar=f(13,"Kalender")?;let out=f(13,"Postausgang")?;let other=f(21,"Kalender")?;
    let rss=f(13,"RSS-Feeds")?;let notes=f(13,"Notizen")?;let custom=f(13,"MUFON")?;
    f(13,"MUFON.Kontakte")?;f(13,"RSS-Feeds.Unterordner")?;
    db.execute("UPDATE folders SET delimiter='.' WHERE account_id=13",[])?;
    crate::mime::store_raw(&store,&db,&raw("Post","post"),notes,Some(13),None,None)?;
    crate::mime::store_raw(&store,&db,&raw("Ausgang","out"),out,Some(13),None,None)?;
    crate::import_sync::request_folder(&db,calendar,None,"Kalender")?;
    let args=json!({"account":13});let first=run(&store,"mailboxFolderReview",args.clone())?;
    let entries=first["entries"].as_array().unwrap();assert_eq!(entries.len(),2,"{first}");
    assert!(entries.iter().any(|r|r["id"]==calendar && r["action"]=="hide"));assert!(entries.iter().any(|r|r["id"]==out && r["to"]=="Postausgang"));
    assert!(!entries.iter().any(|r|[rss,notes,other,custom].contains(&store::n(r,"id"))));
    let merged=run(&store,"mergeMailboxFolders",json!({"account":13,"folders":entries,"duplicatePolicy":"skip"}))?;
    assert_eq!(merged["hidden"],1);assert_eq!(merged["count"],1);
    assert_eq!(db.query_row("SELECT count(*) FROM import_server_folders WHERE folder=?",[calendar],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
    let reopened=Store::open(dir.path())?;let h=run(&reopened,"mailboxFolderReview",args.clone())?;
    assert_eq!(h["hidden"][0]["id"],calendar);assert!(h["entries"].as_array().unwrap().is_empty());
    assert!(run(&store,"restoreOutlookFolder",json!({"account":21,"folder":calendar})).is_err());
    run(&store,"restoreOutlookFolder",json!({"account":13,"folder":calendar}))?;
    assert!(run(&store,"mailboxFolderReview",args)?["entries"].as_array().unwrap().is_empty());
    let entries=run(&store,"mailboxMergePreview",json!({"account":21}))?;
    run(&store,"mergeMailboxFolders",json!({"account":21,"folders":entries,"duplicatePolicy":"skip"}))?;
    crate::mime::store_raw(&store,&db,&raw("Später eingetroffen","later"),other,Some(21),None,None)?;
    assert_eq!(db.query_row("SELECT count(*) FROM hidden_outlook_folders WHERE folder=?",[other],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}
#[test]
fn manual_mapping_previews_entire_subtree_and_preserves_duplicate_identity()->Result<()>{
    let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;let (_,other)=accounts(&db)?;
    let mk=|name|store::folder(&db,Some(13),name,"custom",None);
    let source=mk("Ablage")?;let child=mk("Ablage.Briefwechsel")?;let empty=mk("Ablage.Leer")?;
    let target=mk("MUFON")?;let dest=mk("MUFON.Briefwechsel")?;
    db.execute("UPDATE folders SET delimiter='.' WHERE account_id=13",[])?;
    let raw=raw("Treffen","meeting");crate::mime::store_raw(&store,&db,&raw,child,Some(13),None,None)?;
    let keep=crate::mime::store_raw(&store,&db,&raw,dest,Some(13),None,None)?;
    let args=json!({"account":13,"manual":{"source":source,"target":target}});
    for bad in [child,other]{assert!(run(&store,"mailboxFolderReview",json!({"account":13,"manual":{"source":source,"target":bad}})).is_err());}
    let review=run(&store,"mailboxFolderReview",args.clone())?;assert_eq!(review["entries"].as_array().unwrap().len(),3);
    let mut apply=args;apply["folders"]=review["entries"].clone();apply["duplicatePolicy"]=json!("skip");
    let done=run(&store,"mergeMailboxFolders",apply)?;assert_eq!(done["folders"],3);assert_eq!(done["duplicates"],1);
    assert_eq!(store::one(&db,"SELECT id FROM messages WHERE folder_id=?",[dest])?["id"],keep);
    assert_eq!(db.query_row("SELECT f.name FROM import_folder_merges x JOIN folders f ON f.id=x.target WHERE x.source=?",[empty],|r|r.get::<_,String>(0))?,"MUFON.Leer");
    Ok(())
}

#[test]
fn ordinary_parents_with_two_standard_named_children_keep_their_mail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let source = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    accounts(&db)?;
    for (rel, key) in [("MUFON/alt.eml", "eigener-ordner"),
                       ("MUFON/Posteingang/a.eml", "eigener-eingang"),
                       ("MUFON/Gesendet/b.eml", "eigener-ausgang"),
                       ("Archiv/Posteingang/c.eml", "echter-eingang")] {
        write(source.path(), rel, &raw(key,key))?;
    }
    for (owner, separator) in [(13, "."), (21, "/")] {
        let args = json!({"path":source.path(),"targets":{"single":owner},"archive":"Mailimport"});
        assert_eq!(run(&store,"import",args.clone())?["count"],4);
        assert_eq!(run(&store,"import",args)?["duplicates"],4);
        for (subject, name) in [("eigener-ordner","MUFON".to_owned()),
                                ("eigener-eingang",format!("MUFON{separator}Posteingang")),
                                ("eigener-ausgang",format!("MUFON{separator}Gesendet"))] {
            let f=store::one(&db,"SELECT f.name,f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.subject=? AND m.account_id=?",rusqlite::params![subject,owner])?;
            assert_eq!(f["name"],name); assert_eq!(f["kind"],"custom");
        }
        assert_eq!(store::one(&db,"SELECT f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.subject='echter-eingang' AND m.account_id=?",[owner])?["kind"],"inbox");
        let reopened=Store::open(dir.path())?;
        assert_eq!(run(&reopened,"mailboxFolderReview",json!({"account":owner}))?["entries"],json!([]));
    }
    Ok(())
}

#[test]
fn legacy_outbox_under_imap_namespace_is_part_of_the_same_mailbox() -> Result<()> {
    let path=tempfile::tempdir()?;
    let store=Store::open(path.path())?;
    let db=store.db()?;
    let (inbox,_)=accounts(&db)?;
    let source=store::folder(&db,Some(13),"Postausgang auf Server","custom",Some("INBOX.Outbox"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[source])?;
    let id=crate::mime::store_raw(&store,&db,&raw("Unversendete Nachricht","alt-ausgang"),source,Some(13),None,None)?;
    let entries=run(&store,"mailboxMergePreview",json!({"account":13}))?;
    let rows=entries.as_array().unwrap();
    assert_eq!(rows.len(),1); assert_eq!(rows[0]["id"],source); assert_eq!(rows[0]["to"],"Postausgang");
    run(&store,"mergeMailboxFolders",json!({"account":13,"folders":entries}))?;
    let visible=store::list(&db,&json!({"account":13,"kind":"outbox"}))?;
    assert_eq!(visible.len(),1); assert_eq!(visible[0]["id"],id); assert_eq!(visible[0]["send_state"],"imported");
    assert_ne!(visible[0]["folder_id"],inbox);
    assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
    assert!(store::list(&db,&json!({"account":21,"kind":"outbox"}))?.is_empty());
    Ok(())
}

#[test]
fn manual_mbox_restores_companion_tree_and_retries_only_damaged_sources() -> Result<()> {
    let source=tempfile::tempdir()?; let profile=tempfile::tempdir()?;
    let store=Store::open(profile.path())?; let db=store.db()?; accounts(&db)?;
    let root=source.path();
    let box_file=root.join("Familie.mbox"); let broken=root.join("Arbeit.mbox");
    let message=|subject:&str| [b"From a Thu Jan 01 00:00:00 1970\n".as_slice(), &raw(subject,"same")].concat();
    fs::write(&box_file,message("Elternabend"))?;
    write(root,"Familie.sbd/Schule.sbd/Briefe",&message("Schulbrief"))?;
    write(root,"Familie.sbd/Verein.sbd/Briefe",&message("Vereinsbrief"))?;
    fs::create_dir_all(root.join("Familie.sbd/Verein.sbd/Briefe.sbd/Leer.sbd"))?;
    let paths=json!([box_file,broken]);
    let targets:Value=[(box_file.to_str().unwrap(),json!(21)),(broken.to_str().unwrap(),json!(13))].into_iter().collect();
    let mut args=json!({"paths":paths,"source":"files","mailboxes":paths,"archive":"Test","targets":targets});
    let first=run(&store,"import",args.clone())?;
    assert_eq!(first["count"],3,"{first}");
    assert_eq!(first["retrySources"],json!([broken]));
    assert_eq!(first["issueCount"],1);
    for path in ["Familie","Familie/Schule/Briefe","Familie/Verein/Briefe","Familie/Verein/Briefe/Leer"] {
        assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id=21 AND name=?",[path],|r|r.get::<_,i64>(0))?,1,"{path}");
    }
    fs::write(&box_file,message("Neue Fassung"))?;
    let again=run(&store,"import",args.clone())?;
    assert_eq!(again["duplicates"],3);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE subject='Elternabend'",[],|r|r.get::<_,i64>(0))?,1);
    args["duplicatePolicy"]="replace".into();
    assert_eq!(run(&store,"import",args.clone())?["replaced"],3);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE subject='Neue Fassung'",[],|r|r.get::<_,i64>(0))?,1);
    fs::write(&broken,message("Büro"))?;
    fs::remove_file(&box_file)?;
    args["mailboxes"]=first["retrySources"].clone();
    args["targets"].as_object_mut().unwrap().remove(box_file.to_str().unwrap());
    let recovered=run(&store,"import",args)?;
    assert_eq!(recovered["issueCount"],0);
    assert_eq!(recovered["count"],1);
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE account_id=13 AND subject='Büro'",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(db.query_row("SELECT count(*) FROM imported_imap_mail WHERE publish=1",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}

#[test]
fn local_import_keeps_children_on_flat_imap_without_claiming_literal_remote_names() -> Result<()> {
    let source = tempfile::tempdir()?;
    let profile = tempfile::tempdir()?;
    let store = Store::open(profile.path())?;
    let db = store.db()?;
    let (inbox, _) = accounts(&db)?;
    db.execute("UPDATE folders SET delimiter='' WHERE id=?", [inbox])?;
    let flat = store::folder(&db, Some(13), "INBOX/Schule", "custom", Some("INBOX/Schule"))?;
    db.execute("UPDATE folders SET delimiter='' WHERE id=?", [flat])?;
    write(source.path(), "Posteingang/Schule/Briefe/a.eml", &raw("Schulbrief", "flat"))?;
    fs::create_dir_all(source.path().join("Posteingang/Schule/Leer"))?;
    let args = json!({"path":source.path(),"archive":"Schule","targets":{"single":13}});
    let report = run(&store, "import", args.clone())?;
    assert_eq!(report["issueCount"], 0, "{report}");
    assert_eq!(report["count"], 1);
    for path in ["INBOX//Schule","INBOX//Schule//Briefe","INBOX//Schule//Leer"] {
        assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE account_id=13 AND name=? AND delimiter='//' AND remote_name IS NULL", [path], |r|r.get::<_,i64>(0))?,1);
    }
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE folder_id=?", [flat], |r|r.get::<_,i64>(0))?,0);
    assert_eq!(run(&store, "import", args)?["duplicates"],1);
    Ok(())
}
