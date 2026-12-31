use crate::store::{n, now, one, s, Store};
use anyhow::{anyhow, bail, ensure, Context, Result};
use mailparse::{DispositionType, MailHeaderMap, ParsedMail};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{fmt::Write as _, fs, io::Write, path::Path};
use tempfile::NamedTempFile;

pub(crate) mod reading;

pub(crate) static MAIL_FILES: std::sync::Mutex<()> = std::sync::Mutex::new(());
pub fn file_references(db: &Connection, id: i64) -> Result<Vec<String>> {
    let mut stmt=db.prepare_cached("SELECT raw_path FROM messages WHERE id=? AND raw_path<>'' UNION SELECT path FROM attachments WHERE message_id=?")?;
    let names = stmt
        .query_map([id, id], |r| r.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names)
}
pub fn remove_unreferenced(store: &Store, db: &Connection, paths: &[String]) -> Result<()> {
    let _lock = MAIL_FILES.lock().unwrap_or_else(|e| e.into_inner());
    remove_unused_files(store, db, paths)
}
fn remove_unused_files(store: &Store, db: &Connection, paths: &[String]) -> Result<()> {
    for path in paths {
        let Some((group, _)) = path.split_once('/') else {
            continue;
        };
        if !matches!(group, "raw" | "attachments") {
            continue;
        }
        if db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE raw_path=?) OR EXISTS(SELECT 1 FROM attachments WHERE path=?)",[path,path],|r|r.get::<_,bool>(0))?{continue}
        if crate::backup::defer_removal(store,path){continue;}
        if let Ok(file) = store.local_file(path, group) {
            match fs::remove_file(&file) {
                Ok(()) => (),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            if group == "attachments" {
                if let Some(parent) = file.parent().filter(|p| *p != store.root.join(group)) {
                    let _ = fs::remove_dir(parent);
                }
            }
        }
    }
    Ok(())
}

// Rust slices and byte vectors cannot exceed the addressable size.
// Do not use a fixed application quota for mail or inline resources.
pub const MAX_MAIL: usize = isize::MAX as usize;
pub fn digest(data: &[u8]) -> String {
    let mut st = String::with_capacity(64);
    for b in Sha256::digest(data) {
        write!(&mut st, "{b:02x}").unwrap();
    }
    st
}
pub fn clean_name(value: &str) -> String {
    let leaf = value.rsplit(['\\', '/']).next().unwrap_or("");
    let mut title: String = leaf
        .chars()
        .map(|c| {
            if c.is_control() || crate::protection::bidi(c) || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    title = title.trim_matches([' ', '.']).to_string();
    if title.is_empty() {
        return "Anhang".into();
    }
    // Keep the true final suffix visible, even with very long Unicode names.
    if title.encode_utf16().count() > 150 {
        let suffix = title.rfind('.').map(|i| &title[i..])
            .filter(|s| s.encode_utf16().count() <= 32).unwrap_or(".bin");
        let mut left = 150 - suffix.encode_utf16().count();
        let mut short = String::new();
        for c in title.chars() {
            if c.len_utf16() > left { break; }
            left -= c.len_utf16();
            short.push(c);
        }
        short.push_str(suffix);
        title = short;
    }
    let stem = title.split('.').next().unwrap().trim_end().to_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ((stem.starts_with("LPT") || stem.starts_with("COM")) && stem.chars().count() == 4)
    {
        title.insert(0, '_')
    }
    title
}
pub fn address(header: &str) -> (String, String) {
    if let Ok(addrs) = mailparse::addrparse(header) {
        if let Some(mailparse::MailAddr::Single(a)) = addrs.first() {
            return (a.addr.clone(), a.display_name.clone().unwrap_or_default());
        }
    }
    (header.trim().to_string(), String::new())
}
pub fn headers(raw: &[u8]) -> Result<Value> {
    let (h, _) = mailparse::parse_headers(raw)?;
    let get = |k: &str| h.get_first_value(k).unwrap_or_default();
    let from_fields = h.get_all_values("From");
    let from_value = from_fields.join(", ");
    let single_from = mailparse::addrparse(&from_value).ok().and_then(|list| {
        if let [mailparse::MailAddr::Single(sender)] = list.as_slice() {
            return Some((sender.addr.clone(),sender.display_name.clone().unwrap_or_default()));
        }
        None
    });
    let (from, name) = single_from.filter(|_| from_fields.len()==1)
        .unwrap_or_else(|| (from_value,String::new()));
    let raw_date = get("Date");
    let timestamp = chrono::DateTime::parse_from_rfc2822(raw_date.trim()).ok().map(|d| d.timestamp())
        .or_else(|| mailparse::dateparse(&raw_date).ok().filter(|&v| v != 0));
    let date = timestamp
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|d| d.to_rfc3339())
        .unwrap_or_default();
    let ctype = mailparse::parse_content_type(&get("Content-Type"));
    let disposition = get("Content-Disposition");
    let disp = mailparse::parse_content_disposition(&disposition);
    let attached = ordinary_attachment(&ctype.mimetype.to_ascii_lowercase(),
        disp.disposition == DispositionType::Attachment, !disposition.is_empty() && disp.disposition == DispositionType::Inline,
        disp.params.contains_key("filename") || ctype.params.contains_key("name"), !get("Content-ID").is_empty());
    let attachment_known = attached || !ctype.mimetype.to_ascii_lowercase().starts_with("multipart/");
    let submitted=get("Auto-Submitted");
    let submitted=submitted.split(';').next().unwrap_or("").trim();
    let media=get("Content-Type");
    let automated_reply=(!submitted.is_empty() && !submitted.eq_ignore_ascii_case("no"))
        || media.split(';').next().unwrap_or("").trim().eq_ignore_ascii_case("multipart/report");
    Ok(
        json!({"receipt_notice":crate::mail_receipts::notice(&h,&from),"protected_parts":crate::attachment_selection::protected(&ctype),"automated_reply":automated_reply,"auth_trace":crate::sender_identity::headers(&h),"import_marker":get("X-Sioni-Import-ID"),"calendar_wire":get("X-Sioni-Kalender")=="1","subject":get("Subject"),"sender":from,"sender_name":name,"recipient":get("To"),"cc":get("Cc"),"bcc":get("Bcc"),"message_id":get("Message-ID"),"date":date,"has_attachments":attached,"attachment_known":attachment_known,"reply_to":get("Reply-To"),"references":get("References"),"in_reply_to":get("In-Reply-To")}),
    )
}
// The same distinction drives full MIME imports, headers and IMAP BODYSTRUCTURE.
fn ordinary_attachment(mime: &str, explicit: bool, inline: bool, named: bool, cid: bool) -> bool {
    if explicit {
        return true;
    }
    if mime.is_empty() {
        return named;
    }
    if (inline || cid)
        && (mime.starts_with("image/") || mime.starts_with("text/") && mime != "text/calendar")
    {
        return false;
    }
    named
        || mime == "text/calendar"
        || (!mime.starts_with("text/") && !mime.starts_with("multipart/"))
}

pub fn structure_attachment(part: &imap_proto::types::BodyStructure<'_>) -> bool {
    use imap_proto::types::{BodyParams, BodyStructure::*};
    let (common, cid, children) = match part {
        Basic { common, other, .. }
        | Text { common, other, .. }
        | Message { common, other, .. } => (common, other.id.is_some(), None),
        Multipart { common, bodies, .. } => (common, false, Some(bodies)),
    };
    let mime = format!("{}/{}", common.ty.ty, common.ty.subtype).to_ascii_lowercase();
    let has_param = |params: &BodyParams<'_>, name: &str| {
        params.iter().flatten().any(|(k, _)| {
            k.split('*')
                .next()
                .is_some_and(|k| k.eq_ignore_ascii_case(name))
        })
    };
    let disp = common.disposition.as_ref();
    let named = has_param(&common.ty.params, "name")
        || disp.is_some_and(|d| has_param(&d.params, "filename"));
    if let Some(parts) = children {
        let pgp =
            |value: &str| {
                common.ty.params.iter().flatten().any(|(k, v)| {
                    k.eq_ignore_ascii_case("protocol") && v.eq_ignore_ascii_case(value)
                })
            };
        if mime == "multipart/encrypted" && pgp("application/pgp-encrypted") {
            return false;
        }
        if mime == "multipart/signed" && pgp("application/pgp-signature") && parts.len() == 2 {
            return structure_attachment(&parts[0]);
        }
    }
    ordinary_attachment(
        &mime,
        disp.is_some_and(|d| d.ty.eq_ignore_ascii_case("attachment")),
        disp.is_some_and(|d| d.ty.eq_ignore_ascii_case("inline")),
        named,
        cid,
    ) || children.is_some_and(|parts| parts.iter().any(structure_attachment))
}

