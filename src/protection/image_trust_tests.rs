use super::*;
use crate::{images, mime, safe_senders, store::Store};

fn incoming(store: &Store, db: &Connection, sender: &str, html: &str, key: &str) -> Result<i64> {
    db.execute(
        "INSERT OR IGNORE INTO accounts(id,name,email,imap_host,imap_security)
        VALUES(1,'Lokal','user@example.test','imap.gmail.com','ssl')",
        [],
    )?;
    let inbox = store::folder(db, Some(1), "Posteingang", "inbox", Some("INBOX"))?;
    let raw = format!("From: Versand <{sender}>\r\nTo: user@example.test\r\nSubject: Abholung\r\nMessage-ID: <{key}@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: text/html; charset=utf-8\r\n\r\n{html}<img src=\"https://bilder.example.test/code.png\">");
    mime::store_raw(store, db, raw.as_bytes(), inbox, Some(1), None, None)
}

#[test]
fn full_grant_suppresses_text_warning_for_existing_new_and_reopened_mail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut db = store.db()?;
    let first = incoming(
        &store,
        &db,
        "post@example.test",
        "<p>Abhol&shy;schein</p>",
        "first",
    )?;
    let can_load = |db: &Connection, id| -> Result<bool> {
        Ok(images::content_policy(db, id)?["auto_images"] == true)
    };
    store::set(&db, "mail_image_mode", &json!("always"))?;
    assert_eq!(mime::details(&store, &db, first)?["auto_images"], false);
    store::set(&db, "mail_image_mode", &json!("trusted"))?;
    store::set(&db, "mail_image_senders", &json!(["post@example.test"]))?;
    assert!(!can_load(&db, first)?);
    let grant = |enabled| json!({"id":first,"kind":"address","enabled":enabled});
    safe_senders::change(&mut db, &grant(true))?;
    assert!(can_load(&db, first)?);
    let m = mime::details(&store, &db, first)?;
    assert_eq!(m["screening"]["flags"], 0);
    assert_eq!(m["screening"]["warn"], false);
    assert_eq!(m["screening"]["reasons"], json!([]));
    assert_eq!(
        link(
            &db,
            &json!({"id":first,"url":"https://example.test/"}),
            false
        )?["ask"],
        false
    );
    // Exercise the protected downloader without using a network or a service.
    assert_eq!(
        images::load(&db, &json!({"id":first,"urls":[],"once":false}))?,
        json!({})
    );
    for version in [1, 2] {
        db.execute(
            "UPDATE mail_screening SET flags=?,complete=? WHERE message=?",
            params![INVISIBLE, version, first],
        )?;
        assert!(can_load(&db, first)?);
        assert_eq!(mime::details(&store, &db, first)?["auto_images"], true);
    }
    let next = incoming(
        &store,
        &db,
        "post@example.test",
        "<p>Liefer&#8203;termin</p>",
        "second",
    )?;
    assert_eq!(mime::details(&store, &db, next)?["auto_images"], true);
    let other = incoming(
        &store,
        &db,
        "service@example.test",
        "Abhol&shy;schein",
        "other",
    )?;
    assert_eq!(mime::details(&store, &db, other)?["auto_images"], false);
    let reopened = Store::open(dir.path())?;
    assert!(can_load(&reopened.db()?, first)?);
    safe_senders::change(&mut db, &grant(false))?;
    assert!(!can_load(&db, first)?);
    safe_senders::change(&mut db, &json!({"id":first,"kind":"domain","enabled":true}))?;
    assert!(can_load(&db, other)?);
    let sub = incoming(
        &store,
        &db,
        "post@sub.example.test",
        "Abhol&shy;schein",
        "sub",
    )?;
    assert_eq!(mime::details(&store, &db, sub)?["auto_images"], false);
    Ok(())
}

