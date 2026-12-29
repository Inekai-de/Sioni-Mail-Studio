use crate::{
    attachment_guard::{self as guard, Verdict},
    mime, protection,
    security_providers::Scan,
    sender_identity, spam_similarity,
    store::{self, Store},
};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::{Cursor, Write};
use zip::{write::SimpleFileOptions, ZipWriter};

const MARKER: &[u8] = b"synthetic unit test sample";
fn fixture(bytes: &[u8], _: &str) -> Scan {
    if bytes == MARKER {
        Scan::Blocked
    } else {
        Scan::Checked
    }
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        guard::TEST_PROVIDER.with(|p| p.set(None));
    }
}
fn provider(f: fn(&[u8], &str) -> Scan) -> Reset {
    guard::TEST_PROVIDER.with(|p| p.set(Some(f)));
    Reset
}

fn archive(name: &str, data: &[u8]) -> Result<Vec<u8>> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer.start_file(name, SimpleFileOptions::default())?;
    writer.write_all(data)?;
    Ok(writer.finish()?.into_inner())
}
#[test]
fn scans_nested_attachments_and_reports_uninspectable_archives() -> Result<()> {
    let _provider = provider(fixture);
    let normal = archive("meeting.txt", b"Agenda")?;
    let nested = archive("inner.zip", &archive("sample.txt", MARKER)?)?;
    assert_eq!(guard::inspect("notes.zip", &normal), Verdict::Clear);
    assert_eq!(guard::inspect("nested.docx", &nested), Verdict::Blocked);
    let mut opaque = normal.clone();
    opaque[6] |= 1;
    let central = opaque.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    opaque[central + 8] |= 1;
    assert_eq!(guard::inspect("private.zip", &opaque), Verdict::Encrypted);
    assert_eq!(
        guard::inspect("damaged.zip", b"short file"),
        Verdict::Incomplete
    );
    let mut deep = normal;
    for _ in 0..4 {
        deep = archive("next.zip", &deep)?;
    }
    assert_eq!(guard::inspect("deep.zip", &deep), Verdict::Incomplete);
    let nested_mail=b"From: demo@example.test\r\nContent-Type: multipart/mixed; boundary=outer\r\n\r\n--outer\r\nContent-Type: message/rfc822\r\n\r\nFrom: sample@example.test\r\nContent-Type: application/pkcs7-mime; smime-type=enveloped-data\r\n\r\nsample\r\n--outer--\r\n";
    assert_eq!(mime::inspect_forward(nested_mail)?.0, Verdict::Encrypted);
    Ok(())
}

fn mailbox(db: &Connection, owner: i64) -> Result<i64> {
    db.execute("INSERT INTO accounts(id,name,email,imap_host,imap_security) VALUES(?1,'Test',?2,'imap.gmail.com','ssl')",params![owner,format!("mail{owner}@example.test")])?;
    store::folder(db, Some(owner), "Posteingang", "inbox", Some("INBOX"))
}
fn insert(db: &Connection, owner: i64, folder: i64, sender: &str, body: &str) -> Result<i64> {
    db.execute("INSERT INTO messages(account_id,folder_id,sender,sender_name,subject,body_text,body_state,unread,source_key) VALUES(?,?,?,'Schulbüro','Termin für die Anmeldung',?,'full',1,lower(hex(randomblob(16))))",params![owner,folder,sender,body])?;
    Ok(db.last_insert_rowid())
}

#[test]
fn failed_file_scan_is_distinct_from_detection_and_a_positive_remains_blocked() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let store = Store::open(temp.path())?;
    let db = store.db()?;
    let folder = mailbox(&db, 1)?;
    let id = insert(&db, 1, folder, "friend@example.test", "")?;
    let _provider = provider(|_, _| Scan::Unavailable);
    assert_eq!(
        guard::for_action(&db, id, "note.txt", b"an example")?,
        Verdict::Unavailable
    );
    let _checked = provider(fixture);
    assert_eq!(
        guard::for_action(&db, id, "note.txt", b"an example")?,
        Verdict::Clear
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM mail_file_notices WHERE message=?",
            [id],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    assert!(guard::for_action(&db, id, "note.txt", MARKER)
        .unwrap_err()
        .is::<guard::Blocked>());
    store::set(&db, "guard_attachments", &json!(false))?;
    assert!(guard::for_action(&db, id, "note.txt", b"later")
        .unwrap_err()
        .is::<guard::Blocked>());
    Ok(())
}