struct Attachment {
    listed: bool,
    filename: String,
    mime: String,
    cid: String,
    bytes: Vec<u8>,
}
#[derive(Default)]
struct Body {
    attachment_flags: i64,
    header: Value,
    text: String,
    html: String,
    attachments: Vec<Attachment>,
}

fn collect(mail: &ParsedMail<'_>, body: &mut Body, depth: usize, with_content: bool) -> Result<()> {
    ensure!(
        depth < 40,
        "MIME-Struktur ist zu tief."
    );
    match crate::openpgp::kind(&mail.ctype) {
        "encrypt" => return Ok(()),
        "sign" if mail.subparts.len() == 2 => return collect(&mail.subparts[0], body, depth + 1, with_content),
        _ => (),
    }
    let disp = mail.get_content_disposition();
    let typ = mail.ctype.mimetype.to_lowercase();
    let named = disp
        .params
        .get("filename")
        .or_else(|| mail.ctype.params.get("name"));
    if disp.disposition == DispositionType::Attachment
        || named.is_some()
        || typ == "text/calendar"
        || (!typ.starts_with("text/") && !typ.starts_with("multipart/"))
    {
        if let Some(name) = named { body.attachment_flags |= crate::protection::file_flags(name); }
        let bytes = if with_content { mail.get_body_raw()? } else { Vec::new() };
        let filename = clean_name(
            named
                .map(String::as_str)
                .unwrap_or(if typ == "text/calendar" {
                    "Einladung.ics"
                } else {
                    "Anhang"
                }),
        );
        let cid = mail
            .headers
            .get_first_value("Content-ID")
            .unwrap_or_default();
        let listed = ordinary_attachment(&typ, disp.disposition == DispositionType::Attachment,
            disp.disposition == DispositionType::Inline && mail.headers.get_first_header("Content-Disposition").is_some(), named.is_some(), !cid.is_empty());
        body.attachments.push(Attachment {
            listed,
            filename,
            mime: typ,
            cid: cid.trim_matches(['<', '>']).into(),
            bytes,
        });
    } else if !mail.subparts.is_empty() {
        for c in &mail.subparts {
            collect(c, body, depth + 1, with_content)?;
        }
    } else if with_content && typ == "text/plain" {
        if !body.text.is_empty() {
            body.text.push('\n')
        }
        body.text.push_str(&mail.get_body()?);
    } else if with_content && typ == "text/html" {
        if !body.html.is_empty() {
            body.html.push('\n')
        }
        body.html.push_str(&mail.get_body()?);
    }
    Ok(())
}
fn private_parts(mail: &ParsedMail) -> Result<Body> {
    let mut b = Body::default();
    collect(mail, &mut b, 0, true)?;
    Ok(b)
}
pub fn private_view(db: &Connection, mail: &ParsedMail, id: i64) -> Result<Value> {
    let b = private_parts(mail)?;
    let mut cids = serde_json::Map::new();
    let mut files = Vec::new();

    let mut notices=Vec::new();
    for (i, a) in b.attachments.iter().enumerate() {
        if !a.cid.is_empty()

        {
            let verdict=match crate::attachment_guard::private_action(db,id,&a.filename,&a.bytes){
                Ok(v)=>v,Err(e) if e.is::<crate::attachment_guard::Blocked>()=>crate::attachment_guard::Verdict::Blocked,Err(e)=>return Err(e),
            };
            if verdict!=crate::attachment_guard::Verdict::Clear {
                notices.push(json!({"filename":a.filename,"reason":verdict.label()}));
            } else if let Some(uri) = crate::images::data_image(&a.bytes) {
                cids.insert(a.cid.to_lowercase(), uri.into());

            }
        }
        files.push(json!({"secure_message":id,"secure_part":i,"is_attachment":a.listed,"filename":a.filename,"size":a.bytes.len(),"content_id":a.cid,"content_type":a.mime}));
    }
    Ok(
        json!({"attachment_flags":b.attachment_flags,"body_html":b.html,"body_text":b.text,"attachments":files,"cids":cids,"auto_images":false,"file_notices":notices}),
    )
}
pub fn private_file(mail: &ParsedMail, index: i64) -> Result<(String, Vec<u8>)> {
    let i = usize::try_from(index)?;
    let b = private_parts(mail)?;
    let file = b.attachments.into_iter().nth(i).context("Anhang fehlt.")?;
    Ok((file.filename, file.bytes))
}
#[derive(Debug)]
struct PublishedFile { gone: bool }
impl std::fmt::Display for PublishedFile {
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result { f.write_str("Die gerade gespeicherte Maildatei ist nicht mehr verfügbar.") }
}
impl std::error::Error for PublishedFile {}

