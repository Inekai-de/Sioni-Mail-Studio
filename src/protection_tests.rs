use crate::{
    images, mail_scanner, mime, protection, rules,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};

fn new_mail(db: &Connection, owner: i64, source: &str) -> Result<i64> {
    db.execute(
        "INSERT OR IGNORE INTO accounts(id,name,email) VALUES(?,'Testkonto','konto@example.test')",
        [owner],
    )?;
    let folder = store::folder(db, Some(owner), "Posteingang", "inbox", Some("INBOX"))?;
    db.execute("INSERT INTO messages(account_id,folder_id,sender,source_key,body_state) VALUES(?,?,'info@example.test',?,'headers')",params![owner,folder,source])?;
    Ok(db.last_insert_rowid())
}

#[test]
fn signals_sort_only_new_inbound_and_respect_mailbox_corrections() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let id = new_mail(&db, 1, "new")?;
    let other = new_mail(&db, 2, "second")?;
    let raw=b"From: \"buero@verein.test\" <info@example.test>\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p><a href=\"https://anderes.example.test\">https://verein.test</a></p>";
    let h = mime::headers(raw)?;
    assert!(!protection::register_header(&db, id, &h, 0)?);
    let inbox = store::message(&db, id)?["folder_id"].as_i64().unwrap();
    mime::store_raw(&p, &db, raw, inbox, Some(1), Some(id), None)?;
    let m = mime::details(&p, &db, id)?;
    assert_eq!(m["folder_kind"], "junk");
    assert_eq!(m["screening"]["filed"], "local");
    assert_eq!(m["account_id"], 1);
    assert_eq!(store::message(&db, other)?["folder_kind"], "inbox");
    assert_eq!(rules::sender_status(&db, 1, "info@example.test")?, None);
    assert!(!images::automatic(&db, &m)?);
    rules::mark(&db, &[id], false, true)?;
    assert_eq!(store::message(&db, id)?["folder_kind"], "inbox");
    assert!(!protection::register_header(&db, id, &h, 1)?);
    assert_eq!(
        rules::sender_status(&db, 1, "info@example.test")?,
        Some(false)
    );
    let next = new_mail(&db, 1, "next")?;
    assert!(!protection::register_header(&db, next, &h, 1)?);
    assert!(protection::register_header(&db, other, &h, 1)?);
    let old = new_mail(&db, 2, "old")?;
    db.execute(
        "UPDATE messages SET body_state='full',body_html=?,sender_name=? WHERE id=?",
        params![
            "<a href='https://anderes.test'>verein.test</a>",
            "buero@verein.test",
            old
        ],
    )?;
    let archived = mime::details(&p, &db, old)?;
    assert_eq!(archived["folder_kind"], "inbox");
    assert_eq!(archived["screening"]["warn"], true);
    Ok(())
}

#[test]
fn link_review_is_local_specific_and_reversible() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let id = new_mail(&db, 1, "link-review")?;
    let review =
        |url: &str, label: &str| protection::link(&db, &json!({"id":id,"url":url,"label":label}), false);
    assert_eq!(
        review(
            "https://verein.test/termine",
            "https://www.verein.test/termine"
        )?["ask"],
        false
    );
    let r = review("https://anderes.test/eins", "https://verein.test")?;
    assert_eq!(r["ask"], true);
    assert_eq!(r["host"], "anderes.test");
    assert_eq!(r["target"], "https://anderes.test/eins");
    assert_eq!(
        review("http://verein.test", "https://verein.test")?["ask"],
        true
    );
    assert_eq!(review("http://192.0.2.17", "Termine")?["ask"], true);
    assert!(review("file:///hinweis.txt", "Hinweis").is_err());
    assert_eq!(
        protection::link(
            &db,
            &json!({"id":id,"url":"https://anderes.test","label":"verein.test","once":true}),
            false
        )?["ask"],
        false
    );
    assert_eq!(review("https://anderes.test", "verein.test")?["ask"], true);
    assert_eq!(protection::file_flags("sitzung.pdf"), 0);
    assert_ne!(protection::file_flags("sitzung.pdf.exe"), 0);
    assert_eq!(
        protection::content_flags("<a href='https://verein.test'>Zum Kalender</a>"),
        0
    );
    store::set(&db, "guard_links", &json!(false))?;
    assert_eq!(review("https://anderes.test", "verein.test")?["ask"], false);
    Ok(())
}

