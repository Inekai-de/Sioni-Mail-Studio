use crate::{
    conversations, dav, mime, outbox, service,
    store::{self, n, s, Store},
};
use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

fn exec(profile: &Store, cmd: &str, args: Value) -> Result<Value> {
    service::run(profile, cmd, &args, &AtomicBool::new(false), &|_| {})
}
#[test]
fn conversations_join_late_references_and_never_group_a_subject_or_cross_accounts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = Store::open(dir.path())?;
    let db = profile.db()?;
    for owner in [1, 2] {
        db.execute(
            "INSERT INTO accounts(id,email) VALUES(?,?)",
            params![owner, format!("post{owner}@example.test")],
        )?;
    }
    let raw = |owner: i64, uid: &str, refs: &str, folder: &str| -> Result<i64> {
        let fid = store::folder(&db, Some(owner), folder, folder, None)?;
        let bytes=format!("From: mail@example.test\r\nMessage-ID: <{uid}@test>\r\nReferences: {refs}\r\nSubject: Rechnung\r\n\r\nHallo");
        mime::store_raw(
            &profile,
            &db,
            bytes.as_bytes(),
            fid,
            Some(owner),
            None,
            None,
        )
    };
    let reply = raw(1, "first", "<root@test>", "inbox")?;
    raw(1, "second", "<other@test>", "inbox")?;
    let single = raw(1, "solo", "", "inbox")?;
    raw(2, "first", "<root@test>", "inbox")?;
    raw(1, "other", "<root@test>", "sent")?;
    let grouped = exec(
        &profile,
        "list",
        json!({"kind":"inbox","account":1,"threads":true}),
    )?;
    assert_eq!(grouped.as_array().unwrap().len(), 2);
    assert!(grouped
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["thread_count"] == 2));
    let members = exec(&profile, "conversation", json!({"id":reply}))?;
    assert_eq!(members.as_array().unwrap().len(), 3);
    assert!(!members
        .as_array()
        .unwrap()
        .iter()
        .any(|r| r["id"] == single));
    db.execute("DELETE FROM thread_members WHERE message_id=?", [reply])?;
    assert_eq!(conversations::backfill(&profile, &db)?, 1);
    assert_eq!(
        exec(&profile, "conversation", json!({"id":reply}))?
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let due = chrono::Utc::now().timestamp() + 500;
    exec(
        &profile,
        "action",
        json!({"ids":[reply],"op":"snooze","value":due}),
    )?;
    assert_eq!(
        exec(&profile, "list", json!({"kind":"inbox","account":1}))?
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        exec(&profile, "list", json!({"kind":"snoozed","account":1}))?[0]["id"],
        reply
    );
    exec(
        &profile,
        "action",
        json!({"ids":[single],"op":"pin","value":true}),
    )?;
    db.execute(
        "UPDATE mail_attention SET wake=unixepoch()-1 WHERE message_id=?",
        [reply],
    )?;
    let visible = exec(&profile, "list", json!({"kind":"inbox","account":1}))?;
    assert_eq!(visible.as_array().unwrap().len(), 3);
    assert_eq!(visible[0]["id"], single);
    Ok(())
}
#[test]
fn outbox_restarts_claims_once_preserves_bcc_and_never_retries_uncertain_delivery() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = Store::open(dir.path())?;
    let db = profile.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,name) VALUES(1,'sender@example.test','Sender')",
        [],
    )?;
    let asset = dir.path().join("probe.txt");
    std::fs::write(&asset, "Original")?;
    let due = chrono::Utc::now().timestamp() + 3600;
    let form = json!({"account_id":1,"subject":"Versand","to":"a@example.test","bcc":"blind@example.test","text":"Beispiel","importance":"high","request_receipt":true,"files":[{"path":asset}],"token":uuid::Uuid::new_v4().to_string(),"due":due});
    let id = n(&exec(&profile, "queueSend", form.clone())?, "id");
    assert_eq!(n(&exec(&profile, "queueSend", form.clone())?, "id"), id);
    std::fs::remove_file(&asset)?;
    let queued = exec(&profile, "list", json!({"kind":"outbox"}))?;
    assert_eq!(queued[0]["id"], id);
    assert!(exec(&profile, "list", json!({"kind":"drafts"}))?
        .as_array()
        .unwrap()
        .is_empty());
    let m = store::message(&db, id)?;
    let bytes = mime::bytes(&profile, &m)?;
    let raw = std::str::from_utf8(&bytes)?;
    assert!(
        raw.contains("Original")
            && raw.contains("Disposition-Notification-To:")
            && raw.contains("Importance: high")
    );
    assert!(!raw.to_lowercase().contains("blind@example.test"));
    assert_eq!(s(&m["extra"], "bcc"), "blind@example.test");
    assert!(db
        .query_row(
            "SELECT envelope FROM scheduled_mail WHERE message_id=?",
            [id],
            |r| r.get::<_, String>(0)
        )?
        .contains("blind@example.test"));
    assert!(outbox::claim(&db, due - 1)?.is_none());
    assert_eq!(outbox::claim(&db, due)?, Some(id));
    assert!(outbox::claim(&db, due)?.is_none());
    assert!(outbox::change(&db, id, "cancel", 0).is_err());
    let reopened = Store::open(dir.path())?;
    assert_eq!(
        exec(&reopened, "list", json!({"kind":"outbox"}))?[0]["send_state"],
        "uncertain"
    );
    assert!(outbox::claim(&db, due + 3600)?.is_none());
    outbox::change(&db, id, "cancel", 0)?;
    assert_eq!(
        exec(&reopened, "list", json!({"kind":"drafts"}))?[0]["id"],
        id
    );
    std::fs::write(&asset, "Original")?;
    let mut second = form.clone();
    second["token"] = uuid::Uuid::new_v4().to_string().into();
    second["draft_id"] = id.into();
    let sent = n(&exec(&reopened, "queueSend", second)?, "id");
    assert_eq!(outbox::claim(&db, due)?, Some(sent));
    outbox::accepted(&db, sent, 1)?;
    assert_eq!(
        exec(&reopened, "list", json!({"kind":"sent"}))?[0]["id"],
        sent
    );
    assert!(outbox::claim(&db, due + 1)?.is_none());
    Ok(())
}
#[test]
fn mailing_lists_and_attachment_browser_use_the_profile_and_account_scope() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = Store::open(d.path())?;
    let db = p.db()?;
    let l = exec(
        &p,
        "saveContactList",
        json!({"data":{"name":"Team","members":["A@example.test","a@example.test","B <b@example.test>"]}}),
    )?;
    assert_eq!(
        exec(&p, "contactLists", json!({}))?[0]["members"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(exec(
        &p,
        "saveContactList",
        json!({"data":{"id":l,"name":"Team","members":["abc"]}})
    )
    .is_err());
    let folder = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let data=b"From: peter@example.test\r\nSubject: Material\r\nContent-Type: multipart/mixed; boundary=s\r\n\r\n--s\r\nContent-Type: text/plain\r\n\r\nHallo\r\n--s\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=Entwurf.pdf\r\n\r\nbeispiel\r\n--s--\r\n";
    let mid = mime::store_raw(&p, &db, data, folder, None, None, None)?;
    let files = exec(&p, "attachmentList", json!({"query":"entwurf"}))?;
    assert_eq!(files[0]["message_id"], mid);
    assert!(exec(&p, "attachmentList", json!({"account":2}))?
        .as_array()
        .unwrap()
        .is_empty());
    exec(&p, "action", json!({"ids":[mid],"op":"trash"}))?;
    assert!(exec(&p, "attachmentList", json!({}))?
        .as_array()
        .unwrap()
        .is_empty());
    Ok(())
}

#[test]
fn dav_round_trip_compares_etags_isolates_sources_and_preserves_remote_fields() -> Result<()> {
    use std::{
        collections::HashMap,
        io::{BufRead, BufReader, Read, Write},
        net::{TcpListener, TcpStream},
        sync::{atomic::Ordering, Arc, Mutex},
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    let end = Arc::new(AtomicBool::new(false));
    let stop = end.clone();
    let remote = Arc::new(Mutex::new(HashMap::<String, (usize, String)>::new()));
    let objects = remote.clone();
    let contact="BEGIN:VCARD\r\nVERSION:3.0\r\nUID:c-one\r\nFN:Original\r\nEMAIL:user@example.test\r\nX-EXTRA:bewahren\r\nEND:VCARD\r\n";
    objects
        .lock()
        .unwrap()
        .insert("/book/a.vcf".into(), (1, contact.into()));
    let thread = std::thread::spawn(move || -> Result<()> {
        for conn in listener.incoming() {
            let mut sock = conn?;
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let mut br = BufReader::new(sock.try_clone()?);
            let mut line = String::new();
            br.read_line(&mut line)?;
            let parts: Vec<_> = line.split_whitespace().collect();
            let (method, path) = (parts[0], parts[1]);
            let mut headers = HashMap::new();
            loop {
                let mut h = String::new();
                br.read_line(&mut h)?;
                if h.trim().is_empty() {
                    break;
                }
                if let Some((k, v)) = h.split_once(':') {
                    headers.insert(k.to_lowercase(), v.trim().to_owned());
                }
            }
            let len = headers
                .get("content-length")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            let mut body = vec![0; len];
            br.read_exact(&mut body)?;
            let mut objs = objects.lock().unwrap();
            let mut tag = String::new();
            let (status, out) = match method {
                "PROPFIND" => {
                    let (namespace, resource_type) = if path == "/calendar/" {
                        ("urn:ietf:params:xml:ns:caldav", "calendar")
                    } else {
                        ("urn:ietf:params:xml:ns:carddav", "addressbook")
                    };
                    let mut xml = format!(
                        r#"<D:multistatus xmlns:D="DAV:" xmlns:C="{namespace}"><D:response><D:href>{path}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/><C:{resource_type}/></D:resourcetype></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"#
                    );
                    for (p, (v, _)) in objs.iter().filter(|(p, _)| p.starts_with(path)) {
                        xml.push_str(&format!("<D:response><D:href>{p}</D:href><D:propstat><D:prop><D:getetag>&quot;{v}&quot;</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"));
                    }
                    (207, xml + "</D:multistatus>")
                }
                "GET" => {
                    if let Some((v, b)) = objs.get(path) {
                        tag = format!("ETag: \"{v}\"\r\n");
                        (200, b.clone())
                    } else {
                        (404, String::new())
                    }
                }
                "PUT" | "DELETE" => {
                    let old = objs.get(path).map(|(v, _)| *v);
                    let match_ok = match old {
                        None => headers.get("if-none-match").is_some_and(|v| v == "*"),
                        Some(v) => headers.get("if-match") == Some(&format!("\"{v}\"")),
                    };
                    if !match_ok {
                        (412, String::new())
                    } else if method == "DELETE" {
                        objs.remove(path);
                        (204, String::new())
                    } else {
                        let v = old.unwrap_or(0) + 1;
                        objs.insert(path.into(), (v, String::from_utf8(body)?));
                        tag = format!("ETag: \"{v}\"\r\n");
                        (201, String::new())
                    }
                }
                _ => (405, String::new()),
            };
            write!(sock,"HTTP/1.1 {status} Response\r\nConnection: close\r\n{tag}Content-Length: {}\r\n\r\n{out}",out.len())?;
        }
        Ok(())
    });
    let run = (|| -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = Store::open(dir.path())?;
        let src = dav::save_source(
            &p,
            &json!({"kind":"contacts","name":"Büro","url":format!("http://{address}/book/")}),
        )?;
        exec(
            &p,
            "saveItem",
            json!({"table":"contacts","data":{"name":"Lokaler Kontakt","email":"user@example.test"}}),
        )?;
        let result = dav::sync(&p, src, &AtomicBool::new(false), &|_| {})?;
        assert_eq!(result["count"], 1);
        let list = exec(&p, "organizer", json!({"table":"contacts"}))?;
        assert_eq!(list.as_array().unwrap().len(), 2);
        let mut card = list
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["dav_source"] == src)
            .unwrap()
            .clone();
        card["name"] = "Verändert".into();
        let id = dav::save_item(&p, "contacts", &card)?;
        assert!(remote.lock().unwrap()["/book/a.vcf"]
            .1
            .contains("X-EXTRA:bewahren"));
        let current = exec(&p, "organizer", json!({"table":"contacts"}))?;
        let mut new = current
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == id)
            .unwrap()
            .clone();
        remote.lock().unwrap().insert(
            "/book/a.vcf".into(),
            (5, contact.replace("Original", "Anderes Gerät")),
        );
        new["name"] = "Veraltet".into();
        assert!(dav::save_item(&p, "contacts", &new).is_err());
        assert!(remote.lock().unwrap()["/book/a.vcf"]
            .1
            .contains("Anderes Gerät"));
        dav::sync(&p, src, &AtomicBool::new(false), &|_| {})?;
        let extra = dav::save_item(
            &p,
            "contacts",
            &json!({"dav_source":src,"resource_token":uuid::Uuid::new_v4().to_string(),"name":"Neu","email":"neu@example.test"}),
        )?;
        let list = exec(&p, "organizer", json!({"table":"contacts"}))?;
        let created = list
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["id"] == extra)
            .unwrap();
        dav::delete_item(&p, "contacts", extra, s(created, "dav_etag"))?;
        assert_eq!(remote.lock().unwrap().len(), 1);
        dav::disconnect(&p, src)?;
        let left = exec(&p, "organizer", json!({"table":"contacts"}))?;
        assert_eq!(left.as_array().unwrap().len(), 1);
        assert_eq!(left[0]["name"], "Lokaler Kontakt");
        let calendar = dav::save_source(
            &p,
            &json!({"kind":"events","name":"Team","url":format!("http://{address}/calendar/")}),
        )?;
        let token = uuid::Uuid::new_v4().to_string();
        let event = json!({"dav_source":calendar,"resource_token":token,"title":"Planung","start":"2026-11-17T09:00","end":"2026-11-17T10:00","recurrence":"FREQ=WEEKLY;COUNT=4"});
        let event_id = dav::save_item(&p, "events", &event)?;
        let href = format!("/calendar/{token}.ics");
        {
            let mut all = remote.lock().unwrap();
            let (tag, body) = all.get_mut(&href).unwrap();
            assert!(body.contains("RRULE:FREQ=WEEKLY;COUNT=4"));
            assert!(body.contains("DTSTART:20261117T090000"));
            *tag += 1;
            *body = body.replace(
                "SUMMARY:Planung",
                "SUMMARY:Planung im Team\r\nX-TEAM:behalten",
            );
        }
        dav::sync(&p, calendar, &AtomicBool::new(false), &|_| {})?;
        let events = exec(&p, "organizer", json!({"table":"events"}))?;
        let mut meeting = events[0].clone();
        assert_eq!(meeting["id"], event_id);
        assert_eq!(meeting["title"], "Planung im Team");
        meeting["location"] = "Büro".into();
        dav::save_item(&p, "events", &meeting)?;
        assert!(remote.lock().unwrap()[&href].1.contains("X-TEAM:behalten"));
        assert!(dav::delete_item(&p, "events", event_id, s(&meeting, "dav_etag")).is_err());
        let events = exec(&p, "organizer", json!({"table":"events"}))?;
        dav::delete_item(&p, "events", event_id, s(&events[0], "dav_etag"))?;
        assert!(!remote.lock().unwrap().contains_key(&href));
        Ok(())
    })();
    end.store(true, Ordering::Relaxed);
    let _ = TcpStream::connect(address);
    thread.join().unwrap()?;
    run
}

