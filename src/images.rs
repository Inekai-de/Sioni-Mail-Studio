use crate::store::{on, s, setting, valid_email};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{
    io::{self, Read},
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::Arc,
    time::Duration,
};
use url::Url;
pub fn automatic(db: &Connection, m: &Value) -> Result<bool> {
    automatic_for(db,m,crate::protection::links_blocked(db,crate::store::n(m,"id"))?)
}
pub(crate) fn automatic_for(db: &Connection, m: &Value, blocked:bool) -> Result<bool> {
    let source=crate::safe_senders::lookup(db,crate::store::n(m,"account_id"),s(m,"sender"))?;
    image_preference(db,m,blocked,&source,image_sender_allowed(db,s(m,"sender"))?)
}
fn image_sender_allowed(db:&Connection,sender:&str) -> Result<bool> {
    let address=sender.trim().to_lowercase();
    if !valid_email(&address) {return Ok(false);}
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM settings s, json_each(s.value) j
        WHERE s.key='mail_image_senders' AND j.type='text' AND j.value=? COLLATE NOCASE)")?
        .query_row([address],|r|r.get(0))?)
}
fn image_preference(db:&Connection,m:&Value,blocked:bool,source:&crate::safe_senders::Sources,image_sender:bool) -> Result<bool> {
    if blocked || matches!(s(m, "folder_kind"), "junk" | "trash") || s(m, "body_state") != "full" {
        return Ok(false);
    }
    let id = crate::store::n(m, "id");
    let trusted = source.trusted();
    // Explicit consent is the decision, independent of body, label and attachment
    // heuristics. The reader, live policy, cache and downloader all pass here.
    if source.full_grant() {
        return source.granted_for(db, id);
    }
    let (flags, filed) = crate::protection::policy_verdict(db, id, false)?;
    if crate::protection::notice(flags) {
        // A sender or exact domain must still be trusted at download time.
        // A general image preference or a picture-only grant is insufficient.
        return Ok(trusted
            && filed.is_empty()
            && crate::protection::prose_image_exception(db, id, flags)?);
    }
    if !trusted && !filed.is_empty() {
        return Ok(false);
    }
    if trusted {
        return Ok(true);
    }
    let mode = setting(db, "mail_image_mode", json!("trusted"))?;
    Ok(mode == "always" || (mode == "trusted" && image_sender))
}
pub fn raster_type(bytes: &[u8]) -> Option<&'static str> {
    // Only the format, nonzero dimensions and overflow are relevant here.
    raster_format(bytes,usize::MAX)
}
pub(crate) fn raster_signature(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        Some("jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else {
        None
    }
}
pub(crate) fn raster_format(bytes: &[u8], max_pixels: usize) -> Option<&'static str> {
    let typ = raster_signature(bytes)?;
    let size = imagesize::blob_size(bytes).ok()?;
    if size.width == 0 || size.height == 0 || size.width.checked_mul(size.height)? > max_pixels {
        return None;
    }
    Some(typ)
}
pub fn data_image(bytes: &[u8]) -> Option<String> {
    let typ = raster_type(bytes)?;
    Some(format!("data:image/{typ};base64,{}",STANDARD.encode(bytes)))
}
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(x) => {
            let [a, b, c, _] = x.octets();
            !matches!(a, 0 | 10 | 127 | 224..=255)
                && !(a == 100 && (64..=127).contains(&b))
                && !(a == 169 && b == 254)
                && !(a == 172 && (16..=31).contains(&b))
                && !(a == 192 && (b == 168 || b == 0 || b == 2 || (b == 88 && c == 99)))
                && !(a == 198 && (b == 18 || b == 19 || b == 51))
                && !(a == 203 && b == 0 && c == 113)
        }
        IpAddr::V6(x) => {
            let h = x.segments();
            h[0] & 0xe000 == 0x2000
                && h[0] != 0x2002
                && !(h[0] == 0x2001 && (h[1] <= 0x1ff || h[1] == 0xdb8))
        }
    }
}
pub fn agent() -> Result<ureq::Agent> {
    Ok(ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(12))
        .timeout_write(Duration::from_secs(12))
        .tls_connector(Arc::new(native_tls::TlsConnector::new()?))
        .resolver(|name: &str| -> io::Result<Vec<SocketAddr>> {
            let addrs: Vec<_> = name.to_socket_addrs()?.collect();
            if addrs.is_empty() || addrs.iter().any(|x| !public(x.ip())) {
                return Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "Lokales Bildziel gesperrt.",
                ));
            }
            Ok(addrs)
        })
        .build())
}
mod fetch;
use fetch::fetch_batch;
pub(crate) use fetch::Downloaded;
#[cfg(test)]
pub(crate) use fetch::download;
#[cfg(test)]
mod fetch_tests;