#[test]
fn mail_links_honor_the_current_folder_verdict_and_compose_without_sending() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let id = new_mail(&db, 1, "mail-links")?;
    let other = new_mail(&db, 2, "mail-links-other")?;
    let open = |id, url: &str, once| protection::link(&db, &json!({"id":id,"url":url,"once":once}), false);
    let mail = "mailto:lea+termine@example.test?to=post%40example.test&cc=buero%40example.test&subject=Fr%C3%BCh+Sp%C3%A4t&body=Hallo%0D%0AWelt&bcc=fremd%40example.test&attach=lokal";
    let draft = open(id, mail, false)?["compose"].clone();
    assert_eq!(draft, json!({"type":"new","to":"lea+termine@example.test, post@example.test","cc":"buero@example.test","subject":"Früh+Spät","text":"Hallo\nWelt"}));
    assert!(open(id, "mailto:lea@example.test?subject=A%0d%0aBcc%3Aadresse", true).is_err());
    assert!(open(id, "mailto:nicht%20gueltig", true).is_err());
    assert!(open(9999, mail, true).is_err());
    let changed = protection::link(&db, &json!({"id":id,"url":"mailto:anna@example.test","label":"lea@example.test"}), false)?;
    assert_eq!(changed["ask"], true);
    assert!(changed["compose"].is_null());
    rules::sender_rule(&db, 1, "info@example.test", Some(false))?;
    protection::register_header(&db,id,&json!({}),1)?;
    assert!(!protection::links_blocked(&db,id)?);
    let inbox = store::message(&db,id)?["folder_id"].clone();
    let junk = store::folder(&db,Some(1),"Spam","junk",Some("INBOX.Junk"))?;
    let child = store::folder(&db,Some(1),"Verdacht","custom",Some("INBOX.Junk.Verdacht"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id IN (?,?)",params![junk,child])?;
    store::set(&db, "guard_links", &json!(false))?;
    for target in [child, junk] {
        db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![target,id])?;
        assert_eq!(mime::details(&p,&db,id)?["links_blocked"],true);
        assert!(open(id, mail, true).is_err());
        assert!(open(id, "https://verein.example/", true).is_err());
        assert!(!protection::links_blocked(&db,other)?);
    }
    db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![inbox.as_i64(),id])?;
    protection::reviewed(&db,id,true)?;
    assert!(open(id,mail,false).is_err());
    protection::reviewed(&db,id,false)?;
    assert_eq!(open(id,mail,false)?["compose"],draft);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}

#[test]
fn server_flags_and_windows_blocks_do_not_trust_mail_headers() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    let id = new_mail(&db, 7, "normal")?;
    let raw=b"From: info@example.test\r\nX-Spam-Flag: YES\r\nX-Spam-Status: Yes\r\n\r\nOrdnungsgemaesse Einladung.";
    let h = mime::headers(raw)?;
    protection::register_header(&db, id, &h, -1)?;
    let inbox = store::message(&db, id)?["folder_id"].as_i64().unwrap();
    mime::store_raw(&p, &db, raw, inbox, Some(7), Some(id), None)?;
    assert_eq!(mime::details(&p, &db, id)?["folder_kind"], "inbox");
    assert!(!protection::engine_spam(&db, id)?);
    let blocked = new_mail(&db, 7, "policy")?;
    protection::register_header(&db, blocked, &h, 0)?;
    let hash = mime::digest(b"harmloser Platzhalter in einem simulierten Richtlinienurteil");
    protection::block_windows(&db, blocked, &hash)?;
    let out = mime::details(&p, &db, blocked)?;
    assert_eq!(out["body_state"], "blocked");
    assert_eq!(out["screening"]["filed"], "windows");
    assert_eq!(out["folder_kind"], "junk");
    assert!(!p.root.join("raw").join(format!("{hash}.eml")).exists());
    let private = protection::private_notice(
        &Value::Null,
        &json!({"body_html":"<p>Termin</p>"}),
        (0, "windows".into()),
    );
    assert_eq!(private["warn"], true);
    assert_eq!(private["filed"], "windows");
    Ok(())
}