#[test]
fn pop3_deduplicates_by_uidl_preserves_server_messages_and_applies_spam_to_headers() -> Result<()> {
    use std::io::{BufReader, Cursor, Read, Write};
    struct Wire {
        answers: Cursor<Vec<u8>>,
        commands: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    }
    impl Read for Wire {
        fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
            self.answers.read(out)
        }
    }
    impl Write for Wire {
        fn write(&mut self, v: &[u8]) -> std::io::Result<usize> {
            self.commands.lock().unwrap().extend_from_slice(v);
            Ok(v.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let d = tempfile::tempdir()?;
    let p = Store::open(d.path())?;
    let db = p.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,protocol) VALUES(1,'m@example.test','pop3')",
        [],
    )?;
    crate::rules::sender_rule(&db, 1, "block@example.test", Some(true))?;
    let a = store::account(&db, 1)?;
    let cancel = AtomicBool::new(false);
    let run = |lines: &str| -> Result<(Value, String)> {
        let commands = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let client = crate::pop3::Session(BufReader::new(Wire {
            answers: Cursor::new(lines.replace('\n', "\r\n").into_bytes()),
            commands: commands.clone(),
        }));
        let r = crate::pop3::sync_session(&p, &a, client, &cancel, &|_| {})?;
        let sent = String::from_utf8(commands.lock().unwrap().clone())?;
        Ok((r, sent))
    };
    let listing = "+OK\n1 ABC\n.\n+OK\n1 30000000\n.\n";
    let (r,commands)=run(&(listing.to_owned()+"+OK\nFrom: block@example.test\nSubject: Sonderpreis\nMessage-ID: <pop@test>\n\n.\n+OK\n"))?;
    assert_eq!(r["imported"], 1);
    assert!(commands.contains("TOP 1 0"));
    assert!(!commands.contains("RETR") && !commands.contains("DELE"));
    let spam = exec(&p, "list", json!({"kind":"junk"}))?;
    let id = n(&spam[0], "id");
    assert!(id > 0);
    assert_eq!(spam[0]["body_state"], "headers");
    store::action(&db, id, "trash", &Value::Null)?;
    store::action(&db, id, "purge", &Value::Null)?;
    let (r, commands) = run(&(listing.to_owned() + "+OK\n"))?;
    assert_eq!(r["imported"], 0);
    assert!(!commands.contains("TOP") && !commands.contains("DELE"));
    let inbox = store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    crate::mime::import_raw(&p,&db,b"From: x@example.test\r\nMessage-ID: <imported@example.test>\r\nSubject: Import\r\n\r\nText",inbox,None,&crate::mime::ImportMetadata{publish:None,policy:crate::mime::DuplicatePolicy::Skip,flags:(None,None),opened_at:None, read_by_selection:false,favorite:None,date:None,category:None})?;
    let imported=db.query_row("SELECT id FROM messages WHERE message_id='<imported@example.test>'",[],|r|r.get::<_,i64>(0))?;
    let (result,sent)=run("+OK\n1 STORED\n.\n+OK\n1 30000000\n.\n+OK\nFrom: x@example.test\nMessage-ID: <imported@example.test>\nSubject: Import\n\n.\n+OK\n")?;
    assert_eq!(result["imported"],0);assert!(!sent.contains("DELE"));
    assert_eq!(db.query_row("SELECT message_id FROM pop_downloads WHERE uidl='STORED'",[],|r|r.get::<_,i64>(0))?,imported);
    let owner = exec(&p, "folder", json!({"account_id":1,"name":"POP-Ordner"}))?;
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM folder_jobs WHERE folder_id=?",
            [owner.as_i64().unwrap()],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    Ok(())
}

