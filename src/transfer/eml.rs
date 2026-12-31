//! Single-message export preserves the raw message, including transport headers.
//! The mailbox interchange format and "forward as attachment" intentionally differ.
use crate::{backup, mime, network, security_providers, store::Store, switch_file};
use anyhow::{ensure, Context, Result};
use rusqlite::{Connection, OptionalExtension};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Component, Path},
    sync::atomic::AtomicBool,
};

const BAD_TARGET: &str =
    "Bitte einen anderen Speicherort und einen Dateinamen mit der Endung .eml wählen.";
const NO_ORIGINAL: &str =
    "Die Originalmail fehlt oder ist beschädigt. Prüfe den Datenordner und den Schutzverlauf.";
const WRITE_ERROR: &str = "Speichern fehlgeschlagen. Prüfe den Zielordner und die Schreibrechte.";

pub(crate) fn validate_name(path: &Path) -> Result<()> {
    let name = path
        .file_name()
        .and_then(|v| v.to_str())
        .context(BAD_TARGET)?;
    ensure!(
        path.is_absolute()
            && !path.components().any(|c| matches!(c, Component::ParentDir))
            && !name.contains([':', '/', '\\'])
            && !name
                .chars()
                .any(|ch| ch.is_control() || crate::protection::bidi(ch))
            && path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("eml")),
        BAD_TARGET
    );
    Ok(())
}

fn source(db: &Connection, id: i64) -> Result<(String, String)> {
    let (state, raw, blocked): (String, String, bool) = db
        .query_row(
            "SELECT body_state,raw_path,EXISTS(SELECT 1 FROM mail_file_notices
         WHERE message=m.id AND reason='Vom Virenschutz gesperrt') FROM messages m WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .context("Die E-Mail ist nicht mehr verfügbar.")?;
    ensure!(!blocked && state != "blocked", "Vom Virenschutz gesperrt");
    Ok((state, raw))
}

pub(crate) fn save(
    store: &Store,
    db: &Connection,
    id: i64,
    path: &Path,
    stop: &AtomicBool,
) -> Result<()> {
    super::check(stop)?;
    validate_name(path)?;
    let parent = path
        .parent()
        .context(BAD_TARGET)?
        .canonicalize()
        .context(WRITE_ERROR)?;
    for folder in ["raw", "attachments"] {
        ensure!(!parent.starts_with(store.root.join(folder)), BAD_TARGET);
    }
    let file_name = path
        .file_name()
        .and_then(|v| v.to_str())
        .context(BAD_TARGET)?;
    let output = parent.join(file_name);
    let overwrite = output.try_exists().context(WRITE_ERROR)?;
    if overwrite {
        ensure!(fs::symlink_metadata(&output)?.is_file(), BAD_TARGET);
    }

    // Only fetch after the user chose a destination. Do not call markDisplayedRead.
    let mut entry = source(db, id)?;
    if entry.0 == "headers" {
        network::body(store, id, stop).context("Die vollständige E-Mail konnte nicht geladen werden. Prüfe die Verbindung zum Postfach.")?;
        entry = source(db, id)?;
    }
    let (state, raw) = entry;
    ensure!(
        state == "full",
        "Der Inhalt ist blockiert oder auf dem Server nicht mehr verfügbar."
    );
    let expected = switch_file::hash(&raw).context(NO_ORIGINAL)?;
    let blocked = || -> Result<bool> {
        Ok(db.query_row(
            "SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",
            [expected],
            |r| r.get(0),
        )?)
    };
    ensure!(!blocked()?, "Vom Virenschutz gesperrt");
    let input =
        File::open(store.local_file(&raw, "raw").context(NO_ORIGINAL)?).context(NO_ORIGINAL)?;
    let size = input.metadata()?.len();
    ensure!((1..=mime::MAX_MAIL as u64).contains(&size), NO_ORIGINAL);
    super::check(stop)?;
    // Windows checks the staged file. Verify exactly those bytes before publishing.
    let staged = security_providers::stage_attachment(&parent, file_name, input.take(size + 1))
        .context(WRITE_ERROR)?;
    let data = File::open(&staged).context(WRITE_ERROR)?;
    ensure!(
        data.metadata()?.len() == size
            && backup::digest_stream(data.take(size + 1), io::sink(), stop)? == expected,
        NO_ORIGINAL
    );
    ensure!(!blocked()? && source(db, id)? == (state, raw), NO_ORIGINAL);
    ensure!(!store.access.status().locked, "Die App ist gesperrt.");
    super::check(stop)?;
    // Existing names have already gone through the native Save As overwrite prompt.
    if overwrite {
        staged.persist(output)
    } else {
        staged.persist_noclobber(output)
    }
    .map_err(|e| e.error)
    .context(WRITE_ERROR)?;
    Ok(())
}