#[test]
fn optional_filter_requires_consent_verified_protocol_and_real_verdict() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = Store::open(tmp.path())?;
    let db = p.db()?;
    assert!(!mail_scanner::enabled(&db)?);
    assert_eq!(mail_scanner::tick(&p, &db)?, 0);
    let socket = TcpListener::bind("127.0.0.1:0")?;
    let port = socket.local_addr()?.port();
    let provider = thread::spawn(move || {
        let mut received = Vec::new();
        for reply in [
            "SPAMD/1.5 0 PONG\r\n",
            "SPAMD/1.5 0 EX_OK\r\nSpam: True ; 7 / 5\r\n\r\n",
        ] {
            let (mut conn, _) = socket.accept().unwrap();
            let mut raw = Vec::new();
            conn.read_to_end(&mut raw).unwrap();
            received.push(raw);
            conn.write_all(reply.as_bytes()).unwrap();
        }
        received
    });
    mail_scanner::configure(&db, &json!({"port":port,"enabled":true}))?;
    let id = new_mail(&db, 3, "checked")?;
    let raw = b"From: info@example.test\r\nSubject: Testtermin\r\n\r\nHarmloser Test.";
    protection::register_header(&db, id, &mime::headers(raw)?, 0)?;
    let f = store::message(&db, id)?["folder_id"].as_i64().unwrap();
    mime::store_raw(&p, &db, raw, f, Some(3), Some(id), None)?;
    assert_eq!(mail_scanner::tick(&p, &db)?, 1);
    let packets = provider.join().unwrap();
    assert_eq!(packets[0], b"PING SPAMC/1.5\r\n\r\n");
    assert!(packets[1].starts_with(b"CHECK SPAMC/1.5\r\nContent-length: "));
    assert!(packets[1].ends_with(raw));
    assert_eq!(mime::details(&p, &db, id)?["screening"]["filed"], "engine");
    let mut portable = store::setting(&db, "scanner_local", Value::Null)?;
    portable["device"] = "anderes-geraet".into();
    store::set(&db, "scanner_local", &portable)?;
    assert!(!mail_scanner::enabled(&db)?);
    mail_scanner::configure(&db, &json!({"port":port,"enabled":false}))?;
    assert!(!mail_scanner::enabled(&db)?);
    Ok(())
}

#[test]
fn unrelated_listener_is_not_a_scanner() -> Result<()> {
    let socket = TcpListener::bind("127.0.0.1:0")?;
    let port = socket.local_addr()?.port();
    let responder = thread::spawn(move || {
        let (mut c, _) = socket.accept().unwrap();
        let mut bytes = Vec::new();
        c.read_to_end(&mut bytes).unwrap();
        c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").unwrap();
    });
    assert!(!mail_scanner::probe(port));
    responder.join().unwrap();
    Ok(())
}

