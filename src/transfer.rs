use crate::{
    mime, organizer,
    store::{self, n, on, rows, s, Store},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub type Progress<'a> = &'a dyn Fn(Value);
mod import_progress;
pub(crate) mod eml;
pub(crate) use import_progress::{step as import_step, ImportMeter};
pub(crate) fn check(c: &AtomicBool) -> Result<()> {
    ensure!(!c.load(Ordering::Relaxed), "Abgebrochen.");
    Ok(())
}
fn contact(db: &Connection, mut v: Value) -> Result<i64> {
    let email=s(&v,"email").trim();
    if !email.is_empty(){
        let ids=rows(db,"SELECT id FROM contacts WHERE trim(email)=? COLLATE NOCASE ORDER BY id LIMIT 2",[email])?;
        if let Some(first)=ids.first(){
            let id=n(first,"id");
            return if ids.len()==1{crate::contact_photo::fill_missing(db,id,&v)}else{Ok(id)};
        }
    }else{
        // A telephone or other corroborating field distinguishes phone-only namesakes.
        v=crate::contact_details::prepare(db,&v)?;
        let mut matches=Vec::new();
        for mut existing in rows(db,"SELECT * FROM contacts WHERE email='' AND name=? COLLATE NOCASE",[s(&v,"name")])?{
            crate::contact_details::expand(&mut existing);
            if ["phone","mobile","work_phone","company","birthday"].iter().all(|k|s(&existing,k)==s(&v,k)) && crate::contact_details::same_channels(&existing,&v){matches.push(n(&existing,"id"));}
        }
        if let Some(&id)=matches.first(){
            let identified=["phone","mobile","work_phone"].iter().any(|k|!s(&v,k).trim().is_empty()) || v["other_phones"].as_array().is_some_and(|a|!a.is_empty());
            return if matches.len()==1 && identified{crate::contact_photo::fill_missing(db,id,&v)}else{Ok(id)};
        }
    }
    if v["name"].is_null() {
        v["name"] = v["email"].clone();
    }
    organizer::save(db, "contacts", &v)
}
fn decode(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    std::str::from_utf8(bytes)
        .map(str::to_owned)
        .unwrap_or_else(|_| encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned())
}
pub(crate) fn prop(v: &str) -> String {
    let mut out = String::new();
    let mut chars = v.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(v) = chars.next() {
                out.push(if v == 'n' || v == 'N' { '\n' } else { v })
            }
        } else {
            out.push(c)
        }
    }
    out
}
pub(crate) fn esc(v: &str) -> String {
    v.replace('\\', "\\\\")
        .replace('\r', "")
        .replace('\n', "\\n")
        .replace(',', "\\,")
        .replace(';', "\\;")
}
pub(crate) fn unfolded(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut quoted=false;
    let mut binary_photo=false;
    for line in text.lines() {
        let folded=line.strip_prefix([' ','\t']);
        if let Some(prev)=out.last_mut() {
            if quoted && prev.ends_with('=') {
                prev.pop();prev.push_str(folded.unwrap_or(line));continue;
            }
            if let Some(rest)=folded {prev.push_str(rest);continue;}
            if binary_photo && !line.is_empty() && line.bytes().all(|b|b.is_ascii_alphanumeric() || matches!(b,b'+'|b'/'|b'=')){prev.push_str(line);continue;}
        }
        binary_photo=line.split_once(':').is_some_and(|(k,_)|crate::contact_photo::legacy_base64(k));
        quoted=line.split_once(':').is_some_and(|(k,_)|k.split(';').any(|p|p.eq_ignore_ascii_case("ENCODING=QUOTED-PRINTABLE")));
        out.push(line.to_owned());
    }
    out
}
pub(crate) fn idate(v: &str) -> String {
    if v.len() >= 8
        && v.as_bytes()
            .get(..8)
            .is_some_and(|v| v.iter().all(u8::is_ascii_digit))
    {
        let date = format!("{}-{}-{}", &v[..4], &v[4..6], &v[6..8]);
        if v.as_bytes().get(8) == Some(&b'T')
            && v.len() >= 13
            && v.as_bytes()[9..13].iter().all(u8::is_ascii_digit)
        {
            let secs = if v.len() >= 15 && v.as_bytes()[13..15].iter().all(u8::is_ascii_digit) {
                &v[13..15]
            } else {
                "00"
            };
            return format!(
                "{date}T{}:{}:{secs}{}",
                &v[9..11],
                &v[11..13],
                if v.ends_with('Z') { "Z" } else { "" }
            );
        }
        return date;
    }
    v.to_string()
}
pub(crate) fn calendar_field(v: &str) -> String {
    let mut field = v.split('.').next().unwrap_or(v).replace(['-', ':'], "");
    if v.ends_with('Z') && !field.ends_with('Z') {
        field.push('Z');
    }
    if field.trim_end_matches('Z').len() == 13 && field.contains('T') {
        field.insert_str(13, "00");
    }
    field
}
fn timezones(text: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut block = Vec::new();
    for l in unfolded(text) {
        if l == "BEGIN:VTIMEZONE" {
            block = vec![l];
            continue;
        }
        if !block.is_empty() {
            let end = l == "END:VTIMEZONE";
            block.push(l);
            if end {
                result.push(block.join("\r\n") + "\r\n");
                block.clear();
            }
        }
    }
    result
}
fn field_name(left: &str) -> String {
    left.split(';')
        .next()
        .unwrap_or(left)
        .rsplit('.')
        .next()
        .unwrap_or(left)
        .to_ascii_uppercase()
}
// Keep additional address fields, recurrence exceptions, TZID parameters and nested alarms.
// The editor owns only the first occurrence of each editable field.
pub(crate) fn merge_component(raw: &str, kind: &str, replacements: &[(&str, String)]) -> String {
    let mut values: HashMap<_, _> = replacements.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let mut out = Vec::new();
    let mut nested = 0;
    for l in unfolded(raw) {
        if l == format!("END:{kind}") && nested == 1 {
            for (k, v) in replacements {
                if values.contains_key(k) && !v.is_empty() {
                    let suffix = if matches!(*k,"DTSTART" | "DTEND" | "DUE") && !v.contains('T') { ";VALUE=DATE" } else { "" };
                    out.push(format!("{k}{suffix}:{v}"));
                }
            }
            out.push(l);
            break;
        }
        if l.starts_with("BEGIN:") {
            nested += 1;
            out.push(l);
            continue;
        }
        if l.starts_with("END:") {
            nested -= 1;
            out.push(l);
            continue;
        }
        if nested == 1 {
            if let Some((left, old)) = l.split_once(':') {
                let key = field_name(left);
                if let Some(new) = values.remove(key.as_str()) {
                    if new.is_empty() {
                        continue;
                    }
                    let date = matches!(key.as_str(), "DTSTART" | "DTEND" | "DUE");
                    if date && idate(old) == idate(new) {
                        out.push(l);
                        continue;
                    }
                    let left = if date && !new.contains('T') {
                        format!("{key};VALUE=DATE")
                    } else if date
                        && (new.ends_with('Z') || left.to_ascii_uppercase().contains("VALUE=DATE"))
                    {
                        key
                    } else {
                        left.into()
                    };
                    out.push(format!("{left}:{new}"));
                    continue;
                }
            }
        }
        out.push(l);
    }
    out.join("\r\n") + "\r\n"
}