#[test]
fn meeting_requests_and_responses_use_explicit_sender_and_do_not_leak_bcc() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = Store::open(d.path())?;
    let db = p.db()?;
    db.execute(
        "INSERT INTO accounts(id,email,name) VALUES(1,'office@example.test','Büro')",
        [],
    )?;
    let event = n(
        &json!({"id":exec(&p,"saveItem",json!({"table":"events","data":{"title":"Abstimmung","start":"2026-12-12T10:00","end":"2026-12-12T10:30","location":"Studio"}}))?}),
        "id",
    );
    let acct = store::account(&db, 1)?;
    let form = json!({"account_id":1,"to":"team@example.test","bcc":"secret@example.test","calendar":{"method":"REQUEST","event":event}});
    let (_, ics) = crate::invitations::build(&p, &db, &form, &acct)?.unwrap();
    assert!(
        ics.contains("METHOD:REQUEST")
            && ics.contains("DTSTART:20261212T100000")
            && ics.contains("ATTENDEE;ROLE=REQ-PARTICIPANT;RSVP=TRUE:mailto:team@example.test")
            && !ics.contains("secret@example.test")
    );
    let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
    let raw=format!("From: chef@example.test\r\nTo: office@example.test\r\nSubject: Besprechung\r\nContent-Type: text/calendar; method=REQUEST\r\n\r\n{}",ics.replace("office@example.test","chef@example.test").replace("team@example.test","office@example.test"));
    let mid = mime::store_raw(&p, &db, raw.as_bytes(), inbox, Some(1), None, None)?;
    let m = store::message(&db, mid)?;
    let file = n(&m["attachments"][0], "id");
    assert_eq!(
        crate::invitations::preview(&p, &db, file)?["organizer"],
        "chef@example.test"
    );
    let reply = json!({"to":"chef@example.test","calendar":{"method":"REPLY","attachment":file,"status":"ACCEPTED"}});
    let (_, confirmation) = crate::invitations::build(&p, &db, &reply, &acct)?.unwrap();
    assert!(
        confirmation.contains("PARTSTAT=ACCEPTED:mailto:office@example.test")
            && confirmation.contains("METHOD:REPLY")
    );
    assert!(
        crate::invitations::build(&p, &db, &reply, &json!({"email":"someone@example.test"}))
            .is_err()
    );
    Ok(())
}