fn message_policy_fields(db:&Connection,id:i64) -> Result<Value> {
    crate::store::one(db,"SELECT m.id,m.account_id,m.sender,m.body_state,CASE WHEN f.trash_root IS NULL THEN f.kind ELSE 'trash' END AS folder_kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=?",[id])
}
pub fn content_policy(db:&Connection,id:i64) -> Result<Value> {
    let m=message_policy_fields(db,id)?;
    let blocked=crate::protection::links_blocked(db,id)?;
    display_policy(db,&m,blocked)
}
pub(crate) fn display_policy(db:&Connection,m:&Value,blocked:bool) -> Result<Value> {
    let source = crate::safe_senders::lookup(db,crate::store::n(m,"account_id"),s(m,"sender"))?;
    let trusted = source.trusted();
    let full = source.granted_for(db,crate::store::n(m,"id"))?;
    let visible = trusted && (!source.full_grant() || full) && !blocked && !matches!(s(m,"folder_kind"),"junk"|"trash");
    let kind = if !visible {None} else if source.address_safe || source.always_allowed {Some("address")} else {Some("domain")};
    let image_sender=image_sender_allowed(db,s(m,"sender"))?;
    Ok(json!({"links_blocked":blocked,"image_sender_allowed":image_sender,"auto_images":image_preference(db,m,blocked,&source,image_sender)?,
        "skip_link_comparison":full,
        "explicitly_trusted":trusted,"trusted_source":kind,"folder_kind":m["folder_kind"]}))
}
fn authorize(db: &Connection, a: &Value) -> Result<()> {
    let id = crate::store::n(a, "id");
    let m=message_policy_fields(db,id)?;
    ensure!(!crate::protection::links_blocked(db,id)?, "Externe Bilder sind in dieser Nachricht gesperrt.");
    ensure!(
        on(&a["once"]) || automatic_for(db, &m,false)?,
        "Bilder sind für diesen Absender gesperrt."
    );
    Ok(())
}
pub(crate) mod offline;
pub(crate) fn load_files(db: &Connection, a: &Value) -> Result<(Vec<(String,Downloaded)>,serde_json::Map<String,Value>)> {
    authorize(db,a)?;
    let id=crate::store::n(a,"id");
    let urls = a["urls"].as_array().context("Bildadressen fehlen")?;
    let keep=!on(&a["once"]) && on(&setting(db,"offline_bodies",json!(false))?);
    let path:Option<String>=if keep {
        db.query_row("SELECT raw_path FROM messages WHERE id=? AND body_state='full' AND raw_path<>''",[id],|row|row.get(0)).ok()
    }else{None};
    let mut files=Vec::new();
    let mut missing=Vec::new();
    for url in urls {
        if let (Some(name),Some(original))=(url.as_str(),path.as_deref()){
            if let Ok(Some(download))=offline::restore(db,id,original,name){
                files.push((name.to_owned(),download));continue;
            }
        }
        missing.push(url.clone());
    }
    let (mut fresh,failures)=if missing.is_empty(){(Vec::new(),Default::default())}
    else if on(&a["cache_only"]) || crate::inbox_focus::offline(db)? {
        (Vec::new(),missing.iter().filter_map(Value::as_str).map(|key|(key.to_owned(),json!("offline"))).collect())
    }else{
        fetch::fetch_files(&agent()?,&missing)
    };
    authorize(db,a)?;
    if let Some(original)=path.filter(|_|!fresh.is_empty()){
        if on(&setting(db,"offline_bodies",json!(false))?) {
            // A full disk must never discard an already received image.
            for (url,picture) in &mut fresh {
                let _ = offline::persist(db,id,&original,url,picture);
            }
        }
    }
    files.extend(fresh);
    Ok((files,failures))
}
pub fn load(db: &Connection, a: &Value) -> Result<Value> {
    authorize(db,a)?;
    let id = crate::store::n(a,"id");
    let urls = a["urls"].as_array().context("Bildadressen fehlen")?;
    crate::inbox_focus::require_online(db)?;
    ensure!(!on(&a["cache_only"]), "Das Postfach ist offline.");
    let result = fetch_batch(&agent()?, urls, a["detailed"] == true);
    // A user may revoke the grant while a request is still in flight.
    if crate::protection::links_blocked(db, id)?
        || (!on(&a["once"]) && !automatic(db, &message_policy_fields(db, id)?)?)
    {
        return Ok(Value::Null);
    }
    Ok(result)
}
