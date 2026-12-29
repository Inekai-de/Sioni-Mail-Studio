use crate::{contact_details,contact_photo,service,store::{self,Store}};
use anyhow::Result;
use rusqlite::params;
use serde_json::{json,Value};
use std::{fs,sync::atomic::AtomicBool};

const RED:&str="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNYpWAKAAJ3AQBigS//AAAAAElFTkSuQmCC";
const BLUE:&str="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNQcjgDAAG2AS/LvWo6AAAAAElFTkSuQmCC";
fn url(data:&str)->String{format!("data:image/png;base64,{data}")}
fn run(store:&Store,cmd:&str,v:Value)->Result<Value>{service::run(store,cmd,&v,&AtomicBool::new(false),&|_|{})}

#[test]
fn portrait_edit_cancel_by_omission_replace_remove_persist_and_export()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;
    let save=|v:Value|run(&store,"saveItem",json!({"table":"contacts","data":v}));
    let id=save(json!({"name":"Portrait","email":"picture@example.test","photo_edit":url(RED)}))?.as_i64().unwrap();
    let cards=||run(&store,"organizer",json!({"table":"contacts","summary":true}));
    let first=cards()?[0].clone();assert!(first.get("raw_vcard").is_none());let key=first["photo_key"].as_str().unwrap();
    let get=|k:&str|run(&store,"contactPhoto",json!({"id":id,"key":k}));
    assert_eq!(get(key)?,url(RED));save(json!({"id":id,"notes":"Notiz"}))?;assert_eq!(get(key)?,url(RED));
    assert!(save(json!({"id":id,"photo_edit":"data:image/svg+xml;base64,PHN2Zy8+"})).is_err());assert_eq!(get(key)?,url(RED));
    save(json!({"id":id,"photo_edit":url(BLUE)}))?;let second=cards()?[0].clone();assert_ne!(first["photo_key"],second["photo_key"]);assert!(get(key)?.is_null());
    let new_key=second["photo_key"].as_str().unwrap();
    assert_eq!(run(&Store::open(p.path())?,"contactPhoto",json!({"id":id,"key":new_key}))?,url(BLUE));
    let output=p.path().join("Kontakt.vcf");run(&store,"export",json!({"format":"vcf","path":output,"ids":[]}))?;
    let card=fs::read_to_string(output)?;assert_eq!(contact_photo::key(&card),new_key);
    assert!(card.contains("PHOTO;ENCODING=b;TYPE=PNG:") && card.contains("\r\n "));
    save(json!({"id":id,"photo_edit":null}))?;assert!(get(new_key)?.is_null());assert_eq!(cards()?[0]["photo_key"],"");
    let raw=run(&store,"organizer",json!({"table":"contacts"}))?[0].clone();
    assert!(!raw["raw_vcard"].as_str().unwrap().contains("PHOTO"));assert_eq!(raw["notes"],"Notiz");Ok(())
}

#[test]
fn mobile_vcards_and_older_saved_portraits_fill_only_missing_local_photos()->Result<()>{
    let p=tempfile::tempdir()?;let store=Store::open(p.path())?;let db=store.db()?;let f=p.path().join("Handy.vcf");
    let vcard=|version:&str,name:&str,email:&str,photo:&str|format!("BEGIN:VCARD\r\nVERSION:{version}\r\nFN:{name}\r\nEMAIL:{email}\r\n{photo}\r\nEND:VCARD\r\n");
    let fold=format!("item1.PHOTO;TYPE=JPEG;ENCODING=BASE64:\r\n{}\r\n{}",&RED[..36],&RED[36..]);
    let android=vcard("2.1","Mobil","one@example.test",&fold);
    let apple=vcard("4.0","Privat","two@example.test",&format!("PHOTO;VALUE=uri:{}",url(BLUE)));
    let http=vcard("3.0","Extern","three@example.test","PHOTO;VALUE=URI:https://example.invalid/no-download.png");
    let existing=run(&store,"saveItem",json!({"table":"contacts","data":{"name":"Eigener Name","email":"one@example.test","company":"Bleibt"}}))?;
    fs::write(&f,format!("{android}{apple}{http}"))?;
    let import=||run(&store,"importContacts",json!({"paths":[f]}));
    let r=import()?;assert_eq!(r["count"],2);assert_eq!(r["photos"],2);assert_eq!(r["duplicates"],1);
    let contacts=run(&store,"organizer",json!({"table":"contacts","summary":true}))?;
    let mine=contacts.as_array().unwrap().iter().find(|c|c["id"]==existing).unwrap();
    assert_eq!(mine["name"],"Eigener Name");assert_eq!(mine["company"],"Bleibt");
    assert_eq!(run(&store,"contactPhoto",json!({"id":existing,"key":mine["photo_key"]}))?,url(RED));
    let other=contacts.as_array().unwrap().iter().find(|c|c["name"]=="Privat").unwrap();
    assert_eq!(run(&store,"contactPhoto",json!({"id":other["id"],"key":other["photo_key"]}))?,url(BLUE));
    assert_eq!(contacts.as_array().unwrap().iter().find(|c|c["name"]=="Extern").unwrap()["photo_key"],"");
    fs::write(&f,vcard("3.0","Anderer Name","one@example.test",&format!("PHOTO;ENCODING=b;TYPE=PNG:{BLUE}")))?;
    assert_eq!(import()?["photos"],0);
    assert_eq!(run(&store,"contactPhoto",json!({"id":existing,"key":mine["photo_key"]}))?,url(RED));
    // Simulate an old Outlook/mobile import whose original vCard still has the photograph.
    db.execute("INSERT INTO contacts(name,raw_vcard) VALUES('Alt',?)",[&android])?;let old=db.last_insert_rowid();
    store::set(&db,"contact_photos_indexed",&json!(false))?;contact_photo::migrate(&db)?;
    let migrated=store::one(&db,"SELECT photo_key FROM contacts WHERE id=?",[old])?;
    assert_eq!(contact_photo::picture(&db,old,migrated["photo_key"].as_str().unwrap())?,url(RED));
    let changed=contact_details::render(&json!({"name":"Privat","photo_edit":url(RED)}),&apple,"");
    assert!(changed.contains("PHOTO:data:image/png;base64,"));
    db.execute("DELETE FROM contacts WHERE id=?",params![old])?;assert!(contact_photo::picture(&db,old,migrated["photo_key"].as_str().unwrap())?.is_null());Ok(())
}