#[test]
fn reply_watch_only_completes_for_referenced_mail_from_a_recipient_in_that_postbox() -> Result<()> {
    let d = tempfile::tempdir()?;
    let p = Store::open(d.path())?;
    let db = p.db()?;
    for id in [1, 2] {
        db.execute(
            "INSERT INTO accounts(id,email) VALUES(?,?)",
            params![id, format!("me{id}@example.test")],
        )?;
    }
    let sent = store::folder(&db, Some(1), "Gesendet", "sent", None)?;
    let raw=b"From: me1@example.test\r\nTo: Sam <sam@example.test>\r\nMessage-ID: <sent@one>\r\nSubject: Rueckfrage\r\n\r\nHallo";
    let id = mime::store_raw(&p, &db, raw, sent, Some(1), None, None)?;
    exec(&p, "watchReply", json!({"id":id,"due":"2027-01-02"}))?;
    for (owner, source, refs) in [
        (1, "fremd", "<sent@one>"),
        (2, "sam", "<sent@one>"),
        (1, "sam", "<another@one>"),
        (1, "sam", "<sent@one>"),
    ] {
        let inbox = store::folder(&db, Some(owner), "Posteingang", "inbox", None)?;
        let reply=format!("From: {source}@example.test\r\nIn-Reply-To: {refs}\r\nMessage-ID: <{}@test>\r\n\r\nAntwort",uuid::Uuid::new_v4());
        mime::store_raw(&p, &db, reply.as_bytes(), inbox, Some(owner), None, None)?;
        let wanted = owner == 1 && source == "sam" && refs == "<sent@one>";
        let status = store::message(&db, id)?;
        assert_eq!(n(&status, "watch_answered") != 0, wanted);
        assert_eq!(n(&status, "followup_done") != 0, wanted);
    }
    Ok(())
}