#[cfg(test)]
mod tests;

// Export an independent, edited copy. Reuse the normal verified export to
// stage the source, then verify the reduced copy separately before publishing.
pub(crate) fn copy28(store:&Store,db:&Connection,a:&serde_json::Value,stop:&AtomicBool)->Result<serde_json::Value>{
 use crate::store::{s,n};
 use serde_json::json;
 let id=n(a,"id");
 let (state,raw)=source(db,id)?;
 ensure!(state=="full","Bitte zuerst die vollständige Mail laden.");
 let original=switch_file::hash(&raw).context(NO_ORIGINAL)?;
 ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=?)",[original],|r|r.get::<_,bool>(0))?,"Datei gesperrt.");
 let mut bytes=Vec::new();
 File::open(store.local_file(&raw,"raw")?)?.take(mime::MAX_MAIL as u64+1).read_to_end(&mut bytes)?;
 ensure!(bytes.len()<=mime::MAX_MAIL&&backup::digest_stream(&bytes[..],io::sink(),stop)?==original,NO_ORIGINAL);
 let parsed=mailparse::parse_mail(&bytes)?;
 ensure!(parsed.ctype.mimetype=="multipart/mixed"&&!parsed.parts().any(|p|matches!(p.ctype.mimetype.as_str(),"multipart/encrypted"|"multipart/signed"|"application/pkcs7-mime"|"application/x-pkcs7-mime"|"application/pgp-encrypted"|"application/pgp-signature"|"application/pkcs7-signature"))&&!bytes.windows(14).any(|w|w==b"-----BEGIN PGP"),"Nur ungeschützte Mails mit getrennten Anlagen sind geeignet.");
 let mut names=vec![];let mut spans=vec![];
 for (i,p) in parsed.subparts.iter().enumerate(){
 let d=p.get_content_disposition();
 if d.disposition==mailparse::DispositionType::Inline{continue}
 if let Some(name)=d.params.get("filename").or_else(||p.ctype.params.get("name")){
 names.push(json!({"index":i,"name":name}));
 let start=p.raw_bytes.as_ptr() as usize-bytes.as_ptr() as usize;
 spans.push((i,start,start+p.raw_bytes.len()));
 }}
 ensure!(!names.is_empty(),"Keine separat entfernbaren Anlagen.");
 if s(a,"path").is_empty(){return Ok(json!({"files":names,"digest":original,"subject":db.query_row("SELECT subject FROM messages WHERE id=?",[id],|r|r.get::<_,String>(0))?}))}
 ensure!(s(a,"digest")==original,"Die Nachricht hat sich geändert.");
 let omit=a["omit"].as_array().context("Auswahl fehlt")?;
 let mut data=b"X-Sioni-Edited-Copy: attachments removed\r\n".to_vec();
 let mut pos=0;let mut removed=0;
 for (i,start,end) in spans{
 if omit.contains(&json!(i)){
 ensure!(pos<=start&&end<=bytes.len(),NO_ORIGINAL);
 data.extend_from_slice(&bytes[pos..start]);
 data.extend_from_slice(b"Content-Type: text/plain; charset=us-ascii\r\n\r\n[Anlage aus dieser Kopie entfernt]\r\n");
 pos=end;removed+=1;
 }}
 ensure!(removed>0&&removed==omit.len(),"Bitte Anlagen auswählen.");
 data.extend_from_slice(&bytes[pos..]);
 ensure!(mailparse::parse_mail(&data)?.subparts.len()==parsed.subparts.len(),NO_ORIGINAL);
 let path=Path::new(s(a,"path"));validate_name(path)?;
 let parent=path.parent().context(BAD_TARGET)?.canonicalize()?;
 ensure!(!parent.starts_with(store.root.join("raw"))&&!parent.starts_with(store.root.join("attachments")),BAD_TARGET);
 let name=path.file_name().and_then(|v|v.to_str()).context(BAD_TARGET)?;
 let staged=security_providers::stage_attachment(&parent,name,&data[..]).context(WRITE_ERROR)?;
 ensure!(backup::digest_stream(File::open(&staged)?,io::sink(),stop)?==backup::digest_stream(&data[..],io::sink(),stop)?&&!store.access.status().locked&&source(db,id)?==(state,raw),NO_ORIGINAL);
 staged.persist_noclobber(parent.join(name)).map_err(|e|e.error).context("Bitte neuen Dateinamen wählen.")?;
 Ok(json!(true))
}