#[test]
fn suspicious_context_and_incomplete_scan_cannot_borrow_a_prose_break() {
    let safe = json!({"body_state":"full","reply_to":"","body_html":"Abhol&shy;schein","body_text":"Liefer\u{200b}termin"});
    assert!(only_prose_breaks(&safe));
    for field in [
        "subject",
        "sender",
        "sender_name",
        "reply_to",
        "recipient",
        "cc",
        "bcc",
    ] {
        let mut m = safe.clone();
        m[field] = "po\u{200b}st@example.test".into();
        assert!(!only_prose_breaks(&m), "{field}");
    }
    for dangerous in [
        "Um&#x202e;kehr",
        "<style>/* &#x202e; */</style>",
        "<a href='https://post.example'>Serv&shy;ice</a>",
        "<a href='https://po&#x200b;st.example'>Hilfe</a>",
        "<a href='https://post.example/%E2%80%8B'>Hilfe</a>",
        "<a href='https://post.example'>Liefer<strong>&#x200b;</strong>termin</a>",
        "<img src='https://bil&#x200b;der.example/test.png'>",
        "https://po&#x200b;st.example",
        "po&#x200b;st@example.test",
        "<input type='password'>",
        "<a href='https://other.example'>post.example</a>",
    ] {
        let mut m = safe.clone();
        m["body_html"] = format!("<p>Abhol&shy;schein</p>{dangerous}").into();
        assert!(!only_prose_breaks(&m), "{dangerous}");
    }
    for dangerous in [
        "https://po\u{200b}st.example",
        "Po\u{202e}st",
        "po\u{ad}st@example.test",
    ] {
        let mut m = safe.clone();
        m["body_text"] = dangerous.into();
        assert!(!only_prose_breaks(&m), "{dangerous}");
    }
    let mut m = safe.clone();
    m["body_html"] = "<a href='https://post.example'>Post</a>"
        .repeat(MAX_LINKS + 1)
        .into();
    assert!(!only_prose_breaks(&m));
    let mut m = safe.clone();
    m["body_text"] = "x".repeat(MAX_SCAN_BYTES + 1).into();
    assert!(!only_prose_breaks(&m));
}

#[test]
fn legacy_spam_override_respects_authentication_and_other_findings() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    let id = incoming(
        &store,
        &db,
        "post@example.test",
        "<p>Abhol&shy;schein</p>",
        "secured",
    )?;
    // A global spam override is weaker than an explicit safe sender.
    db.execute("INSERT INTO global_sender_rules(kind,source,blocked) VALUES('address','post@example.test',0)", [])?;
    assert_eq!(mime::details(&store, &db, id)?["auto_images"], true);
    for danger in [
        BRAND_MISMATCH,
        LINK_MISMATCH,
        LINK_IDENTITY,
        LINK_SCRIPT,
        LINK_IP,
        LINK_LOCAL,
        DISPLAY_ADDRESS,
        FILE_ACTIVE,
        FILE_DISGUISED,
        PASSWORD_FIELD,
        crate::sender_identity::NAME_CHANGE,
        crate::sender_identity::DOMAIN_FAIL,
        8192,
        MIXED,
    ] {
        db.execute(
            "UPDATE mail_screening SET flags=? WHERE message=?",
            params![INVISIBLE | PROSE_BREAK | danger, id],
        )?;
        assert_eq!(
            images::content_policy(&db, id)?["auto_images"],
            false,
            "{danger}"
        );
    }
    db.execute(
        "UPDATE mail_screening SET flags=? WHERE message=?",
        params![INVISIBLE | PROSE_BREAK, id],
    )?;
    for (flag, clear) in [
        ("server_mark=1", "server_mark=0"),
        ("reviewed=1", "reviewed=0"),
        ("engine='spam'", "engine=''"),
        ("filed='server'", "filed=''"),
    ] {
        db.execute(
            &format!("UPDATE mail_screening SET {flag} WHERE message=?"),
            [id],
        )?;
        assert_eq!(
            images::content_policy(&db, id)?["auto_images"],
            false,
            "{flag}"
        );
        db.execute(
            &format!("UPDATE mail_screening SET {clear} WHERE message=?"),
            [id],
        )?;
    }
    db.execute(
        "INSERT INTO provider_auth_results(message,outcome,host) VALUES(?,'fail','mx.google.com')",
        [id],
    )?;
    let m = mime::details(&store, &db, id)?;
    assert_eq!(m["screening"]["provider_auth"], "fail");
    assert_eq!(m["auto_images"], false);
    db.execute("DELETE FROM provider_auth_results WHERE message=?", [id])?;
    assert_eq!(mime::details(&store, &db, id)?["auto_images"], true);
    store::action(&db, id, "junk", &Value::Null)?;
    assert_eq!(images::content_policy(&db, id)?["auto_images"], false);
    Ok(())
}