#[test]
fn feeds_parse_rss_and_atom_and_roundtrip_opml_subscriptions() -> Result<()> {
    let url = url::Url::parse("https://www.example.test/news/")?;
    let atom = r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>urn:a1</id><title>A &amp; B</title><link rel="alternate" href="article"/><summary type="html"><![CDATA[<b>Hallo</b>]]></summary><updated>2026-11-17T10:30:00Z</updated></entry></feed>"#;
    let result = crate::feeds::parse(atom, &url)?;
    assert_eq!(result[0]["title"], "A & B");
    assert_eq!(result[0]["link"], "https://www.example.test/news/article");
    assert_eq!(result[0]["body"], "<b>Hallo</b>");
    let rss="<rss><channel><item><guid>ID1</guid><title>C</title><link>javascript:alert(1)</link><description>Beitrag</description></item></channel></rss>";
    let items = crate::feeds::parse(rss, &url)?;
    assert_eq!(items[0]["id"], "ID1");
    assert_eq!(items[0]["link"], "");
    assert!(crate::feeds::parse("<html>Falsche Seite</html>", &url).is_err());
    let dir = tempfile::tempdir()?;
    let p = Store::open(dir.path())?;
    let db = p.db()?;
    crate::feeds::add(&db, &json!({"url":url.as_str(),"name":"A & B"}))?;
    let path = dir.path().join("Abo.opml");
    assert_eq!(crate::feeds::opml(&db, &path, false)?, 1);
    db.execute("DELETE FROM feeds", [])?;
    crate::feeds::opml(&db, &path, true)?;
    assert_eq!(crate::feeds::list(&db)?[0]["name"], "A & B");
    Ok(())
}

