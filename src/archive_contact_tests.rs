use crate::{contact_details,mime,planning,service,store::{self,Store},transfer};
use anyhow::Result;
use chrono::{Local,TimeZone};
use rusqlite::params;
use serde_json::{json,Value};
use std::{fs,path::Path,sync::atomic::AtomicBool,io::Write};
fn run(store:&Store,cmd:&str,v:Value)->Result<Value>{service::run(store,cmd,&v,&AtomicBool::new(false),&|_|{})}
fn mail(id:&str,subject:&str,payload:&str)->Vec<u8>{
    format!("From: a@example.test\r\nTo: b@example.test\r\nSubject: {subject}\r\nMessage-ID: <{id}@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n{payload}\r\n--b\r\nContent-Type: application/octet-stream; name=\"file.bin\"\r\nContent-Disposition: attachment; filename=\"file.bin\"\r\n\r\n{payload}\r\n--b--\r\n").into_bytes()
}
#[test]
fn archive_replacement_is_atomic_scoped_and_preserves_local_references()->Result<()>{
    let temp=tempfile::tempdir()?;let src=tempfile::tempdir()?;let store=Store::open(temp.path())?;let file=src.path().join("source.eml");
    let load=|name:&str,policy:&str|run(&store,"import",json!({"path":file,"archive":name,"duplicatePolicy":policy}));
    let old=mail("one","Alte Version","vorher");let new=mail("one","Neue Version","nachher");
    fs::write(&file,&old)?;assert_eq!(load("A","skip")?["count"],1);assert_eq!(load("B","skip")?["count"],1);
    let db=store.db()?;
    let result=|name:&str|->Result<Value>{store::one(&db,"SELECT m.id,m.raw_path,m.subject,m.body_text,m.category,a.path AS file FROM messages m JOIN folders f ON f.id=m.folder_id JOIN attachments a ON a.message_id=m.id WHERE f.name=?",[name])};
    let first=result("A")?;db.execute("UPDATE messages SET category='Lokal' WHERE id=?",[store::n(&first,"id")])?;
    fs::write(&file,&new)?;assert_eq!(load("A","skip")?["duplicates"],1);assert_eq!(result("A")?["raw_path"],first["raw_path"]);
    db.execute("INSERT INTO blocked_mail_files(digest,reason) VALUES(?,'Prüfung')",[mime::digest(&new)])?;
    assert_eq!(load("A","replace")?["issueCount"],1);assert_eq!(fs::read(store.root.join(store::s(&first,"raw_path")))?,old);
    db.execute("DELETE FROM blocked_mail_files WHERE digest=?",[mime::digest(&new)])?;
    let r=load("A","replace")?;assert_eq!(r["replaced"],1);assert_eq!(r["count"],0);
    let after=result("A")?;assert_eq!(after["id"],first["id"]);assert_eq!(after["subject"],"Neue Version");assert_eq!(after["category"],"Lokal");
    assert!(store::s(&after,"body_text").contains("nachher"));assert_ne!(after["file"],first["file"]);assert_eq!(result("B")?["raw_path"],first["raw_path"]);
    assert!(store.root.join(store::s(&first,"file")).exists());assert_eq!(fs::read(store.root.join(store::s(&after,"raw_path")))?,new);
    fs::write(&file,mail("two","Neue Version","verschieden"))?;assert_eq!(load("A","replace")?["count"],1);
    assert!(load("A","oops").is_err());Ok(())
}

