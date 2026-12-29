use super::*;
use crate::{images, mime, rules, safe_senders, store::Store};

const SENDER: &str = "post@example.test";
const LABEL: &str = "https://shop.example.test/deals";
const TARGET: &str = "https://click.example.test/offer";

fn incoming(
    store: &Store,
    db: &Connection,
    owner: i64,
    sender: &str,
    key: &str,
    extra: &str,
) -> Result<i64> {
    let recipient = format!("user{owner}@example.test");
    db.execute(
        "INSERT OR IGNORE INTO accounts(id,name,email,imap_host,imap_security)
         VALUES(?,'Lokal',?,'imap.gmail.com','ssl')",
        params![owner, recipient],
    )?;
    let inbox = store::folder(db, Some(owner), "Posteingang", "inbox", Some("INBOX"))?;
    let raw = format!(
        "From: {sender}\r\nTo: {recipient}\r\nSubject: Angebote\r\n\
         Message-ID: <{key}@example.test>\r\nMIME-Version: 1.0\r\n\
         Content-Type: text/html; charset=utf-8\r\n\r\n\
         <a href='{TARGET}'>{LABEL}</a><img src='https://images.example.test/logo.png'>{extra}"
    );
    mime::store_raw(store, db, raw.as_bytes(), inbox, Some(owner), None, None)
}

fn grant(db: &mut Connection, id: i64, kind: &str, enabled: bool) -> Result<()> {
    safe_senders::change(db, &json!({"id":id,"kind":kind,"enabled":enabled}))?;
    Ok(())
}

fn web(id: i64) -> Value {
    json!({"id":id,"label":LABEL,"url":TARGET})
}

fn check(store: &Store, db: &Connection, id: i64, skip: bool) -> Result<()> {
    let m = mime::details(store, db, id)?;
    let policy = images::content_policy(db, id)?;
    for v in [&m, &policy] {
        assert_eq!(v["skip_link_comparison"], skip, "message {id}");
        assert_eq!(v["auto_images"], skip, "message {id}");
    }
    let expected = if skip { 0 } else { LINK_MISMATCH };
    assert_eq!(m["screening"]["flags"], expected, "message {id}");
    assert_eq!(m["screening"]["warn"], !skip, "message {id}");
    assert_eq!(link(db, &web(id), false)?["ask"], !skip, "message {id}");
    Ok(())
}

#[test]
fn explicit_trust_is_per_mailbox_and_exact_for_existing_and_new_mail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut db = store.db()?;
    store::set(&db, "mail_image_mode", &json!("trusted"))?;
    let first = incoming(&store, &db, 1, SENDER, "first", "")?;
    check(&store, &db, first, false)?;
    store::set(&db, "mail_image_senders", &json!([SENDER]))?;
    check(&store, &db, first, false)?;
    rules::sender_rule(&db, 1, SENDER, Some(false))?;
    check(&store, &db, first, false)?;
    grant(&mut db, first, "address", true)?;
    check(&store, &db, first, true)?;
    let new = incoming(&store, &db, 1, SENDER, "new", "")?;
    assert_eq!(known(&db, new)?.0 & LINK_MISMATCH, 0);
    check(&store, &db, new, true)?;
    let other = incoming(&store, &db, 1, "service@example.test", "other", "")?;
    let second = incoming(&store, &db, 2, SENDER, "second", "")?;
    check(&store, &db, other, false)?;
    check(&store, &db, second, false)?;
    grant(&mut db, first, "domain", true)?;
    grant(&mut db, first, "address", false)?;
    check(&store, &db, first, true)?;
    check(&store, &db, other, true)?;
    check(&store, &db, second, false)?;
    let later = incoming(&store, &db, 1, "info@example.test", "later", "")?;
    assert_eq!(known(&db, later)?.0 & LINK_MISMATCH, 0);
    check(&store, &db, later, true)?;
    let sub = incoming(&store, &db, 1, "post@sub.example.test", "sub", "")?;
    check(&store, &db, sub, false)?;
    grant(&mut db, first, "domain", false)?;
    for id in [first, new, other, later] {
        check(&store, &db, id, false)?;
    }
    Ok(())
}

