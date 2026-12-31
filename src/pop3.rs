use crate::{
    mime, network, rules,
    store::{self, n, on, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use native_tls::{Protocol, TlsConnector, TlsStream};
use rusqlite::params;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpStream, ToSocketAddrs},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

pub(crate) struct Session<S>(pub BufReader<S>);
impl<S: Read + Write> Session<S> {
    fn line(&mut self, limit: usize) -> Result<Vec<u8>> {
        let mut row = Vec::new();
        self.0
            .by_ref()
            .take(limit as u64 + 1)
            .read_until(b'\n', &mut row)?;
        ensure!(
            row.len() <= limit && row.ends_with(b"\n"),
            "POP3-Antwort unvollständig oder zu groß."
        );
        Ok(row)
    }
    pub(crate) fn command(&mut self, command: &str) -> Result<bool> {
        ensure!(
            !command.contains(['\r', '\n', '\0']),
            "Ungültiger POP3-Befehl."
        );
        self.0.get_mut().write_all(command.as_bytes())?;
        self.0.get_mut().write_all(b"\r\n")?;
        self.0.get_mut().flush()?;
        let line = self.line(4096)?;
        if line.starts_with(b"+OK") {
            Ok(true)
        } else if line.starts_with(b"-ERR") {
            Ok(false)
        } else {
            bail!("Unbekannte POP3-Antwort.")
        }
    }
    pub(crate) fn multiline(&mut self, limit: usize, c: &AtomicBool) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        loop {
            ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
            let line = self.line((limit - data.len()).saturating_add(4).min(2 * 1024 * 1024))?;
            if matches!(line.as_slice(), b".\r\n" | b".\n") {
                break;
            }
            let value = if line.starts_with(b"..") {
                &line[1..]
            } else {
                &line
            };
            ensure!(
                value.len() <= limit - data.len(),
                "POP3-Nachricht überschreitet das Größenlimit."
            );
            data.extend_from_slice(value);
        }
        Ok(data)
    }
    pub(crate) fn listing(&mut self, cmd: &str, c: &AtomicBool) -> Result<BTreeMap<u32, String>> {
        ensure!(
            self.command(cmd)?,
            "Der POP3-Server unterstützt {cmd} nicht."
        );
        let raw = self.multiline(16 * 1024 * 1024, c)?;
        let mut map = BTreeMap::new();
        for l in std::str::from_utf8(&raw)?.lines() {
            let mut words = l.split_ascii_whitespace();
            let index: u32 = words.next().context("POP3-Nummer fehlt.")?.parse()?;
            let uid = words.next().context("POP3-Kennung fehlt.")?;
            ensure!(
                index > 0 && uid.len() <= 255 && uid.is_ascii() && words.next().is_none(),
                "Ungültige POP3-Auflistung."
            );
            map.insert(index, uid.into());
        }
        Ok(map)
    }
}
pub fn credential(store: &Store, account: &Value) -> Result<String> {
    let key=s(account,"pop_secret_key");
    if key.is_empty() {return network::credential(store,account);}
    crate::switch_access::incoming_password(store,account)
}
pub fn check_uidl(a:&Value,password:&str,stop:&AtomicBool)->Result<()> {
    let mut c=connect(a,password)?;
    c.listing("UIDL",stop)?;
    ensure!(c.command("QUIT")?,"POP3-Verbindung nicht bestätigt.");
    Ok(())
}
pub fn connect(a: &Value, password: &str) -> Result<Session<TlsStream<TcpStream>>> {
    ensure!(
        s(a, "auth_type") != "oauth2" || !s(a,"pop_username").is_empty(),
        "POP3 unterstützt Passwort oder App-Passwort."
    );
    let host = s(a, "imap_host");
    let port = n(a, "imap_port").try_into()?;
    let socket = (host, port)
        .to_socket_addrs()?
        .take(4)
        .find_map(|addr| TcpStream::connect_timeout(&addr, Duration::from_secs(6)).ok())
        .context("POP3-Server nicht erreichbar.")?;
    socket.set_read_timeout(Some(Duration::from_secs(18)))?;
    socket.set_write_timeout(Some(Duration::from_secs(18)))?;
    let tls = TlsConnector::builder()
        .min_protocol_version(Some(Protocol::Tlsv12))
        .build()?;
    let implicit = s(a, "imap_security") == "ssl";
    let socket = if implicit {
        socket
    } else {
        ensure!(
            s(a, "imap_security") == "starttls",
            "POP3 benötigt eine verschlüsselte Verbindung."
        );
        let mut clear = Session(BufReader::new(socket));
        ensure!(
            clear.line(4096)?.starts_with(b"+OK") && clear.command("STLS")?,
            "POP3-Server unterstützt STLS nicht."
        );
        ensure!(clear.0.buffer().is_empty(), "Unerwartete Daten vor TLS.");
        clear.0.into_inner()
    };
    let secure = tls
        .connect(host, socket)
        .map_err(|e| anyhow::anyhow!("POP3-TLS: {e}"))?;
    let mut session = Session(BufReader::new(secure));
    if implicit {
        ensure!(
            session.line(4096)?.starts_with(b"+OK"),
            "POP3-Begrüßung fehlt."
        );
    }
    ensure!(
        session.command(&format!("USER {}", if s(a,"pop_username").is_empty(){s(a,"username")}else{s(a,"pop_username")}))?
            && session.command(&format!("PASS {password}"))?,
        "POP3-Anmeldung abgelehnt."
    );
    Ok(session)
}
pub fn verify(a: &Value, secret: &str) -> Result<()> {
    let mut client = connect(a, secret)?;
    ensure!(client.command("QUIT")?, "POP3-Verbindung nicht bestätigt.");
    Ok(())
}
pub(crate) fn sync_session<S: Read + Write>(
    store: &Store,
    a: &Value,
    mut client: Session<S>,
    cancel: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    let account = n(a, "id");
    let db = store.db()?;
    let folder = store::folder(&db, Some(account), "Posteingang", "inbox", None)?;
    let inventory = client.listing("UIDL", cancel)?;
    let sizes = client.listing("LIST", cancel)?;
    let mut known = HashSet::<String>::new();
    let mut query = db.prepare("SELECT uidl FROM pop_downloads WHERE account=?")?;
    for uid in query.query_map([account], |r| r.get(0))? {
        known.insert(uid?);
    }
    let new: Vec<_> = inventory
        .iter()
        .rev()
        .filter(|(_, uid)| !known.contains(uid.as_str()))
        .collect();
    if !cancel.load(Ordering::Relaxed) {
        crate::desktop_settings::baseline_pop(&db,account,new.iter().map(|(_,uid)|uid.as_str()))?;
    }
    let mut arrival_ids = Vec::new();
    let mut issues = Vec::new();
    let pop3_mark = !new.is_empty() && n(a, "imap_port") == 995 && s(a, "imap_security") == "ssl"
        && match store::setting(&db, "bd_pop3_mode", json!("auto"))?.as_str() {
            Some("on") => true,
            Some("auto") => crate::security_providers::active_bitdefender(),
            _ => false,
        };
    let mut imported = 0;
    let mut matched = 0;
    let mut exhausted = false;
    let mut last = Instant::now() - Duration::from_secs(1);
    for (offset, (index, uid)) in new.iter().copied().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let raw = if client.command(&format!("TOP {index} 0"))? {
            client.multiline(512 * 1024, cancel)?
        } else {
            ensure!(
                client.command(&format!("RETR {index}"))?,
                "POP3-Nachricht ist nicht mehr erreichbar."
            );
            let mut head = Vec::new();
            while head.len() < 512 * 1024 {
                let line = client.line(65536)?;
                if matches!(line.as_slice(), b"\r\n" | b"\n" | b".\r\n") {
                    break;
                }
                head.extend_from_slice(
                    line.strip_prefix(b"..")
                        .map(|_| &line[1..])
                        .unwrap_or(&line),
                );
            }
            exhausted = true;
            head
        };
        let h = mime::headers(&raw)?;
        let size = sizes
            .get(index)
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        if on(&h["calendar_wire"]) && size>0 && size<=crate::calendar_share::WIRE_LIMIT as i64 {
            let data=if exhausted {
                let mut data=raw.clone();
                data.extend_from_slice(b"\r\n");
                data.extend(client.multiline(crate::calendar_share::WIRE_LIMIT-data.len(),cancel)?);
                exhausted=false;
                Some(data)
            } else if client.command(&format!("RETR {index}"))? {
                Some(client.multiline(crate::calendar_share::WIRE_LIMIT,cancel)?)
            } else { None };
            if let Some(data)=data {
                if crate::calendar_share::receive(&db,a,&data)? {
                    db.execute("INSERT OR IGNORE INTO pop_downloads(account,uidl) VALUES(?,?)",params![account,uid])?;
                    continue;
                }
            }
        }
        let tx = db.unchecked_transaction()?;
        if tx.execute(
            "INSERT OR IGNORE INTO pop_downloads(account,uidl) VALUES(?,?)",
            params![account, uid],
        )? > 0
        {
            let old = tx.execute("DELETE FROM pop_notice_baseline WHERE account=? AND uidl=?",params![account,uid])?!=0;
            if let Some(existing) = crate::pop_import::imported_message(&tx, account, &h)? {
                tx.execute("UPDATE pop_downloads SET message_id=? WHERE account=? AND uidl=?", params![existing,account,uid])?;
                crate::pop_import::remember(&tx, existing)?;
                mime::cache_complete_header(&tx,existing,&raw)?;
                tx.commit()?;
                matched += 1;
            } else {
                tx.execute("INSERT INTO messages(account_id,folder_id,message_id,subject,sender,sender_name,recipient,cc,date,source_key,size,has_attachments,attachment_checked,body_state,created,read_origin,read_origin_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,'headers',?,'pop3',unixepoch())",
                    params![account,folder,s(&h,"message_id"),s(&h,"subject"),s(&h,"sender"),s(&h,"sender_name"),s(&h,"recipient"),s(&h,"cc"),s(&h,"date"),format!("pop:{account}:{uid}"),size,on(&h["has_attachments"]),on(&h["attachment_known"]),store::now()])?;
                let mid = tx.last_insert_rowid();
                mime::cache_complete_header(&tx, mid, &raw)?;
                tx.execute(
                    "UPDATE pop_downloads SET message_id=? WHERE account=? AND uidl=?",
                    params![mid, account, uid],
                )?;
                crate::conversations::index(&tx, mid, account, &h, true)?;
                let protected = crate::protection::register_header(&tx,mid,&h,0)?
                    || crate::protection::pop3_subject(&tx, mid, s(&h,"subject"), pop3_mark)?;
                let blocked = rules::sender_status(&tx, account, s(&h, "sender"))? == Some(true);
                let junk = protected || blocked;
                if blocked && !protected {
                    store::action(&tx, mid, "junk", &Value::Null)?;
                }
                if !junk {
                    let arrivals = [mid];
                    rules::incoming_batch(&tx, &arrivals, false, if old { &[] } else { &arrivals })?;
                    if !old {arrival_ids.push(mid);}
                }
                tx.commit()?;
                if !old {
                    if let Some(info)=crate::mail_receipts::arrival(&h){progress(json!({"receiptNotices":[info]}));}
                }
                imported += 1;
            }
        }
        if last.elapsed() >= Duration::from_millis(300) || offset + 1 == new.len() {
            progress(json!({"label":"POP3 · Kopfzeilen","current":offset+1,"total":new.len()}));
            last = Instant::now();
        }
        if exhausted {
            break;
        }
    }
    if !exhausted {
        let filters = rules::body_filters(&db, account)?;
        let offline = on(&store::setting(&db, "offline_bodies", json!(false))?) && !crate::offline_mail::configured(&db,account)?;
        if !cancel.load(Ordering::Relaxed) {
            let engine=crate::mail_scanner::enabled(&db)?;
            let positions: HashMap<_, _> = inventory.iter().map(|(k, v)| (v.as_str(), *k)).collect();
            // UIDLs removed by the provider must not occupy every slot on subsequent syncs.
            let mut candidates = Vec::new();
            {
                let mut stmt = db.prepare("SELECT m.id,m.folder_id,p.uidl,m.rule_queue
                    FROM pop_downloads p JOIN messages m ON m.id=p.message_id JOIN folders f ON f.id=m.folder_id
                    WHERE p.account=?1 AND m.account_id=?1 AND m.body_state='headers'
                    AND ((?3 AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash'))
                        OR (m.size BETWEEN 1 AND 4194304 AND
                            ((m.folder_id=?2 AND ((m.rule_queue='' AND ?4) OR (m.rule_hit=0 AND ?5)))
                             OR m.rule_queue NOT IN ('','[]','done'))))
                    ORDER BY m.date DESC,m.id DESC")?;
                let mut rows=stmt.query(params![account,folder,offline,filters.content_rules,filters.trained_spam])?;
                while candidates.len()<6 && !cancel.load(Ordering::Relaxed) {
                    let Some(row)=rows.next()? else {break;};
                    let uidl:String=row.get(2)?;
                    if positions.contains_key(uidl.as_str()) {
                        candidates.push(json!({"id":row.get::<_,i64>(0)?,"folder_id":row.get::<_,i64>(1)?,
                            "uidl":uidl,"rule_queue":row.get::<_,String>(3)?}));
                    }
                }
            }
            let targeted=store::rows(&db,"SELECT m.id,m.folder_id,m.size,p.uidl,m.rule_queue FROM forward_rule_pending q JOIN messages m ON m.id=q.message JOIN pop_downloads p ON p.message_id=m.id WHERE p.account=? AND m.body_state='headers' ORDER BY q.message LIMIT 6",[account])?;
            for m in targeted {
                if n(&m,"size") as usize > mime::MAX_MAIL {
                    crate::rule_forward::too_large(&db,n(&m,"id"),&mut issues)?;
                } else if !candidates.iter().any(|c|c["id"]==m["id"]) {
                    candidates.push(m);
                }
            }
            let review=store::rows(&db,"SELECT m.id,m.folder_id,p.uidl FROM pop_downloads p JOIN messages m ON m.id=p.message_id JOIN mail_screening s ON s.message=m.id WHERE p.account=? AND m.folder_id=? AND m.body_state='headers' AND m.size BETWEEN 1 AND 524288 AND s.inbound=1 AND s.reviewed=0 AND (s.flags & 1 !=0 OR ?) ORDER BY m.date DESC,m.id DESC LIMIT 2",params![account,folder,engine])?;
            for m in review {if !candidates.iter().any(|c| c["id"]==m["id"]){candidates.push(m);}}
            for m in candidates {
                if cancel.load(Ordering::Relaxed) || (offline && !on(&store::setting(&db,"offline_bodies",json!(false))?)) {
                    break;
                }
                if let Some(pos) = positions.get(s(&m, "uidl")) {
                    if client.command(&format!("RETR {pos}"))? {
                        let data = client.multiline(mime::MAX_MAIL, cancel)?;
                        let id = n(&m, "id");
                        if cancel.load(Ordering::Relaxed) { break; }
                        mime::store_raw(store, &db, &data, n(&m,"folder_id"), Some(account), Some(id), None)?;
                        if n(&m,"folder_id")==folder || rules::pending(&m) {
                            rules::incoming(&db, &[id], true)?;
                        }
                    }
                }
            }
            match crate::offline_mail::automatic(store,&db,account,cancel,progress,|job|job.run(true,|m|{
                let Some(pos)=positions.get(s(m,"uidl")) else {return Ok(None);};
                if !client.command(&format!("RETR {pos}"))? {return Ok(None);}
                Ok(Some(client.multiline(mime::MAX_MAIL,cancel)?))
            })){
                Ok(notices)=>issues.extend(notices),
                Err(error)=>issues.push(error.to_string()),
            }
        }
        let _ = client.command("QUIT");
    }
    let arrivals = crate::desktop_settings::Arrival::from_messages(&db,&arrival_ids)?;
    Ok(json!({"arrivals":arrivals,"imported":imported,"matched":matched,"issues":issues,"cancelled":cancel.load(Ordering::Relaxed)}))
}
fn position<S: Read + Write>(db: &rusqlite::Connection, client: &mut Session<S>, id: i64, stop: &AtomicBool) -> Result<u32> {
    let uid: String = db.query_row("SELECT uidl FROM pop_downloads WHERE message_id=?", [id], |r|r.get(0))?;
    client.listing("UIDL",stop)?.into_iter().find(|(_,v)|v==&uid).map(|(pos,_)|pos)
        .context("Diese Nachricht liegt nicht mehr auf dem POP3-Server.")
}
pub fn original_header(store: &Store, db: &rusqlite::Connection, a: &Value, m: &Value, stop: &AtomicBool) -> Result<Vec<u8>> {
    let mut client = connect(a,&credential(store,a)?)?;
    let pos = position(db,&mut client,n(m,"id"),stop)?;
    if client.command(&format!("TOP {pos} 0"))? {
        let header = client.multiline(mime::MAX_MAIL,stop)?;
        let _ = client.command("QUIT");
        return Ok(header);
    }
    ensure!(client.command(&format!("RETR {pos}"))?, "Der POP3-Server hat die Nachricht nicht geliefert.");
    let mut header = Vec::new();
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "Abruf des Original-Headers abgebrochen.");
        let line = client.line(mime::MAX_MAIL.saturating_sub(header.len()))?;
        ensure!(!matches!(line.as_slice(),b".\r\n"|b".\n"),"Der POP3-Server hat einen unvollständigen Header geliefert.");
        header.extend_from_slice(if line.starts_with(b".."){&line[1..]}else{&line});
        if matches!(line.as_slice(),b"\r\n"|b"\n") { return Ok(header); }
    }
}
pub fn body(store: &Store, a: &Value, m: &Value, cancel: &AtomicBool) -> Result<()> {
    ensure!(
        n(m, "size") <= mime::MAX_MAIL as i64,
        "Nachricht überschreitet 64 MiB."
    );
    let db = store.db()?;
    let mut client = connect(a, &credential(store, a)?)?;
    let pos = position(&db,&mut client,n(m,"id"),cancel)?;
    ensure!(
        client.command(&format!("RETR {pos}"))?,
        "POP3-Nachricht ist nicht mehr verfügbar."
    );
    let raw = client.multiline(mime::MAX_MAIL, cancel)?;
    mime::store_raw(
        store,
        &db,
        &raw,
        n(m, "folder_id"),
        Some(n(a, "id")),
        Some(n(m, "id")),
        None,
    )?;
    if s(m, "folder_kind") == "inbox" || rules::pending(m) {
        rules::incoming(&db, &[n(m, "id")], true)?;
    }
    let _ = client.command("QUIT");
    Ok(())
}