#[test]
fn package_roundtrip_individual_all_empty_hierarchies_and_damage()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;
    for (id,email) in [(1,"alpha@example.test"),(2,"beta@example.test")]{
        db.execute("INSERT INTO accounts(id,email,username,enabled) VALUES(?,?,'sensitive-credential',0)",params![id,email])?;
        for leaf in ["INBOX","News/Space","News/Empty"]{
            let f=store::folder(&db,Some(id),leaf,"custom",Some(leaf))?;
            db.execute("UPDATE folders SET delimiter='/' WHERE id=?",[f])?;
            if leaf.ends_with("Space"){let i=mime::store_raw(&store,&db,&mail("one","Test","Inhalt"),f,Some(id),None,None)?;db.execute("UPDATE messages SET unread=0,starred=1,opened_at=unixepoch() WHERE id=?",[i])?;}
        }
    }
    let output=tempfile::tempdir()?;let partial=output.path().join("single.zip");let all=output.path().join("all.zip");
    let save=|path:&Path,keys:Value|run(&store,"exportMailboxes",json!({"path":path,"mailboxes":keys}));
    assert!(save(&partial,json!([])).is_err());assert!(save(&partial,json!(["99"])).is_err());assert!(!partial.exists());
    assert_eq!(save(&partial,json!(["2"]))?["count"],1);assert_eq!(save(&all,json!(["0","1","2"]))?["mailboxes"],3);
    let preview=run(&store,"mailImportSources",json!({"path":partial}))?;
    assert_eq!(preview["mailboxes"],json!([{"key":"2","name":"beta@example.test"}]));
    let mut z=zip::ZipArchive::new(fs::File::open(&partial)?)?;assert!(z.file_names().all(|n|n=="sioni-postfaecher.json"||n.starts_with("Postfaecher/2/")));
    use std::io::Read;
    let mut manifest=String::new();z.by_name("sioni-postfaecher.json")?.read_to_string(&mut manifest)?;assert!(!manifest.contains("sensitive-credential"));
    let target=tempfile::tempdir()?;let dest=Store::open(target.path())?;
    let import=|path:&Path,keys:Value,policy:&str|run(&dest,"import",json!({"path":path,"archive":"Postfachsicherung","mailboxes":keys,"duplicatePolicy":policy}));
    assert!(import(&all,json!([]),"replace").is_err());
    assert_eq!(import(&all,json!(["2"]),"skip")?["count"],1);
    let db=dest.db()?;assert_eq!(db.query_row("SELECT count(*) FROM folders WHERE name LIKE '%alpha%'",[],|r|r.get::<_,i64>(0))?,0);
    let m=store::one(&db,"SELECT m.id,m.unread,m.opened_at,m.starred,m.raw_path FROM messages m JOIN folders f ON f.id=m.folder_id WHERE f.name='Postfachsicherung/beta@example.test/News/Space'",[])?;
    assert_eq!(m["unread"],0);assert!(m["opened_at"].is_i64());assert_eq!(m["starred"],1);
    assert!(db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE name='Postfachsicherung/beta@example.test/News/Empty')",[],|r|r.get::<_,bool>(0))?);
    let r=import(&all,json!(["0","1","2"]),"skip")?;assert_eq!(r["count"],1);assert_eq!(r["duplicates"],1);
    db.execute("UPDATE messages SET unread=1,starred=0 WHERE id=?",[store::n(&m,"id")])?;
    assert_eq!(import(&partial,json!(["2"]),"replace")?["replaced"],1);
    assert_eq!(db.query_row("SELECT unread*2+starred FROM messages WHERE id=?",[store::n(&m,"id")],|r|r.get::<_,i64>(0))?,2);
    let damaged=output.path().join("kaputt.zip");let mut writer=zip::ZipWriter::new(fs::File::create(&damaged)?);
    let opt=zip::write::SimpleFileOptions::default();
    for name in z.file_names(){writer.start_file(name,opt)?;writer.write_all(if name.ends_with(".json"){manifest.as_bytes()}else{b"broken"})?;}writer.finish()?;
    let failed=import(&damaged,json!(["2"]),"replace")?;assert_eq!(failed["issueCount"],1);assert_eq!(failed["replaced"],0);
    assert!(dest.root.join(store::s(&m,"raw_path")).is_file());Ok(())
}
#[test]
fn thunderbird_directory_and_zip_choose_only_requested_mailboxes()->Result<()>{
    let source=tempfile::tempdir()?;let root=source.path().join("profil");fs::create_dir_all(&root)?;fs::write(root.join("prefs.js"),b"")?;
    let arch=source.path().join("Thunderbird.zip");let mut z=zip::ZipWriter::new(fs::File::create(&arch)?);let opt=zip::write::SimpleFileOptions::default();
    z.start_file("Profil/prefs.js",opt)?;
    for (owner,id) in [("Mail/Alpha","a"),("ImapMail/Beta","b")]{
        fs::create_dir_all(root.join(owner))?;let mut mbox=b"From a Thu Jan 01 00:00:00 1970\n".to_vec();mbox.extend(mail(id,id,"Text"));
        fs::write(root.join(owner).join("Inbox"),&mbox)?;z.start_file(format!("Profil/{owner}/Inbox"),opt)?;z.write_all(&mbox)?;
    }z.finish()?;
    for (path,prefix) in [(&root,""),(&arch,"Profil/")]{
        let temp=tempfile::tempdir()?;let store=Store::open(temp.path())?;
        assert_eq!(run(&store,"mailImportSources",json!({"path":path}))?["mailboxes"].as_array().unwrap().len(),2);
        let r=run(&store,"import",json!({"path":path,"archive":"TB","mailboxes":[format!("{prefix}ImapMail/Beta")]}))?;
        assert_eq!(r["count"],1);assert_eq!(store.db()?.query_row("SELECT subject FROM messages",[],|r|r.get::<_,String>(0))?,"b");
    }Ok(())
}
#[test]
fn batch_postbox_files_and_scoped_flat_exports_never_leak_another_account()->Result<()>{
    use std::io::Write;
    let profile=tempfile::tempdir()?;let store=Store::open(profile.path())?;let input=tempfile::tempdir()?;
    let (p1,p2)=(input.path().join("Arbeit.mbox"),input.path().join("Privat.mbox"));
    for (p,key) in [(&p1,"a"),(&p2,"b")]{
        let mut f=fs::File::create(p)?;f.write_all(b"From a Thu Jan 01 00:00:00 1970\\n")?;f.write_all(&mail(key,key,"Archiv"))?;
    }
    let paths=json!([p1,p2]);
    let preview=run(&store,"mailImportSources",json!({"paths":paths}))?.get("mailboxes").cloned().unwrap();
    assert_eq!(preview.as_array().unwrap().len(),2);
    let import=|keys:Value|run(&store,"import",json!({"source":"files","paths":paths,"archive":"Dateibestand","mailboxes":keys}));
    assert_eq!(import(json!([p2]))?["count"],1);assert_eq!(import(json!([p1,p2]))?["duplicates"],1);
    let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'empty@example.test'),(2,'other@example.test')",[])?;
    let f=store::folder(&db,Some(2),"Posteingang","inbox",None)?;
    mime::store_raw(&store,&db,&mail("personal","Nur Postfach zwei","Inhalt"),f,Some(2),None,None)?;
    let out=input.path().join("export.mbox");
    let export=|keys:Value|run(&store,"exportMailboxes",json!({"format":"mbox","mailboxes":keys,"path":out}));
    assert_eq!(export(json!(["1"]))?["count"],0);assert_eq!(fs::metadata(&out)?.len(),0);
    assert_eq!(export(json!(["2"]))?["count"],1);assert!(fs::read_to_string(&out)?.contains("Nur Postfach zwei"));
    assert_eq!(export(json!(["0"]))?["count"],2);assert!(!fs::read_to_string(&out)?.contains("Nur Postfach zwei"));
    Ok(())
}

