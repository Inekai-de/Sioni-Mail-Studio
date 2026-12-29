use crate::{
    store::{self, n, s, Store},
    transfer,
};
use anyhow::{ensure, Context, Result};
use lettre::message::Mailboxes;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::path::Path;

#[derive(Clone, Copy)]
pub enum CalendarFile {
    Saved(i64),
    Protected(i64, i64),
}
impl From<i64> for CalendarFile {
    fn from(id: i64) -> Self {
        Self::Saved(id)
    }
}
impl CalendarFile {
    pub fn from_args(a: &Value, key: &str) -> Self {
        match a["secure_message"].as_i64() {
            Some(id) => Self::Protected(id, n(a, "secure_part")),
            None => Self::Saved(n(a, key)),
        }
    }
}
pub(crate) fn property(line: &str) -> Option<(&str, &str)> {
    let mut quoted = false;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ':' if !quoted => return Some((&line[..i], &line[i + 1..])),
            _ => (),
        }
    }
    None
}
pub(crate) fn value<'a>(lines: &'a [String], key: &str) -> &'a str {
    lines
        .iter()
        .filter_map(|l| property(l))
        .find(|(k, _)| {
            k.split(';')
                .next()
                .is_some_and(|v| v.eq_ignore_ascii_case(key))
        })
        .map(|(_, v)| v)
        .unwrap_or("")
}
pub(crate) fn address(raw: &str) -> Option<String> {
    let addr = raw
        .get(..7)
        .filter(|p| p.eq_ignore_ascii_case("mailto:"))
        .and_then(|_| raw.get(7..))?
        .trim();
    store::valid_email(addr).then(|| addr.to_owned())
}
pub(crate) fn primary(text: &str) -> Result<(Vec<String>, String)> {
    let all = transfer::unfolded(text);
    let method = value(&all, "METHOD").to_ascii_uppercase();
    let start = all
        .iter()
        .position(|l| l.eq_ignore_ascii_case("BEGIN:VEVENT"))
        .context("Kein Termin in dieser Datei.")?;
    let end = all[start..]
        .iter()
        .position(|l| l.eq_ignore_ascii_case("END:VEVENT"))
        .context("Unvollständige Einladung.")?
        + start;
    let mut lines = Vec::new();
    let mut depth = 0;
    for line in &all[start + 1..end] {
        if line.starts_with("BEGIN:") {
            depth += 1;
        } else if line.starts_with("END:") {
            depth -= 1;
        } else if depth == 0 {
            lines.push(line.clone());
        }
    }
    ensure!(
        !value(&lines, "UID").is_empty()
            && (!value(&lines, "DTSTART").is_empty()
                || matches!(method.as_str(), "REPLY" | "CANCEL")),
        "Der Termin enthält keine UID oder Startzeit."
    );
    Ok((lines, method))
}
pub(crate) fn attachment(
    store: &Store,
    db: &Connection,
    file: impl Into<CalendarFile>,
) -> Result<String> {
    let id = match file.into() {
        CalendarFile::Saved(id) => id,
        CalendarFile::Protected(mid, part) => {
            let (name, data) = crate::openpgp::attachment(store, db, mid, part)?;
            ensure!(
                name.to_ascii_lowercase().ends_with(".ics") && data.len() <= 3 * 1024 * 1024,
                "Kein unterstützter Kalenderanhang."
            );
            return Ok(String::from_utf8(data)?);
        }
    };
    let v = store::one(
        db,
        "SELECT path,filename,content_type FROM attachments WHERE id=?",
        [id],
    )?;
    ensure!(
        s(&v, "content_type").eq_ignore_ascii_case("text/calendar")
            || Path::new(s(&v, "filename"))
                .extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("ics")),
        "Kein Kalenderanhang."
    );
    let path = store.local_file(s(&v, "path"), "attachments")?;
    ensure!(
        path.metadata()?.len() <= 3 * 1024 * 1024,
        "Kalendereinladung zu groß."
    );
    Ok(std::fs::read_to_string(path)?)
}
pub fn preview(store: &Store, db: &Connection, id: impl Into<CalendarFile>) -> Result<Value> {
    let file = id.into();
    let data = attachment(store,db,file)?;
    let (lines, method) = primary(&data)?;
    let proposal = if method == "REQUEST" {
        crate::dav::parse_items("events",&data).unwrap_or_default()
    } else { Vec::new() };
    let source = crate::invite_policy::source(db,file)?;
    let own = store::rows(db,"SELECT event FROM meeting_inbox WHERE account=? AND organizer=? AND uid=? AND event IS NOT NULL",
        params![n(&source,"account_id"),s(&source,"sender").to_lowercase(),value(&lines,"UID")])?;
    let onsite = value(&lines,"X-SIONI-IN-PERSON").eq_ignore_ascii_case("TRUE");
    let response = lines
        .iter()
        .find_map(|line| crate::meetings::attendee(line));
    Ok(
        json!({"rule18":value(&lines,"RRULE"),"start18":value(&lines,"DTSTART"),"title":transfer::prop(value(&lines,"SUMMARY")),"start":transfer::idate(value(&lines,"DTSTART")),"location":transfer::prop(value(&lines,"LOCATION")),"organizer":address(value(&lines,"ORGANIZER")),"method":method,"response":response,"participants":crate::meetings::invited(&lines),"proposal":proposal,"existing":own,"policy":crate::invite_policy::preview(db,&source,&lines,&method)?,"onsite":onsite}),
    )
}
pub fn import(store: &Store, db: &Connection, file: impl Into<CalendarFile>) -> Result<usize> {
    let id = file.into();
    let data = attachment(store, db, id)?;
    let (lines, method) = primary(&data)?;
    ensure!(
        matches!(method.as_str(), "" | "REQUEST" | "PUBLISH"),
        "Diese Datei ist eine Antwort oder Absage."
    );
    if method == "REQUEST" && address(value(&lines, "ORGANIZER")).is_some() {
        return crate::meetings::apply_calendar(db, id, "request", &data, lines, method);
    }
    // A calendar attachment can carry other component types. The calendar action
    // imports only events and the time zones those events refer to.
    let mut events = String::from("BEGIN:VCALENDAR\r\n");
    let mut depth = 0;
    for line in transfer::unfolded(&data) {
        if depth == 0 && !matches!(line.as_str(), "BEGIN:VEVENT" | "BEGIN:VTIMEZONE") {
            continue;
        }
        if line.starts_with("BEGIN:") {
            depth += 1;
        }
        if line.starts_with("END:") {
            depth -= 1;
        }
        events.push_str(&line);
        events.push_str("\r\n");
    }
    ensure!(depth == 0, "Unvollständige Kalendereinladung.");
    events.push_str("END:VCALENDAR\r\n");
    let tx = db.unchecked_transaction()?;
    let count = transfer::import_cards(&tx, &events)?;
    tx.commit()?;
    Ok(count)
}
pub fn build(
    store: &Store,
    db: &Connection,
    form: &Value,
    acct: &Value,
) -> Result<Option<(String, String)>> {
    let spec = &form["calendar"];
    if !spec.is_object() {
        return Ok(None);
    }
    let stamp = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let sender = s(acct, "email");
    ensure!(
        store::valid_email(sender),
        "Für eine Einladung ein Absenderkonto auswählen."
    );
    let method = s(spec, "method");
    let event = match method {
        "REQUEST" | "CANCEL" => {
            let id = n(spec, "event");
            let event = store::one(db, "SELECT * FROM events WHERE id=?", [id])?;
            let uid = event["uid"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| uuid::Uuid::new_v4().to_string() + "@sioni");
            if s(&event, "uid").is_empty() {
                db.execute(
                    "UPDATE events SET uid=? WHERE id=? AND coalesce(uid,'')=''",
                    params![uid, id],
                )?;
            }
            let real: String =
                db.query_row("SELECT uid FROM events WHERE id=?", [id], |r| r.get(0))?;
            let sequence =
                crate::meetings::outgoing_revision(db, id, n(acct, "id"), sender, method)?;
            let original = s(&event, "ical_raw");
            if !original.is_empty() {
                let lines = transfer::unfolded(original);
                if let Some(owner) = address(value(&lines, "ORGANIZER")) {
                    ensure!(
                        owner.eq_ignore_ascii_case(sender),
                        "Nur der Organisator kann diese Einladung verschicken."
                    );
                }
            }
            let mut body = format!(
                "UID:{}\r\nSEQUENCE:{sequence}\r\nDTSTAMP:{stamp}\r\nSUMMARY:{}\r\nORGANIZER:mailto:{sender}\r\n",
                transfer::esc(&real),
                transfer::esc(s(&event, "title"))
            );
            if method=="REQUEST" {body.push_str(&crate::organizer::invitation_status(&event));}
            let priority = transfer::priority_field(&event);
            if !priority.is_empty() { body.push_str(&format!("PRIORITY:{priority}\r\n")); }
            for (field, key) in [("DTSTART", "start"), ("DTEND", "end")] {
                if !s(&event, key).is_empty() {
                    let suffix = if store::on(&event["all_day"]) {
                        ";VALUE=DATE".to_owned()
                    } else {
                        transfer::unfolded(original)
                            .into_iter()
                            .find_map(|l| {
                                let (k, _) = l.split_once(':')?;
                                if k.split(';').next()? != field {
                                    return None;
                                }
                                k.split(';')
                                    .find(|p| p.starts_with("TZID="))
                                    .map(|p| format!(";{p}"))
                            })
                            .unwrap_or_default()
                    };
                    body.push_str(&format!(
                        "{field}{suffix}:{}\r\n",
                        transfer::calendar_field(s(&event, key))
                    ));
                }
            }
            for (field, key) in [("LOCATION", "location"), ("DESCRIPTION", "description")] {
                let value=s(&event,key);
                let label=crate::organizer::meeting_label(&event);
                if method=="REQUEST" && key=="description" && !label.is_empty()
                    && !value.starts_with(&format!("{label}.")) {
                    body.push_str(&format!("DESCRIPTION:{}\r\n",transfer::esc(format!("{label}.\n{value}").trim_end())));
                } else if !value.is_empty() {
                    body.push_str(&format!("{field}:{}\r\n", transfer::esc(value)));
                }
            }
            let rule = s(&event, "recurrence");
            if !rule.is_empty() {
                ensure!(!rule.contains(['\r', '\n']), "Ungültige Terminserie.");
                body.push_str(&format!("RRULE:{rule}\r\n"));
            }
            for line in transfer::unfolded(original) {
                match line.split([';',':']).next(){
                    Some("EXDATE"|"RDATE")=>{body.push_str(&line);body.push_str("\r\n");}
                    Some("RECURRENCE-ID")=>{
                     ensure!(s(&event,"source_key").starts_with("counter18:")&&rule.is_empty(),"Eine einzelne Serienausnahme kann nicht als ganze Besprechung versendet werden.");
                     body.push_str(&line);body.push_str("\r\n");
                    }
                    _=>()
                }
            }
            if method == "CANCEL" {
                if spec["removed"] == true {
                    // A removed attendee must not learn the revised location,
                    // participant list, title or contents of this meeting.
                    body=format!("UID:{}\r\nSEQUENCE:{sequence}\r\nDTSTAMP:{stamp}\r\nORGANIZER:mailto:{sender}\r\n",
                        transfer::esc(&real));
                }
                body.push_str("STATUS:CANCELLED\r\n");
            }
            for (mail, optional) in crate::meetings::participants(form)? {
                let role = crate::meetings::role(optional);
                let rsvp = if method == "CANCEL" { "" } else { ";RSVP=TRUE" };
                let resource=if s(&spec["room19"],"email").eq_ignore_ascii_case(&mail) {";CUTYPE=ROOM"}else{""};
                body.push_str(&format!("ATTENDEE;ROLE={role}{resource}{rsvp}:mailto:{mail}\r\n"));
            }
            let meta: Value = serde_json::from_str(s(&event, "metadata")).unwrap_or(Value::Null);
            let zones = meta["timezones"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|z| {
                    z.starts_with("BEGIN:VTIMEZONE") && z.trim_end().ends_with("END:VTIMEZONE")
                })
                .map(|z| format!("{}\r\n", z.trim_end()))
                .collect::<String>();
            format!("{zones}BEGIN:VEVENT\r\n{body}END:VEVENT\r\n")
        }
        "DECLINECOUNTER"=>{
            let (lines,kind)=primary(&attachment(store,db,CalendarFile::from_args(spec,"attachment"))?)?;
            let org=address(value(&lines,"ORGANIZER")).context("Organisator fehlt.")?;
            let guests=crate::meetings::invited(&lines);
            let who=guests.keys().next().context("Teilnehmer fehlt.")?;
            let to=s(form,"to").parse::<Mailboxes>()?.into_iter().collect::<Vec<_>>();
            ensure!(kind=="COUNTER"&&guests.len()==1&&org.eq_ignore_ascii_case(sender)&&to.len()==1&&to[0].email.to_string().eq_ignore_ascii_case(who),"Absender oder Empfänger passt nicht zum Gegenvorschlag.");
            let uid=value(&lines,"UID");let seq=crate::meetings::sequence(&lines)?;
            let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_hosts h JOIN events e ON e.id=h.event JOIN meeting_members m ON m.event=e.id WHERE h.account=? AND e.uid=? AND h.sequence=? AND m.address=? AND h.cancelled=0)",params![n(acct,"id"),uid,seq,who],|r|r.get(0))?;
            ensure!(ok,"Keine passende aktuelle Einladung. Bitte als normale Mail antworten.");
            let rid=lines.iter().find(|l|l.starts_with("RECURRENCE-ID:")||l.starts_with("RECURRENCE-ID;")).map(|l|format!("{l}\r\n")).unwrap_or_default();
            format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{stamp}\r\nSEQUENCE:{seq}\r\n{rid}ORGANIZER:mailto:{sender}\r\nATTENDEE:mailto:{who}\r\nEND:VEVENT\r\n")
        }
        "REPLY" | "COUNTER" => {
            let (lines, kind) = primary(&attachment(
                store,
                db,
                CalendarFile::from_args(spec, "attachment"),
            )?)?;
            ensure!(kind == "REQUEST", "Dies ist keine Besprechungsanfrage.");
            let organizer = address(value(&lines, "ORGANIZER"))
                .context("Die Adresse des Organisators fehlt.")?;
            let status = s(spec, "status");
            ensure!(
                matches!(status, "ACCEPTED" | "DECLINED" | "TENTATIVE"),
                "Ungültige Teilnahmeantwort."
            );
            let recipient = s(form, "to")
                .parse::<Mailboxes>()?
                .into_iter()
                .any(|a| a.email.to_string().eq_ignore_ascii_case(&organizer));
            ensure!(
                recipient,
                "Die Teilnahmeantwort muss an den Organisator gehen."
            );
            let attendees = crate::meetings::invited(&lines);
            let mine = attendees.get(&sender.to_lowercase());
            ensure!(
                attendees.is_empty() || mine.is_some(),
                "Das gewählte Absenderkonto steht nicht in der Einladung."
            );
            let role = crate::meetings::role(mine.copied().unwrap_or(false));
            let uid = transfer::esc(value(&lines, "UID"));
            let sequence = value(&lines, "SEQUENCE").parse::<u32>().unwrap_or(0);
            let mut recurrence = lines
                .iter()
                .find(|l| l.split([';', ':']).next() == Some("RECURRENCE-ID"))
                .map(|v| format!("{v}\r\n"))
                .unwrap_or_default();
            let counter=if method=="COUNTER"{
                if !value(&lines,"RRULE").is_empty(){
                    let slot=s(spec,"slot18");
                    crate::meetings::slot18(value(&lines,"DTSTART"),value(&lines,"RRULE"),slot)?;
                    ensure!(recurrence.is_empty()&&!lines.iter().any(|l|l.starts_with("EXDATE")||l.starts_with("RDATE")||l.starts_with("DTSTART;TZID")),"Serie im Originalkalender ändern.");
                    recurrence=format!("RECURRENCE-ID:{slot}\r\n");
                }
                ensure!(mine.is_some(),"Nur eingeladene Teilnehmer eines Einzeltermins können eine andere Zeit vorschlagen.");
                let start=chrono::DateTime::parse_from_rfc3339(s(spec,"start"))?.to_utc();
                let end=chrono::DateTime::parse_from_rfc3339(s(spec,"end"))?.to_utc();
                ensure!(end>start&&end-start<=chrono::Duration::days(7),"Uhrzeiten prüfen.");
                format!("DTSTART:{}\r\nDTEND:{}\r\nSUMMARY:{}\r\n",start.format("%Y%m%dT%H%M%SZ"),end.format("%Y%m%dT%H%M%SZ"),transfer::esc(&transfer::prop(value(&lines,"SUMMARY"))))
            }else{String::new()};
            format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:{stamp}\r\nSEQUENCE:{sequence}\r\n{counter}{recurrence}ORGANIZER:mailto:{organizer}\r\nATTENDEE;ROLE={role};PARTSTAT={status}:mailto:{sender}\r\nEND:VEVENT\r\n")
        }
        _ => anyhow::bail!("Unbekannte Kalendermethode."),
    };
    Ok(Some((method.to_owned(),crate::task_format::fold(&format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Sioni//Mail Studio//DE\r\nMETHOD:{method}\r\n{event}END:VCALENDAR\r\n")))))
}
