use crate::{contact_details, images, mime, store, transfer};
use std::collections::HashMap;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

const MAX_ENCODED: usize = 8 * 1024 * 1024;

pub fn property(left: &str) -> bool {
    left.split(';').next().unwrap_or("").rsplit('.').next()
        .is_some_and(|name| name.eq_ignore_ascii_case("PHOTO"))
}

pub fn legacy_base64(left: &str) -> bool {
    property(left) && left.split(';').any(|p| p.eq_ignore_ascii_case("ENCODING=BASE64") || p.eq_ignore_ascii_case("ENCODING=B") || p.eq_ignore_ascii_case("BASE64"))
}

struct Photo {
    format: &'static str,
    bytes: Vec<u8>,
}

impl Photo {
    fn decode(encoded: &str) -> Option<Self> {
        if encoded.len() > MAX_ENCODED + MAX_ENCODED / 16 { return None; }
        let mut clean: Vec<_> = encoded.bytes().filter(|c| !c.is_ascii_whitespace()).collect();
        if clean.is_empty() || clean.len() > MAX_ENCODED { return None; }
        while clean.len() % 4 != 0 { clean.push(b'='); }
        let bytes = STANDARD.decode(clean).ok()?;
        let format = images::raster_type(&bytes)?;
        Some(Self {format, bytes})
    }

    fn from_data_url(url: &str) -> Option<Self> {
        let (media, data) = url.split_once(',')?;
        let media = media.to_ascii_lowercase();
        if !media.starts_with("data:image/") || !media.split(';').skip(1).any(|p| p=="base64") { return None; }
        Self::decode(data)
    }

    fn from_card(raw: &str) -> Option<Self> {
        for line in transfer::unfolded(raw) {
            let Some((left, value)) = line.split_once(':') else { continue };
            if !property(left) { continue; }
            let photo = if value.get(..5).is_some_and(|s|s.eq_ignore_ascii_case("data:")) {
                Self::from_data_url(value)
            } else if legacy_base64(left) {
                Self::decode(value)
            } else { None };
            if photo.is_some() { return photo; }
        }
        None
    }

    fn data_url(&self) -> String {
        format!("data:image/{};base64,{}", self.format, STANDARD.encode(&self.bytes))
    }
}

pub fn key(raw: &str) -> String {
    Photo::from_card(raw).map(|photo|mime::digest(&photo.bytes)).unwrap_or_default()
}

pub fn validate_edit(data: &Value) -> Result<()> {
    if let Some(value) = data.get("photo_edit") {
        ensure!(value.is_null() || value.as_str().and_then(Photo::from_data_url).is_some(), "Bitte ein gültiges Kontaktfoto als JPG, PNG, GIF oder WebP auswählen.");
    }
    Ok(())
}

pub fn picture(db: &Connection, id: i64, expected: &str) -> Result<Value> {
    let raw: Option<String> = db.query_row("SELECT raw_vcard FROM contacts WHERE id=? AND photo_key=? AND photo_key<>''",params![id,expected],|r|r.get(0)).optional()?;
    Ok(raw.as_deref().and_then(Photo::from_card).map(|p|Value::String(p.data_url())).unwrap_or(Value::Null))
}

pub fn fold(line: &str) -> String {
    let mut out=String::with_capacity(line.len()); let mut width=0;
    for ch in line.chars() {
        if width+ch.len_utf8()>75 {out.push_str("\r\n ");width=1;}
        out.push(ch);width+=ch.len_utf8();
    }
    out
}

pub fn edited_line(value: &Value, version: &str) -> Option<String> {
    let photo=Photo::from_data_url(value.as_str()?)?;
    let encoded=STANDARD.encode(&photo.bytes);
    let line=match version.trim() {
        "4.0"=>format!("PHOTO:data:image/{};base64,{encoded}",photo.format),
        "2.1"=>format!("PHOTO;TYPE={};ENCODING=BASE64:{encoded}",photo.format.to_uppercase()),
        _=>format!("PHOTO;ENCODING=b;TYPE={}:{encoded}",photo.format.to_uppercase()),
    };
    Some(fold(&line))
}

pub fn fill_missing(db:&Connection,id:i64,incoming:&Value)->Result<i64>{
    let Some(picture)=Photo::from_card(store::s(incoming,"raw_vcard")) else{return Ok(id)};
    // A CardDAV resource is updated through its ETag-protected save operation.
    let existing:Option<String>=db.query_row("SELECT raw_vcard FROM contacts WHERE id=?1 AND photo_key='' AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='contacts' AND item=?1)",[id],|r|r.get(0)).optional()?;
    if let Some(raw)=existing{
        let mut data=store::one(db,"SELECT * FROM contacts WHERE id=?",[id])?;
        crate::contact_details::expand(&mut data);
        data["photo_edit"]=picture.data_url().into();
        let updated=crate::contact_details::render(&data,&raw,"");
        db.execute("UPDATE contacts SET raw_vcard=?,photo_key=? WHERE id=? AND photo_key=''",params![updated,mime::digest(&picture.bytes),id])?;
    }
    Ok(id)
}