fn priority_number(value: &str) -> i64 {
    value.trim().parse::<i64>().ok().filter(|p| (0..=9).contains(p)).unwrap_or(0)
}
pub(crate) fn priority_field(v: &Value) -> String {
    let priority = n(v,"priority");
    if (1..=9).contains(&priority) { priority.to_string() } else { String::new() }
}
pub(crate) fn restore_event_priorities(db: &Connection) -> Result<()> {
    let mut query = db.prepare("SELECT id,ical_raw FROM events WHERE instr(upper(ical_raw),'PRIORITY')>0")?;
    let mut records = query.query([])?;
    while let Some(row) = records.next()? {
        let raw: String = row.get(1)?;
        let mut depth = 0;
        for line in unfolded(&raw) {
            if line.starts_with("BEGIN:") {depth += 1; continue}
            if line.starts_with("END:") {depth -= 1; continue}
            if let Some((key,value)) = line.split_once(':') {
                if depth == 1 && field_name(key) == "PRIORITY" {
                    db.execute("UPDATE events SET priority=? WHERE id=?",params![priority_number(value),row.get::<_,i64>(0)?])?;
                    break;
                }
            }
        }
    }
    Ok(())
}

pub fn import_cards(db: &Connection, text: &str) -> Result<usize> {
    let zones = timezones(text);
    let mut nested = 0;
    let mut count = 0;
    let mut typ = String::new();
    let mut data = HashMap::<String, String>::new();
    let mut raw = Vec::<String>::new();
    for line in unfolded(text) {
        if let Some(v) = line.strip_prefix("BEGIN:") {
            if matches!(v, "VCARD" | "VEVENT" | "VTODO") {
                typ = v.into();
                nested = 0;
                data.clear();
                raw = vec![line];
            } else if !typ.is_empty() {
                nested += 1;
                raw.push(line)
            }
            continue;
        }
        if typ.is_empty() {
            continue;
        }
        raw.push(line.clone());
        if nested > 0 {
            if line.starts_with("END:") {
                nested -= 1;
            }
            continue;
        }
        if line == format!("END:{typ}") {
            let g = |k: &str| data.get(k).map(String::as_str).unwrap_or("");
            let raw = raw.join("\r\n") + "\r\n";
            let key = mime::digest(raw.as_bytes());
            if typ == "VCARD" {
                let mut v=crate::contact_details::parse(&raw);
                if !s(&v,"name").trim().is_empty() || !s(&v,"email").is_empty(){
                    v["raw_vcard"]=raw.into();
                    contact(db,v)?;
                    count += 1;
                }
            } else if typ == "VEVENT" {
                let uid = g("UID");
                let recurrence_id = g("RECURRENCE-ID");
                let existing=rows(db,"SELECT e.ical_raw,e.metadata,e.local_calendar,coalesce(e.series_origin,e.local_calendar,0) AS origin,
                    NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='events' AND l.item=e.id)
                    AND NOT EXISTS(SELECT 1 FROM meeting_inbox i WHERE i.event=e.id)
                    AND NOT EXISTS(SELECT 1 FROM meeting_hosts h WHERE h.event=e.id) AS local_import
                    FROM events e WHERE e.source_key=? OR (e.uid<>'' AND e.uid=?)",params![key,uid])?;
                let same=existing.iter().any(|e|{
                    let prior:Value=serde_json::from_str(s(e,"metadata")).unwrap_or(Value::Null);
                    s(e,"ical_raw")==raw||!uid.is_empty()&&s(&prior,"recurrence_id")==recurrence_id
                });
                if !same {
                    let mut books=existing.iter().filter(|e|!uid.is_empty() && e["local_import"]==1)
                        .map(|e|(e["local_calendar"].as_i64(),e["origin"].as_i64()));
                    let placement=books.next().filter(|first|books.all(|other|other==*first)).unwrap_or((None,None));
                    db.execute("INSERT INTO events(title,start,end,location,description,all_day,uid,ical_raw,recurrence,source_key,metadata,priority,local_calendar,series_origin) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",params![g("SUMMARY"),idate(g("DTSTART")),idate(g("DTEND")),g("LOCATION"),g("DESCRIPTION"),!g("DTSTART").contains('T'),uid,raw,g("RRULE"),key,json!({"timezones":zones,"recurrence_id":recurrence_id}).to_string(),priority_number(g("PRIORITY")),placement.0,placement.1])?;
                    count += 1;
                }
            } else {
                if crate::task_format::import(db, &raw, &zones)? {
                    count += 1;
                }
            }
            typ.clear();
            continue;
        }
        if let Some((field, v)) = line.split_once(':') {
            let field = field
                .split(';')
                .next()
                .unwrap_or(field)
                .rsplit('.')
                .next()
                .unwrap_or(field)
                .to_ascii_uppercase();
            data.entry(field).or_insert_with(|| prop(v));
        }
    }
    Ok(count)
}
fn csv_contacts(db: &Connection, path: &Path) -> Result<usize> {
    let raw = decode(&fs::read(path)?);
    let first = raw.lines().next().unwrap_or("");
    let delim = if first.matches(';').count() > first.matches(',').count() {
        b';'
    } else {
        b','
    };
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(delim)
        .from_reader(raw.as_bytes());
    let cols = reader.headers()?.clone();
    let mut count = 0;
    for row in reader.records() {
        let row = row?;
        let sioni = cols
            .iter()
            .position(|k| k == "Sioni-CSV-Format")
            .and_then(|i| row.get(i))
            == Some("1");
        let get = |names: &[&str]| {
            cols.iter()
                .position(|x| names.contains(&x.trim().to_lowercase().as_str()))
                .and_then(|i| row.get(i))
                .map(|v| {
                    if sioni
                        && v.starts_with('\'')
                        && v[1..].starts_with(['=', '+', '-', '@', '\t', '\r', '\''])
                    {
                        &v[1..]
                    } else {
                        v
                    }
                })
                .unwrap_or("")
        };
        let name = get(&["name", "display name", "anzeigename", "full name"]);
        let email = get(&[
            "email",
            "e-mail",
            "e-mail-adresse",
            "e-mail address", "email address", "e-mail 1 - value",
            "primary email",
            "haupt-e-mail-adresse",
        ]);
        let full = if name.is_empty() {
            format!(
                "{} {}",
                get(&["vorname", "first name"]),
                get(&["nachname", "last name"])
            )
            .trim()
            .into()
        } else {
            name.to_owned()
        };
        if full.is_empty() && email.is_empty() {
            continue;
        }
        let mut v=json!({"name":full,"email":email,"phone":get(&["telefon","phone","home phone","telefon privat","privattelefon"]),"company":get(&["firma","company","organisation"]),"notes":get(&["notizen","notes"])});
        v["home_email"]=get(&["e-mail privat"]).into();
        v["work_email"]=get(&["e-mail geschäftlich"]).into();
        v["mobile"]=get(&["handy","mobiltelefon","mobile phone"]).into();
        v["work_phone"]=get(&["telefon geschäftlich","business phone","geschäftstelefon"]).into();
        v["honorific"]=get(&["titel","title"]).into();
        v["job_title"]=get(&["position","job title"]).into();
        v["department"]=get(&["abteilung","department"]).into();
        v["birthday"]=get(&["geburtstag","birthday"]).into();
        v["home_street"]=get(&["straße privat","home street"]).into();
        v["home_extra"]=get(&["adresszusatz privat","home street 2"]).into();
        v["home_box"]=get(&["postfach privat","home address po box"]).into();
        v["home_zip"]=get(&["plz privat","home postal code"]).into();
        v["home_city"]=get(&["ort privat","home city"]).into();
        v["home_region"]=get(&["region privat","home state"]).into();
        v["home_country"]=get(&["land privat","home country/region"]).into();
        v["work_street"]=get(&["straße geschäftlich","business street"]).into();
        v["work_extra"]=get(&["adresszusatz geschäftlich","business street 2"]).into();
        v["work_box"]=get(&["postfach geschäftlich","business address po box"]).into();
        v["work_zip"]=get(&["plz geschäftlich","business postal code"]).into();
        v["work_city"]=get(&["ort geschäftlich","business city"]).into();
        v["work_region"]=get(&["region geschäftlich","business state"]).into();
        v["work_country"]=get(&["land geschäftlich","business country/region"]).into();
        if sioni {
            for (key,column) in [("other_phones","weitere telefonnummern"),("other_addresses","weitere anschriften")] {
                let value=get(&[column]);
                if !value.trim().is_empty() {v[key]=serde_json::from_str(value).with_context(||format!("Die CSV-Spalte „{column}“ enthält ungültige Einträge."))?;}
            }
        } else {
            let mut phones=Vec::new();
            for (kind,names) in [
                ("home",&["home phone 2","telefon privat 2","privattelefon 2"][..]),
                ("work",&["business phone 2","telefon geschäftlich 2","geschäftstelefon 2"]),
                ("home_fax",&["home fax","fax privat"]),("work_fax",&["business fax","fax geschäftlich"]),
                ("fax",&["other fax","weiteres fax"]),("pager",&["pager"]),("other",&["other phone","weiteres telefon"])
            ] {
                let value=get(names).trim();
                if !value.is_empty(){phones.push(json!({"kind":kind,"value":value}));}
            }
            v["other_phones"]=phones.into();
            let mut address=json!({"kind":"other"});
            for (key,names) in [
                ("street",&["other street","weitere straße"][..]),("extra",&["other street 2","weiterer adresszusatz"]),
                ("box",&["other address po box","weiteres postfach"]),("city",&["other city","weiterer ort"]),
                ("zip",&["other postal code","weitere plz"]),("region",&["other state","weitere region"]),
                ("country",&["other country/region","weiteres land"])
            ] {let value=get(names).trim();if !value.is_empty(){address[key]=value.into();}}
            if address.as_object().is_some_and(|fields|fields.len()>1){v["other_addresses"]=json!([address]);}
        }
        v["other_emails"]=json!(get(&["weitere e-mail-adressen"]).split([',',';']).map(str::trim).filter(|s|!s.is_empty()).collect::<Vec<_>>());
        if s(&v,"home_email").is_empty() && s(&v,"work_email").is_empty(){v["home_email"]=email.into();}
        if let Some(list)=v["other_emails"].as_array_mut() {
            for email in [get(&["e-mail 2 address","e-mail 2: adresse","e-mail 2-adresse"]),get(&["e-mail 3 address","e-mail 3: adresse","e-mail 3-adresse"])] {
                if !email.is_empty(){list.push(json!(email));}
            }
        }
        contact(db,v)?;
        count += 1;
    }
    Ok(count)
}
fn tb_contacts(db: &Connection, path: &Path) -> Result<usize> {
    let tb = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let fields = rows(&tb, "SELECT card,name,value FROM properties", [])?;
    let mut cards = HashMap::<String, HashMap<String, String>>::new();
    for v in fields {
        cards
            .entry(s(&v, "card").into())
            .or_default()
            .insert(s(&v, "name").into(), s(&v, "value").into());
    }
    let mut count = 0;
    for v in cards.into_values() {
        let g = |k: &str| v.get(k).map(String::as_str).unwrap_or("");
        if let Some(card) = v.get("_vCard") {
            count += import_cards(db, card)?;
        } else if !g("PrimaryEmail").is_empty() || !g("DisplayName").is_empty() {
            contact(
                db,
                json!({"name":g("DisplayName"),"email":g("PrimaryEmail"),"home_email":g("PrimaryEmail"),"other_emails":[g("SecondEmail")],
                    "phone":g("HomePhone"),"work_phone":g("WorkPhone"),"mobile":g("CellularNumber"),"company":g("Company"),"notes":g("Notes"),
                    "job_title":g("JobTitle"),"department":g("Department"),"birthday":match (g("BirthYear").parse::<u32>(),g("BirthMonth").parse::<u32>(),g("BirthDay").parse::<u32>()){(Ok(y),Ok(m),Ok(d))=>format!("{y:04}-{m:02}-{d:02}"),_=>String::new()},
                    "home_street":g("HomeAddress"),"home_extra":g("HomeAddress2"),"home_zip":g("HomeZipCode"),"home_city":g("HomeCity"),"home_region":g("HomeState"),"home_country":g("HomeCountry"),
                    "work_street":g("WorkAddress"),"work_extra":g("WorkAddress2"),"work_zip":g("WorkZipCode"),"work_city":g("WorkCity"),"work_region":g("WorkState"),"work_country":g("WorkCountry")}),
            )?;
            count += 1;
        }
    }
    Ok(count)
}
mod archive;
pub mod contact_import;
#[cfg(test)]
pub use archive::{load_archive,copy_pop3};
pub(crate) use archive::combine_duplicate;
pub use archive::{account_preview,review_accounts,review,unhide,merge_account,archives,assignment_preview,assign,suggestions,import_request,copy_request,import_sources_request,export_boxes,mailbox_list,outlook_choices,multiple_files,interchange,mapped_folders,pst_export_info};
#[cfg(test)]
pub fn import(store: &Store, path: &Path, c: &AtomicBool, progress: Progress) -> Result<Value> {
    load_archive(store,path,"",None,c,progress)
}
// Sioni prefixes stored attachment names with their part number after cleaning the
// original name. Validate that original separately so a full-length name round-trips.
// Older profiles counted Unicode scalars. Only a numeric-prefixed attachment
// inside its exact hash directory may use that old length rule. The prefix
// prevents a reserved device stem from becoming the actual output filename.
fn legacy_attachment_leaf(name: &str) -> bool {
    name.chars().count() <= 150 && name.trim_matches([' ', '.']) == name
        && !name.chars().any(|c| c.is_control() || crate::protection::bidi(c)
            || r#"<>:"/\|?*"#.contains(c))
}

#[test]
fn legacy_paths_23() {
    let dir = format!("attachments/{}/001_", "a".repeat(64));
    assert!(safe_archive_path(&format!("{dir}{}.pdf", "🏠".repeat(90))));
    for tail in ["../secret", "a:b", "a\\b", "end.", "a\u{202e}b"] {
        assert!(!safe_archive_path(&format!("{dir}{tail}")));
    }
    assert!(!safe_archive_path("CONIN$.txt"));
    assert!(!safe_archive_path("LPT¹.txt"));
}

fn safe_archive_path(name: &str) -> bool {
    let path = name.strip_suffix('/').unwrap_or(name);
    let mut parts = path.split('/');
    let generated = match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some("attachments"), Some(hash), Some(leaf), None)
            if hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()) => {
            leaf.split_once('_').is_some_and(|(ordinal, original)| {
                (3..=20).contains(&ordinal.len()) && ordinal.bytes().all(|b| b.is_ascii_digit())
                    && !original.is_empty() && (mime::clean_name(original) == original
                        || legacy_attachment_leaf(original)
                        || original.strip_prefix('_').is_some_and(|raw| mime::clean_name(raw) == original))
            })
        }
        _ => false,
    };
    generated || path.split('/').all(|part| !part.is_empty() && mime::clean_name(part) == part)
}

