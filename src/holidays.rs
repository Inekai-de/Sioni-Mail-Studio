//! Local import of Outlook .hol files. The preview binds the selection to
//! exact file contents. Calendar sharing and duplicates are rechecked on write.
use crate::{calendar_books, store::{n, s}, transfer};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, NaiveDate};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{collections::{BTreeMap, BTreeSet}, fs::File, io::Read, path::Path};

#[derive(Default)]
struct Region {
    dates: Vec<(String, NaiveDate)>,
    invalid: usize,
    declared: usize,
}

type Regions = BTreeMap<String, Region>;

fn decode(bytes: &[u8]) -> Result<String> {
    let utf16 = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(b"[\0") {
        Some(encoding_rs::UTF_16LE)
    } else if bytes.starts_with(&[0xfe, 0xff]) || bytes.starts_with(b"\0[") {
        Some(encoding_rs::UTF_16BE)
    } else { None };
    if let Some(encoding) = utf16 {
        let (text, _, errors) = encoding.decode(bytes);
        ensure!(!errors, "Die Feiertagsdatei enthält ungültigen Text.");
        return Ok(text.into_owned());
    }
    if let Some(rest) = bytes.strip_prefix(b"\xef\xbb\xbf") {
        return Ok(std::str::from_utf8(rest)
            .context("Die Feiertagsdatei enthält ungültigen Text.")?.to_owned());
    }
    Ok(std::str::from_utf8(bytes).map(str::to_owned)
        .unwrap_or_else(|_| encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned()))
}

fn holiday(line: &str) -> Option<(String,NaiveDate)> {
    // Commas can occur in the name. Never interpret non-Gregorian calendar
    // identifiers as Gregorian dates, even if the numeric date is valid.
    let (left, last) = line.rsplit_once(',')?;
    let (title, raw) = if matches!(last.trim(), "1" | "2") {
        left.rsplit_once(',')?
    } else { (left,last) };
    let title = title.trim().trim_matches('"').trim();
    if title.is_empty() || title.chars().any(char::is_control) { return None; }
    let raw = raw.trim();
    let parts: Vec<_> = raw.split('/').collect();
    if parts.len()!=3 || parts[0].len()!=4 || parts[1].len()>2 || parts[2].len()>2
        || parts.iter().any(|v| v.is_empty() || !v.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    let date = NaiveDate::from_ymd_opt(parts[0].parse().ok()?, parts[1].parse().ok()?, parts[2].parse().ok()?)?;
    if date.year()<1601 || date.succ_opt()?.year()>9999 { return None; }
    Some((title.to_owned(),date))
}

fn read(args: &Value) -> Result<(String, Regions)> {
    let path = Path::new(s(args,"path"));
    ensure!(path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("hol")),
        "Bitte eine Outlook-Feiertagsdatei (.hol) auswählen.");
    let mut bytes=Vec::new();
    let file=File::open(path)?;
    ensure!(file.metadata()?.is_file(),"Bitte eine Outlook-Feiertagsdatei (.hol) auswählen.");
    const MAX_HOL: u64 = 32 * 1024 * 1024;
    file.take(MAX_HOL+1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_HOL,"Die Feiertagsdatei ist zu groß.");
    let fingerprint=format!("{:x}",Sha256::digest(&bytes));
    let text=decode(&bytes)?;
    let mut regions=Regions::new();
    let mut current: Option<&mut Region>=None;
    for line in text.split(['\r','\n']).map(str::trim) {
        if line.is_empty() || line.starts_with([';','#']) { continue; }
        if let Some(header)=line.strip_prefix('[') {
            // A malformed section must not be assigned to the previous region.
            current=None;
            if let Some((name,count))=header.rsplit_once(']') {
                let name=name.trim();
                if name.is_empty() || name.chars().any(char::is_control) { continue; }
                let region=regions.entry(name.to_owned()).or_default();
                region.declared=region.declared.saturating_add(count.trim().parse::<usize>().unwrap_or(0));
                current=Some(region);
            }
        } else if let Some(region)=current.as_deref_mut() {
            if let Some(item)=holiday(line) { region.dates.push(item); }
            else { region.invalid+=1; }
        }
    }
    ensure!(regions.values().any(|r|!r.dates.is_empty()),
        "Keine gültigen Feiertage in dieser Datei gefunden.");
    Ok((fingerprint,regions))
}