#[test]
fn contact_fields_clear_sync_transfer_and_annual_birthday()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;
    let save=|data:Value|run(&store,"saveItem",json!({"table":"contacts","data":data}));
    let initial=json!({"name":"Mara Beispiel","home_email":"mara@privat.test","work_email":"team@firma.test","other_emails":["eins@mehr.test","zwei@mehr.test"],"phone":"0123","work_phone":"0456","mobile":"0789","home_street":"Weg 1","home_zip":"00101","home_city":"Ort","work_city":"Büro","job_title":"Leitung","department":"Technik","company":"Firma","birthday":"2000-02-29"});
    let id=save(initial.clone())?.as_i64().unwrap();let book=||run(&store,"organizer",json!({"table":"contacts"}));
    let current=book()?[0].clone();assert_eq!(current["home_zip"],"00101");assert_eq!(current["other_emails"].as_array().unwrap().len(),2);
    for fmt in ["csv","vcf"]{
        let temp=tempfile::tempdir()?;let file=temp.path().join(format!("Kontakte.{fmt}"));let target=tempfile::tempdir()?;
        transfer::export(&store,fmt,&[],&file,&AtomicBool::new(false),&|_|{})?;
        let dest=Store::open(target.path())?;run(&dest,"import",json!({"path":file}))?;
        let m=run(&dest,"organizer",json!({"table":"contacts"}))?[0].clone();
        for k in initial.as_object().unwrap().keys(){assert_eq!(initial[k],m[k],"{fmt}, {k}");}
    }
    let moment=|year:i32,day:u32|Local.with_ymd_and_hms(year,2,day,12,0,0).single().unwrap().timestamp();
    let alerts=|when:i64,claim:bool|planning::reminders(&db,when,claim);
    assert_eq!(alerts(moment(2028,28),true)?["fresh"],0);assert_eq!(alerts(moment(2028,29),true)?["fresh"],1);assert_eq!(alerts(moment(2028,29),true)?["fresh"],0);
    store::set(&db,"birthday_reminders",&json!(false))?;assert_eq!(alerts(moment(2029,28),true)?["items"],json!([]));
    store::set(&db,"birthday_reminders",&json!(true))?;let pending=alerts(moment(2029,28),true)?;assert_eq!(pending["fresh"],1);
    let mut action=pending["items"][0].clone();action["op"]=json!("dismiss");planning::change_reminder(&db,&action)?;assert_eq!(alerts(moment(2029,28),true)?["items"],json!([]));
    save(json!({"id":id,"home_email":"","other_emails":["zwei@mehr.test"],"mobile":"","home_street":"","birthday":""}))?;
    let new=book()?[0].clone();assert_eq!(new["email"],"team@firma.test");assert_eq!(new["mobile"],"");assert_eq!(new["work_phone"],"0456");
    let card=contact_details::render(&new,store::s(&new,"raw_vcard"),"");
    for old in ["mara@privat.test","eins@mehr.test","0789","Weg 1","BDAY:"]{assert!(!card.contains(old),"{old}");}
    assert_eq!(crate::reply_contacts::directory(&db)?.len(),2);assert_eq!(alerts(moment(2032,29),true)?["fresh"],0);
    assert_eq!(run(&Store::open(p.path())?,"organizer",json!({"table":"contacts"}))?[0]["home_email"],"");
    Ok(())
}

