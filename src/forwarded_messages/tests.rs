use super::*;
use crate::security_providers::Scan;
use tempfile::tempdir;

fn school(subject: &str, number: usize) -> Vec<u8> {
    format!("From: Office <school@example.test>\r\nTo: family@example.test\r\nBcc: hidden@example.test,\r\n second-hidden@example.test\r\nDelivered-To: internal@example.test\r\nReceived: via internal-server\r\nX-Sioni-Note: private-note\r\nSubject: {subject}\r\nMessage-ID: <letter{number}@example.test>\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=letter\r\n\r\n--letter\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nLetter {number}\r\n--letter\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=plan.pdf\r\nContent-Transfer-Encoding: base64\r\n\r\nU2Nob29sIHBsYW4=\r\n--letter--\r\n").into_bytes()
}

#[test]
fn durable_draft_keeps_distinct_eml_files_with_all_parts_and_empty_recipients() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db, "guard_attachments", &json!(false))?;
    for id in [1, 2] {
        db.execute(
            "INSERT INTO accounts(id,name,email,enabled) VALUES(?,?,?,1)",
            params![id, format!("Box {id}"), format!("mail{id}@example.test")],
        )?;
    }
    store::set(&db, "default_sender", &json!(2))?;
    let mut ids = vec![];
    for (number, account) in [(1, 1), (2, 2)] {
        let inbox = store::folder(&db, Some(account), "Posteingang", "inbox", None)?;
        ids.push(mime::store_raw(
            &store,
            &db,
            &school("Elternbrief", number),
            inbox,
            Some(account),
            None,
            None,
        )?);
    }
    db.execute(
        "UPDATE messages SET unread=1,starred=1,category='private category'",
        [],
    )?;
    let both = prepare(&store, &db, &json!({"ids":[ids[0],ids[1],ids[0]]}))?;
    assert_eq!(both["count"], 2);
    assert_eq!(both["account_id"], 2);
    let single = prepare(&store, &db, &json!({"ids":[ids[0]]}))?;
    assert_eq!(single["account_id"], 1);
    assert_eq!(
        store::message(&db, single["draft"].as_i64().unwrap())?["subject"],
        "WG: Elternbrief"
    );
    let draft = both["draft"].as_i64().unwrap();
    assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE unread=1 AND starred=1 AND category='private category'",[],|r|r.get::<_,usize>(0))?,2);
    db.execute(
        "DELETE FROM messages WHERE id IN(?1,?2)",
        params![ids[0], ids[1]],
    )?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM scheduled_mail", [], |r| r
            .get::<_, usize>(0))?,
        0
    );
    drop(db);
    drop(store);
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    let mail = store::message(&db, draft)?;
    assert_eq!(mail["subject"], "Weitergeleitete Nachrichten (2)");
    for field in ["recipient", "cc", "bcc"] {
        assert_eq!(mail[field], "");
    }
    let wire = mime::bytes(&store, &mail)?;
    use mailparse::MailHeaderMap;
    assert!(mailparse::parse_headers(&wire)?
        .0
        .get_first_header("To")
        .is_none());
    let files = store::rows(
        &db,
        "SELECT id,filename FROM attachments WHERE message_id=? ORDER BY id",
        [draft],
    )?;
    assert_eq!(files[0]["filename"], "Elternbrief.eml");
    assert_eq!(files[1]["filename"], "Elternbrief (2).eml");
    let form = json!({"to":"recipient@example.test","subject":"School","mail_format":"plain","text":"Here are both letters.","files":files});
    let outgoing = compose::build(&store, &db, &form, &store::account(&db, 2)?, false)?
        .0
        .formatted();
    let outer = mailparse::parse_mail(&outgoing)?;
    assert_eq!(outer.subparts.len(), 3);
    for (index, part) in outer.subparts[1..].iter().enumerate() {
        let bytes = part.get_body_raw()?;
        assert_eq!(bytes, shareable(&school("Elternbrief", index + 1)).unwrap());
        let content = String::from_utf8_lossy(&bytes);
        for key in ["hidden@", "internal", "private-note", "private category"] {
            assert!(!content.contains(key));
        }
        let inner = mailparse::parse_mail(&bytes)?;
        assert_eq!(inner.subparts[1].get_body_raw()?, b"School plan");
    }
    Ok(())
}

#[test]
fn partial_selection_creates_nothing_until_the_user_chooses_available_mail() -> Result<()> {
    let dir = tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db, "guard_attachments", &json!(false))?;
    db.execute(
        "INSERT INTO accounts(id,email,enabled) VALUES(1,'box@example.test',1)",
        [],
    )?;
    let folder = store::folder(&db, Some(1), "Inbox", "inbox", None)?;
    let good = mime::store_raw(&store, &db, &school("Good", 1), folder, Some(1), None, None)?;
    let blocked = mime::store_raw(
        &store,
        &db,
        &school("Blocked", 2),
        folder,
        Some(1),
        None,
        None,
    )?;
    attachment_guard::record(&db, blocked, "plan.pdf", Verdict::Blocked)?;
    let pending=db.query_row("INSERT INTO messages(account_id,folder_id,source_key,uid,body_state) VALUES(1,?,'onserver','22','headers') RETURNING id",[folder],|r|r.get::<_,i64>(0))?;
    let plan = prepare(
        &store,
        &db,
        &json!({"ids":[good,blocked,pending,999],"reviewed":{blocked.to_string():"anything"}}),
    )?;
    assert_eq!(plan["eligible"], json!([good]));
    let reasons: Vec<_> = plan["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["reason"].as_str().unwrap())
        .collect();
    assert_eq!(reasons, ["blocked", "fetch", "missing"]);
    assert_eq!(db.query_row("SELECT count(*) FROM messages m JOIN folders f ON m.folder_id=f.id WHERE f.kind='drafts'",[],|r|r.get::<_,usize>(0))?,0);
    assert!(prepare(&store, &db, &json!({"ids":[good]}))?["draft"].is_i64());
    assert_eq!(prepare(&store, &db, &json!({"ids":vec![good;1025]}))?["count"],1);
    Ok(())
}