#[test]
fn cached_mismatch_reopens_and_revocation_restores_the_original_check() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut db = store.db()?;
    store::set(&db, "mail_image_mode", &json!("always"))?;
    let id = incoming(&store, &db, 1, SENDER, "old", "")?;
    grant(&mut db, id, "address", true)?;
    db.execute(
        "UPDATE mail_screening SET flags=?,complete=2 WHERE message=?",
        params![LINK_MISMATCH, id],
    )?;
    drop(db);
    drop(store);
    let reopened = Store::open(dir.path())?;
    let mut db = reopened.db()?;
    check(&reopened, &db, id, true)?;
    let m = mime::details(&reopened, &db, id)?;
    assert_eq!(inspect_summary(&m)["flags"], LINK_MISMATCH);
    let report = inspect_links(&json!({"links":[web(id)]}))?;
    assert_eq!(report[0]["reasons"], json!(reasons(LINK_MISMATCH)));
    check(&reopened, &db, id, true)?;
    grant(&mut db, id, "address", false)?;
    // The downloader and the click handler can run before the next reading view.
    assert_eq!(images::content_policy(&db, id)?["auto_images"], false);
    assert_eq!(link(&db, &web(id), false)?["ask"], true);
    check(&reopened, &db, id, false)?;
    Ok(())
}

#[test]
fn spam_and_explicit_blocks_take_precedence_over_trust() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut db = store.db()?;
    let id = incoming(&store, &db, 1, SENDER, "blocked", "")?;
    grant(&mut db, id, "domain", true)?;
    let junk = incoming(&store, &db, 1, "service@example.test", "junk", "")?;
    store::action(&db, junk, "junk", &Value::Null)?;
    safe_senders::change(
        &mut db,
        &json!({"id":id,"kind":"address","scope":"blocked","enabled":true}),
    )?;
    for message in [id, junk] {
        let policy = images::content_policy(&db, message)?;
        assert_eq!(policy["links_blocked"], true);
        assert_eq!(policy["auto_images"], false);
        assert!(link(&db, &web(message), false).is_err());
    }
    Ok(())
}

#[test]
fn explicit_consent_allows_pictures_but_does_not_authorise_unsafe_clicks_or_forms() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let mut db = store.db()?;
    let id = incoming(&store, &db, 1, SENDER, "regular", "")?;
    grant(&mut db, id, "address", true)?;
    check(&store, &db, id, true)?;
    for url in [
        "javascript:alert(1)",
        "file:///tmp/test",
        "data:text/plain,x",
    ] {
        assert!(link(&db, &json!({"id":id,"url":url,"once":true}), false).is_err());
    }
    for (key, url, label, expected) in [
        (
            "downgrade",
            "http://click.example.test/offer",
            LABEL,
            LINK_DOWNGRADE,
        ),
        (
            "mail",
            "mailto:info@example.test",
            "post@example.test",
            LINK_MISMATCH,
        ),
    ] {
        let result = link(&db, &json!({"id":id,"url":url,"label":label}), false)?;
        assert_eq!(result["ask"], true);
        assert_eq!(result["reasons"], json!(reasons(expected)));
        let extra = format!("<a href='{url}'>{label}</a>");
        let other = incoming(&store, &db, 1, SENDER, key, &extra)?;
        let m = mime::details(&store, &db, other)?;
        assert_eq!(m["screening"]["flags"], expected);
        assert_eq!(m["auto_images"], true);
    }
    let password = incoming(&store, &db, 1, SENDER, "pw", "<input type='password'>")?;
    let m = mime::details(&store, &db, password)?;
    assert_eq!(m["screening"]["flags"], PASSWORD_FIELD);
    assert_eq!(m["screening"]["warn"], true);
    assert_eq!(m["auto_images"], true);
    db.execute(
        "INSERT INTO provider_auth_results(message,outcome,host) VALUES(?,'fail','mx.google.com')",
        [id],
    )?;
    let m = mime::details(&store, &db, id)?;
    assert_eq!(m["screening"]["provider_auth"], "fail");
    assert_eq!(m["auto_images"], false);
    Ok(())
}