#[test]
fn source_calendars_preserve_existing_events_and_assignments() -> Result<()> {
    let tmp=tempfile::tempdir()?;
    let store=Store::open(tmp.path())?;
    let original=run(&store,"saveItem",json!({"table":"events","data":{"title":"Alt","start":"2026-11-18","color":"#a18aef"}}))?;
    let book=run(&store,"changeCalendar",json!({"name":"Familie","color":"#4fab97"}))?;
    let key=book.as_str().unwrap();
    let id=key.strip_prefix("local:").unwrap().parse::<i64>()?;
    let list=||run(&store,"organizer",json!({"table":"events"}));
    assert!(list()?[0]["local_calendar"].is_null());
    run(&store,"saveItem",json!({"table":"events","data":{"id":original,"title":"Alt","start":"2026-11-18","local_calendar":id}}))?;
    run(&store,"changeCalendar",json!({"key":key,"visible":false}))?;
    run(&store,"changeCalendar",json!({"key":key,"color":"#f49a50"}))?;
    run(&store,"changeCalendar",json!({"layout":"beside"}))?;
    let restarted=Store::open(tmp.path())?;
    let catalog=run(&restarted,"calendarBooks",json!({}))?;
    assert_eq!(catalog["layout"],"beside");
    assert_eq!(catalog["local"][0]["name"],"Familie");
    assert_eq!(catalog["appearance"][0]["color"],"#f49a50");
    assert_eq!(catalog["appearance"][0]["visible"],0);
    let stored=list()?;
    assert_eq!(stored[0]["id"],original);
    assert_eq!(stored[0]["local_calendar"],id);
    assert_eq!(stored[0]["color"],"#a18aef");
    assert!(run(&store,"saveItem",json!({"table":"events","data":{"id":original,"title":"Ungültig","start":"2026-11-18","local_calendar":99999}})).is_err());
    assert_eq!(list()?[0]["title"],"Alt");
    Ok(())
}
#[test]
fn handset_contacts_preserve_typed_numbers_and_repeat_import_safely() -> Result<()> {
    let tmp=tempfile::tempdir()?;let store=Store::open(tmp.path())?;
    let source=tmp.path().join("Handy.vcf");
    fs::write(&source,concat!("BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:J=C3=B6=\r\nrg\r\nTEL;CELL:1111\r\nEND:VCARD\r\n",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Jörg\r\nTEL;TYPE=CELL:2222\r\nEMAIL;TYPE=WORK:j@example.test\r\nEND:VCARD\r\n",
        "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Jörg\r\nTEL;TYPE=CELL:3333\r\nEND:VCARD\r\n"))?;
    let args=json!({"paths":[source]});
    let first=run(&store,"importContacts",args.clone())?;
    assert_eq!((first["count"].as_i64(),first["duplicates"].as_i64(),first["issueCount"].as_i64()),(Some(3),Some(0),Some(0)));
    let next=run(&store,"importContacts",args)?;
    assert_eq!((next["count"].as_i64(),next["duplicates"].as_i64()),(Some(0),Some(3)));
    let contacts=run(&store,"organizer",json!({"table":"contacts"}))?;
    assert!(contacts.as_array().unwrap().iter().all(|c|c["name"]=="Jörg"));
    assert!(contacts.as_array().unwrap().iter().any(|c|c["mobile"]=="2222" && c["work_email"]=="j@example.test"));
    let mixed=tmp.path().join("Mixed.vcf");
    fs::write(&mixed,"BEGIN:VCARD\nFN:A\nEND:VCARD\nBEGIN:VEVENT\nSUMMARY:Kein Kontakt\nEND:VEVENT\n")?;
    assert_eq!(run(&store,"importContacts",json!({"paths":[mixed]}))?["issueCount"],1);
    assert_eq!(run(&store,"organizer",json!({"table":"events"}))?.as_array().unwrap().len(),0);
    Ok(())
}