#[test]
fn sender_photos_follow_exact_addresses_through_both_lists_and_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    let folder = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let senders = ["HOME@EXAMPLE.TEST", "Alias <WORK@example.test>", "second@example.test",
        "second+news@example.test", "not-the-same@example.test", "not an address",
        "work@example.test, Other <second@example.test>"];
    for sender in senders {
        db.execute("INSERT INTO messages(folder_id,sender,sender_name,source_key,unread)
            VALUES(?,?,'Gleicher Anzeigename',?,1)", params![folder, sender, sender])?;
    }
    let query = || run(&store, "list", json!({"kind":"inbox"}));
    let photo = |list: &Value, sender: &str| -> Value {
        list.as_array().unwrap().iter().find(|row| row["sender"] == sender).unwrap()["sender_photo"].clone()
    };
    let save = |v:Value| run(&store,"saveItem",json!({"table":"contacts","data":v}));
    assert!(query()?.as_array().unwrap().iter().all(|r| r.get("sender_photo").is_none()));
    let id = save(json!({"name":"Kontakt","home_email":"home@example.test","work_email":"work@example.test",
        "other_emails":["second@example.test","second+news@example.test"],"photo_edit":url(RED)}))?;
    let flat = query()?;
    let bounds = json!({"tomorrow":86400,"today":0,"yesterday":-86400,"week":-172800,
        "last_week":-777600,"two_weeks":-1382400,"month":-2592000,"last_month":-5270400});
    let grouped = run(&store,"listPeriods",json!({"kind":"inbox","boundaries":bounds}))?;
    let grouped_rows = &grouped[0]["rows"];
    let first = photo(&flat, senders[0]);
    assert_eq!(first["id"], id);
    for sender in &senders[..4] {
        assert_eq!(photo(&flat,sender), first);
        assert_eq!(photo(grouped_rows,sender), first);
    }
    for sender in &senders[4..] { assert!(photo(&flat,sender).is_null()); }
    assert_eq!(run(&store,"contactPhoto",json!({"id":id,"key":first["photo_key"]}))?,url(RED));
    save(json!({"id":id,"work_email":"new-work@example.test","photo_edit":url(BLUE)}))?;
    let new = query()?;
    assert!(photo(&new,senders[1]).is_null());
    let updated = photo(&new,senders[0]); assert_ne!(updated["photo_key"],first["photo_key"]);
    assert_eq!(run(&store,"contactPhoto",json!({"id":id,"key":updated["photo_key"]}))?,url(BLUE));
    let second=save(json!({"name":"Weiterer Kontakt","home_email":"second@example.test","photo_edit":url(RED)}))?;
    assert!(photo(&query()?,senders[2]).is_null());
    run(&store,"deleteItem",json!({"table":"contacts","id":second}))?;
    assert_eq!(photo(&query()?,senders[2]),updated);
    save(json!({"id":id,"photo_edit":null}))?;
    assert!(query()?.as_array().unwrap().iter().all(|r| r.get("sender_photo").is_none() && r["unread"]==1));
    // Older imports can still hold additional addresses only in the original vCard.
    let card=format!("BEGIN:VCARD\r\nVERSION:3.0\r\nEMAIL;TYPE=WORK:work@example.test\r\nEMAIL:second@example.test\r\nPHOTO;ENCODING=b:{RED}\r\nEND:VCARD\r\n");
    db.execute("INSERT INTO contacts(name,email,raw_vcard,photo_key) VALUES('Alt','primary@example.test',?,?)",
        params![card,contact_photo::key(&card)])?;
    let legacy=db.last_insert_rowid();let rows=query()?;
    assert_eq!(photo(&rows,senders[1])["id"],legacy);
    assert_eq!(photo(&rows,senders[2])["id"],legacy);
    db.execute("DELETE FROM contacts WHERE id=?",[legacy])?;
    assert!(photo(&query()?,senders[2]).is_null());
    Ok(())
}
