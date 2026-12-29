use crate::{
    organizer, profile,
    store::{self, n, one, rows, s, Store},
    transfer,
};
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use quick_xml::{events::Event, Reader};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashSet},
    io::Read,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use url::Url;

pub(crate) mod share;
#[path="offline_calendar.rs"]
pub(crate) mod offline;
pub(crate) static DAV_IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn table(kind: &str) -> Result<&'static str> {
    match kind {
        "events" => Ok("events"),
        "contacts" => Ok("contacts"),
        "tasks" => Ok("tasks"),
        _ => bail!("Unbekannter Sammlungstyp."),
    }
}
fn base_url(raw: &str) -> Result<Url> {
    let mut url = Url::parse(raw.trim())?;
    let tls = url.scheme() == "https";
    #[cfg(test)]
    let tls = tls || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1"));
    ensure!(
        tls && url.has_host()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "Bitte die HTTPS-Adresse der Kalender-, Aufgaben- oder Adressbuchsammlung eingeben."
    );
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| anyhow::anyhow!("Ungültige Adresse"))?
            .push("");
    }
    Ok(url)
}
fn child(base: &Url, raw: &str) -> Result<Url> {
    let target = base.join(raw)?;
    let relative = target.path().strip_prefix(base.path());
    ensure!(
        target.origin() == base.origin()
            && target.username().is_empty()
            && target.password().is_none()
            && target.query().is_none()
            && target.fragment().is_none()
            && relative.is_some_and(|r| !r.is_empty() && !r.contains('/')),
        "Der Server lieferte einen Pfad außerhalb der Sammlung."
    );
    Ok(target)
}
struct Client {
    agent: ureq::Agent,
    base: Url,
    auth: Option<String>,
}
impl Client {
    fn new(src: &Value, secret: &str) -> Result<Self> {
        let auth = (!s(src, "username").is_empty()).then(|| {
            format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{secret}", s(src, "username")))
            )
        });
        let agent = ureq::AgentBuilder::new()
            .redirects(0)
            .timeout_connect(Duration::from_secs(7))
            .timeout(Duration::from_secs(24))
            .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
            .build();
        Ok(Self {
            agent,
            base: base_url(s(src, "url"))?,
            auth,
        })
    }
    fn request(&self, method: &str, url: &Url) -> ureq::Request {
        let r = self.agent.request(method, url.as_str());
        if let Some(auth) = &self.auth {
            r.set("Authorization", auth)
        } else {
            r
        }
    }
    fn listing(&self, kind: &str) -> Result<BTreeMap<String, String>> {
        let request = self
            .request("PROPFIND", &self.base)
            .set("Depth", "1")
            .set("Content-Type", "application/xml; charset=utf-8");
        let response=request.send_string(r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:" xmlns:c="urn:ietf:params:xml:ns:caldav"><d:prop><d:resourcetype/><d:getetag/><c:supported-calendar-component-set/></d:prop></d:propfind>"#)?;
        ensure!(
            response.status() == 207,
            "Der Server bietet hier keine DAV-Sammlung an."
        );
        let xml = text(response, 8 * 1024 * 1024)?;
        let mut output = BTreeMap::new();
        let mut found = false;
        for item in parse_listing(&xml)? {
            let target = self.base.join(&item.href)?;
            if target.origin() == self.base.origin()
                && target.path().trim_end_matches('/') == self.base.path().trim_end_matches('/')
            {
                if kind != "contacts" && item.component_set {
                    ensure!(
                        item.components
                            .contains(if kind == "tasks" { "VTODO" } else { "VEVENT" }),
                        "Diese Sammlung unterstützt keine {}.",
                        if kind == "tasks" {
                            "Aufgaben (VTODO)"
                        } else {
                            "Termine (VEVENT)"
                        }
                    );
                }
                found = item.types.contains(if kind != "contacts" {
                    "calendar"
                } else {
                    "addressbook"
                });
            } else if !item.types.contains("collection") && !item.etag.is_empty() {
                let url = child(&self.base, &item.href)?;
                output.insert(url.into(), item.etag);
            } else if !item.types.contains("collection") {
                bail!("Der Server liefert keinen Versionsstand (ETag). Der lokale Bestand wurde beibehalten.");
            }
        }
        ensure!(
            found,
            "Die URL muss direkt auf einen CalDAV-Kalender oder ein CardDAV-Adressbuch zeigen."
        );
        Ok(output)
    }
    fn fetch(&self, href: &str) -> Result<(String, String)> {
        let r = self.request("GET", &child(&self.base, href)?).call()?;
        ensure!(
            r.status() == 200,
            "Die Ressource konnte nicht gelesen werden."
        );
        let etag = r.header("ETag").unwrap_or("").to_owned();
        Ok((etag, text(r, 6 * 1024 * 1024)?))
    }
}
fn text(response: ureq::Response, limit: usize) -> Result<String> {
    let mut value = Vec::new();
    response
        .into_reader()
        .take(limit as u64 + 1)
        .read_to_end(&mut value)?;
    ensure!(value.len() <= limit, "DAV-Antwort ist zu groß.");
    Ok(String::from_utf8(value)?)
}
#[derive(Default)]
struct Entry {
    href: String,
    etag: String,
    types: HashSet<String>,
    components: HashSet<String>,
    component_set: bool,
}
fn parse_listing(xml: &str) -> Result<Vec<Entry>> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let mut path = Vec::<String>::new();
    let mut buf = String::new();
    let mut current = Entry::default();
    let mut prop = Entry::default();
    let mut status = String::new();
    let mut result = Vec::new();
    let mut closed = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                let name = std::str::from_utf8(e.local_name().as_ref())?.to_owned();
                if path.is_empty() {
                    ensure!(name == "multistatus" && !closed, "Ungültige DAV-Antwort.");
                }
                if name == "response" {
                    current = Entry::default();
                }
                if name == "propstat" {
                    prop = Entry::default();
                    status.clear();
                }
                if name == "supported-calendar-component-set" {
                    prop.component_set = true;
                }
                if name == "comp"
                    && path
                        .last()
                        .is_some_and(|k| k == "supported-calendar-component-set")
                {
                    for a in e.attributes() {
                        let a = a?;
                        if a.key.as_ref() == b"name" {
                            prop.components.insert(
                                a.decode_and_unescape_value(reader.decoder())?
                                    .to_uppercase(),
                            );
                        }
                    }
                }
                if path.last().is_some_and(|k| k == "resourcetype") {
                    prop.types.insert(name.clone());
                }
                ensure!(path.len() < 40, "DAV-Antwort ist zu tief verschachtelt.");
                path.push(name);
                buf.clear();
            }
            Event::Text(e) => buf.push_str(&e.decode()?),
            Event::CData(e) => buf.push_str(&e.decode()?),
            Event::GeneralRef(e) => {
                buf.push_str(&quick_xml::escape::unescape(&format!("&{};", e.decode()?))?)
            }
            Event::End(_) => {
                let name = path.pop().context("Unvollständige DAV-Antwort.")?;
                let parent = path.last().map(String::as_str).unwrap_or("");
                match (name.as_str(), parent) {
                    ("href", "response") => current.href = buf.trim().into(),
                    ("getetag", "prop") => prop.etag = buf.trim().into(),
                    ("status", "propstat") => status = buf.trim().into(),
                    ("status", "response") => ensure!(
                        buf.split_whitespace().nth(1) == Some("200"),
                        "Der Server meldet eine unvollständige Sammlung."
                    ),
                    ("propstat", "response") => {
                        if status.split_whitespace().nth(1) == Some("200") {
                            if !prop.etag.is_empty() {
                                current.etag = std::mem::take(&mut prop.etag);
                            }
                            current.types.extend(prop.types.drain());
                            current.components.extend(prop.components.drain());
                            current.component_set |= prop.component_set;
                        }
                    }
                    ("response", "multistatus") => {
                        ensure!(
                            !current.href.is_empty() && result.len() < 25000,
                            "Ungültige oder zu große DAV-Sammlung."
                        );
                        result.push(std::mem::take(&mut current));
                    }
                    ("multistatus", "") => closed = true,
                    _ => (),
                }
                buf.clear();
            }
            Event::DocType(_) => bail!("Ungültige XML-Deklaration."),
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(closed && path.is_empty(), "Unvollständige DAV-Auflistung.");
    Ok(result)
}
pub fn sources(db: &Connection) -> Result<Vec<Value>> {
    rows(
        db,
        "SELECT s.*,(SELECT count(*) FROM offline_calendar q JOIN dav_objects o ON o.id=q.object WHERE o.source=s.id) AS calendar_pending,
        (SELECT count(*) FROM offline_calendar q JOIN dav_objects o ON o.id=q.object WHERE o.source=s.id AND q.attempted=1) AS calendar_blocked,
        m.calendar_id AS ms_calendar,m.editable AS ms_editable,m.owner AS ms_owner,coalesce((SELECT capable FROM ms_meeting_options WHERE source=s.id),0) AS ms_teams,coalesce((SELECT enabled FROM ms_meeting_options WHERE source=s.id),0) AS ms_teams_default FROM dav_sources s LEFT JOIN ms_calendars m ON m.source=s.id ORDER BY s.name COLLATE NOCASE",
        [],
    )
}
pub fn save_source(store: &Store, v: &Value) -> Result<i64> {
    let _guard = DAV_IO.lock().unwrap_or_else(|e| e.into_inner());
    save_source_locked(store, v)
}
fn save_source_locked(store: &Store, v: &Value) -> Result<i64> {
    let name = s(v, "name").trim();
    let kind = table(s(v, "kind"))?;
    ensure!(
        !name.is_empty() && !s(v, "username").contains(':'),
        "Namen und Benutzer prüfen."
    );
    let url = base_url(s(v, "url"))?.to_string();
    let db = store.db()?;
    let id = n(v, "id");
    ensure!(id==0 || crate::ms_calendar::source(&db,id)?.is_none(),"Microsoft-Kalender bitte über Microsoft verbinden.");
    if id>0 && offline::queued(&db,id)? {
        let old=one(&db,"SELECT username FROM dav_sources WHERE id=?",[id])?;
        ensure!(s(&old,"username")==s(v,"username"),"Bitte zuerst die vorgemerkten Kalenderänderungen klären.");
    }
    let password = if id > 0 && s(v, "password").is_empty() {
        let old = one(&db, "SELECT * FROM dav_sources WHERE id=?", [id])?;
        ensure!(
            s(&old, "url") == url
                && s(&old, "username") == s(v, "username")
                && s(&old, "kind") == kind,
            "Für eine andere Sammlung eine neue Verbindung anlegen."
        );
        profile::secret(&store.root, &format!("dav:{id}"))?.unwrap_or_default()
    } else {
        s(v, "password").to_owned()
    };
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM dav_sources s JOIN ms_calendars m ON m.source=s.id WHERE s.url=?)",[&url],|r|r.get::<_,bool>(0))?,"Microsoft-Kalender bitte über Microsoft verbinden.");
    let client = Client::new(v, &password)?;
    client.listing(kind)?;
    let tx = db.unchecked_transaction()?;
    let target = if id > 0 {
        ensure!(
            tx.execute(
                "UPDATE dav_sources SET name=?,username=? WHERE id=? AND url=? AND kind=?",
                params![name, s(v, "username"), id, url, kind]
            )? == 1,
            "Bitte eine neue Verbindung anlegen."
        );
        id
    } else {
        tx.execute(
            "INSERT INTO dav_sources(kind,name,url,username) VALUES(?,?,?,?)",
            params![kind, name, url, s(v, "username")],
        )?;
        tx.last_insert_rowid()
    };
    if !password.is_empty() {
        profile::save_secret(&store.root, &format!("dav:{target}"), Some(&password))?;
    }
    tx.commit()?;
    Ok(target)
}
fn client(store: &Store, db: &Connection, id: i64) -> Result<(Value, Client)> {
    let src = one(db, "SELECT * FROM dav_sources WHERE id=?", [id])?;
    let password = profile::secret(&store.root, &format!("dav:{id}"))?.unwrap_or_default();
    let client = Client::new(&src, &password)?;
    Ok((src, client))
}
pub(crate) fn remove_object(db: &Connection, id: i64) -> Result<()> {
    for l in rows(db, "SELECT kind,item FROM dav_links WHERE object=?", [id])? {
        organizer::delete(db, table(s(&l, "kind"))?, n(&l, "item"))?;
    }
    db.execute("DELETE FROM dav_objects WHERE id=?", [id])?;
    Ok(())
}
pub fn disconnect(store: &Store, id: i64) -> Result<()> {
    let _guard = DAV_IO.lock().unwrap_or_else(|e| e.into_inner());
    let db = store.db()?;
    let tx = db.unchecked_transaction()?;
    ensure!(!offline::queued(&tx,id)?,"Bitte zuerst die vorgemerkten Kalenderänderungen klären.");
    let ms=crate::ms_calendar::source(&tx,id)?;
    for obj in rows(&tx, "SELECT id FROM dav_objects WHERE source=?", [id])? {
        remove_object(&tx, n(&obj, "id"))?;
    }
    let book=format!("dav:{id}");
    tx.execute("DELETE FROM calendar_appearance WHERE key=?",[&book])?;
    if store::setting(&tx,"calendar_default",json!("main"))?==book {store::set(&tx,"calendar_default",&json!("main"))?;}
    if id>0 { crate::calendar_share::end_source(&tx,id)?; }
    tx.execute("DELETE FROM dav_sources WHERE id=?", [id])?;
    crate::calendar_books::forget_order(&tx)?;
    tx.commit()?;
    if let Some(ms)=ms {crate::ms_calendar::release_grant(store,&db,s(&ms,"grant_id"))?;} else {
        profile::save_secret(&store.root, &format!("dav:{id}"), None)?;
    }
    Ok(())
}
pub(crate) fn parse_items(kind: &str, body: &str) -> Result<Vec<Value>> {
    let tmp = Connection::open_in_memory()?;
    tmp.execute_batch(include_str!("schema.sql"))?;
    transfer::import_cards(&tmp, body)?;
    let items = organizer::list(&tmp, kind)?;
    if items.is_empty() {
        let other = if kind == "tasks" { "events" } else { "tasks" };
        ensure!(
            kind != "contacts"
                && body.trim_end().ends_with("END:VCALENDAR")
                && !organizer::list(&tmp, other)?.is_empty(),
            "Das DAV-Objekt enthält keinen passenden Kontakt, Termin oder Aufgabe."
        );
    }
    Ok(items)
}
fn install(db: &Connection, src: &Value, href: &str, etag: &str, body: &str) -> Result<Vec<i64>> {
    let kind = table(s(src, "kind"))?;
    let items = parse_items(kind, body)?;
    let tx = db.unchecked_transaction()?;
    let oid:i64=tx.query_row("INSERT INTO dav_objects(source,href,etag,body) VALUES(?,?,?,?) ON CONFLICT(source,href) DO UPDATE SET etag=excluded.etag,body=excluded.body RETURNING id",params![n(src,"id"),href,etag,body],|r|r.get(0))?;
    let mut keep = Vec::new();
    for (index, mut item) in items.into_iter().enumerate() {
        let meta: Value = serde_json::from_str(s(
            &item,
            if kind == "tasks" {
                "task_metadata"
            } else {
                "metadata"
            },
        ))
        .unwrap_or(Value::Null);
        let slot = if matches!(kind, "events" | "tasks") && !s(&item, "uid").is_empty() {
            format!("{}|{}", s(&item, "uid"), s(&meta, "recurrence_id"))
        } else {
            index.to_string()
        };
        let old: Option<i64> = tx
            .query_row(
                "SELECT item FROM dav_links WHERE object=? AND slot=?",
                params![oid, slot],
                |r| r.get(0),
            )
            .optional()?;
        item["id"] = old.unwrap_or(0).into();
        if kind == "events" {
            // The selected display colour belongs to this device, including after a DAV refresh.
            if let Some(fields) = item.as_object_mut() { fields.remove("color"); fields.remove("category"); }
        }
        let local = if kind == "tasks" {
            item["due"] = item["due_original"].clone();
            crate::task_format::install(&tx, &item)?
        } else {
            organizer::save(&tx, kind, &item)?
        };
        if kind == "events" {
            tx.execute(
                "UPDATE events SET uid=?,ical_raw=?,metadata=?,calendar_private=NULL,meeting_type='' WHERE id=?",
                params![
                    s(&item, "uid"),
                    s(&item, "ical_raw"),
                    s(&item, "metadata"),
                    local
                ],
            )?;
        } else if kind == "contacts" {
            tx.execute(
                "UPDATE contacts SET raw_vcard=? WHERE id=?",
                params![s(&item, "raw_vcard"), local],
            )?;
        }
        tx.execute(
            "INSERT OR IGNORE INTO dav_links VALUES(?,?,?,?)",
            params![oid, kind, local, slot],
        )?;
        keep.push(local);
    }
    for old in rows(&tx, "SELECT item FROM dav_links WHERE object=?", [oid])? {
        let id = n(&old, "item");
        if !keep.contains(&id) {
            organizer::delete(&tx, kind, id)?;
            tx.execute(
                "DELETE FROM dav_links WHERE object=? AND item=?",
                params![oid, id],
            )?;
        }
    }
    tx.commit()?;
    Ok(keep)
}
pub fn sync(store: &Store, id: i64, c: &AtomicBool, progress: &dyn Fn(Value)) -> Result<Value> {
    let _guard = DAV_IO.lock().unwrap_or_else(|e| e.into_inner());
    let db = store.db()?;
    if offline::queued(&db,id)? {
        let sent=offline::flush(store,&db,id,c,None)?;
        if offline::queued(&db,id)? {
            return Ok(json!({"count":sent,"remaining":0,"issues":["Bitte zuerst die vorgemerkten Kalenderänderungen klären."]}));
        }
    }
    if let Some(ms)=crate::ms_calendar::source(&db,id)? {
        return crate::ms_calendar::sync(store,&db,&ms,c,progress);
    }
    let (src, client) = client(store, &db, id)?;
    let remote = client.listing(s(&src, "kind"))?;
    let known = rows(
        &db,
        "SELECT id,href,etag FROM dav_objects WHERE source=?",
        [id],
    )?;
    let by_href: BTreeMap<_, _> = known.iter().map(|v| (s(v, "href"), s(v, "etag"))).collect();
    let mut count = 0;
    let mut issues = Vec::new();
    let mut remaining = 0;
    for (href, etag) in &remote {
        if c.load(Ordering::Relaxed) {
            return Ok(json!({"cancelled":true,"count":count}));
        }
        if by_href.get(href.as_str()) == Some(&etag.as_str()) {
            continue;
        }
        if count >= 100 {
            remaining += 1;
            continue;
        }
        let result = (|| -> Result<()> {
            let (server, body) = client.fetch(href)?;
            install(
                &db,
                &src,
                href,
                if server.is_empty() { etag } else { &server },
                &body,
            )?;
            Ok(())
        })();
        match result {
            Ok(_) => count += 1,
            Err(e) => {
                if issues.len() < 8 {
                    issues.push(format!("{e:#}"));
                }
            }
        }
        if count % 10 == 0 {
            progress(json!({"label":format!("{} · {} übernommen",s(&src,"name"),count)}));
        }
    }
    let tx = db.unchecked_transaction()?;
    for obj in known {
        if !remote.contains_key(s(&obj, "href")) {
            remove_object(&tx, n(&obj, "id"))?;
        }
    }
    tx.execute(
        "UPDATE dav_sources SET last_sync=? WHERE id=?",
        params![store::now(), id],
    )?;
    tx.commit()?;
    Ok(json!({"count":count,"issues":issues,"remaining":remaining}))
}