#[test]
fn contact_channels_keep_whole_addresses_grouped_labels_and_repeated_numbers() -> Result<()> {
    let tmp=tempfile::tempdir()?;
    let profile=Store::open(tmp.path())?;
    let db=profile.db()?;
    let raw=concat!("BEGIN:VCARD\r\nVERSION:4.0\r\nUID:local-person\r\nFN:Testperson\r\n",
        "item1.TEL;TYPE=HOME;PREF=1:tel:+49-101\r\nitem1.X-ABLabel:Zuhause\r\n",
        "item2.TEL;TYPE=HOME;PREF=2:tel:+49-102\r\nitem2.X-ABLabel:Nebenstelle\r\n",
        "item3.TEL;TYPE=WORK,CELL:tel:+49-103\r\n",
        "item4.ADR;TYPE=HOME;PREF=1:;;Uferweg 1;;;;\r\n",
        "item5.ADR;TYPE=HOME:;;;Zweitort;;12345;DE\r\nitem5.X-ABADR:de\r\n",
        "X-EXAMPLE:bleibt\r\nEND:VCARD\r\n");
    transfer::import_cards(&db,raw)?;
    let book=||run(&profile,"organizer",json!({"table":"contacts"}));
    let initial=book()?[0].clone();
    assert_eq!(initial["phone"],"+49-101");
    assert_eq!(initial["home_street"],"Uferweg 1");
    assert_eq!(initial["home_city"],"");
    assert_eq!(initial["other_addresses"][0]["city"],"Zweitort");
    assert_eq!(initial["other_addresses"][0]["street"],"");
    let mut phones=initial["other_phones"].clone();
    assert_eq!(phones[0]["value"],"+49-102");
    assert_eq!(phones[1]["kind"],"work_mobile");
    phones[0]["value"]="+49-222".into();
    phones.as_array_mut().unwrap().push(json!({"kind":"work_fax","value":"+49-17"}));
    let id=&initial["id"];
    run(&profile,"saveItem",json!({"table":"contacts","data":{"id":id,"phone":"","other_phones":phones,
        "other_addresses":[{"kind":"work","street":"Parkweg 4","city":"Dorf"}]}}))?;
    let changed=book()?[0].clone();
    assert_eq!(changed["phone"],"+49-222");
    assert_eq!(changed["work_city"],"Dorf");
    assert_eq!(changed["other_phones"][0]["kind"],"work_mobile");
    let card=store::s(&changed,"raw_vcard");
    for text in ["item2.TEL;TYPE=HOME;PREF=2;VALUE=text:+49-222","item2.X-ABLabel:Nebenstelle","item3.TEL;TYPE=WORK,CELL:tel:+49-103","UID:local-person","X-EXAMPLE:bleibt"] {
        assert!(card.contains(text),"missing {text}");
    }
    for text in ["item1.","item5.","Zweitort","+49-101"] {assert!(!card.contains(text),"leftover {text}");}
    let restore=|fmt:&str| -> Result<()> {
        let path=tmp.path().join(format!("Export.{fmt}"));
        transfer::export(&profile,fmt,&[],&path,&AtomicBool::new(false),&|_|{})?;
        if fmt=="csv" {let content=fs::read_to_string(&path)?;assert!(!content.contains("source"));assert!(content.contains("Weitere Telefonnummern"));}
        let dest=tempfile::tempdir()?;let copy=Store::open(dest.path())?;
        for _ in 0..2 {run(&copy,"import",json!({"path":path}))?;}
        let list=run(&copy,"organizer",json!({"table":"contacts"}))?;
        assert_eq!(list.as_array().unwrap().len(),1);
        assert_eq!(list[0]["phone"],"+49-222");
        assert!(contact_details::same_channels(&list[0],&changed));
        Ok(())
    };
    restore("vcf")?;restore("csv")?;
    Ok(())
}