#[test]
#[ignore = "Integration mit einem getrennten lokalen SMTP-/IMAP-Testserver über TLS"]
fn scheduled_message_crosses_smtp_and_records_the_server_copy() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let p = Store::open(dir.path())?;
    let db = p.db()?;
    let smtp = std::env::var("SIONI_TEST_SMTP")?.parse::<u16>()?;
    let imap = std::env::var("SIONI_TEST_IMAP")?.parse::<u16>()?;
    db.execute("INSERT INTO accounts(id,name,email,username,imap_host,imap_port,smtp_host,smtp_port) VALUES(1,'Test','office@example.test','test','localhost',?,'localhost',?)",params![imap,smtp])?;
    let mut form = json!({"account_id":1,"is_reply":true,"to":"Team <team@example.test>","bcc":"private@example.test","subject":"SMTP Integration","text":"Terminlieferung","token":uuid::Uuid::new_v4().to_string(),"due":chrono::Utc::now().timestamp()});
    form["reply_check"]=json!({"received":"private-receiving-account@example.test","recipient":"old-recipient@example.test"});
    form["html"]=r##"<h2 style="color:#216699">Terminlieferung</h2><table><tr><td>Samstag</td></tr></table><a href="https://example.test/termin">Programm</a><img src="cid:logo@sioni.test">"##.into();
    form["inline_images"]=json!([{"cid":"logo@sioni.test","name":"Logo.png","data":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO9iBu0AAAAASUVORK5CYII="}]);
    let id = n(&exec(&p, "queueSend", form)?, "id");
    let result = outbox::dispatch_with_credentials(&p, |_| Ok("qa-only".to_owned()))?;
    assert_eq!(result["sent"], true, "{result}");
    assert!(result["warning"].is_null(), "{result}");
    let m = store::message(&db, id)?;
    assert_eq!(m["folder_kind"], "sent");
    assert_eq!(m["uid"], "41");
    assert_eq!(crate::reply_contacts::directory(&db)?,vec![json!({"name":"Team","email":"team@example.test"})]);
    assert!(outbox::dispatch_with_credentials(&p, |_| panic!("Doppelter Versand"))?.is_null());
    Ok(())
}

#[test]
fn reply_contacts_use_final_recipients_and_preserve_manual_aliases() -> Result<()> {
    let dir=tempfile::tempdir()?;let p=Store::open(dir.path())?;let db=p.db()?;
    db.execute("INSERT INTO accounts(email,enabled) VALUES('self@example.test',0)",[])?;
    db.execute("INSERT INTO contacts(name,email,notes,raw_vcard) VALUES('Bestehend','main@example.test','behalten',?)",
        ["BEGIN:VCARD\r\nEMAIL:main@example.test\r\nitem2.EMAIL;TYPE=work:alias@exam\r\n ple.test\r\nEND:VCARD"])?;
    let form=json!({"is_reply":true,"reply_name":"Absendername","reply_name_address":"from@example.test","bcc":"blind@example.test"});
    let to="Reply <target@example.test>, SELf@example.test, alias@example.test";
    let cc="\"Beispiel, Karin\" <k@example.test>, target@example.test";
    let add=|v:&Value|crate::reply_contacts::record(&db,v,to,cc);
    for skip in [json!({}),json!({"is_reply":false,"in_reply_to":"<old@test>"}),json!({"is_reply":true,"calendar":{"method":"REPLY"}})]{assert_eq!(add(&skip)?,0);}
    assert_eq!(add(&form)?,2);assert_eq!(add(&form)?,0);
    assert_eq!(crate::reply_contacts::record(&db,&json!({"in_reply_to":"<old@test>"}),"target@example.test","")?,0);
    let entries=crate::reply_contacts::directory(&db)?;
    assert_eq!(entries.len(),4);
    assert!(entries.contains(&json!({"name":"Beispiel, Karin","email":"k@example.test"})));
    assert!(entries.contains(&json!({"name":"Reply","email":"target@example.test"})));
    assert_eq!(db.query_row("SELECT notes FROM contacts WHERE name='Bestehend'",[],|r|r.get::<_,String>(0))?,"behalten");
    store::set(&db,"auto_reply_contacts",&json!(false))?;
    assert_eq!(crate::reply_contacts::record(&db,&form,"new@example.test","")?,0);
    Ok(())
}

#[test]
fn reply_draft_undo_failed_send_and_header_only_reply_to() -> Result<()> {
    let dir=tempfile::tempdir()?;let p=Store::open(dir.path())?;let db=p.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'self@example.test')",[])?;
    let folder=store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
    db.execute("INSERT INTO messages(account_id,folder_id,source_key,body_state,message_id) VALUES(1,?,'test','headers','<source@test>')",[folder])?;
    let source=db.last_insert_rowid();
    mime::cache_complete_header(&db,source,b"From: A <a@example.test>\r\nReply-To: Empfang <b@example.test>\r\n\r\n")?;
    assert_eq!(mime::details(&p,&db,source)?["reply_to"],"Empfang <b@example.test>");
    let mut f=json!({"is_reply":true,"account_id":1,"to":"Empfang <b@example.test>","cc":"c@example.test","text":"Antwort","subject":"Hallo","token":uuid::Uuid::new_v4().to_string(),"due":chrono::Utc::now().timestamp()});
    let draft=n(&crate::compose::deliver(&p,&f,true)?,"id"); assert!(draft>0);
    f["draft_id"]=draft.into();
    let id=n(&outbox::enqueue(&p,&f)?,"id");
    outbox::change(&db,id,"cancel",0)?;
    assert!(crate::reply_contacts::directory(&db)?.is_empty());
    f["draft_id"]=id.into(); f["token"]=uuid::Uuid::new_v4().to_string().into();
    let id=n(&outbox::enqueue(&p,&f)?,"id");
    let failed=outbox::dispatch_with_credentials(&p,|_|anyhow::bail!("synthetischer Versandfehler"))?;
    assert!(failed["sent"]!=true);assert!(crate::reply_contacts::directory(&db)?.is_empty());
    assert!(store::setting(&db,&format!("draft_extra_{id}"),Value::Null)?["is_reply"]==true);
    Ok(())
}

#[test]
fn pop3_subject_marker_respects_safe_senders_and_settings() -> Result<()> {
    let dir=tempfile::tempdir()?;let p=Store::open(dir.path())?;let db=p.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'mine@example.test','pop3')",[])?;
    let fid=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    db.execute("INSERT INTO messages(account_id,folder_id,sender,source_key) VALUES(1,?,'addr@example.test','pop-check')",[fid])?;
    let id=db.last_insert_rowid();crate::protection::register_header(&db,id,&json!({}),0)?;
    let mark=|subject:&str,mode:bool|crate::protection::pop3_subject(&db,id,subject,mode);
    assert!(!mark("Re: [spam] Mail",true)?);assert!(!mark("[spam] Mail",false)?);
    crate::rules::sender_rule(&db,1,"addr@example.test",Some(false))?;
    assert!(!mark("[SPAM] Mail",true)?);
    crate::rules::sender_rule(&db,1,"addr@example.test",None)?;
    store::set(&db,"guard_sort",&json!(false))?;assert!(!mark("[SPAM] Mail",true)?);
    store::set(&db,"guard_sort",&json!(true))?;assert!(mark("[sPaM] Mail",true)?);assert!(!mark("[spam] Mail",true)?);
    assert_eq!(crate::protection::known(&db,id)?.1,"pop3");assert_eq!(crate::rules::sender_status(&db,1,"addr@example.test")?,None);
    Ok(())
}

