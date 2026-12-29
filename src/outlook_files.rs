//! Local MSG preview/opening and reusable OFT mail templates. Templates are
//! persisted as converted MIME, never as executable forms or references to a path.
mod cfb;
mod msg;
mod rtf;
mod oft;
mod writer;

use crate::{attachment_guard, mime, store::{self,n,s,Store}};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::path::Path;

const CHANGED:&str="Die Datei hat sich geändert. Bitte öffne die Vorschau erneut.";

pub(crate) fn load(path:&Path) -> Result<(bool,String,Vec<u8>)> {
    let ext=path.extension().and_then(|v|v.to_str()).unwrap_or_default();
    let oft=ext.eq_ignore_ascii_case("oft");
    ensure!(oft || ext.eq_ignore_ascii_case("msg"), "Bitte eine MSG- oder OFT-Datei auswählen.");
    #[cfg(windows)]
    ensure!(matches!(path.components().next(),Some(std::path::Component::Prefix(prefix))
        if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))),
        "Bitte eine lokale Datei wählen.");
    ensure!(std::fs::symlink_metadata(path)?.is_file(),"Bitte eine lokale Datei wählen.");
    let input=attachment_guard::read_file(path)?;
    let raw=msg::convert(&input)?;
    ensure!(!oft || object(&raw)?.is_empty(),"Nur E-Mail-Vorlagen können als OFT geöffnet werden.");
    Ok((oft,mime::digest(&input),raw))
}
fn object(raw:&[u8])->Result<String>{
    use mailparse::MailHeaderMap;
    Ok(mailparse::parse_headers(raw)?.0.get_first_value("X-Sioni-Outlook-Object").unwrap_or_default())
}

fn source(db:&Connection,a:&Value)->Result<(bool,String,Vec<u8>)> {
    let id=n(a,"id");
    if id<=0 {return load(Path::new(s(a,"path")));}
    let bytes:Vec<u8>=db.query_row("SELECT eml FROM outlook_file_templates WHERE id=?",[id],|r|r.get(0))?;
    Ok((true,mime::digest(&bytes),bytes))
}
fn preview(db:&Connection,raw:&[u8])->Result<Value> {
    let mut result=mime::headers(raw)?;
    let parsed=mailparse::parse_mail(raw)?;
    let view=mime::private_view(db,&parsed,0)?;
    for (key,value) in view.as_object().unwrap(){result[key]=value.clone();}
    if result["sender"]=="unknown@outlook.invalid" {result["sender"]="".into();}
    Ok(result)
}

// Copy only the MIME body headers, subject and optionally the visible recipients
// approved in the preview. Never inherit a sender, Bcc, receipt or thread header.
fn fresh_draft(raw:&[u8],address:&str,recipients:bool)->Result<Vec<u8>> {
    let from=address.parse::<lettre::Address>()?;
    let end=mime::header_end(raw).context("Ungültige Mailvorlage.")?;
    let mut draft=format!("From: {from}\r\nDate: {}\r\nMessage-ID: <{}@localhost.invalid>\r\n",
        chrono::Utc::now().to_rfc2822(),uuid::Uuid::new_v4()).into_bytes();
    let mut include=false;
    for line in raw[..end].split_inclusive(|&b|b==b'\n') {
        if !line.starts_with(b" ") && !line.starts_with(b"\t") {
            let key=line.split(|b|*b==b':').next().unwrap_or_default().to_ascii_lowercase();
            include=matches!(key.as_slice(),b"subject"|b"mime-version"|b"content-type"|b"content-transfer-encoding")
                || (recipients && matches!(key.as_slice(),b"to"|b"cc"));
        }
        if include {draft.extend_from_slice(line);}
    }
    draft.extend_from_slice(&raw[end..]);
    Ok(draft)
}

pub(crate) fn command(store:&Store,db:&Connection,cmd:&str,a:&Value)->Result<Value> {
    let id=n(a,"id");
    if cmd=="oftExport"{return oft::export(store,db,a);}
    if cmd=="oftList" {
        if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='outlook_file_templates')",[], |r|r.get::<_,bool>(0))? {
            return Ok(json!([]));
        }
        return Ok(Value::Array(store::rows(db,"SELECT id,name,subject,digest FROM outlook_file_templates ORDER BY name COLLATE NOCASE,id",[])?));
    }
    if cmd=="oftDelete" {
        ensure!(a["confirmed"]==true && db.execute("DELETE FROM outlook_file_templates WHERE id=? AND digest=?",
            params![id,s(a,"digest")])?==1, CHANGED);
        return Ok(json!(true));
    }
    let (oft,digest,raw)=source(db,a)?;
    if cmd!="outlookPreview" {ensure!(digest==s(a,"digest"),CHANGED);}
    let blocked:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",[&digest],|r|r.get(0))?;
    ensure!(!blocked,"Vom Virenschutz gesperrt");
    if attachment_guard::enabled(db)? {
        let (verdict,_)=mime::inspect_forward(&raw)?;
        ensure!(verdict!=attachment_guard::Verdict::Blocked,"Vom Virenschutz gesperrt");
    }
    match cmd {
        "outlookPreview"=>{
            let mut view=preview(db,&raw)?;
            view["oft"]=oft.into();
            view["outlook_object"]=object(&raw)?.into();
            view["digest"]=digest.into();
            Ok(view)
        }
        "outlookRead" if !oft=>{
            let folder=store::folder(db,None,"Outlook","custom",None)?;
            let key=format!("outlook-file:{folder}:{digest}");
            let id=mime::store_raw(store,db,&raw,folder,None,None,Some(&key))?;
            Ok(json!({"id":id}))
        }
        "oftSave" if oft && id==0=>{
            let name=s(a,"name").trim();
            ensure!(!name.is_empty() && name.chars().count()<=180 && !name.chars().any(char::is_control),
                "Bitte einen Vorlagennamen eingeben.");
            let header=mime::headers(&raw)?;
            db.execute_batch("CREATE TABLE IF NOT EXISTS outlook_file_templates(
                id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, name_key TEXT NOT NULL UNIQUE,
                subject TEXT NOT NULL, digest TEXT NOT NULL, eml BLOB NOT NULL)")?;
            let saved=db.execute("INSERT OR IGNORE INTO outlook_file_templates(name,name_key,subject,digest,eml) VALUES(?,?,?,?,?)",
                params![name,name.to_lowercase(),s(&header,"subject"),mime::digest(&raw),raw])?;
            ensure!(saved==1,"Eine Vorlage mit diesem Namen ist bereits vorhanden.");
            Ok(json!({"id":db.last_insert_rowid()}))
        }
        "oftDraft" if oft=>{
            let account=n(a,"account");
            let owner=(account>0).then_some(account);
            let address=if account>0 {
                let acct=store::account(db,account)?;
                s(&acct,"email").to_owned()
            } else {"entwurf@localhost.invalid".into()};
            let draft=fresh_draft(&raw,&address,a["recipients"]==true)?;
            let folder=store::folder(db,owner,"Entwürfe","drafts",None)?;
            let id=mime::store_prepared_draft(store,db,&draft,folder,owner,&|tx,id|{
                tx.execute("UPDATE messages SET unread=0,read_origin='draft',bcc='' WHERE id=?",[id])?;
                Ok(())
            })?;
            Ok(json!({"id":id,"account_id":account}))
        }
        _=>bail!("Bitte eine MSG- oder OFT-Datei auswählen."),
    }
}