pub fn preview(args:&Value)->Result<Value> {
    let (fingerprint,regions)=read(args)?;
    let regions:Vec<_>=regions.into_iter().map(|(name,r)| {
        let years=r.dates.iter().map(|(_,d)| d.year());
        json!({"name":name,"count":r.dates.len(),"invalid":r.invalid,
            "mismatch":r.declared!=0 && r.declared!=r.dates.len()+r.invalid,
            "first":years.clone().min(),"last":years.max()})
    }).collect();
    Ok(json!({"fingerprint":fingerprint,"regions":regions}))
}

fn identity(title:&str, start:&str)->(String,String) {
    (title.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(),
        start.split('T').next().unwrap_or(start).to_owned())
}

pub fn import(db:&mut Connection, args:&Value)->Result<Value> {
    let (fingerprint,regions)=read(args)?;
    ensure!(fingerprint==s(args,"fingerprint"),"Die Feiertagsdatei hat sich geändert. Bitte erneut öffnen.");
    let chosen:BTreeSet<String>=serde_json::from_value(args["regions"].clone())?;
    ensure!(!chosen.is_empty() && chosen.iter().all(|name|regions.get(name).is_some_and(|r|!r.dates.is_empty())),
        "Bitte eine Region mit gültigen Feiertagen auswählen.");
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target=s(args,"target");
    let book=if target=="main" { None } else {
        Some(target.strip_prefix("local:").and_then(|id|id.parse::<i64>().ok())
            .context("Bitte einen lokalen Kalender wählen.")?)
    };
    calendar_books::validate_assignment(&tx,&json!({"local_calendar":book}))?;
    let shares:Vec<_>=calendar_books::catalog(&tx)?["outgoing"].as_array().unwrap().iter()
        .filter(|row|n(row,"source")==-book.unwrap_or(0)).map(|row|n(row,"id")).collect();
    ensure!(args["audience"]==json!(shares),"Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.");
    let mut seen=BTreeSet::new();
    {
        let mut query=tx.prepare("SELECT title,start FROM events e WHERE all_day=1 AND local_calendar IS ?
            AND NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.item=e.id AND l.kind='events')")?;
        let mut rows=query.query([book])?;
        while let Some(row)=rows.next()? {
            seen.insert(identity(&row.get::<_,String>(0)?,&row.get::<_,String>(1)?));
        }
    }
    let mut added=0;
    let mut duplicates=0;
    let mut invalid=0;
    let stamp=chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    for name in chosen {
        let region=&regions[&name];
        invalid+=region.invalid;
        for (title,date) in &region.dates {
            let start=date.to_string();
            if !seen.insert(identity(title,&start)) { duplicates+=1; continue; }
            let end=date.succ_opt().context("Ungültiges Datum.")?;
            let uid=format!("{}@sioni",uuid::Uuid::new_v4());
            let raw=crate::task_format::fold(&format!(
                "BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{stamp}\r\nDTSTART;VALUE=DATE:{}\r\nDTEND;VALUE=DATE:{}\r\nSUMMARY:{}\r\nLOCATION:{}\r\nTRANSP:TRANSPARENT\r\nEND:VEVENT\r\n",
                date.format("%Y%m%d"),end.format("%Y%m%d"),transfer::esc(title),transfer::esc(&name)));
            tx.execute("INSERT INTO events(title,start,end,all_day,location,local_calendar,uid,ical_raw,source_key)
                VALUES(?,?,?,1,?,?,?,?,?)",params![title,start,end.to_string(),name,book,uid,raw,format!("hol:{uid}")])?;
            added+=1;
        }
    }
    tx.commit()?;
    Ok(json!({"added":added,"duplicates":duplicates,"invalid":invalid}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;
    use std::fs;

    #[test]
    fn regional_holidays_are_validated_and_deduplicated_in_each_calendar() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let mut db=store.db()?;
        db.execute("INSERT INTO local_calendars(id,name) VALUES(3,'Familie')",[])?;
        let path=temp.path().join("Outlook.HOL");
        let text="[Bayern] 4\r\nNeujahr, 2028/1/1\r\nSchalttag, 2028/02/29\r\nUngültig, 2027/2/29\r\nFalscher Kalender, 2027/02/10,6\r\n[Hessen] 2\r\nneujahr,2028/01/01\r\nFeiertag, regional, 2028/12/31,1\r\n[Zürich] 1\r\nBerchtoldstag, 2028/1/2\r\n";
        let bytes:Vec<_>=format!("\u{feff}{text}").encode_utf16().flat_map(u16::to_le_bytes).collect();
        fs::write(&path,bytes)?;
        let preview=preview(&json!({"path":path}))?;
        assert_eq!(preview["regions"][0]["invalid"],2);
        assert_eq!(preview["regions"][2]["name"],"Zürich");
        let mut args=json!({"target":"local:3","path":path,"regions":["Bayern","Hessen"],
            "fingerprint":preview["fingerprint"],"audience":[]});
        assert_eq!(import(&mut db,&args)?,json!({"added":3,"duplicates":1,"invalid":2}));
        assert_eq!(import(&mut db,&args)?["duplicates"],4);
        let rows=crate::store::rows(&db,"SELECT * FROM events ORDER BY start",[])?;
        assert_eq!(rows.len(),3);
        assert!(rows.iter().all(|r| r["local_calendar"]==3 && r["all_day"]==1
            && s(r,"ical_raw").contains("TRANSP:TRANSPARENT")));
        assert_eq!(rows[1]["end"],"2028-03-01");
        assert_eq!(rows[2]["title"],"Feiertag, regional");
        assert_eq!(rows[2]["end"],"2029-01-01");
        args["target"]=json!("main");
        args["regions"]=json!(["Bayern"]);
        assert_eq!(import(&mut db,&args)?["added"],2);
        args["target"]=json!("dav:3");
        assert!(import(&mut db,&args).is_err());
        args["target"]=json!("local:4");
        assert!(import(&mut db,&args).is_err());
        args["target"]=json!("main");
        args["audience"]=json!([123]);
        assert!(import(&mut db,&args).is_err());
        args["audience"]=json!([]);
        args["regions"]=json!(["Zürich","unknown"]);
        assert!(import(&mut db,&args).is_err());
        args["regions"]=json!(["Zürich"]);
        fs::write(&path,text)?;
        assert!(import(&mut db,&args).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM events",[],|r|r.get::<_,usize>(0))?,5);
        Ok(())
    }

    #[test]
    fn legacy_text_and_malformed_sections() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let path=temp.path().join("kalender.hol");
        let args=json!({"path":path});
        fs::write(&path,b"[K\xf6ln] 2\r\nFastelovend, 2030/03/04\r\n[broken\r\nWrong, 2031/3/7")?;
        let info=preview(&args)?;
        assert_eq!(info["regions"][0]["name"],"Köln");
        assert_eq!(info["regions"][0]["mismatch"],true);
        assert_eq!(info["regions"][0]["count"],1);
        let bytes:Vec<_>="\u{feff}[Wien] 1\nHeute, 2027/3/2".encode_utf16().flat_map(u16::to_be_bytes).collect();
        fs::write(&path,bytes)?;
        assert_eq!(preview(&args)?["regions"][0]["first"],2027);
        fs::write(&path,"[Test] 3\nNope,2027/0/7\nFebruar,2029/02/29\nXX,2026/12/32")?;
        assert!(preview(&args).is_err());
        Ok(())
    }
}
