use crate::{compose, store::{self, s}};
use anyhow::Result;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub(crate) fn is_reply(form: &Value) -> bool {
    form["calendar"].is_null() && form["is_reply"].as_bool()
        .unwrap_or_else(|| !s(form, "in_reply_to").trim().is_empty())
}

/// Reconstruct only a unique, local source for replies drafted before 1.2.6.
/// The original reply address and quotation are never guessed from the subject.
/// Iterate accounts first to use the indexed (account_id,message_id) lookup.
pub(crate) fn previous_source(db: &Connection, message: &mut Value) -> Result<()> {
    let extra = &message["extra"];
    let parent = s(extra, "in_reply_to").trim();
    if s(message, "folder_kind") != "drafts" || extra["reply_check"].is_object()
        || !is_reply(extra) || parent.is_empty()
    {
        return Ok(());
    }
    let previous = store::rows(db,
        "SELECT m.account_id, a.email AS received, m.sender, m.recipient, m.cc, f.kind AS folder_kind
         FROM accounts a CROSS JOIN messages m JOIN folders f ON m.folder_id=f.id
         WHERE m.account_id=a.id AND m.message_id<>'' AND m.message_id=?1
           AND m.id<>?2 AND f.kind NOT IN ('drafts','outbox') LIMIT 2",
        params![parent, store::n(message,"id")])?;
    if let [source] = previous.as_slice() {
        message["extra"]["reply_check"] = source.clone();
    }
    Ok(())
}

// Keep only EMAIL properties while unfolding. A vCard may also contain a large PHOTO.
fn card_addresses(card: &str) -> Vec<String> {
    let mut values = Vec::<String>::new();
    let mut continuing = false;
    for line in card.lines() {
        if let Some(tail) = line.strip_prefix([' ', '\t']) {
            if continuing { values.last_mut().unwrap().push_str(tail); }
            continue;
        }
        continuing = false;
        if let Some((field, value)) = line.split_once(':') {
            let field = field.split(';').next().unwrap_or(field).rsplit('.').next().unwrap_or(field);
            if field.eq_ignore_ascii_case("EMAIL") {
                values.push(value.to_owned());
                continuing = true;
            }
        }
    }
    values.into_iter().filter_map(|v| {
        let v = v.trim();
        let v = if v.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("mailto:")) { &v[7..] } else { v };
        v.parse::<lettre::Address>().ok().map(|a| a.to_string())
    }).collect()
}

pub(crate) fn directory(db: &Connection) -> Result<Vec<Value>> {
    let mut list = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut q = db.prepare("SELECT name,email,raw_vcard FROM contacts ORDER BY name COLLATE NOCASE,id")?;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let name: String = row.get(0)?;
        let primary: String = row.get(1)?;
        let more = card_addresses(row.get_ref(2)?.as_str()?);
        for addr in std::iter::once(primary.trim()).chain(more.iter().map(String::as_str)) {
            if addr.parse::<lettre::Address>().is_ok() && seen.insert(addr.to_ascii_lowercase()) {
                list.push(json!({"name":name,"email":addr}));
            }
        }
    }
    Ok(list)
}

/// The outbound envelope has already been accepted by SMTP when this runs.
pub(crate) fn record(db: &Connection, form: &Value, to: &str, cc: &str) -> Result<usize> {
    if !is_reply(form) || !store::on(&store::setting(db, "auto_reply_contacts", json!(true))?) {
        return Ok(0);
    }
    let mut people = BTreeMap::new();
    for list in [to, cc] {
        for mb in compose::recipients(list)? {
            let address = mb.email.to_string();
            let label = mb.name.filter(|n| !n.trim().is_empty()).or_else(|| {
                (s(form, "reply_name_address").eq_ignore_ascii_case(&address))
                    .then(|| s(form, "reply_name").to_owned())
            }).unwrap_or_default();
            let entry = people.entry(address.to_ascii_lowercase()).or_insert((address, String::new()));
            if entry.1.is_empty() { entry.1 = label.trim().to_owned(); }
        }
    }
    if people.is_empty() { return Ok(0); }
    let tx = rusqlite::Transaction::new_unchecked(db, TransactionBehavior::Immediate)?;
    let mut known = tx.prepare_cached(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE trim(email)=?1 COLLATE NOCASE)
          OR EXISTS(SELECT 1 FROM contacts WHERE trim(email)=?1 COLLATE NOCASE)")?;
    for key in people.keys().cloned().collect::<Vec<_>>() {
        if known.query_row([&key], |r| r.get::<_, bool>(0))? { people.remove(&key); }
    }
    drop(known);
    if !people.is_empty() {
        let mut cards = tx.prepare("SELECT raw_vcard FROM contacts WHERE raw_vcard<>''")?;
        let mut rows = cards.query([])?;
        while let Some(row) = rows.next()? {
            for email in card_addresses(row.get_ref(0)?.as_str()?) {
                people.remove(&email.to_ascii_lowercase());
            }
            if people.is_empty() { break; }
        }
    }
    let mut added = 0;
    for (address, name) in people.values() {
        let label = if name.is_empty() { address } else { name };
        added += tx.execute("INSERT INTO contacts(name,email) VALUES(?,?)", params![label, address])?;
    }
    tx.commit()?;
    Ok(added)
}

pub(crate) fn record_queued(db: &Connection, id: i64) -> Result<usize> {
    let form = store::setting(db, &format!("draft_extra_{id}"), Value::Null)?;
    if !is_reply(&form) { return Ok(0); }
    let (to, cc): (String, String) = db.query_row(
        "SELECT recipient,cc FROM messages WHERE id=?", [id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    record(db, &form, &to, &cc)
}