#[test]
fn explicit_safe_sources_cover_existing_and_new_mail_and_survive_restart() -> Result<()> {
    use crate::safe_senders;
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let mut db = store.db()?;
    let old = new_mail(&db,1,"original")?;
    let same = new_mail(&db,1,"second-sender")?;
    let other = new_mail(&db,2,"other-account")?;
    db.execute("UPDATE messages SET body_state='full',unread=1",[])?;
    db.execute("UPDATE messages SET sender='Team <Second@Example.test>' WHERE id=?",[same])?;
    store::set(&db,"mail_image_mode",&json!("never"))?;
    let can_load=|db:&Connection,id| -> Result<bool> { Ok(images::content_policy(db,id)?["auto_images"]==true) };
    // A pre-existing ham decision is not permission to download external images.
    rules::sender_rule(&db,1,"info@example.test",Some(false))?;
    assert!(!can_load(&db,old)?);
    safe_senders::change(&mut db,&json!({"id":old,"kind":"address","enabled":true,"source":"forged.example"}))?;
    assert!(can_load(&db,old)?);
    assert!(!can_load(&db,same)? && !can_load(&db,other)?);
    safe_senders::change(&mut db,&json!({"id":same,"kind":"domain","enabled":true}))?;
    assert_eq!(safe_senders::for_message(&db,same)?["domain"],"example.test");
    assert!(can_load(&db,same)? && !can_load(&db,other)?);
    let new = new_mail(&db,1,"future")?;
    db.execute("UPDATE messages SET sender='different@example.test' WHERE id=?",[new])?;
    assert!(!protection::register_header(&db,new,&json!({}),1)?);
    assert!(!protection::engine_spam(&db,new)?);
    assert!(!protection::pop3_subject(&db,new,"[SPAM] example",true)?);
    assert!(!protection::links_blocked(&db,new)?);
    let reopened=Store::open(temp.path())?;
    assert!(can_load(&reopened.db()?,same)?);
    safe_senders::change(&mut db,&json!({"id":same,"kind":"domain","enabled":false}))?;
    assert!(!can_load(&db,same)? && can_load(&db,old)?);
    assert!(protection::links_blocked(&db,new)?);
    safe_senders::change(&mut db,&json!({"id":old,"kind":"address","enabled":false}))?;
    assert!(!can_load(&db,old)?);
    assert_eq!(db.query_row("SELECT COUNT(*) FROM messages WHERE id IN (?1,?2,?3) AND unread=1",
        params![old,same,other],|r|r.get::<_,i64>(0))?,3);
    Ok(())
}

#[test]
fn explicit_spam_quarantine_and_exact_blocks_override_domain_trust() -> Result<()> {
    use crate::safe_senders;
    let temp=tempfile::tempdir()?;
    let store=Store::open(temp.path())?;
    let mut db=store.db()?;
    let first=new_mail(&db,1,"flagged")?;
    let second=new_mail(&db,1,"unflagged")?;
    db.execute("UPDATE messages SET body_state='full'",[])?;
    let grant=json!({"id":first,"kind":"domain","enabled":true});
    safe_senders::change(&mut db,&grant)?;
    let plan=rules::spam_plan(&db,&[first],true)?;
    let mut selected=plan.clone(); selected["scope"]="selected".into();selected["remember"]=false.into();
    rules::apply_spam_plan(&mut db,&selected,true)?;
    let open=|id|json!({"id":id,"url":"https://example.test/","once":true});
    let load=|id|json!({"id":id,"urls":[],"once":true});
    assert!(protection::link(&db,&open(first),false).is_err());
    assert!(images::load(&db,&load(first)).is_err());
    assert_eq!(images::content_policy(&db,second)?["auto_images"],true);
    // A reviewed spam message stays inert even after an ordinary folder move.
    db.execute("UPDATE messages SET folder_id=(SELECT folder_id FROM messages WHERE id=?1) WHERE id=?2",params![second,first])?;
    assert!(images::load(&db,&load(first)).is_err());
    rules::sender_rule(&db,1,"info@example.test",Some(true))?;
    assert!(protection::link(&db,&open(second),false).is_err());
    assert!(images::load(&db,&load(second)).is_err());
    safe_senders::change(&mut db,&grant)?;
    assert!(protection::links_blocked(&db,second)?);
    assert!(safe_senders::change(&mut db,&json!({"id":second,"kind":"address","enabled":true})).is_err());
    store::action(&db,second,"junk",&Value::Null)?;
    safe_senders::allow_spam_sender(&mut db,second)?;
    assert!(!protection::links_blocked(&db,second)?);
    assert!(protection::links_blocked(&db,first)?);
    let mismatch=json!({"id":second,"url":"https://actual.example/","label":"https://printed.example/"});
    // The exact domain is still explicitly trusted in this account. The
    // global spam override alone must not skip the web label comparison.
    assert_eq!(safe_senders::for_message(&db,second)?["domain_safe"],true);
    assert_eq!(protection::link(&db,&mismatch,false)?["ask"],false);
    safe_senders::change(&mut db,&json!({"id":second,"kind":"domain","enabled":false}))?;
    assert_eq!(safe_senders::for_message(&db,second)?["always_allowed"],true);
    assert_eq!(protection::link(&db,&mismatch,false)?["ask"],true);
    for scheme in ["javascript:alert(1)","file:///private","data:text/plain,x"] {
        assert!(protection::link(&db,&json!({"id":second,"url":scheme,"once":true}),false).is_err());
    }
    db.execute("UPDATE messages SET body_state='blocked' WHERE id=?",[second])?;
    assert!(images::load(&db,&load(second)).is_err());
    assert!(protection::links_blocked(&db,second)?);
    Ok(())
}