fn linked(db: &Connection, kind: &str, id: i64) -> Result<Option<Value>> {
    Ok(rows(db,"SELECT o.*,s.name AS collection,(SELECT count(*) FROM dav_links other WHERE other.object=o.id) AS parts
        FROM dav_links l JOIN dav_objects o ON o.id=l.object JOIN dav_sources s ON s.id=o.source WHERE l.kind=? AND l.item=?",params![kind,id])?.pop())
}
fn render(kind: &str, v: &Value, original: &str, uid: &str) -> Result<String> {
    use transfer::{calendar_field, esc, merge_component};
    if kind == "tasks" {
        return crate::task_format::calendar(v);
    }
    if kind=="contacts"{return Ok(crate::contact_details::render(v,v["raw_vcard"].as_str().unwrap_or(original),uid));}
    let kind_name="VEVENT";
    let base=if original.is_empty(){format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Sioni//Mail Studio//DE\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",chrono::Utc::now().format("%Y%m%dT%H%M%SZ"))}else{original.replace("\r\n","\n").replace('\n',"\r\n")};
    let begin = format!("BEGIN:{kind_name}\r\n");
    let end = format!("END:{kind_name}\r\n");
    let pos = base.find(&begin).context("Komponente fehlt.")?;
    let stop = base[pos..]
        .find(end.trim_end())
        .context("Komponente ist unvollständig.")?
        + pos
        + end.trim_end().len();
    ensure!(
        !base[stop..].contains(&begin),
        "Zusammengehörige Serienausnahmen werden hier schreibgeschützt angezeigt."
    );
    let fields = {
        ensure!(
            !s(v, "title").trim().is_empty()
                && !s(v, "start").is_empty()
                && (s(v, "end").is_empty() || s(v, "start") <= s(v, "end")),
            "Titel und Zeitraum prüfen."
        );
        let dates = |k| {
            let d = calendar_field(s(v, k));
            if d.len() == 13 && d.contains('T') {
                format!("{d}00")
            } else {
                d
            }
        };
        let recur = s(v, "recurrence");
        ensure!(!recur.contains(['\r', '\n']), "Ungültige Wiederholung.");
        let mut fields = vec![
            ("SUMMARY", esc(s(v, "title"))),
            ("DTSTART", dates("start")),
            ("DTEND", dates("end")),
            ("LOCATION", esc(s(v, "location"))),
            ("DESCRIPTION", esc(s(v, "description"))),
            ("RRULE", recur.to_owned()),
        ];
        fields.extend(organizer::status_fields(v));
        if v.get("priority").is_some() { fields.push(("PRIORITY",transfer::priority_field(v))); }
        if !s(v,"end").is_empty() { fields.push(("DURATION",String::new())); }
        fields
    };
    let mut updated = merge_component(&base[pos..stop], kind_name, &fields);
    if kind == "events" && store::on(&v["all_day"]) {
        updated = updated
            .lines()
            .map(|line| {
                if let Some((key, date)) = line.split_once(':') {
                    let field = key.split(';').next().unwrap_or(key);
                    if matches!(field, "DTSTART" | "DTEND") {
                        return format!("{field};VALUE=DATE:{date}");
                    }
                }
                line.to_owned()
            })
            .collect::<Vec<_>>()
            .join("\r\n");
    }
    Ok(format!(
        "{}{}{}",
        &base[..pos],
        updated.trim_end(),
        &base[stop..]
    ))
}
fn checked_response(r: Result<ureq::Response, ureq::Error>) -> Result<ureq::Response> {
    match r {Ok(r) if (200..300).contains(&r.status())=>Ok(r),Ok(_)=>bail!("Der Server hat die Änderung nicht bestätigt."),
        Err(ureq::Error::Status(412,_))=>bail!("Die Serverversion wurde geändert. Bitte die Sammlung aktualisieren und die Änderung erneut prüfen."),
        Err(e)=>Err(e.into())}
}
pub fn save_item(store: &Store, kind: &str, v: &Value) -> Result<i64> {
    if kind=="events" {
        organizer::validate_status(v)?;
        if v.get("review_followup").is_some(){
            ensure!(n(v,"id")==0 && n(v,"dav_source")==0,"Bitte einen neuen lokalen Folgetermin wählen.");
        }
    }
    let _guard = DAV_IO.lock().unwrap_or_else(|e| e.into_inner());
    let db = store.db()?;
    let id = n(v, "id");
    let original = linked(&db, kind, id)?;
    if kind=="events" && original.is_some() {
        ensure!(v["local_calendar"].is_null() && v.get("from_calendar").is_none(),
            "Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.");
    }
    let source = original
        .as_ref()
        .map(|v| n(v, "source"))
        .unwrap_or(n(v, "dav_source"));
    if v["follow24"]==true{
        ensure!(kind=="events" && source>0 && id==0 && crate::ms_calendar::source(&db,source)?.is_none() && !crate::inbox_focus::offline(&db)? && !store::on(&v["offline_calendar"]),"Nur CalDAV im Onlinemodus.");
        ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM events e JOIN dav_links l ON l.kind='events' AND l.item=e.id JOIN dav_objects o ON o.id=l.object WHERE o.source=? AND e.start=? AND e.title=?)",params![source,s(v,"start"),s(v,"title")],|r|r.get::<_,bool>(0))?,"Termin schon vorhanden.");
    }
    if source == 0 {
        return if kind == "events" {
            crate::calendar_moves::save_local(&db,v)
        } else if kind == "tasks" {
            crate::planning::save_task(&db, v)
        } else {
            organizer::save(&db, kind, v)
        };
    }
    ensure!(
        id == 0 || original.is_some(),
        "Dieser lokale Eintrag gehört nicht zur Sammlung."
    );
    if kind=="events" && (store::on(&v["offline_calendar"]) || crate::inbox_focus::offline(&db)? || offline::pending(&db,original.as_ref())?) {
        return offline::stage(&db,source,id,original.as_ref(),s(v,"dav_etag"),Some(v));
    }
    if let Some(ms)=crate::ms_calendar::source(&db,source)? {
        ensure!(kind=="events","Sammlungstyp passt nicht.");
        return crate::ms_calendar::save(store,&db,&ms,v,original.as_ref());
    }
    let (src, client) = client(store, &db, source)?;
    ensure!(s(&src, "kind") == table(kind)?, "Sammlungstyp passt nicht.");
    let uid = if id == 0 {
        uuid::Uuid::parse_str(s(v, "resource_token"))?.to_string()
    } else {
        uuid::Uuid::new_v4().to_string()
    };
    let (href, etag, body) = if let Some(o) = &original {
        let etag = s(o, "etag");
        ensure!(
            n(o, "parts") == 1,
            "Serien mit einzelnen Ausnahmen lassen sich hier nur lesen."
        );
        ensure!(
            !etag.is_empty() && !etag.starts_with("W/") && etag == s(v, "dav_etag"),
            "Die Version hat sich geändert oder ist schreibgeschützt. Bitte neu öffnen."
        );
        (child(&client.base, s(o, "href"))?, etag, s(o, "body"))
    } else {
        (
            child(
                &client.base,
                &format!("{uid}.{}", if kind == "contacts" { "vcf" } else { "ics" }),
            )?,
            "",
            "",
        )
    };
    let task;
    let data = if kind == "tasks" {
        task = crate::task_format::editable(&db, id, v, &uid)?;
        &task
    } else {
        v
    };
    let contact;
    let data=if kind=="contacts"{contact=crate::contact_details::prepare(&db,data)?;&contact}else{data};
    let content = render(kind, data, body, &uid)?;
    let req = client.request("PUT", &href).set(
        "Content-Type",
        if kind == "contacts" {
            "text/vcard; charset=utf-8"
        } else {
            "text/calendar; charset=utf-8"
        },
    );
    let req = if original.is_some() {
        req.set("If-Match", etag)
    } else {
        req.set("If-None-Match", "*")
    };
    let r = checked_response(req.send_string(&content))?;
    let (tag, body) = if let Some(tag) = r.header("etag").filter(|v| !v.is_empty()) {
        (tag.to_owned(), content)
    } else {
        client.fetch(href.as_str())?
    };
    let ids = install(&db, &src, href.as_str(), &tag, &body)?;
    if kind == "events" {
        if let Some(id) = ids.first() {
            organizer::save_event_appearance(&db, *id, data)?;
        }
    }
    if kind == "tasks" {
        if let Some(local) = ids.first() {
            if let Some(mid) = data["source_message"].as_i64().filter(|v| *v > 0) {
                db.execute("UPDATE task_details SET source_message=? WHERE task=? AND EXISTS(SELECT 1 FROM messages WHERE id=?)",params![mid,local,mid])?;
            }
        }
    }
    ids.first()
        .copied()
        .context("Serverantwort enthält keinen Eintrag.")
}
#[cfg(test)]
pub fn delete_item(store: &Store, kind: &str, id: i64, expected: &str) -> Result<()> {
    delete_when(store,kind,id,expected,false)
}
pub fn delete_when(store: &Store, kind: &str, id: i64, expected: &str, disconnected: bool) -> Result<()> {
    let _guard = DAV_IO.lock().unwrap_or_else(|e| e.into_inner());
    let db = store.db()?;
    let Some(o) = linked(&db, kind, id)? else {
        ensure!(kind!="events" || expected.is_empty(),"Bitte die Sammlung aktualisieren.");
        if kind=="events" {return crate::calendar_actions::history::remove_single(&db,id);}
        return organizer::delete(&db, kind, id);
    };
    if kind=="events" && (disconnected || crate::inbox_focus::offline(&db)? || offline::pending(&db,Some(&o))?) {
        offline::stage(&db,n(&o,"source"),id,Some(&o),expected,None)?;
        return Ok(());
    }
    if let Some(ms)=crate::ms_calendar::source(&db,n(&o,"source"))? {
        ensure!(kind=="events","Sammlungstyp passt nicht.");
        return crate::ms_calendar::delete(store,&db,&ms,&o,expected);
    }
    ensure!(
        n(&o, "parts") == 1
            && !expected.is_empty()
            && !expected.starts_with("W/")
            && s(&o, "etag") == expected,
        "Diese Version lässt sich nicht löschen. Bitte die Sammlung aktualisieren."
    );
    let (_, client) = client(store, &db, n(&o, "source"))?;
    checked_response(
        client
            .request("DELETE", &child(&client.base, s(&o, "href"))?)
            .set("If-Match", expected)
            .call(),
    )?;
    let tx = db.unchecked_transaction()?;
    remove_object(&tx, n(&o, "id"))?;
    tx.commit()?;
    Ok(())
}