fn publish(path: &Path, bytes: &[u8]) -> Result<()> {
    match fs::metadata(path) {
        Ok(meta) => {ensure!(meta.is_file(),"Ungültiger Dateiverweis.");return Ok(());}
        Err(e) if e.kind()==std::io::ErrorKind::NotFound=>(),
        Err(e)=>return Err(anyhow::Error::new(e).context(PublishedFile{gone:false})),
    }
    let dir = path.parent().context("Zielordner fehlt")?;
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes).context(PublishedFile{gone:false})?;
    tmp.flush().context(PublishedFile{gone:false})?;
    match tmp.persist_noclobber(path) {
        Ok(_) => (),
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(anyhow::Error::new(e.error).context(PublishedFile{gone:false})),
    };
    fs::metadata(path).context(PublishedFile{gone:true})?;
    Ok(())
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum DuplicatePolicy { Skip, Replace }
impl DuplicatePolicy {
    pub fn parse(value: &Value) -> Result<Self> {
        match value.as_str() {
            None if value.is_null() => Ok(Self::Skip),
            Some("skip") => Ok(Self::Skip),
            Some("replace") => Ok(Self::Replace),
            _ => bail!("Unbekannte Auswahl für Duplikate."),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MailWrite { Added, Replaced, Skipped, ReadStatusRestored }
pub struct ImportMetadata<'a> {
    pub publish: Option<i64>,
    pub policy: DuplicatePolicy,
    pub flags: (Option<bool>, Option<bool>),
    pub date: Option<&'a str>,
    pub category: Option<&'a str>,
    pub opened_at: Option<i64>,
    pub read_by_selection: bool,
    pub favorite: Option<&'a crate::favorite_transfer::Mark>,
}

pub(crate) fn valid_message_id(mid:&str)->bool{
    let inner=mid.strip_prefix('<').and_then(|s|s.strip_suffix('>')).unwrap_or(mid);
    inner.contains('@') && !inner.starts_with('@') && !inner.ends_with('@') && mid.len()<=998 &&
        !inner.chars().any(|c|c.is_whitespace() || c.is_control() || matches!(c,'<'|'>'))
}
pub(crate) fn archive_match(db: &Connection, folder: i64, source: &str, raw_path: &str, mid: &str, replacing: bool) -> Result<Option<i64>> {
    let known = db.prepare_cached("SELECT id FROM messages WHERE folder_id=? AND source_key=?")?.query_row(params![folder,source], |row| row.get(0)).optional()?;
    if known.is_some() { return Ok(known); }
    let exact = db.prepare_cached("SELECT id FROM messages WHERE folder_id=? AND raw_path=? AND raw_path<>\x27\x27 ORDER BY id LIMIT 1")?.query_row(
        params![folder,raw_path], |row|row.get(0)).optional()?;
    if exact.is_some() { return Ok(exact); }
    let mid = mid.trim();
    // An empty or malformed identifier is never evidence that two different emails are the same.
    if !valid_message_id(mid){return Ok(None);}
    let mut stmt = db.prepare_cached("SELECT id FROM messages WHERE folder_id=? AND message_id<>'' AND trim(message_id)=? ORDER BY id LIMIT 2")?;
    let ids = stmt.query_map(params![folder,mid],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    ensure!(!replacing || ids.len()<2,"Die Nachrichten-ID kommt im Zielordner mehrfach vor. Diese Mail wurde übersprungen.");
    Ok(ids.first().copied())
}
fn import_target(db: &Connection, folder: i64, source: &str, raw: &str, header: &Value,
                 replacing: bool, pop_account: Option<i64>) -> Result<Option<i64>> {
    let target = archive_match(db, folder, source, raw, s(header,"message_id"), replacing)?;
    match (target, pop_account) {
        (None, Some(account)) => crate::pop_import::inbox_download(db, account, header),
        _ => Ok(target),
    }
}

fn link_pop_import(db: &Connection, id: i64, folder: i64) -> Result<()> {
    // Only an unclaimed POP3 inbox row can have been selected outside the target folder.
    db.execute("UPDATE messages SET folder_id=? WHERE id=? AND folder_id<>?", params![folder,id,folder])?;
    crate::pop_import::remember(db,id)
}

pub fn store_raw(
    store: &Store,
    db: &Connection,
    raw: &[u8],
    folder: i64,
    aid: Option<i64>,
    existing: Option<i64>,
    identity: Option<&str>,
) -> Result<i64> {
    Ok(store_content(store, db, raw, folder, aid, existing, identity, None, None)?.0)
}
pub fn import_raw(store: &Store, db: &Connection, raw: &[u8], folder: i64, identity: Option<&str>, options: &ImportMetadata) -> Result<MailWrite> {
    let owner=db.query_row("SELECT account_id FROM folders WHERE id=?",[folder],|r|r.get::<_,Option<i64>>(0))?;
    let (id, written) = store_content(store, db, raw, folder, owner, None, identity, Some(options), None)?;
    if written != MailWrite::Added {
        if let Some(unread) = options.flags.0 {
            // Before 0.1.73, imported received mail lost its source flag. Only repair an
            // untouched row matched by this archive item or identical bytes in this folder.
            let source = identity.map(str::to_owned).unwrap_or_else(|| format!("import:{folder}:{}", digest(raw)));
            let fixed=db.prepare_cached("UPDATE messages SET unread=?1,read_origin='import',read_origin_at=unixepoch(),
                read_revision=read_revision+1 WHERE id=?2 AND folder_id=?3 AND source_key=?4
                AND read_origin='import_unopened' AND opened_at IS NULL AND unread=1")?
                .execute(params![unread, id, folder, source])?;
            if fixed == 1 && !unread && written == MailWrite::Skipped {return Ok(MailWrite::ReadStatusRestored);}
        }
    }
    Ok(written)
}
// Persist the MIME files, the outgoing message and its queue record as one database change.
pub(crate) fn store_outgoing(store: &Store, db: &Connection, raw: &[u8], folder: i64, account: i64,
    identity: &str, enqueue: &dyn Fn(&Connection, i64) -> Result<()>) -> Result<i64> {
    Ok(store_content(store,db,raw,folder,Some(account),None,Some(identity),None,Some(enqueue))?.0)
}
pub(crate) fn store_prepared_draft(
    store: &Store, db: &Connection, raw: &[u8], folder: i64, account: Option<i64>,
    finish: &dyn Fn(&Connection, i64) -> Result<()>,
) -> Result<i64> {
    Ok(store_content(store, db, raw, folder, account, None, None, None, Some(finish))?.0)
}

fn blocked_import(db:&Connection, digest:&str)->Result<anyhow::Error> {
    let note:String=db.query_row("SELECT reason FROM blocked_mail_files WHERE digest=?",[digest],|r|r.get(0))?;
    if note==crate::switch_file::REMOVED || note.starts_with("Diese Mail bleibt auf deinen Wunsch") {
        return Ok(anyhow::anyhow!(note));
    }
    Ok(crate::attachment_guard::Blocked(note.trim_start_matches("Vom Virenschutz gesperrt · ").to_owned()).into())
}

pub(crate) fn inspect_forward(raw:&[u8]) -> Result<(crate::attachment_guard::Verdict,String)> {
    use crate::attachment_guard::{inspect,Verdict};
    fn walk(mail:&ParsedMail,depth:usize,remaining:&mut usize,budget:&mut usize,out:&mut (Verdict,String))->Result<()>{
        if depth>=32 || *remaining==0 {if out.0<Verdict::Incomplete{*out=(Verdict::Incomplete,String::new());}return Ok(());}
        *remaining-=1;
        let content=mail.ctype.mimetype.to_ascii_lowercase();
        let disp=mail.get_content_disposition();
        let name=disp.params.get("filename").or_else(||mail.ctype.params.get("name"));
        let filename=clean_name(name.map(String::as_str).unwrap_or("Anhang"));
        if crate::openpgp::kind(&mail.ctype)=="encrypt" || crate::smime::kind(&mail.ctype)=="encrypted" {
            if out.0<Verdict::Encrypted{*out=(Verdict::Encrypted,filename);}return Ok(());
        }
        if !mail.subparts.is_empty(){
            for sub in &mail.subparts {walk(sub,depth+1,remaining,budget,out)?;if out.0==Verdict::Blocked{break;}}
        }else if name.is_some() || disp.disposition==DispositionType::Attachment || !matches!(content.as_str(),"text/plain"|"text/html"){
            let data=mail.get_body_raw()?;
            if data.len()>*budget {if out.0<Verdict::Incomplete{*out=(Verdict::Incomplete,filename);}return Ok(());}
            *budget-=data.len();
            let verdict=inspect(&filename,&data);
            if verdict>out.0 {*out=(verdict,filename.clone());}
            if verdict!=Verdict::Blocked && (content=="message/rfc822" || filename.to_ascii_lowercase().ends_with(".eml")){
                let inner=mailparse::parse_mail(&data)?;
                walk(&inner,depth+1,remaining,budget,out)?;
            }
        }
        Ok(())
    }
    let mut result=(Verdict::Clear,String::new());
    let mut parts=raw.len();
    let mut budget=MAX_MAIL;
    walk(&mailparse::parse_mail(raw)?,0,&mut parts,&mut budget,&mut result)?;
    Ok(result)
}

fn store_content(store: &Store, db: &Connection, raw: &[u8], folder: i64, aid: Option<i64>, existing: Option<i64>,
    identity: Option<&str>, archive: Option<&ImportMetadata>, enqueue: Option<&dyn Fn(&Connection,i64) -> Result<()>>) -> Result<(i64, MailWrite)> {

    let hash = digest(raw);
    let raw_name = format!("raw/{hash}.eml");
    if db.query_row(
        "SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",
        [&hash],
        |r| r.get::<_, bool>(0),
    )? {
        if let Some(id)=existing { db.execute("UPDATE messages SET body_state=\x27blocked\x27,body_note=\x27Der Dateischutz hat diesen Inhalt bereits gesperrt.\x27 WHERE id=? AND body_state=\x27headers\x27",[id])?; return Ok((id, MailWrite::Skipped)); }
        if archive.is_some() { return Err(blocked_import(db,&hash)?); }
        bail!("Diese Maildatei wurde bereits blockiert.")
    }
    let source = identity
        .map(str::to_owned)
        .unwrap_or_else(|| format!("import:{folder}:{hash}"));
    if archive.is_none() && existing.is_none() {
        if let Some(id)=db.query_row("SELECT id FROM messages WHERE source_key=? OR (folder_id=? AND raw_path=?) LIMIT 1",params![source,folder,raw_name],|r|r.get(0)).optional()?{return Ok((id, MailWrite::Skipped))}
    }
    let header = headers(raw)?;
    let pop_account = if archive.is_some() && aid.is_some() && crate::pop_import::eligible_folder(db,folder)? { aid } else { None };
    if let Some(options) = archive.filter(|o| o.policy==DuplicatePolicy::Skip) {
        // Check before staging MIME files. Repeat the lookup in the write transaction for newly arrived headers.
        if let Some(id)=import_target(db,folder,&source,&raw_name,&header,false,pop_account)? {
            if pop_account.is_some() {
                let tx=rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
                if let Some(current)=import_target(&tx,folder,&source,&raw_name,&header,false,pop_account)? {
                    if tx.query_row("SELECT body_state<>'headers' FROM messages WHERE id=?",[current],|r|r.get::<_,bool>(0))? {
                        link_pop_import(&tx,current,folder)?;
                        if let Some(mark) = options.favorite { mark.apply(&tx, current, options.policy)?; }
                        tx.commit()?;
                        return Ok((current,MailWrite::Skipped));
                    }
                }
            } else {
                if db.query_row("SELECT body_state='headers' FROM messages WHERE id=?",[id],|r|r.get::<_,bool>(0))? {
                    store_content(store,db,raw,folder,aid,Some(id),identity,None,None)?;
                    if db.query_row("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",[&hash],|r|r.get::<_,bool>(0))? {
                        return Err(blocked_import(db,&hash)?);
                    }
                }
                if let Some(mark) = options.favorite {
                    let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
                    if tx.query_row("SELECT body_state='full' FROM messages WHERE id=?", [id], |r| r.get::<_, bool>(0))? {
                        mark.apply(&tx, id, options.policy)?;
                    }
                    crate::import_sync::remember(&tx,id,options.publish)?;
                    tx.commit()?;
                } else {
                    crate::import_sync::remember(db,id,options.publish)?;
                }
                return Ok((id,MailWrite::Skipped));
            }
        }
    }
    let parsed = mailparse::parse_mail(raw)?;
    let mut body = Body {
        header,
        text: String::new(),
        html: String::new(),
        attachments: vec![],
        attachment_flags: 0,
    };
    collect(&parsed, &mut body, 0, true)?;
    let mut file_notices = Vec::new();
    if archive.is_some() || existing.is_some() {
        use crate::attachment_guard::{self as guard, Verdict};
        if guard::enabled(db)? {
            for part in &body.attachments {
                let verdict = guard::inspect(&part.filename, &part.bytes);
                if verdict == Verdict::Blocked {
                    let _files=MAIL_FILES.lock().unwrap_or_else(|e|e.into_inner());
                    if let Some(id) = existing {
                        guard::record(db,id,&part.filename,verdict)?;
                        crate::protection::block_windows(db,id,&hash)?;
                        return Ok((id,MailWrite::Skipped));
                    }
                    db.execute("INSERT OR IGNORE INTO blocked_mail_files VALUES(?,?)",
                               params![hash,guard::Blocked(part.filename.clone()).to_string()])?;
                    return Err(guard::Blocked(part.filename.clone()).into());
                }
                if verdict != Verdict::Clear { file_notices.push((part.filename.as_str(),verdict)); }
            }
        }
        let (content,html)=if body.html.is_empty(){(&body.text,false)}else{(&body.html,true)};
        if cfg!(windows) && !content.is_empty() && content.len()<=crate::mail_scanner::MAX_BYTES &&
            crate::store::on(&crate::store::setting(db,"guard_windows",json!(true))?) &&
            crate::security_providers::scan_text(content.as_bytes(),html)==crate::security_providers::Scan::Blocked {
            let _files=MAIL_FILES.lock().unwrap_or_else(|e|e.into_inner());
            if let Some(id)=existing { crate::protection::block_windows(db,id,&hash)?; return Ok((id,MailWrite::Skipped)); }
            let reason="Die Windows-Inhaltsprüfung hat diesen Nachrichteninhalt gesperrt.";
            db.execute("INSERT OR IGNORE INTO blocked_mail_files VALUES(?,?)",params![hash,reason])?;
            return Err(guard::Blocked(String::new()).into());
        }
    }
    let _files=MAIL_FILES.lock().unwrap_or_else(|e|e.into_inner());
    if db.query_row("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",[&hash],|r|r.get::<_,bool>(0))? {
        if let Some(id)=existing {db.execute("UPDATE messages SET body_state='blocked',body_note='Der Dateischutz hat diesen Inhalt bereits gesperrt.' WHERE id=?",[id])?;return Ok((id, MailWrite::Skipped));}
        if archive.is_some() { return Err(blocked_import(db,&hash)?); }
        bail!("Diese Maildatei wurde bereits blockiert.")
    }
    if let Some(id)=existing {
        if db.query_row("SELECT body_state FROM messages WHERE id=?",[id],|r|r.get::<_,String>(0))? != "headers" {return Ok((id, MailWrite::Skipped));}
    } else if archive.is_none() { if let Some(id)=db.query_row("SELECT id FROM messages WHERE source_key=? OR (folder_id=? AND raw_path=?) LIMIT 1",params![source,folder,raw_name],|r|r.get(0)).optional()?{return Ok((id, MailWrite::Skipped))} }
    let mut files = Vec::new();
    let mut target = raw_name.clone();
    let write = (|| -> Result<()> {
        publish(&store.root.join(&target), raw)?;
        for (index, a) in body.attachments.iter().enumerate() {
            target = format!("attachments/{hash}/{index:03}_{}", a.filename);
            publish(&store.root.join(&target), &a.bytes)?;
            files.push(target.clone());
        }
        Ok(())
    })();
    if let Err(error) = write {
        let os = crate::switch_file::os_error(&error);
        let final_file = error.downcast_ref::<PublishedFile>();
        let security = os.is_some_and(crate::switch_file::virus) ||
            (final_file.is_some_and(|f|f.gone) && os.is_some_and(|e|e.kind()==std::io::ErrorKind::NotFound)
                && store.root.join(&target).parent().is_some_and(|p| fs::read_dir(p).is_ok()));
        let confirmed=os.is_some_and(crate::switch_file::virus);
        if security {
            let note=if confirmed { "Vom Virenschutz gesperrt" } else {crate::switch_file::REMOVED};
            crate::switch_file::block(db, existing.unwrap_or(0), &raw_name, note)?;
        }
        files.push(raw_name.clone());
        let _ = remove_unused_files(store, db, &files);
        if confirmed && archive.is_some() {return Err(crate::attachment_guard::Blocked(String::new()).into());}
        if let Some(id)=existing {
            if security { return Ok((id,MailWrite::Skipped)); }
            if final_file.is_some() {
                if let Some(issue)=crate::switch_file::isolated(store,id,&raw_name,&target,&error,true) {
                    return Err(error.context(issue));
                }
            }
        }
        return Err(error.context("Die Nachrichtendatei konnte nicht gespeichert werden. Bitte die Zugriffsrechte im Datenordner prüfen."));
    }
    let h = &body.header;
    let skip_web = crate::safe_senders::lookup(db, aid.unwrap_or(0), s(h,"sender"))?
        .full_grant();
    let content_flags = crate::protection::content_flags_for(&body.html, skip_web)
        | crate::protection::text_flags(&body.text) | body.attachment_flags;
    let preview = body
        .text
        .split_whitespace()
        .take(42)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(220)
        .collect::<String>();
    let mut cleanup = Vec::new();
    let saved = (|| -> Result<(i64, MailWrite)> {
        let tx = rusqlite::Transaction::new_unchecked(db, rusqlite::TransactionBehavior::Immediate)?;
        let mut change = MailWrite::Added;
        let duplicate = if let Some(options) = archive {
            import_target(&tx, folder, &source, &raw_name, h, options.policy==DuplicatePolicy::Replace, pop_account)?
        } else { None };
        let id = if let Some(id) = duplicate {
            if pop_account.is_some() { link_pop_import(&tx,id,folder)?; }
            if let Some(o)=archive.filter(|o|o.policy==DuplicatePolicy::Skip) {
                crate::import_sync::remember(&tx,id,o.publish)?;
                if !tx.query_row("SELECT body_state='headers' FROM messages WHERE id=?",[id],|r|r.get::<_,bool>(0))? {
                    if let Some(mark) = o.favorite { mark.apply(&tx, id, o.policy)?; }
                    tx.commit()?;return Ok((id,MailWrite::Skipped));
                }
                // The server has only supplied headers. Fill the existing row and retain its local flags.
                change=MailWrite::Skipped;
            } else {
                change=MailWrite::Replaced;
                cleanup=file_references(&tx,id)?;
                tx.execute("DELETE FROM attachments WHERE message_id=?",[id])?;
                tx.execute("DELETE FROM provider_auth_results WHERE message=?",[id])?;
                tx.execute("DELETE FROM original_message_headers WHERE message_id=?",[id])?;
                tx.execute("DELETE FROM pending_attachment_review WHERE message_id=?",[id])?;
                tx.execute("UPDATE messages SET message_id=?,subject=?,sender=?,sender_name=?,recipient=?,cc=?,date=? WHERE id=?",
                    params![s(h,"message_id"),s(h,"subject"),s(h,"sender"),s(h,"sender_name"),s(h,"recipient"),s(h,"cc"),s(h,"date"),id])?;
            }
            id
        } else if let Some(id)=existing {
            let state:String=tx.query_row("SELECT body_state FROM messages WHERE id=?", [id], |r|r.get(0))?;
            if state=="full" {return Ok((id,MailWrite::Skipped));}
            id
        } else {
            let mut source=source.clone();
            if archive.is_some() {
                while let Some(other)=tx.query_row("SELECT id FROM messages WHERE source_key=?",[&source],|r|r.get::<_,i64>(0)).optional()? {
                    source=format!("{source}:{other}");
                }
            }
            let origin = match archive {
                Some(options) if options.read_by_selection => "selection",
                Some(options) if options.opened_at.is_some() => "sioni_restore",
                Some(options) if options.flags.0.is_some() => "import",
                Some(_) => "import_default",
                None => "local",
            };
            tx.execute("INSERT INTO messages(account_id,folder_id,message_id,subject,sender,sender_name,recipient,cc,date,source_key,created,read_origin,read_origin_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,unixepoch())",
                params![aid,folder,s(h,"message_id"),s(h,"subject"),s(h,"sender"),s(h,"sender_name"),s(h,"recipient"),s(h,"cc"),s(h,"date"),source,now(),origin])?;
            tx.last_insert_rowid()
        };
        tx.execute("UPDATE messages SET body_text=?,body_html=?,preview=?,raw_path=?,size=?,has_attachments=?,protected_parts=?,attachment_checked=1,body_state='full',body_note='' WHERE id=?",params![body.text,body.html,preview,raw_name,raw.len(),body.attachments.iter().any(|a| a.listed),h["protected_parts"].as_bool(),id])?;
        if !s(h,"bcc").is_empty(){tx.execute("UPDATE messages SET bcc=? WHERE id=?",params![s(h,"bcc"),id])?;}
        for (a, file) in body.attachments.iter().zip(&files) {
            tx.execute("INSERT INTO attachments(message_id,filename,content_type,size,path,content_id,is_attachment) VALUES(?,?,?,?,?,?,?)",params![id,a.filename,a.mime,a.bytes.len(),file,a.cid,a.listed])?;
        }
        tx.execute("DELETE FROM mail_file_notices WHERE message=?",[id])?;
        for (name,v) in &file_notices { crate::attachment_guard::record(&tx,id,name,*v)?; }
        crate::protection::body(&tx, id, h, content_flags, raw.len(), skip_web)?;
        crate::conversations::index(&tx, id, aid.unwrap_or(0), h, true)?;
        crate::comfort28::index(&tx,id,&h)?;
        crate::mail_receipts::index(&tx,id,&parsed,s(h,"sender"))?;
        if let Some(options) = archive {
            crate::import_sync::remember(&tx,id,options.publish)?;
            // When refreshing the content, retain the user's current read state and favorite.
            if change==MailWrite::Added {
                tx.execute("UPDATE messages SET unread=coalesce(?,unread),starred=coalesce(?,starred),opened_at=?,category=coalesce(?,category) WHERE id=?",
                    params![options.flags.0,options.flags.1,options.opened_at,options.category,id])?;
            }
            if let Some(mark) = options.favorite { mark.apply(&tx, id, options.policy)?; }
            if let Some(date)=options.date {tx.execute("UPDATE messages SET date=? WHERE id=?",params![date,id])?;}
        }
        if existing.is_some() && tx.query_row("SELECT EXISTS(SELECT 1 FROM forward_rule_pending WHERE message=?)",[id],|r|r.get::<_,bool>(0))? {
            crate::rules::incoming_batch(&tx,&[id],true,&[])?;
        }
        if let Some(enqueue) = enqueue { enqueue(&tx,id)?; }
        tx.commit()?;
        Ok((id,change))
    })();
    if saved.is_err() || matches!(saved, Ok((_, MailWrite::Skipped))) {
        cleanup=files;
        cleanup.push(raw_name);
    }
    // Content-addressed files may still belong to another mail in a different folder.
    let _ = remove_unused_files(store, db, &cleanup);
    saved
}
pub fn bytes(store: &Store, m: &Value) -> Result<Vec<u8>> {
    ensure!(
        s(m, "body_state") == "full",
        "Der Nachrichteninhalt ist noch nicht geladen."
    );
    let p = store.local_file(s(m, "raw_path"), "raw")?;
    ensure!(
        p.metadata()?.len() <= MAX_MAIL as u64,
        "Nachricht ist zu groß."
    );
    Ok(fs::read(p)?)
}
// Versions before 0.1.16 kept Content-ID but discarded the original disposition.
// Re-read MIME structure for the ambiguous files only. Attachment payloads are never decoded here.
pub fn review_old_attachments(
    store: &Store,
    db: &Connection,
    selected: Option<i64>,
) -> Result<bool> {
    let batch = crate::store::rows(db, "SELECT m.id,m.raw_path,m.body_state,m.size FROM pending_attachment_review p
        JOIN messages m ON m.id=p.message_id WHERE (?1 IS NULL OR p.message_id=?1) ORDER BY p.message_id DESC LIMIT 4", [selected])?;
    let mut consumed = 0;
    for message in batch {
        let id = n(&message, "id");
        let size = n(&message, "size").max(1);
        if consumed > 0 && consumed + size > 2 * 1024 * 1024 {
            break;
        }
        consumed += size;
        let metadata = bytes(store, &message).ok().and_then(|raw| {
            let mail = mailparse::parse_mail(&raw).ok()?;
            let mut meta = Body::default();
            collect(&mail, &mut meta, 0, false).ok()?;
            Some(meta.attachments)
        });
        let tx = db.unchecked_transaction()?;
        if tx.execute(
            "DELETE FROM pending_attachment_review WHERE message_id=?",
            [id],
        )? > 0
        {
            if let Some(parts) = metadata {
                let old = crate::store::rows(
                    &tx,
                    "SELECT id,filename FROM attachments WHERE message_id=? ORDER BY id",
                    [id],
                )?;
                if parts.len() == old.len()
                    && parts
                        .iter()
                        .zip(&old)
                        .all(|(a, b)| a.filename == s(b, "filename"))
                {
                    for (part, previous) in parts.iter().zip(old) {
                        tx.execute(
                            "UPDATE attachments SET is_attachment=? WHERE id=?",
                            params![part.listed, n(&previous, "id")],
                        )?;
                    }
                    tx.execute("UPDATE messages SET has_attachments=?,attachment_checked=1 WHERE id=? AND body_state='full'",params![parts.iter().any(|a| a.listed),id])?;
                }
            }
        }
        tx.commit()?;
    }
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pending_attachment_review)",
        [],
        |r| r.get(0),
    )?)
}

pub fn details(store: &Store, db: &Connection, id: i64) -> Result<Value> {
    review_old_attachments(store, db, Some(id))?;
    let mut m = crate::store::message(db, id)?;
    if s(&m, "body_state") == "full" && !s(&m, "raw_path").is_empty() {
        let raw = s(&m, "raw_path").to_owned();
        let atts = crate::store::rows(db, "SELECT path FROM attachments WHERE message_id=?", [id])?;
        let mut files = vec![(raw.as_str(), "raw")];
        files.extend(atts.iter().map(|v| (s(v, "path"), "attachments")));
        for (name, group) in files {
            if let Err(error) = store.local_file(name, group) {
                let unavailable = error.chain().any(|e| {
                    e.downcast_ref::<std::io::Error>().is_some_and(|e| {
                        e.kind() == std::io::ErrorKind::NotFound
                            || matches!(e.raw_os_error(), Some(225 | 226))
                    })
                });
                if !unavailable || !store.root.join(group).is_dir() {
                    return Err(
                        error.context("Die Nachrichtendateien sind gerade nicht erreichbar.")
                    );
                }
                if crate::switch_file::hash(&raw).is_some() {
                    let _files=MAIL_FILES.lock().unwrap_or_else(|e|e.into_inner());
                    crate::switch_file::block(db,id,&raw,crate::switch_file::REMOVED)?;
                } else {
                    return Err(error.context("Ungültiger Dateiverweis."));
                }
                m = crate::store::message(db, id)?;
                break;
            }
        }
    }
    // Header-only messages can still supply Reply-To and threading fields while offline.
    let mut header_bytes: Option<Vec<u8>> = db.query_row(
        "SELECT content FROM original_message_headers WHERE message_id=?", [id], |r| r.get(0)).optional()?;
    if header_bytes.is_none() && !s(&m, "raw_path").is_empty() {
        if let Ok(file) = store.local_file(s(&m, "raw_path"), "raw") {
            use std::io::Read;
            let mut part = Vec::new();
            fs::File::open(file)?.take(64 * 1024).read_to_end(&mut part)?;
            header_bytes = Some(part);
        }
    }
    if let Some(part) = header_bytes {
        if let Ok((head, _)) = mailparse::parse_headers(&part) {
            crate::mail_receipts::annotate(db,&mut m,&head)?;
            if head.get_first_value("X-Sioni-Kalender").as_deref()==Some("1") {
                m["calendar_invite"]=db.query_row("SELECT id FROM calendar_shares WHERE account=? AND side='reader' AND phase='pending' AND invite_message=? AND peer=lower(?)",params![n(&m,"account_id"),s(&m,"message_id"),s(&m,"sender")],|r|r.get::<_,i64>(0)).optional()?.into();
            }
            if let Some(typ) = head.get_first_value("Content-Type") {
                let ct=mailparse::parse_content_type(&typ);
                m["pgp_kind"] = crate::openpgp::kind(&ct).into();
                m["smime_kind"] = crate::smime::kind(&ct).into();
            }
            for (k, field) in [("reply_to","Reply-To"), ("references","References"), ("in_reply_to","In-Reply-To")] {
                m[k] = head.get_first_value(field).unwrap_or_default().into();
            }
        }
    }
    let mut cids = serde_json::Map::new();
    for a in rows_cid(db, id)? {
        if n(&a,"size") <= 0 { continue; }
        if let Ok(path) = store.local_file(s(&a, "path"), "attachments") {
            if let Ok(mut file)=fs::File::open(path) {
                use std::io::Read;
                let mut data=Vec::new();
                if file.read_to_end(&mut data).is_err() || data.len() as i64!=n(&a,"size"){continue;}
                if !matches!(crate::attachment_guard::for_action(db,id,s(&a,"filename"),&data),Ok(crate::attachment_guard::Verdict::Clear)) {continue;}
                if let Some(uri) = crate::images::data_image(&data) {

                    cids.insert(
                        s(&a, "content_id").trim_matches(['<', '>']).to_lowercase(),
                        uri.into(),
                    );
                }
            }
        }
    }
    m["file_notices"] = serde_json::to_value(crate::store::rows(db,"SELECT filename,reason FROM mail_file_notices WHERE message=? ORDER BY filename",[id])?)?;
    m["screening"] = crate::protection::reading(db,id,&m)?;
    let blocked = crate::protection::links_blocked(db, id)?;
    let policy = crate::images::display_policy(db,&m,blocked)?;
    m["links_blocked"] = policy["links_blocked"].clone();
    m["auto_images"] = policy["auto_images"].clone();
    m["trusted_source"] = policy["trusted_source"].clone();
    m["skip_link_comparison"] = policy["skip_link_comparison"].clone();
    m["image_sender_allowed"] = policy["image_sender_allowed"].clone();
    m["cids"] = Value::Object(cids);
    Ok(m)
}
fn rows_cid(db: &Connection, id: i64) -> Result<Vec<Value>> {
    crate::store::rows(db,"SELECT size,content_id,path,filename FROM attachments WHERE message_id=? AND content_id!='' ORDER BY id",[id])
}
pub fn attach_path(
    store: &Store,
    db: &Connection,
    id: i64,
) -> Result<(String, std::path::PathBuf)> {
    let row = one(db, "SELECT filename,path FROM attachments WHERE id=?", [id])?;
    Ok((
        clean_name(s(&row, "filename")),
        store
            .local_file(s(&row, "path"), "attachments")
            .map_err(|_| anyhow!("Die Anhangdatei ist nicht verfügbar."))?,
    ))
}

// The blank separator belongs to the message envelope, not the displayed body.
pub fn header_end(bytes: &[u8]) -> Option<usize> {
    let mut offset = 0;
    for line in bytes.split_inclusive(|&b| b == b'\n') {
        if matches!(line, b"\r\n" | b"\n") { return Some(offset); }
        offset += line.len();
    }
    None
}
pub fn cache_complete_header(db: &Connection, id: i64, raw: &[u8]) -> Result<()> {
    if let Some(end) = header_end(raw) {
        db.execute("INSERT OR IGNORE INTO original_message_headers(message_id,content) SELECT id,? FROM messages WHERE id=?", params![&raw[..end],id])?;
    }
    Ok(())
}
fn header_text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|err| err.into_bytes().into_iter().map(char::from).collect())
}
pub fn original_headers(store: &Store, db: &Connection, id: i64, stop: &std::sync::atomic::AtomicBool) -> Result<String> {
    use std::io::{BufRead, BufReader, Read};
    let cached: Option<Vec<u8>> = db.query_row("SELECT content FROM original_message_headers WHERE message_id=?", [id], |r| r.get(0)).optional()?;
    if let Some(bytes) = cached { return Ok(header_text(bytes)); }
    let m = one(db,"SELECT id,account_id,folder_id,remote_folder_id,uid,uidvalidity,raw_path,body_state FROM messages WHERE id=?",[id])?;
    if !s(&m,"raw_path").is_empty() {
        let file = fs::File::open(store.local_file(s(&m,"raw_path"),"raw")?)?;
        let mut reader = BufReader::new(file.take((MAX_MAIL + 1) as u64));
        let mut bytes = Vec::new();
        loop {
            let start = bytes.len();
            let read = reader.read_until(b'\n', &mut bytes)?;
            if read == 0 { break; }
            if matches!(&bytes[start..], b"\r\n" | b"\n") { bytes.truncate(start); break; }
            ensure!(bytes.len() <= MAX_MAIL, "Der Original-Header übersteigt das Nachrichtenlimit.");
        }
        return Ok(header_text(bytes));
    }
    ensure!(!m["account_id"].is_null(), "Für diese lokale Nachricht ist kein Original-Header gespeichert.");
    let raw = crate::network::original_header(store,db,&m,stop)?;
    let end = header_end(&raw).context("Der Server hat keinen vollständigen Original-Header geliefert.")?;
    cache_complete_header(db,id,&raw)?;
    Ok(header_text(raw[..end].to_vec()))
}

#[test]
fn windows_attachment_names_23() {
    for name in ["NUL .txt", "COM¹.pdf", "lpt².doc", "conin$.csv", "CONOUT$"] {
        assert!(clean_name(name).starts_with('_'));
    }
    let long = clean_name(&format!("{}.pdf.exe", "🏠".repeat(150)));
    assert!(long.ends_with(".exe") && long.encode_utf16().count() <= 150);
    assert_eq!(clean_name("../Ordner/Plan 2027.pdf"), "Plan 2027.pdf");
    assert_eq!(clean_name(".."), "Anhang");
}