#[test]
fn group_blind_copies_reach_the_envelope_but_never_the_delivered_headers() -> Result<()> {
    use mailparse::MailHeaderMap;
    let dir=tempfile::tempdir()?;
    let profile=Store::open(dir.path())?;
    let db=profile.db()?;
    let members=["lea@example.test","joao@example.test"];
    exec(&profile,"saveContactList",json!({"data":{"name":"Família – Großeltern","members":members}}))?;
    let groups=exec(&profile,"contactLists",json!({}))?;
    let blind=groups[0]["members"].as_array().unwrap().iter().map(|v|v.as_str().unwrap()).collect::<Vec<_>>().join(", ");
    let account=json!({"name":"François","email":"self@example.test"});
    let form=json!({"to":"self@example.test","bcc":blind,"subject":"Für João","body":"Hallo"});
    let (message,_)=crate::compose::build(&profile,&db,&form,&account,false)?;
    let mut delivered=message.envelope().to().iter().map(ToString::to_string).collect::<Vec<_>>();
    delivered.sort();
    assert_eq!(delivered,["joao@example.test","lea@example.test","self@example.test"]);
    let wire=message.formatted();
    let parsed=mailparse::parse_mail(&wire)?;
    assert!(parsed.headers.get_first_value("To").unwrap().contains("self@example.test"));
    assert!(parsed.headers.get_first_value("Bcc").is_none() && parsed.headers.get_first_value("Cc").is_none());
    for address in members {assert!(!String::from_utf8_lossy(&wire).contains(address));}
    Ok(())
}