/// Preserve POP-only originals before the account stops using UIDL. The inbox rules are not run again.
pub(crate) fn cache_for_switch(store:&Store,account:&Value,ids:&[i64],stop:&AtomicBool,show:&dyn Fn(Value)) -> Result<()> {
    if ids.is_empty(){return Ok(());}
    let owner=n(account,"id");
    let db=store.db()?;
    let password=zeroize::Zeroizing::new(credential(store,account)?);
    let mut session=connect(account,&password)?;
    let positions:HashMap<_,_>=session.listing("UIDL",stop)?.into_iter().map(|(pos,key)|(key,pos)).collect();
    for (index,id) in ids.iter().enumerate() {
        crate::protocol_switch::check_stop(stop)?;
        let m=store::one(&db,"SELECT m.id,m.folder_id,m.subject,m.message_id,m.size,m.body_state,p.uidl FROM messages m LEFT JOIN pop_downloads p
            ON p.message_id=m.id AND p.account=m.account_id WHERE m.id=? AND m.account_id=?",params![id,owner])?;
        if s(&m,"body_state")!="headers"{continue;}
        show(json!({"label":"POP3-Inhalte lokal sichern","current":index,"total":ids.len()}));
        let pos=positions.get(s(&m,"uidl")).with_context(||format!("„{}“ ist beim POP3-Anbieter nicht mehr vollständig abrufbar. Das Postfach bleibt bei POP3.",s(&m,"subject")))?;
        ensure!(n(&m,"size")<=mime::MAX_MAIL as i64 && session.command(&format!("RETR {pos}"))?,"Die POP3-Nachricht konnte nicht vollständig übernommen werden.");
        let raw=session.multiline(mime::MAX_MAIL,stop)?;let h=mime::headers(&raw)?;
        ensure!(s(&m,"message_id").is_empty() || s(&h,"message_id").trim()==s(&m,"message_id").trim(),"Die POP3-Nachrichtenkennung hat sich geändert.");
        mime::store_raw(store,&db,&raw,n(&m,"folder_id"),Some(owner),Some(*id),None)?;
    }
    let _=session.command("QUIT");Ok(())
}