mod archive_buffer;

pub fn extract(path: &Path, dir: &Path, c: &AtomicBool, show: Progress) -> Result<()> {
    extract_matching(path, dir, c, |_| true, show)
}
pub(crate) fn extract_checked_reader<R: Read + Seek>(source: R, dir: &Path, c: &AtomicBool, show: Progress) -> Result<crate::backup::WrittenFiles> {
    let mut files = crate::backup::WrittenFiles::new();
    extract_entries(source, dir, c, |_| true, show, Some(&mut files))?;
    Ok(files)
}
pub(crate) fn extract_matching(path: &Path, dir: &Path, c: &AtomicBool, keep: impl Fn(&str) -> bool, show: Progress) -> Result<()> {
    let source = File::open(path).context("Sicherungsdatei konnte nicht geöffnet werden.")?;
    extract_entries(source, dir, c, keep, show, None)
}
pub(crate) fn extract_entries<R: Read + Seek>(source: R, dir: &Path, c: &AtomicBool, keep: impl Fn(&str) -> bool, show: Progress,
    mut files: Option<&mut crate::backup::WrittenFiles>) -> Result<()> {
    use sha2::{Digest, Sha256};
    let mut z = zip::ZipArchive::new(archive_buffer::NearbyReads::new(source)?).map_err(|e| match &e {
        zip::result::ZipError::InvalidArchive(_) => anyhow::Error::new(e).context("Das Archiv ist unvollständig oder hat ein anderes Format. Kopiere die fertige Sicherungsdatei erneut oder wähle eine andere Sicherung."),
        _ => anyhow::Error::new(e),
    })?;
    ensure!(z.len() < 250001, "Zu viele ZIP-Einträge.");
    let mut selected = 0u64;
    let mut byte_total = 0u64;
    for (name, size) in z.entry_sizes().filter(|(name, _)| keep(name)) {
        ensure!(safe_archive_path(name), "Unzulässiger Archivpfad: {name}");
        byte_total = byte_total.checked_add(size).context("Ungültige ZIP-Größe.")?;
        ensure!(byte_total < 128 * 1024 * 1024 * 1024, "ZIP übersteigt 128 GiB.");
        selected += 1;
    }
    let mut meter = ImportMeter::new(show, "profile-extract", "Archiv entpacken", "entries", selected);
    let mut completed = 0;
    meter.bytes(0, byte_total);
    let mut previous_parent = std::path::PathBuf::new();
    let mut buffer = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    let mut seen = std::collections::HashSet::new();
    for i in 0..z.len() {
        check(c)?;
        if !z.name_for_index(i).is_some_and(&keep) { continue; }
        let f = z.by_index(i)?;
        let rel = f.enclosed_name().context("Unsicherer ZIP-Pfad.")?;
        let name = f.name().to_owned();
        ensure!(safe_archive_path(&name), "Unzulässiger Archivpfad: {name}");
        ensure!(seen.insert(name.to_lowercase()), "Doppelter Archivpfad: {name}");
        ensure!(!f.is_symlink(), "Dateiverweise im ZIP sind unzulässig.");
        let out = dir.join(rel);
        if f.is_dir() {
            fs::create_dir_all(out)?;
            completed += 1;
            meter.update(completed, &name, None);
            continue;
        }
        total = total
            .checked_add(f.size())
            .context("Ungültige ZIP-Größe.")?;
        ensure!(total < 128 * 1024 * 1024 * 1024, "ZIP übersteigt 128 GiB.");
        let parent = out.parent().context("Ungültiger ZIP-Pfad.")?;
        if previous_parent != parent {
            fs::create_dir_all(parent)?;
            previous_parent.clear();
            previous_parent.push(parent);
        }
        let mut hash = files.is_some().then(Sha256::new);
        let mut to = File::create_new(&out).with_context(|| format!("Archivdatei konnte nicht angelegt werden: {name}"))?;
        let limit = f.size();
        let is_login = name == crate::backup::mail_credentials::ENTRY;
        if is_login { ensure!(limit <= crate::backup::mail_credentials::LIMIT, "Anmeldedaten sind zu groß."); }
        let mut logins = is_login.then(|| zeroize::Zeroizing::new(Vec::with_capacity(limit as usize)));
        let mut reader = f.take(limit + 1);
        let mut written = 0;
        loop {
            check(c)?;
            let n = reader.read(&mut buffer).with_context(|| format!("Archivdatei konnte nicht gelesen werden: {name}"))?;
            if n == 0 { break; }
            written += n as u64;
            ensure!(written <= limit, "Falsche ZIP-Größe.");
            if let Some(hash) = &mut hash { hash.update(&buffer[..n]); }
            if let Some(bytes) = &mut logins {
                bytes.extend_from_slice(&buffer[..n]);
                zeroize::Zeroize::zeroize(&mut buffer[..n]);
            } else {
                to.write_all(&buffer[..n]).with_context(|| format!("Archivdatei konnte nicht geschrieben werden: {name}"))?;
            }
            meter.bytes(total - limit + written, byte_total);
            meter.update(completed, &name, Some((written, limit)));
        }
        ensure!(written == limit, "Falsche ZIP-Größe.");
        if let Some(bytes) = logins { crate::backup::mail_credentials::protect(&bytes, &mut to)?; }
        drop(to);
        if let (Some(hash), Some(files)) = (hash, files.as_deref_mut()) {
            files.insert(name, crate::backup::WrittenFile::new(&out, format!("{:x}", hash.finalize()))?);
        }
        completed += 1;
    }
    check(c)?;
    meter.finish();
    Ok(())
}
pub fn export(
    store: &Store,
    fmt: &str,
    ids: &[i64],
    path: &Path,
    c: &AtomicBool,
    progress: Progress,
) -> Result<Value> {
    export_with_scope(store,fmt,ids,path,c,progress,None)
}
fn export_with_scope(store:&Store,fmt:&str,ids:&[i64],path:&Path,c:&AtomicBool,progress:Progress,scope:Option<&HashMap<i64,String>>)->Result<Value>{
    let db = store.db()?;
    if matches!(fmt, "csv" | "vcf" | "ics" | "tasks-ics") {
        let mut out = tempfile::NamedTempFile::new_in(path.parent().context("Zielordner fehlt")?)?;
        if fmt == "csv" {
            out.write_all(b"\xef\xbb\xbf")?;
            let mut w = csv::Writer::from_writer(&mut out);
            w.write_record(["Name","Email","Telefon","Firma","Notizen","E-Mail privat","E-Mail geschäftlich","Weitere E-Mail-Adressen","Handy","Telefon geschäftlich","Titel","Position","Abteilung","Geburtstag","Straße privat","Adresszusatz privat","Postfach privat","PLZ privat","Ort privat","Region privat","Land privat","Straße geschäftlich","Adresszusatz geschäftlich","Postfach geschäftlich","PLZ geschäftlich","Ort geschäftlich","Region geschäftlich","Land geschäftlich","Sioni-CSV-Format","Weitere Telefonnummern","Weitere Anschriften"])?;
            for m in organizer::list(&db,"contacts")? {
                let mut values:Vec<_>=["name","email","phone","company","notes","home_email","work_email","other_emails","mobile","work_phone","honorific","job_title","department","birthday","home_street","home_extra","home_box","home_zip","home_city","home_region","home_country","work_street","work_extra","work_box","work_zip","work_city","work_region","work_country"]
                    .iter()
                    .map(|k| {
                        let more;let v=if *k=="other_emails"{more=m[*k].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");&more}else{s(&m,k)};
                        if v.starts_with(['=', '+', '-', '@', '\t', '\r', '\'']) {
                            format!("'{v}")
                        } else {
                            v.into()
                        }
                    })
                    .collect();
                values.push("1".into());
                for key in ["other_phones","other_addresses"]{
                    values.push(serde_json::to_string(&crate::contact_details::portable_channels(&m,key))?);
                }
                w.write_record(values)?;
            }
            w.flush()?;
        }
        if fmt == "vcf" {
            for m in organizer::list(&db, "contacts")? {
                out.write_all(crate::contact_details::render(&m,s(&m,"raw_vcard"),"").as_bytes())?;
            }
        }
        if matches!(fmt, "ics" | "tasks-ics") {
            write!(
                out,
                "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Sioni//Mail Studio//DE\r\n"
            )?;
            let events = if fmt == "tasks-ics" {
                Vec::new()
            } else {
                organizer::list(&db, "events")?
            };
            crate::task_format::seed(&db)?;
            let tasks = organizer::list(&db, "tasks")?
                .into_iter()
                .filter(|t| fmt != "tasks-ics" || ids.is_empty() || ids.contains(&n(t, "id")))
                .collect::<Vec<_>>();
            let mut zones = std::collections::BTreeSet::new();
            for m in &events {
                if let Ok(meta) = serde_json::from_str::<Value>(s(m, "metadata")) {
                    for z in meta["timezones"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        if z.trim_start().starts_with("BEGIN:VTIMEZONE")
                            && z.trim_end().ends_with("END:VTIMEZONE")
                        {
                            zones.insert(z.to_owned());
                        }
                    }
                }
            }
            for task in &tasks {
                if let Ok(meta) = serde_json::from_str::<Value>(s(task, "task_metadata")) {
                    for z in meta["timezones"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                    {
                        zones.insert(z.to_owned());
                    }
                }
            }
            for z in zones {
                write!(out, "{}\r\n", z.trim_end())?;
            }
            for m in events {
                if s(&m, "ical_raw").starts_with("BEGIN:VEVENT") {
                    let mut fields = vec![
                        ("SUMMARY", esc(s(&m, "title"))),
                        ("PRIORITY", priority_field(&m)),
                        ("DTSTART", calendar_field(s(&m, "start"))),
                        ("DTEND", calendar_field(s(&m, "end"))),
                        ("LOCATION", esc(s(&m, "location"))),
                        ("DESCRIPTION", esc(s(&m, "description"))),
                    ];
                    if !s(&m,"end").is_empty() { fields.push(("DURATION",String::new())); }
                    fields.extend(organizer::status_fields(&m));
                    let recurrence = s(&m, "recurrence");
                    if recurrence.is_empty() || recurrence.to_uppercase().contains("FREQ=") {
                        fields.push(("RRULE", recurrence.replace(['\r', '\n'], "")));
                    }
                    out.write_all(
                        merge_component(s(&m, "ical_raw"), "VEVENT", &fields).as_bytes(),
                    )?;
                    continue;
                }
                let uid = m["uid"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("event-{}@sioni", n(&m, "id")));
                write!(
                    out,
                    "BEGIN:VEVENT\r\nUID:{}\r\nDTSTAMP:{}\r\nSUMMARY:{}\r\nDTSTART{}:{}\r\n",
                    esc(&uid),
                    chrono::Utc::now().format("%Y%m%dT%H%M%SZ"),
                    esc(s(&m, "title")),
                    if on(&m["all_day"]) { ";VALUE=DATE" } else { "" },
                    calendar_field(s(&m, "start"))
                )?;
                for (field,value) in organizer::status_fields(&m) {
                    if !value.is_empty() { write!(out,"{field}:{value}\r\n")?; }
                }
                let priority = priority_field(&m);
                if !priority.is_empty() { write!(out,"PRIORITY:{priority}\r\n")?; }
                for (k, field) in [
                    ("end", if on(&m["all_day"]) { "DTEND;VALUE=DATE" } else { "DTEND" }),
                    ("location", "LOCATION"),
                    ("description", "DESCRIPTION"),
                    ("recurrence", "RRULE"),
                ] {
                    if !s(&m, k).is_empty() {
                        let val = if k == "end" {
                            calendar_field(s(&m, k))
                        } else if k == "recurrence" {
                            s(&m, k).replace(['\r', '\n'], "")
                        } else {
                            esc(s(&m, k))
                        };
                        write!(out, "{field}:{val}\r\n")?;
                    }
                }
                write!(out, "END:VEVENT\r\n")?;
            }
            if fmt == "tasks-ics" && !ids.is_empty() {
                ensure!(
                    tasks.len() == ids.len(),
                    "Eine ausgewählte Aufgabe existiert nicht mehr."
                );
            }
            for m in tasks {
                check(c)?;
                out.write_all(crate::task_format::component(&m)?.as_bytes())?;
            }
            write!(out, "END:VCALENDAR\r\n")?;
        }
        out.persist(path)?;
        return Ok(json!({"path":path}));
    }
    let all: Vec<i64> = if ids.is_empty() && scope.is_none() {
        let mut st = db.prepare("SELECT id FROM messages ORDER BY id")?;
        let result = st
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        result
    } else {
        ids.to_vec()
    };
    if fmt == "pst" {
        return crate::outlook::export(store, &db, &all, path, c, progress, scope);
    }
    ensure!(matches!(fmt, "eml" | "mbox"), "Unbekanntes Exportformat.");
    let mut out = if fmt == "mbox" {
        Some(tempfile::NamedTempFile::new_in(
            path.parent().context("Zielordner fehlt")?,
        )?)
    } else {
        fs::create_dir_all(path)?;
        None
    };
    let mut count = 0;
    let mut issues = vec![];
    for (i, id) in all.iter().enumerate() {
        check(c)?;
        let op = (|| -> Result<()> {
            crate::network::body(store, *id, c)?;
            let m = store::message(&db, *id)?;
            ensure!(scope.is_none_or(|owners|owners.contains_key(&n(&m,"account_id"))),"Postfachzuordnung hat sich geändert.");
            let bytes = mime::bytes(store, &m)?;
            let mark = crate::favorite_transfer::Mark::from_message(&m);
            if let Some(out) = &mut out {
                out.write_all(b"From sioni@localhost Thu Jan 01 00:00:00 1970\n")?;
                if let Some(mark) = &mark { crate::favorite_transfer::write_header(out, mark, bytes.len())?; }
                for line in bytes.split_inclusive(|&c| c == b'\n') {
                    if line
                        .iter()
                        .skip_while(|x| **x == b'>')
                        .copied()
                        .take(5)
                        .eq(b"From ".iter().copied())
                    {
                        out.write_all(b">")?;
                    }
                    out.write_all(line)?;
                }
                out.write_all(b"\n")?;
            } else {
                let dest = path.join(format!("{id}_{}.eml", mime::clean_name(s(&m, "subject"))));
                let mut temp = tempfile::NamedTempFile::new_in(path)?;
                if let Some(mark) = &mark { crate::favorite_transfer::write_header(&mut temp, mark, bytes.len())?; }
                temp.write_all(&bytes)?;
                temp.persist_noclobber(dest)?;
            }
            Ok(())
        })();
        match op {
            Ok(()) => count += 1,
            Err(e) if issues.len() < 16 => issues.push(format!("{id}: {e}")),
            Err(_) => (),
        };
        if i % 25 == 0 {
            progress(json!({"label":"Export","current":i+1,"total":all.len()}));
        }
    }
    if let Some(out) = out {
        out.persist(path)?;
    }
    Ok(json!({"count":count,"issues":issues,"path":path}))
}

pub(crate) use archive::{component_for_server,restore_archive_inboxes};