#[test]
fn exact_grant_overrides_cached_hidden_characters_before_reading_and_reverses() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let html="<p>135&#8203;x200</p><a href='https://www.amazon.de/orders'>Bestel&shy;lungen</a>";
    let sender="bestellbestaetigung@amazon.de";
    let id=incoming(&store,&db,sender,html,"ordered")?;
    let load=json!({"id":id,"urls":[],"once":false});
    let grant=|enabled| json!({"owner":1,"kind":"domain","source":"@Amazon.DE","enabled":enabled});
    assert_eq!(mime::details(&store,&db,id)?["screening"]["warn"],true);
    assert!(images::load(&db,&load).is_err());
    safe_senders::change(&mut db,&grant(true))?;
    for old in [1,2,-2] {
        db.execute("UPDATE mail_screening SET flags=?,complete=? WHERE message=?",params![INVISIBLE|PROSE_BREAK,old,id])?;
        assert_eq!(images::load(&db,&load)?,json!({}));
        let m=mime::details(&store,&db,id)?;
        assert_eq!(m["trusted_source"],"domain");
        assert_eq!(m["screening"]["warn"],false);
        assert_eq!(m["auto_images"],true);
        assert_ne!(inspect_summary(&m)["flags"].as_i64().unwrap() & INVISIBLE,0);
        let target=json!({"id":id,"url":"https://www.amazon.de/orders","label":"Bestel\u{ad}lungen"});
        assert_eq!(link(&db,&target,false)?["ask"],false);
    }
    let new=incoming(&store,&db,"versand@amazon.de",html,"arrived")?;
    assert_eq!(mime::details(&store,&db,new)?["auto_images"],true);
    for other in ["x@amazon.de.evil.test","x@sub.amazon.de","x@ama\u{200b}zon.de"] {
        assert!(!safe_senders::lookup(&db,1,other)?.trusted());
    }
    assert!(!safe_senders::lookup(&db,2,sender)?.trusted());
    let reopened=Store::open(dir.path())?;
    let mut next=reopened.db()?;
    assert_eq!(images::content_policy(&next,id)?["auto_images"],true);
    safe_senders::change(&mut next,&grant(false))?;
    assert!(images::load(&db,&load).is_err());
    for mid in [id,new] {
        let m=mime::details(&store,&db,mid)?;
        assert_eq!(m["screening"]["warn"], true);
        assert_eq!(m["auto_images"],false);
    }
    Ok(())
}

#[test]
fn only_full_grant_takes_priority_over_saved_message_heuristics() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let id=incoming(&store,&db,"post@example.test","Info&#8203;123","cached")?;
    db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(1,'domain','EXAMPLE.Test')",[])?;
    for flag in [INVISIBLE,PROSE_BREAK,LINK_MISMATCH,LINK_IDENTITY,LINK_SCRIPT,LINK_IP,LINK_LOCAL,DISPLAY_ADDRESS,
        FILE_ACTIVE,FILE_DISGUISED,PASSWORD_FIELD,crate::sender_identity::NAME_CHANGE,8192,MIXED,BRAND_MISMATCH] {
        db.execute("UPDATE mail_screening SET flags=? WHERE message=?",params![INVISIBLE|flag,id])?;
        assert_eq!(images::content_policy(&db,id)?["auto_images"],true,"{flag}");
    }
    db.execute("INSERT INTO provider_auth_results(message,outcome,host) VALUES(?,'fail','mx.google.com')",[id])?;
    assert_eq!(images::content_policy(&db,id)?["auto_images"],false);
    db.execute("DELETE FROM provider_auth_results WHERE message=?",[id])?;
    safe_senders::change(&mut db,&json!({"id":id,"kind":"domain","enabled":false}))?;
    assert_eq!(images::content_policy(&db,id)?["auto_images"],false);
    Ok(())
}