#[test]
fn contact_channels_upgrade_legacy_cache_and_outlook_csv_with_namesakes() -> Result<()> {
    let tmp=tempfile::tempdir()?;let profile=Store::open(tmp.path())?;let db=profile.db()?;
    let raw="BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Altbestand\r\nTEL;TYPE=HOME:0123\r\nTEL;TYPE=HOME:0456\r\nADR;TYPE=HOME:;;Bergweg;;;;\r\nADR;TYPE=HOME:;;;Talstadt;;;\r\nEND:VCARD\r\n";
    db.execute("INSERT INTO contacts(name,phone,raw_vcard,contact_details) VALUES('Altbestand','0123',?,?)",
        params![raw,json!({"home_city":"Talstadt","home_street":"Bergweg","mobile":"","department":"Vertrieb"}).to_string()])?;
    db.execute("DELETE FROM settings WHERE key='contact_channels_migrated'",[])?;
    let updated=Store::open(tmp.path())?;
    let list=||run(&updated,"organizer",json!({"table":"contacts"}));
    let m=list()?[0].clone();
    assert_eq!(m["other_phones"][0]["value"],"0456");
    assert_eq!(m["department"],"Vertrieb");
    assert_eq!(m["home_city"],"");assert_eq!(m["other_addresses"][0]["city"],"Talstadt");
    assert_eq!(m["raw_vcard"],raw);
    run(&updated,"saveItem",json!({"table":"contacts","data":{"id":m["id"],"other_phones":[]}}))?;
    let csv=tmp.path().join("Outlook.csv");
    fs::write(&csv,"Name;Home Phone;Home Phone 2;Business Fax;Other Street;Other City\r\nMeier;111;222;333;Fluss 4;Bonn\r\nMeier;111;999;333;Fluss 4;Bonn\r\n")?;
    for _ in 0..2 {run(&updated,"import",json!({"path":csv}))?;}
    let all=run(&Store::open(tmp.path())?,"organizer",json!({"table":"contacts"}))?;
    assert_eq!(all.as_array().unwrap().len(),3);
    let meier:Vec<_>=all.as_array().unwrap().iter().filter(|v|v["name"]=="Meier").collect();
    assert_eq!(meier.len(),2);
    assert_ne!(meier[0]["other_phones"][0]["value"],meier[1]["other_phones"][0]["value"]);
    assert_eq!(meier[0]["other_phones"][1]["kind"],"work_fax");
    assert_eq!(meier[0]["other_addresses"][0]["city"],"Bonn");
    assert_eq!(all.as_array().unwrap().iter().find(|v|v["name"]=="Altbestand").unwrap()["other_phones"],json!([]));
    Ok(())
}