#[test]
fn authentication_is_bound_to_the_receiving_account_and_its_first_transfer() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let p = Store::open(temp.path())?;
    let db = p.db()?;
    let folder = mailbox(&db, 1)?;
    let trace="Authentication-Results: mx.google.com; dmarc=fail header.from=other.test\r\nReceived: from edge.example.test by mx.google.com with ESMTPS; Sat, 21 Nov 2026 10:00:00 +0000\r\n";
    let inspect = |trace: &str, live: bool| -> Result<(i64, String)> {
        let raw =
            format!("From: Schulbüro <office@other.test>\r\n{trace}Subject: Test\r\n\r\ntest");
        let id = insert(&db, 1, folder, "office@other.test", "test")?;
        if live {
            protection::register_header(&db, id, &mime::headers(raw.as_bytes())?, 0)?;
        }
        sender_identity::identity(&db, id, "Schulbüro", "office@other.test")
    };
    db.execute("INSERT INTO contacts(name,email,contact_details) VALUES('Schulbüro','büro@school.test','{}')",[])?;
    let (flags, auth) = inspect(trace, true)?;
    assert_eq!(auth, "fail");
    assert_ne!(flags & sender_identity::DOMAIN_FAIL, 0);
    assert_ne!(flags & sender_identity::NAME_CHANGE, 0);
    assert_eq!(inspect(trace, false)?.1, "");
    assert_eq!(inspect("Received: from edge.example.test by mx.google.com with ESMTPS;\r\nAuthentication-Results: mx.google.com; dmarc=pass header.from=other.test\r\n",true)?.1,"");
    assert_eq!(
        inspect(
            &format!(
                "Received: from remote.example.test by mail.other.test with ESMTPS;\r\n{trace}"
            ),
            true
        )?
        .1,
        ""
    );
    assert_eq!(inspect(&format!("{trace}Authentication-Results: mx.google.com; dmarc=pass header.from=other.test\r\n"),true)?.1,"");
    assert_eq!(
        inspect(
            &trace.replace("header.from=other.test", "header.from=unrelated.test"),
            true
        )?
        .1,
        ""
    );
    assert_eq!(
        inspect(&trace.replace("dmarc=fail", "dmarc=pass"), true)?.1,
        "pass"
    );
    db.execute(
        "UPDATE contacts SET contact_details=?",
        [json!({"work_email":"office@other.test"}).to_string()],
    )?;
    assert_eq!(inspect(trace, true)?.0 & sender_identity::NAME_CHANGE, 0);
    db.execute("UPDATE accounts SET imap_security='none' WHERE id=1", [])?;
    assert_eq!(inspect(trace, true)?.1, "");
    Ok(())
}

#[test]
fn similar_messages_across_mailboxes_are_reviewed_before_moving() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let p = Store::open(temp.path())?;
    let mut db = p.db()?;
    let one = mailbox(&db, 1)?;
    let two = mailbox(&db, 2)?;
    let body="one two three four five six seven eight nine ten eleven twelve thirteen fourteen fifteen sixteen seventeen eighteen nineteen twenty https://domain.example.test/notice";
    let a = insert(&db, 1, one, "one@example.test", body)?;
    let b = insert(&db, 2, two, "two@example.test", body)?;
    let c = insert(&db, 2, two, "three@example.test", body)?;
    let clean = insert(
        &db,
        2,
        two,
        "four@example.test",
        "A genuinely different message.",
    )?;
    let already = insert(&db, 1, one, "five@example.test", body)?;
    db.execute(
        "INSERT INTO mail_screening(message,reviewed) VALUES(?,-1)",
        [already],
    )?;
    let before = spam_similarity::page(&db, &[a], &Value::Null)?;
    let found: Vec<i64> = before["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_i64().unwrap())
        .collect();
    assert_eq!(found, vec![b, c]);
    let message = store::message(&db, c)?;
    spam_similarity::train(&db, a, true)?;
    assert!(!spam_similarity::recurring(&db, c, &message)?);
    spam_similarity::apply(&mut db, &[b, clean], &json!({"anchors":[a]}))?;
    assert_ne!(store::message(&db, b)?["folder_id"], two);
    assert_eq!(store::message(&db, c)?["folder_id"], two);
    assert_eq!(store::message(&db, clean)?["folder_id"], two);
    assert!(spam_similarity::recurring(&db, c, &message)?);
    spam_similarity::train(&db, a, false)?;
    assert!(!spam_similarity::recurring(&db, c, &message)?);
    Ok(())
}
