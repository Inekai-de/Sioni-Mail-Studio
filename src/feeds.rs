use crate::store::{n, one, rows, s};
use anyhow::{bail, ensure, Context, Result};
use quick_xml::{events::Event, Reader};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Read,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
use url::Url;

fn web(raw: &str) -> Result<Url> {
    let u = Url::parse(raw.trim())?;
    ensure!(
        matches!(u.scheme(), "https" | "http")
            && u.has_host()
            && u.username().is_empty()
            && u.password().is_none()
            && matches!(u.port_or_known_default(), Some(80 | 443)),
        "Bitte eine öffentliche HTTP- oder HTTPS-Feedadresse eingeben."
    );
    Ok(u)
}
pub fn add(db: &Connection, v: &Value) -> Result<i64> {
    let url = web(s(v, "url"))?;
    let name = s(v, "name").trim();
    ensure!(name.len() <= 250, "Feedname zu lang.");
    let name = if name.is_empty() {
        url.host_str().unwrap_or("Newsfeed")
    } else {
        name
    };
    Ok(db.query_row("INSERT INTO feeds(name,url) VALUES(?,?) ON CONFLICT(url) DO UPDATE SET name=excluded.name RETURNING id",params![name,url.as_str()],|r|r.get(0))?)
}
pub fn list(db: &Connection) -> Result<Vec<Value>> {
    rows(db,"SELECT f.id,f.name,f.url,f.refreshed,coalesce(sum(i.unread),0) AS unread FROM feeds f LEFT JOIN feed_items i ON i.feed=f.id GROUP BY f.id ORDER BY f.name COLLATE NOCASE",[])
}
pub fn items(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    rows(db,"SELECT i.id,i.title,i.link,i.date,i.unread,i.starred,f.name FROM feed_items i JOIN feeds f ON f.id=i.feed WHERE (?1=0 OR f.id=?1) AND (?2='' OR instr(lower(i.title||' '||i.body),lower(?2))>0) AND (?3!='unread' OR i.unread=1) AND (?3!='star' OR i.starred=1) ORDER BY i.date DESC,i.id DESC LIMIT 100 OFFSET ?4",params![n(a,"feed"),s(a,"query"),s(a,"filter"),n(a,"offset").max(0)])
}
pub(crate) fn parse(data: &str, base: &Url) -> Result<Vec<Value>> {
    let mut reader = Reader::from_str(data);
    reader.config_mut().expand_empty_elements = true;
    let mut path = Vec::<String>::new();
    let mut fields = HashMap::<String, String>::new();
    let mut depth = 0;
    let mut result = Vec::new();
    let mut root = false;
    let mut closed = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) => {
                let name =
                    String::from_utf8(e.local_name().as_ref().to_vec())?.to_ascii_lowercase();
                if path.is_empty() {
                    ensure!(
                        !root && matches!(name.as_str(), "rss" | "rdf" | "feed"),
                        "Diese Adresse enthält keinen RSS- oder Atom-Feed."
                    );
                    root = true;
                }
                if depth == 0 && matches!(name.as_str(), "item" | "entry") {
                    depth = path.len() + 1;
                    fields.clear();
                }
                if depth > 0 && path.len() == depth && name == "link" {
                    let mut href = None;
                    let mut rel = None;
                    for att in e.attributes() {
                        let att = att?;
                        match att.key.as_ref() {
                            b"href" => href = Some(att.unescape_value()?.into_owned()),
                            b"rel" => rel = Some(att.unescape_value()?.into_owned()),
                            _ => (),
                        }
                    }
                    if rel.as_deref().is_none_or(|s| s == "alternate") {
                        if let Some(href) = href {
                            fields.insert("href".into(), href);
                        }
                    }
                }
                ensure!(path.len() < 48, "Feed zu tief verschachtelt.");
                path.push(name);
            }
            event @ (Event::Text(_) | Event::CData(_) | Event::GeneralRef(_)) => {
                if depth > 0 && path.len() > depth {
                    let key = &path[depth];
                    if matches!(
                        key.as_str(),
                        "title"
                            | "encoded"
                            | "content"
                            | "description"
                            | "summary"
                            | "id"
                            | "guid"
                            | "published"
                            | "pubdate"
                            | "date"
                            | "updated"
                            | "link"
                    ) {
                        let field = fields.entry(key.clone()).or_default();
                        match event {
                            Event::Text(e) => field.push_str(&e.decode()?),
                            Event::CData(e) => field.push_str(&e.decode()?),
                            Event::GeneralRef(e) => field.push_str(&quick_xml::escape::unescape(
                                &format!("&{};", e.decode()?),
                            )?),
                            _ => (),
                        }
                    }
                }
            }
            Event::End(_) => {
                if depth > 0 && depth == path.len() {
                    let get = |keys: &[&str]| {
                        keys.iter()
                            .filter_map(|k| fields.get(*k))
                            .map(|s| s.trim())
                            .find(|s| !s.is_empty())
                            .unwrap_or("")
                    };
                    let title = get(&["title"]);
                    let body = get(&["encoded", "content", "description", "summary"]);
                    let url = get(&["href", "link"]);
                    let link = if url.is_empty() {
                        None
                    } else {
                        base.join(url).ok().and_then(|u| web(u.as_str()).ok())
                    };
                    let raw_id = get(&["id", "guid"]);
                    let identity = if !raw_id.is_empty() {
                        raw_id.to_owned()
                    } else if let Some(u) = &link {
                        u.to_string()
                    } else {
                        crate::mime::digest(format!("{title}\n{body}").as_bytes())
                    };
                    let raw_date = get(&["published", "pubdate", "date", "updated"]);
                    let date = chrono::DateTime::parse_from_rfc3339(raw_date)
                        .or_else(|_| chrono::DateTime::parse_from_rfc2822(raw_date))
                        .ok()
                        .map(|d| d.to_utc().to_rfc3339())
                        .unwrap_or_default();
                    if !title.is_empty() || !body.is_empty() {
                        result.push(json!({"id":identity,"title":if title.is_empty(){"(Ohne Titel)"}else{title},"body":body,"link":link.map(String::from).unwrap_or_default(),"date":date}));
                    }
                    ensure!(result.len() <= 4000, "Der Feed enthält zu viele Einträge.");
                    depth = 0;
                }
                path.pop();
                if path.is_empty() {
                    closed = true;
                }
            }
            Event::DocType(_) => bail!("DTD-Deklarationen in Feeds werden nicht unterstützt."),
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(root && closed && path.is_empty(), "Unvollständiger Feed.");
    Ok(result)
}
pub fn sync(db: &Connection, id: i64, c: &AtomicBool) -> Result<Value> {
    let feed = one(db, "SELECT * FROM feeds WHERE id=?", [id])?;
    let agent = crate::images::agent()?;
    let mut url = web(s(&feed, "url"))?;
    let now = crate::store::now();
    for _ in 0..6 {
        ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
        let mut request = agent.get(url.as_str()).set(
            "Accept",
            "application/atom+xml, application/rss+xml, application/xml, text/xml",
        );
        if !s(&feed, "etag").is_empty() {
            request = request.set("If-None-Match", s(&feed, "etag"));
        }
        if !s(&feed, "modified").is_empty() {
            request = request.set("If-Modified-Since", s(&feed, "modified"));
        }
        let response = request.call()?;
        if response.status() == 304 {
            db.execute("UPDATE feeds SET refreshed=? WHERE id=?", params![now, id])?;
            return Ok(json!({"count":0}));
        }
        if matches!(response.status(), 301 | 302 | 303 | 307 | 308) {
            url = web(url
                .join(response.header("Location").context("Fehlendes Feedziel.")?)?
                .as_str())?;
            continue;
        }
        ensure!(
            response.status() == 200,
            "Der Server konnte den Feed nicht liefern."
        );
        let tag = response.header("ETag").unwrap_or("").to_owned();
        let modified = response.header("Last-Modified").unwrap_or("").to_owned();
        let mut body = Vec::new();
        response
            .into_reader()
            .take(4 * 1024 * 1024 + 1)
            .read_to_end(&mut body)?;
        ensure!(
            body.len() <= 4 * 1024 * 1024,
            "Der Feed überschreitet 4 MiB."
        );
        let decoded = std::str::from_utf8(&body)
            .map(std::borrow::Cow::Borrowed)
            .unwrap_or_else(|_| encoding_rs::WINDOWS_1252.decode(&body).0);
        let parsed = parse(&decoded, &url)?;
        let tx = db.unchecked_transaction()?;
        let mut count = 0;
        for item in parsed {
            if c.load(Ordering::Relaxed) {
                return Ok(json!({"cancelled":true,"count":0}));
            }
            let date = s(&item, "date");
            count+=tx.execute("INSERT OR IGNORE INTO feed_items(feed,identity,title,link,body,date) VALUES(?,?,?,?,?,?)",params![id,s(&item,"id"),s(&item,"title"),s(&item,"link"),s(&item,"body"),if date.is_empty(){&now}else{date}])?;
            tx.execute("UPDATE feed_items SET title=?,link=?,body=?,date=coalesce(nullif(?,''),date) WHERE feed=? AND identity=?",params![s(&item,"title"),s(&item,"link"),s(&item,"body"),date,id,s(&item,"id")])?;
        }
        tx.execute(
            "UPDATE feeds SET etag=?,modified=?,refreshed=? WHERE id=?",
            params![tag, modified, now, id],
        )?;
        tx.commit()?;
        return Ok(json!({"count":count}));
    }
    bail!("Zu viele Feedweiterleitungen.")
}
pub fn opml(db: &Connection, path: &Path, import: bool) -> Result<usize> {
    if !import {
        let feeds = list(db)?;
        let mut xml=String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><opml version=\"2.0\"><head><title>Sioni Newsfeeds</title></head><body>");
        for f in &feeds {
            xml.push_str(&format!(
                "<outline type=\"rss\" text=\"{}\" xmlUrl=\"{}\"/>",
                quick_xml::escape::escape(s(f, "name")),
                quick_xml::escape::escape(s(f, "url"))
            ));
        }
        xml.push_str("</body></opml>");
        let mut temp = tempfile::NamedTempFile::new_in(path.parent().context("Ziel fehlt.")?)?;
        use std::io::Write;
        temp.write_all(xml.as_bytes())?;
        temp.persist(path)?;
        return Ok(feeds.len());
    }
    ensure!(
        path.metadata()?.len() <= 2 * 1024 * 1024,
        "OPML-Datei zu groß."
    );
    let data = std::fs::read_to_string(path)?;
    let mut reader = Reader::from_str(&data);
    reader.config_mut().expand_empty_elements = true;
    let tx = db.unchecked_transaction()?;
    let mut count = 0;
    let mut found = false;
    loop {
        match reader.read_event()? {
            Event::Start(e) if e.local_name().as_ref() == b"opml" => found = true,
            Event::Start(e) if found && e.local_name().as_ref() == b"outline" => {
                let mut name = String::new();
                let mut link = String::new();
                for a in e.attributes() {
                    let a = a?;
                    match a.key.as_ref() {
                        b"text" | b"title" => name = a.unescape_value()?.into_owned(),
                        b"xmlUrl" => link = a.unescape_value()?.into_owned(),
                        _ => (),
                    }
                }
                if !link.is_empty() {
                    add(&tx, &json!({"name":name,"url":link}))?;
                    count += 1;
                    ensure!(count <= 2000, "Zu viele Feeds.");
                }
            }
            Event::DocType(_) => bail!("Ungültige OPML-Datei."),
            Event::Eof => break,
            _ => (),
        }
    }
    ensure!(found, "Keine OPML-Datei.");
    tx.commit()?;
    Ok(count)
}