#[test]
fn review_belongs_to_the_exact_content_and_cannot_override_a_block() -> Result<()> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            attachment_guard::TEST_PROVIDER.with(|v| v.set(None));
        }
    }
    let _reset = Reset;
    let dir = tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    let folder = store::folder(&db, None, "Inbox", "inbox", None)?;
    let id = mime::store_raw(&store, &db, &school("Test", 1), folder, None, None, None)?;
    attachment_guard::TEST_PROVIDER.with(|v| v.set(Some(|_, _| Scan::Unavailable)));
    let plan = prepare(&store, &db, &json!({"ids":[id]}))?;
    assert_eq!(plan["issues"][0]["reason"], "review");
    let args = json!({"ids":[id],"reviewed":{id.to_string():plan["issues"][0]["token"]}});
    let allowed = prepare(&store, &db, &args)?;
    assert!(allowed["draft"].is_i64(), "{allowed}");
    let other = mime::store_raw(&store, &db, &school("Test", 2), folder, None, None, None)?;
    db.execute(
        "UPDATE messages SET raw_path=(SELECT raw_path FROM messages WHERE id=?1) WHERE id=?2",
        params![other, id],
    )?;
    assert_eq!(
        prepare(&store, &db, &args)?["issues"][0]["reason"],
        "review"
    );
    attachment_guard::TEST_PROVIDER.with(|v| v.set(Some(|_, _| Scan::Blocked)));
    assert_eq!(
        prepare(&store, &db, &args)?["issues"][0]["reason"],
        "blocked"
    );
    store::set(&db, "guard_attachments", &json!(false))?;
    assert_eq!(
        prepare(&store, &db, &args)?["issues"][0]["reason"],
        "blocked"
    );
    Ok(())
}

#[test]
fn long_unicode_names_and_noncanonical_mail_survive_resaving() -> Result<()> {
    let mut names = Names::default();
    let long = "🟡".repeat(150);
    let name = names.assign(&long);
    assert!(name.len() < 240 && name.ends_with(".eml"));
    assert_ne!(name, names.assign(&long));
    assert_eq!(names.assign("CON"), "_CON.eml");
    let long_ascii = names.assign(&"z".repeat(220));
    assert_eq!(mime::clean_name(&long_ascii), long_ascii);
    let dir = tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db, "guard_attachments", &json!(false))?;
    store::set(&db, "compose_format", &json!("plain"))?;
    let folder = store::folder(&db, None, "Inbox", "inbox", None)?;
    let raw="Subject: Grüße aus Québec\nFrom: a@example.test\nBcc: private@example.test\nContent-Type: text/plain; charset=utf-8\n\nSchöne Grüße!\n".as_bytes();
    let id = mime::store_raw(&store, &db, raw, folder, None, None, None)?;
    let result = prepare(&store, &db, &json!({"ids":[id]}))?;
    let draft = result["draft"].as_i64().unwrap();
    let item: i64 = db.query_row(
        "SELECT id FROM attachments WHERE message_id=?",
        [draft],
        |r| r.get(0),
    )?;
    let (name, path) = mime::attach_path(&store, &db, item)?;
    assert_eq!(name, "Grüße aus Québec.eml");
    assert_eq!(std::fs::read(path)?, shareable(raw).unwrap());
    let saved = compose::deliver(
        &store,
        &json!({"draft_id":draft,"mail_format":"plain","subject":"Gruß","files":[{"id":item}]}),
        true,
    )?;
    let next = saved["file_refs"][0]["id"].as_i64().unwrap();
    assert_eq!(
        std::fs::read(mime::attach_path(&store, &db, next)?.1)?,
        shareable(raw).unwrap()
    );
    Ok(())
}

#[test]
fn large_originals_survive_as_complete_draft() -> Result<()> {
    use std::io::Write;
    let dir = tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    store::set(&db, "guard_attachments", &json!(false))?;
    let folder = store::folder(&db, None, "Inbox", "inbox", None)?;
    let mut file = std::fs::File::create(dir.path().join("raw/large.eml"))?;
    file.write_all(b"From: sender@example.test\r\nSubject: Large\r\n\r\n")?;
    file.set_len((21 * 1024 * 1024 + 4096) as u64)?;
    let mut ids = Vec::new();
    for key in ["a", "b"] {
        ids.push(db.query_row(
            "INSERT INTO messages(folder_id,subject,source_key,body_state,raw_path)
            VALUES(?1,?2,?2,'full','raw/large.eml') RETURNING id",
            params![folder, key],
            |r| r.get::<_, i64>(0),
        )?);
    }
    let saved = prepare(&store, &db, &json!({"ids":ids}))?;
    assert_eq!(saved["count"],2);
    assert_eq!(db.query_row("SELECT count(*) FROM messages m JOIN folders f ON m.folder_id=f.id WHERE f.kind='drafts'",[],|r|r.get::<_,usize>(0))?,1);
    Ok(())
}