#[test]
fn safe_domain_matching_handles_idn_and_rejects_ambiguous_domains() -> Result<()> {
    use crate::safe_senders::{change,lookup};
    let temp=tempfile::tempdir()?;
    let store=Store::open(temp.path())?;
    let mut db=store.db()?;
    let id=new_mail(&db,1,"validation")?;
    let grant=|source:&str| json!({"owner":1,"kind":"domain","source":source,"enabled":true});
    change(&mut db,&grant("@BÜCHER.example"))?;
    assert!(lookup(&db,1,"Team <info@xn--bcher-kva.example>")?.trusted());
    assert!(lookup(&db,1,"info@bücher.example")?.trusted());
    for raw in ["From: first@xn--bcher-kva.example, second@example.test\r\n\r\n",
                "From: first@xn--bcher-kva.example\r\nFrom: second@example.test\r\n\r\n"] {
        let header=mime::headers(raw.as_bytes())?;
        assert!(!lookup(&db,1,store::s(&header,"sender"))?.trusted());
    }
    for sender in ["info@sub.xn--bcher-kva.example","info@xn--bcher-kva.example.evil",
        "\"info@xn--bcher-kva.example\" <user@different.example>",
        "a@xn--bcher-kva.example, b@different.example"] {
        assert!(!lookup(&db,1,sender)?.trusted(),"{sender}");
    }
    for source in ["*","*.example","x..example","example.org/path","example.org:80",
        "look@real.example","https://example.org","evil%2eexample","127.0.0.1","-bad.example"] {
        assert!(change(&mut db,&grant(source)).is_err(),"{source}");
    }
    assert!(change(&mut db,&json!({"owner":888,"kind":"domain","source":"example.test","enabled":true})).is_err());
    db.execute("UPDATE messages SET sender='a@one.test, b@two.test' WHERE id=?",[id])?;
    assert!(change(&mut db,&json!({"id":id,"kind":"domain","enabled":true})).is_err());
    db.execute("DELETE FROM accounts WHERE id=1",[])?;
    assert_eq!(db.query_row("SELECT count(*) FROM mail_trusted_sources",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}

#[test]
fn sender_directory_lists_persisted_permissions_without_widening_their_scope() -> Result<()> {
    use crate::{safe_senders, sender_directory};
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let id=new_mail(&db,1,"directory")?;
    let other=new_mail(&db,2,"directory-other")?;
    db.execute("UPDATE accounts SET email='second@account.test' WHERE id=2",[])?;
    let grant=safe_senders::change(&mut db,&json!({"id":id,"kind":"address","enabled":true}))?;
    assert_eq!(grant["owner"],1);
    assert_eq!(grant["mailbox"],"konto@example.test");
    let grant=safe_senders::change(&mut db,&json!({"id":other,"kind":"domain","enabled":true}))?;
    assert_eq!(grant["mailbox"],"second@account.test");
    store::set(&db,"mail_image_senders",&json!(["image@example.test"]))?;
    rules::sender_rule(&db,1,"filter@example.test",Some(false))?;
    drop(db);
    let mut db=store.db()?;
    let all=sender_directory::page(&mut db,&json!({}))?;
    assert_eq!(all["total"],4);
    let types=all["entries"].as_array().unwrap();
    assert!(types.iter().any(|r| r["source"]=="image@example.test" && r["owner"].is_null() && r["scope"]=="images"));
    assert!(types.iter().any(|r| r["source"]=="filter@example.test" && r["owner"]==1 && r["scope"]=="filter"));
    let filtered=sender_directory::page(&mut db,&json!({"owner":2,"search":"@EXAMPLE.TEST"}))?;
    assert_eq!(filtered["total"],2); // domain and global image-only entry
    assert_eq!(sender_directory::page(&mut db,&json!({"search":"second@account.test"}))?["total"],1);
    assert_eq!(sender_directory::page(&mut db,&json!({"owner":0}))?["total"],1);
    assert_eq!(sender_directory::page(&mut db,&json!({"search":"%"}))?["total"],0);
    assert!(!safe_senders::lookup(&db,1,"image@example.test")?.trusted());
    assert!(!safe_senders::lookup(&db,1,"filter@example.test")?.trusted());
    for n in 0..21 {
        safe_senders::change(&mut db,&json!({"owner":2,"scope":"blocked","kind":"address","source":format!("x{n:02}@many.test"),"enabled":true}))?;
    }
    let page=sender_directory::page(&mut db,&json!({"list":"blocked","page":1000}))?;
    assert_eq!((page["page"].as_i64(),page["total"].as_i64()),(Some(3),Some(21)));
    assert_eq!(page["entries"][0]["source"],"x20@many.test");
    let mut last=page["entries"][0].clone();
    last["enabled"]=false.into();
    safe_senders::change(&mut db,&last)?;
    let page=sender_directory::page(&mut db,&json!({"list":"blocked","page":3}))?;
    assert_eq!(page["page"],2);
    assert_eq!(page["entries"].as_array().unwrap().len(),10);
    Ok(())
}

#[test]
fn global_domain_blocks_and_individual_exceptions_survive_reopen_and_account_changes() -> Result<()> {
    use crate::{safe_senders::{allow_spam_sender,change,lookup},sender_directory};
    let dir=tempfile::tempdir()?;
    let profile=Store::open(dir.path())?;
    let mut db=profile.db()?;
    let first=new_mail(&db,1,"first")?;
    let second=new_mail(&db,2,"second")?;
    let alias=|source:&str| json!({"kind":"address","scope":"blocked","source":source,"enabled":true});
    for form in ["bücher.example","@BÜCHER.example","*@xn--bcher-kva.example"] {
        let row=change(&mut db,&alias(form))?;
        assert_eq!(row["kind"],"domain");
        assert_eq!(row["owner"],-1);
    }
    for invalid in ["*@example com","*@ example.com","*.example.com","*","*@","bad@","user*@example.com"] {
        assert!(change(&mut db,&alias(invalid)).is_err(),"{invalid}");
    }
    db.execute("UPDATE messages SET body_state='full',sender='staff@bücher.example' WHERE id IN (?1,?2)",params![first,second])?;
    for owner in [0,1,2] {
        assert_eq!(lookup(&db,owner,"someone@bücher.example")?.spam_policy(),Some(true));
        for address in ["staff@sub.bücher.example","staff@bücher.example.evil"] {
            assert_eq!(lookup(&db,owner,address)?.spam_policy(),None);
        }
        let page=sender_directory::page(&mut db,&json!({"list":"blocked","owner":owner,"search":"*@xn--bcher-kva.example"}))?;
        assert_eq!(page["total"],1);
    }
    let local_grant=json!({"id":second,"kind":"address","enabled":true});
    assert!(change(&mut db,&local_grant).is_err());
    assert!(allow_spam_sender(&mut db,second).is_err());
    store::action(&db,first,"junk",&Value::Null)?;
    store::action(&db,second,"junk",&Value::Null)?;
    let result=allow_spam_sender(&mut db,second)?;
    assert_eq!(result["ids"],json!([second]));
    assert_eq!(store::message(&db,second)?["folder_id"],store::folder(&db,Some(2),"Posteingang","inbox",Some("INBOX"))?);
    assert_eq!(store::message(&db,first)?["folder_kind"],"junk");
    assert!(protection::links_blocked(&db,first)?);
    assert_eq!(images::content_policy(&db,second)?["trusted_source"],"address");
    assert!(allow_spam_sender(&mut db,second).is_err());
    db.execute("DELETE FROM accounts WHERE id=1",[])?;
    drop(db);
    let mut db=Store::open(dir.path())?.db()?;
    new_mail(&db,3,"new-account")?;
    for owner in [0,2,3] {
        assert_eq!(lookup(&db,owner,"staff@xn--bcher-kva.example")?.spam_policy(),Some(false));
        assert_eq!(lookup(&db,owner,"someone@bücher.example")?.spam_policy(),Some(true));
    }
    let entries=sender_directory::page(&mut db,&json!({"list":"safe","owner":3,"search":"staff@"}))?;
    let mut exception=entries["entries"][0].clone();
    assert_eq!(exception["scope"],"always");
    exception["enabled"]=false.into();
    change(&mut db,&exception)?;
    assert_eq!(lookup(&db,2,"staff@bücher.example")?.spam_policy(),Some(true));
    let mut removal=alias("@BÜCHER.example");removal["enabled"]=false.into();
    change(&mut db,&removal)?;
    assert_eq!(lookup(&db,3,"staff@bücher.example")?.spam_policy(),None);
    Ok(())
}

#[test]
fn upgrades_legacy_blocks_once_and_preserves_local_safe_senders() -> Result<()> {
    use crate::{safe_senders::{change,lookup},sender_directory};
    let dir=tempfile::tempdir()?;
    let profile=Store::open(dir.path())?;
    let db=profile.db()?;
    for owner in [1,2] {
        new_mail(&db,owner,&format!("legacy-{owner}"))?;
        db.execute("INSERT INTO spam_senders(owner,address,blocked) VALUES(?, 'info@bücher.example',1)",[owner])?;
        db.execute("INSERT INTO mail_blocked_domains(owner,domain) VALUES(?,'EXAMPLE.NET')",[owner])?;
    }
    db.execute("INSERT INTO spam_senders(owner,address,blocked) VALUES(1,'local@example.test',0)",[])?;
    db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(2,'domain','allow.example')",[])?;
    drop(db);
    let mut db=Store::open(dir.path())?.db()?;
    assert_eq!(sender_directory::page(&mut db,&json!({"list":"blocked"}))?["total"],2);
    assert_eq!(lookup(&db,0,"info@xn--bcher-kva.example")?.spam_policy(),Some(true));
    assert_eq!(lookup(&db,0,"any@example.net")?.spam_policy(),Some(true));
    assert_eq!(lookup(&db,1,"local@example.test")?.spam_policy(),Some(false));
    assert_eq!(lookup(&db,2,"local@example.test")?.spam_policy(),None);
    assert!(lookup(&db,2,"mail@allow.example")?.trusted());
    assert!(!lookup(&db,1,"mail@allow.example")?.trusted());
    change(&mut db,&json!({"scope":"blocked","kind":"address","source":"info@bücher.example","enabled":false}))?;
    drop(db);
    let db=Store::open(dir.path())?.db()?;
    assert_eq!(lookup(&db,1,"info@bücher.example")?.spam_policy(),None);
    Ok(())
}

#[test]
fn pop_arrivals_in_a_new_account_use_global_blocks_and_only_the_exact_exception() -> Result<()> {
    use crate::{pop_import_tests::sync,safe_senders};
    let temp=tempfile::tempdir()?;
    let profile=Store::open(temp.path())?;
    let mut db=profile.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'first@example.test','imap')",[])?;
    safe_senders::change(&mut db,&json!({"owner":1,"kind":"domain","source":"*@sample.example","scope":"blocked","enabled":true}))?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(2,'new@example.test','pop3')",[])?;
    let receive=|uid:&str,from:&str| -> Result<(i64,String)> {
        let head=format!("From: {from}\r\nSubject: Test {uid}\r\nMessage-ID: <{uid}@mail.example>\r\n");
        let (report,_)=sync(&profile,2,uid,&head)?;
        assert_eq!(report["imported"],1);
        let read=profile.db()?;
        Ok(read.query_row("SELECT m.id,f.kind FROM pop_downloads p JOIN messages m ON p.message_id=m.id
            JOIN folders f ON f.id=m.folder_id WHERE p.account=2 AND p.uidl=?",[uid],|r|Ok((r.get(0)?,r.get(1)?)))?)
    };
    let (id,kind)=receive("first","alice@sample.example")?;
    assert_eq!(kind,"junk");
    safe_senders::allow_spam_sender(&mut db,id)?;
    assert_eq!(receive("allowed","Alice@sample.example")?.1,"inbox");
    assert_eq!(receive("blocked","bob@sample.example")?.1,"junk");
    assert_eq!(receive("different","bob@sub.sample.example")?.1,"inbox");
    Ok(())
}
