// Full production outbox -> real SMTP/TLS -> second local mailbox. No external
// addresses, providers, credentials, permanent changes to certificate stores or
// network exceptions. The child process gets an ephemeral local trust anchor.
#![cfg(target_os = "linux")]

use crate::{
    compose, mime, outbox,
    store::{self, n, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use openssl::ssl::{SslAcceptor, SslFiletype, SslMethod};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn gifs() -> Result<Vec<Vec<u8>>> {
    if let Some(dir) = std::env::var_os("SIONI_REAL_GIFS") {
        let mut files = std::fs::read_dir(dir)?
            .map(|e| e.map(|f| f.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        files.retain(|p| p.extension().and_then(|s| s.to_str()) == Some("gif"));
        files.sort();
        ensure!(
            files.len() == 4,
            "Expected four original GIFs in SIONI_REAL_GIFS"
        );
        return files.iter().map(|p| Ok(std::fs::read(p)?)).collect();
    }
    // Four distinct valid 1x1 GIFs keep the default CI pass fast.
    let mut image = STANDARD.decode("R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==")?;
    Ok((0..4)
        .map(|i| {
            image[13] = i;
            image.clone()
        })
        .collect())
}

fn server(listener: TcpListener, dir: &Path, reject: bool) -> Result<Vec<u8>> {
    let mut ctx = SslAcceptor::mozilla_intermediate(SslMethod::tls_server())?;
    ctx.set_certificate_file(dir.join("cert.pem"), SslFiletype::PEM)?;
    ctx.set_private_key_file(dir.join("key.pem"), SslFiletype::PEM)?;
    listener.set_nonblocking(true)?;
    let start = std::time::Instant::now();
    let (stream, peer) = loop {
        match listener.accept() {
            Ok(pair) => break pair,
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    && start.elapsed() < Duration::from_secs(30) =>
            {
                std::thread::sleep(Duration::from_millis(5))
            }
            Err(e) => return Err(e).context("No SMTP connection to local server"),
        }
    };
    stream.set_nonblocking(false)?;
    ensure!(peer.ip().is_loopback());
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut client = BufReader::new(ctx.build().accept(stream)?);
    let mut auth = false;
    let mut sender = false;
    let mut recipient = false;
    let mut body = Vec::new();
    client.get_mut().write_all(b"220 loopback.test ESMTP\r\n")?;
    let mut line = Vec::new();
    loop {
        line.clear();
        if client.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        let cmd = std::str::from_utf8(&line)?.trim();
        let reply = if cmd.starts_with("EHLO ") {
            "250-loopback.test\r\n250-AUTH PLAIN\r\n250 8BITMIME\r\n"
        } else if cmd.starts_with("AUTH PLAIN ") {
            auth = true;
            "235 2.7.0 Authenticated\r\n"
        } else if auth && cmd.starts_with("MAIL FROM:<writer@example.test>") {
            sender = true;
            "250 2.1.0 Sender OK\r\n"
        } else if sender && cmd == "RCPT TO:<reader@example.test>" {
            recipient = true;
            "250 2.1.5 Recipient OK\r\n"
        } else if recipient && cmd == "DATA" {
            client.get_mut().write_all(b"354 Send message\r\n")?;
            loop {
                line.clear();
                ensure!(
                    client.read_until(b'\n', &mut line)? > 0,
                    "Premature SMTP EOF"
                );
                if line == b".\r\n" {
                    break;
                }
                body.extend_from_slice(if line.starts_with(b"..") {
                    &line[1..]
                } else {
                    &line
                });
            }
            if reject {
                "552 5.3.4 Simulation: message too large\r\n"
            } else {
                "250 2.0.0 Stored\r\n"
            }
        } else if cmd == "QUIT" {
            let _ = client.get_mut().write_all(b"221 Closing\r\n");
            break;
        } else if cmd == "NOOP" {
            "250 OK\r\n"
        } else {
            bail!("Unexpected SMTP command: {cmd:?}");
        };
        client.get_mut().write_all(reply.as_bytes())?;
        if !body.is_empty() {
            break;
        }
    }
    ensure!(!body.is_empty(), "No SMTP DATA received");
    Ok(body)
}

fn check(store: &Store, id: i64, folder: &str, images: &[Vec<u8>]) -> Result<Value> {
    let view = mime::details(store, &store.db()?, id)?;
    assert_eq!(s(&view, "folder_kind"), folder);
    assert_eq!(
        view["cids"]
            .as_object()
            .context("missing inline images")?
            .len(),
        images.len()
    );
    for (i, image) in images.iter().enumerate() {
        let cid = format!("inline{i}@example.test");
        ensure!(
            s(&view, "body_html").contains(&format!("cid:{cid}")),
            "Missing HTML link {cid}"
        );
        let data = s(&view["cids"], &cid)
            .strip_prefix("data:image/gif;base64,")
            .context("Missing CID")?;
        ensure!(image == &STANDARD.decode(data)?, "Changed image {i}");
    }
    Ok(view)
}

fn exercise(home: PathBuf) -> Result<()> {
    // Linux lacks Windows AMSI. Use the existing thread-local test provider
    // for the isolated child only. Reject unexpected types or data in this fixture.
    crate::attachment_guard::TEST_PROVIDER.with(|p| {
        p.set(Some(|data, name| {
            if name.ends_with(".gif") && crate::images::raster_type(data) == Some("gif") {
                crate::security_providers::Scan::Checked
            } else {
                crate::security_providers::Scan::Blocked
            }
        }))
    });
    let profile = tempfile::tempdir()?;
    let store = Store::open(profile.path())?;
    let db = store.db()?;
    db.execute_batch(
        "INSERT INTO accounts(id,email,enabled,username,smtp_host,smtp_security,protocol)
        VALUES(41,'writer@example.test',1,'writer','127.0.0.1','ssl','pop3'),
              (42,'reader@example.test',1,'reader','127.0.0.1','ssl','pop3');",
    )?;
    let inbox = store::folder(&db, Some(42), "Posteingang", "inbox", None)?;
    let images = gifs()?;
    eprintln!(
        "GIF bytes: {:?}",
        images.iter().map(Vec::len).collect::<Vec<_>>()
    );
    let mut form = json!({"account_id":41,"to":"reader@example.test","subject":"WG: GIFs","mail_format":"html","text":"Original\r\n.Smtp","request_receipt":true});
    form["html"] = Value::String(
        (0..images.len())
            .map(|i| format!(r#"<img src="cid:inline{i}@example.test">"#))
            .collect(),
    );
    form["inline_images"]=Value::Array(images.iter().enumerate().map(|(i,gif)|json!({"cid":format!("inline{i}@example.test"),"name":format!("bild{i}.gif"),"data":STANDARD.encode(gif)})).collect());
    let draft = compose::deliver(&store, &form, true)?;
    let mut old = n(&draft, "id");
    check(&store, old, "drafts", &images)?;
    eprintln!("Initial draft: {} bytes", draft["mime_bytes"]);
    for reject in [true, false] {
        let local = TcpListener::bind(("127.0.0.1", 0))?;
        let port = local.local_addr()?.port();
        db.execute("UPDATE accounts SET smtp_port=? WHERE id=41", [port])?;
        form["draft_id"] = old.into();
        form["token"] = uuid::Uuid::new_v4().to_string().into();
        form["due"] = chrono::Utc::now().timestamp().into();
        let id = n(&outbox::enqueue(&store, &form)?, "id");
        let raw = mime::bytes(&store, &store::message(&db, id)?)?;
        let keys = home.clone();
        let worker = std::thread::spawn(move || server(local, &keys, reject));
        let result = outbox::dispatch_with_credentials(&store, |a| {
            ensure!(
                s(a, "smtp_host") == "127.0.0.1"
                    && n(a, "smtp_port") == i64::from(port)
                    && s(a, "protocol") == "pop3"
            );
            Ok("loopback-test-only".to_owned())
        })?;
        eprintln!(
            "SMTP/TLS {}: {} MIME bytes, {result}",
            if reject { 552 } else { 250 },
            raw.len()
        );
        ensure!(n(&result, "id") == id);
        let wire = worker
            .join()
            .map_err(|_| anyhow::anyhow!("Loopback thread failed"))??;
        ensure!(
            wire == raw || wire.strip_suffix(b"\r\n") == Some(raw.as_slice()),
            "Queued MIME differs from SMTP DATA ({} vs {})",
            raw.len(),
            wire.len()
        );
        if reject {
            ensure!(
                s(&result, "error").contains("552")
                    && s(&result, "error").contains(&raw.len().to_string())
            );
            let held = check(&store, id, "outbox", &images)?;
            assert_eq!(held["send_state"], "error");
            ensure!(
                outbox::claim(&db, i64::MAX)?.is_none(),
                "Automatic retry after rejection"
            );
            outbox::change(&db, id, "cancel", 0)?;
            let recovered = check(&store, id, "drafts", &images)?;
            ensure!(mime::bytes(&store, &recovered)? == raw);
            // Recreate the next form from actual images in the persisted draft.
            form["html"] = recovered["body_html"].clone();
            for (i, image) in form["inline_images"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .enumerate()
            {
                image["data"] = s(&recovered["cids"], &format!("inline{i}@example.test"))
                    .split_once(',')
                    .unwrap()
                    .1
                    .into();
            }
            old = id;
        } else {
            assert_eq!(result["sent"], true);
            check(&store, id, "sent", &images)?;
            let received = mime::store_raw(
                &store,
                &db,
                &wire,
                inbox,
                Some(42),
                None,
                Some("loopback:received"),
            )?;
            let read = check(&store, received, "inbox", &images)?;
            assert_eq!(read["receipt_request"]["to"], "writer@example.test");
            eprintln!("SMTP accepted, 4/4 original GIFs recovered byte for byte from the recipient mailbox.");
        }
    }
    Ok(())
}

#[test]
fn gif_delivery_and_552_recovery() -> Result<()> {
    if let Some(home) = std::env::var_os("SIONI_SMTP_TLS_CHILD") {
        return exercise(home.into());
    }
    let dir = tempfile::tempdir()?;
    let generated = Command::new("openssl")
        .current_dir(dir.path())
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-days",
            "1",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName=IP:127.0.0.1",
            "-keyout",
            "key.pem",
            "-out",
            "cert.pem",
        ])
        .output()?;
    ensure!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let state = Command::new(std::env::current_exe()?)
        .env("SIONI_SMTP_TLS_CHILD", dir.path())
        .env("SSL_CERT_FILE", dir.path().join("cert.pem"))
        .args([
            "--exact",
            "smtp_roundtrip_tests::gif_delivery_and_552_recovery",
            "--nocapture",
        ])
        .status()?;
    ensure!(state.success(), "SMTP/TLS child failed");
    Ok(())
}