#[test]
fn conversation_queue_upgrades_and_tracks_committed_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(dir.path())?;
    let db = store.db()?;
    let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
    db.execute_batch("DROP TRIGGER queue_thread_index; DROP TRIGGER finish_thread_index;
        DROP TRIGGER requeue_thread_index; DROP TABLE pending_thread_index;
        DELETE FROM settings WHERE key='thread_queue_initialized'")?;
    for key in ["already-indexed", "missing"] {
        db.execute("INSERT INTO messages(folder_id,source_key) VALUES(?,?)", params![inbox, key])?;
    }
    db.execute("INSERT INTO thread_members SELECT id,-id,1 FROM messages WHERE source_key='already-indexed'", [])?;
    drop(db);
    let reopened = Store::open(dir.path())?;
    let mut db = reopened.db()?;
    let count = |conn: &rusqlite::Connection| conn.query_row("SELECT count(*) FROM pending_thread_index", [], |row|row.get::<_,i64>(0));
    assert_eq!(count(&db)?, 1);
    assert_eq!(conversations::backfill(&reopened,&db)?, 1);
    assert_eq!(count(&db)?, 0);
    let tx = db.transaction()?;
    tx.execute("DELETE FROM thread_members WHERE message_id=(SELECT id FROM messages WHERE source_key='already-indexed')", [])?;
    assert_eq!(count(&tx)?, 1);
    tx.rollback()?;
    assert_eq!(count(&db)?, 0);
    db.execute("INSERT INTO messages(folder_id,source_key) VALUES(?,'transient')", [inbox])?;
    assert_eq!(count(&db)?, 1);
    db.execute("DELETE FROM messages WHERE source_key IN ('transient','missing')", [])?;
    assert_eq!(count(&db)?, 0);
    assert_eq!(store::summary(&db)?["needs_index"], false);
    Ok(())
}

#[test]
fn two_people18()->Result<()>{
 let d=tempfile::tempdir()?;let st=Store::open(d.path())?;let db=st.db()?;
 db.execute("INSERT INTO accounts(id,email) VALUES(1,'me@example.test')",[])?;
 let sent=store::folder(&db,Some(1),"Gesendet","sent",None)?;
 let inbox=store::folder(&db,Some(1),"Eingang","inbox",None)?;
 let mid=mime::store_raw(&st,&db,b"From: me@example.test\r\nTo: a@example.test, b@example.test\r\nMessage-ID: <team@example.test>\r\nSubject: Test\r\n\r\nHallo",sent,Some(1),None,None)?;
 exec(&st,"watchReply",json!({"id":mid,"due":"2031-02-02T14:37","people":["a@example.test","b@example.test"]}))?;
 let v=exec(&st,"people18",json!({"id":mid}))?;
 assert_eq!(v["picked"].as_array().unwrap().len(),2);
 assert_eq!(v["due"].as_i64().unwrap()%3600,37*60);
 for (i,sender) in ["a","a","b"].iter().enumerate(){
 let msg=format!("From: {sender}@example.test\r\nIn-Reply-To: <team@example.test>\r\nMessage-ID: <{i}@example.test>\r\n\r\nJa");
 mime::store_raw(&st,&db,msg.as_bytes(),inbox,Some(1),None,None)?;
 assert_eq!(db.query_row("SELECT answered FROM reply_watch WHERE message_id=?",[mid],|r|r.get::<_,bool>(0))?,i==2)
 }Ok(())
}