pub fn migrate(db:&Connection)->Result<()>{
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('contacts') WHERE name='photo_key')",[],|r|r.get::<_,bool>(0))?{
        db.execute_batch("ALTER TABLE contacts ADD COLUMN photo_key TEXT NOT NULL DEFAULT ''")?;
    }
    db.execute_batch(include_str!("sender_photos.sql"))?;
    if store::setting(db,"contact_photos_indexed",json!(false))?==true{return Ok(());}
    let ids=store::rows(db,"SELECT id FROM contacts WHERE raw_vcard LIKE '%PHOTO%' AND photo_key=''",[])?;
    for row in ids {
        let id=row["id"].as_i64().context("Kontakt-ID fehlt.")?;
        let raw:String=db.query_row("SELECT raw_vcard FROM contacts WHERE id=?",[id],|r|r.get(0))?;
        let digest=key(&raw);
        if !digest.is_empty(){db.execute("UPDATE contacts SET photo_key=? WHERE id=?",params![digest,id])?;}
    }
    store::set(db,"contact_photos_indexed",&json!(true))
}


#[derive(Default)]
pub struct SenderDirectory {
    revision: String,
    // A shared address with conflicting pictures has no unique portrait.
    addresses: HashMap<String, Option<(i64, String)>>,
}

fn mailbox_key(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if !raw.contains('@') { return None; }
    let address = if raw.chars().any(|c| c.is_whitespace() || matches!(c, '<' | '>' | ',' | ';' | '(' | '"' | ':')) {
        let parsed = mailparse::addrparse(raw).ok()?;
        match &parsed[..] {
            [mailparse::MailAddr::Single(mail)] => mail.addr.trim().to_lowercase(),
            _ => return None,
        }
    } else {
        raw.to_lowercase()
    };
    let (local, domain) = address.rsplit_once('@')?;
    if local.is_empty() || domain.is_empty() { return None; }
    Some(address)
}

impl SenderDirectory {
    fn load(db: &Connection, revision: String) -> Result<Self> {
        let mut directory = Self { revision, addresses: HashMap::new() };
        let cards = store::rows(db, "SELECT id,email,photo_key,contact_details,
            CASE WHEN contact_details='' OR NOT json_valid(contact_details) THEN raw_vcard ELSE '' END AS raw_vcard
            FROM contacts WHERE photo_key<>'' ORDER BY id", [])?;
        for card in cards {
            let id = store::n(&card, "id");
            let key = store::s(&card, "photo_key");
            let details = serde_json::from_str(store::s(&card, "contact_details"))
                .unwrap_or_else(|_| contact_details::parse(store::s(&card, "raw_vcard")));
            let primary = store::s(&card, "email");
            for raw in contact_details::addresses(&details).iter().map(String::as_str).chain([primary]) {
                if let Some(address) = mailbox_key(raw) {
                    directory.addresses.entry(address).and_modify(|entry| {
                        if entry.as_ref().is_some_and(|(_, previous)| previous != key) { *entry = None; }
                    }).or_insert_with(|| Some((id, key.to_owned())));
                }
            }
        }
        Ok(directory)
    }
}

pub fn attach_senders<'a>(store: &store::Store, db: &Connection, rows: impl Iterator<Item=&'a mut Value>) -> Result<()> {
    let mut rows = rows.peekable();
    if rows.peek().is_none() { return Ok(()); }
    let mut cache = store.sender_photos.lock().map_err(|_| anyhow::anyhow!("Kontaktfotos konnten nicht zugeordnet werden."))?;
    // Read revision and contacts from the same SQLite snapshot, including during an import.
    let tx = db.unchecked_transaction()?;
    let revision: String = tx.query_row("SELECT revision FROM sender_photo_state WHERE id=1", [], |r| r.get(0))?;
    if cache.revision != revision { *cache = SenderDirectory::load(&tx, revision)?; }
    tx.commit()?;
    if cache.addresses.is_empty() { return Ok(()); }
    for row in rows {
        if let Some(Some((id, key))) = mailbox_key(store::s(row, "sender")).and_then(|a| cache.addresses.get(&a)) {
            row["sender_photo"] = json!({"id": id, "photo_key": key});
        }
    }
    Ok(())
}
