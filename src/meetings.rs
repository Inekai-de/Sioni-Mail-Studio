use crate::{
    dav,
    invitations::{address, attachment, primary, value},
    organizer,
    store::{self, n, s, Store},
    transfer,
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[path = "targeted_meetings.rs"]
pub(crate) mod targeted;

// For invitations the same addresses drive To/Cc, ATTENDEE roles and tracking.
// Blind copies remain ordinary mail copies and never enter the calendar data.
pub(crate) type Participants = BTreeMap<String, bool>; // address -> optional
pub(crate) fn participants(form: &Value) -> Result<Participants> {
    let mut out = Participants::new();
    for (key, optional) in [("to", false), ("cc", true)] {
        for mailbox in crate::compose::recipients(s(form, key))? {
            let address = mailbox.email.to_string().to_lowercase();
            ensure!(out.insert(address, optional).is_none(),
                "Jede Teilnehmeradresse darf nur einmal eingetragen sein.");
        }
    }
    Ok(out)
}

pub(crate) fn role(optional: bool) -> &'static str {
    if optional { "OPT-PARTICIPANT" } else { "REQ-PARTICIPANT" }
}

fn host(db: &Connection, event: i64) -> Result<Option<Value>> {
    Ok(store::rows(db, "SELECT * FROM meeting_hosts WHERE event=?", [event])?.pop())
}
// Compare and insert in a single write transaction so a simultaneous local change
// cannot slip between the worker's conflict check and saving this meeting.
pub fn save_planned(db:&mut Connection, args:&Value) -> Result<i64> {
    use rusqlite::{OptionalExtension, TransactionBehavior};
    let token=uuid::Uuid::parse_str(s(args,"token"))?;
    let uid=format!("{token}@sioni");
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if let Some(id)=tx.query_row("SELECT id FROM events WHERE uid=? AND source_key=?",params![uid,format!("planner:{token}")],|r|r.get(0)).optional()? {
        return Ok(id);
    }
    let versions:[i64;2]=serde_json::from_value(args["version"].clone())?;
    let current=tx.query_row("SELECT c.version,s.version FROM calendar_revision c,calendar_share_clock s",[],|r|Ok([r.get::<_,i64>(0)?,r.get(1)?]))?;
    ensure!(versions==current,"Der Kalender hat sich geändert. Bitte den Termin erneut prüfen.");
    let start=chrono::DateTime::parse_from_rfc3339(s(args,"start"))?;
    let end=chrono::DateTime::parse_from_rfc3339(s(args,"end"))?;
    ensure!(start>chrono::Utc::now() && end>start,"Bitte einen künftigen Termin wählen.");
    let data=json!({"title":s(args,"title").trim(),"location":s(args,"location").trim(),
        "description":s(args,"description"),
        "start":start.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs,true),
        "end":end.to_utc().to_rfc3339_opts(chrono::SecondsFormat::Secs,true),
        "local_calendar":args["local_calendar"]});
    crate::calendar_books::validate_assignment(&tx,&data)?;
    let id=organizer::save(&tx,"events",&data)?;
    tx.execute("UPDATE events SET uid=?,source_key=? WHERE id=?",params![uid,format!("planner:{token}"),id])?;
    tx.commit()?;
    Ok(id)
}
pub fn details(db: &Connection, id: i64) -> Result<Value> {
    let pending = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM meeting_queue WHERE event=?1) OR EXISTS(SELECT 1 FROM meeting_deliveries WHERE event=?1)",
        [id],
        |r| r.get::<_, bool>(0),
    )?;
    let members = store::rows(
        db,
        "SELECT m.address,m.status,m.stamp,EXISTS(SELECT 1 FROM meeting_optional o
            WHERE o.event=m.event AND o.address=m.address) AS optional
         FROM meeting_members m WHERE m.event=? ORDER BY optional,m.address",
        [id],
    )?;
    let host=host(db,id)?;
    let stamp=if host.is_some() {targeted::fingerprint(db,id)?} else {String::new()};
    let drafts=if host.is_none(){store::rows(db,"SELECT address,optional FROM followup_guests221 WHERE event=? ORDER BY optional,address",[id])?}else{vec![]};
    Ok(json!({"drafts221":drafts,"host":host,"pending":pending,"members":members,"stamp":stamp}))
}
pub fn outgoing_revision(
    db: &Connection,
    event: i64,
    account: i64,
    organizer: &str,
    method: &str,
) -> Result<i64> {
    if let Some(h) = host(db, event)? {
        ensure!(
            n(&h, "account") == account && s(&h, "organizer").eq_ignore_ascii_case(organizer),
            "Dieses Konto organisiert die Besprechung nicht."
        );
        ensure!(
            !store::on(&h["cancelled"]),
            "Die Besprechung wurde bereits abgesagt."
        );
        return Ok(n(&h, "sequence") + 1);
    }
    ensure!(
        method == "REQUEST",
        "Zu diesem Termin wurde noch keine Einladung versendet."
    );
    Ok(0)
}
pub fn prepare(
    db: &Connection,
    form: &Value,
    acct: &Value,
    sequence: i64,
) -> Result<Option<Participants>> {
    let spec = &form["calendar"];
    let method = s(spec, "method");
    if !matches!(method, "REQUEST" | "CANCEL") {
        return Ok(None);
    }
    let event = n(spec, "event");
    let account = n(acct, "id");
    let from = s(acct, "email").to_lowercase();
    ensure!(
        sequence == outgoing_revision(db, event, account, &from, method)?,
        "Ein anderes Fenster hat den Besprechungsstand geändert. Bitte neu öffnen."
    );
    let members = participants(form)?;
    ensure!(
        !members.is_empty(),
        "Bitte mindestens einen erforderlichen oder optionalen Teilnehmer eintragen."
    );
    let current = details(db, event)?;
    ensure!(
        !store::on(&current["pending"]),
        "Eine Einladung, Änderung oder Absage für diesen Termin liegt bereits im Postausgang."
    );
    for p in current["members"].as_array().unwrap() {
        ensure!(
            members.contains_key(s(p, "address")),
            "Eine Aktualisierung oder Absage muss alle bisher eingeladenen Teilnehmer erreichen."
        );
    }
    if method == "CANCEL" {
        ensure!(
            members.len() == current["members"].as_array().unwrap().len(),
            "Eine Absage geht an die bisherigen Teilnehmer."
        );
    }
    Ok(Some(members))
}
pub fn reserve(
    db: &Connection,
    form: &Value,
    acct: &Value,
    message: i64,
    sequence: i64,
) -> Result<()> {
    let Some(members) = prepare(db, form, acct, sequence)? else {
        return Ok(());
    };
    let spec = &form["calendar"];
    let method = s(spec, "method");
    let event = n(spec, "event");
    let account = n(acct, "id");
    let from = s(acct, "email").to_lowercase();
    db.execute("INSERT INTO meeting_queue(message,event,account,organizer,sequence,method,members) VALUES(?,?,?,?,?,?,?)",params![message,event,account,from,sequence,method,json!({"attendees":members,"content":targeted::fingerprint(db,event)?}).to_string()])?;
    Ok(())
}
fn record(
    db: &Connection,
    event: i64,
    account: i64,
    from: &str,
    seq: i64,
    cancel: bool,
    members: &Participants,
) -> Result<()> {
    db.execute("INSERT INTO meeting_hosts(event,account,organizer,sequence,cancelled) VALUES(?,?,?,?,?) ON CONFLICT(event) DO UPDATE SET sequence=excluded.sequence,cancelled=excluded.cancelled",params![event,account,from,seq,cancel])?;
    if !cancel {
        db.execute("DELETE FROM meeting_members WHERE event=?", [event])?;
        for (address, optional) in members {
            db.execute(
                "INSERT INTO meeting_members(event,address) VALUES(?,?)",
                params![event, address],
            )?;
            if *optional {
                db.execute(
                    "INSERT INTO meeting_optional(event,address) VALUES(?,?)",
                    params![event, address],
                )?;
            }
        }
    }
    db.execute(
        "UPDATE calendar_revision SET version=version+1 WHERE id=1",
        [],
    )?;
    Ok(())
}
pub fn sent(db: &Connection, message: i64) -> Result<()> {
    if targeted::sent(db,message)? {return Ok(());}
    if let Some(q) =
        store::rows(db, "SELECT * FROM meeting_queue WHERE message=?", [message])?.pop()
    {
        // Queues from earlier releases contain only a list of addresses.
        let raw = s(&q, "members");
        let serialized:Value=serde_json::from_str(raw)?;
        let members: Participants = if serialized["attendees"].is_object() {
            serde_json::from_value(serialized["attendees"].clone())?
        } else if raw.trim_start().starts_with('[') {
            serde_json::from_str::<Vec<String>>(raw)?.into_iter().map(|m| (m,false)).collect()
        } else {
            serde_json::from_str(raw)?
        };
        record(
            db,
            n(&q, "event"),
            n(&q, "account"),
            s(&q, "organizer"),
            n(&q, "sequence"),
            s(&q, "method") == "CANCEL",
            &members,
        )?;
        let eid=n(&q,"event");
        if s(&q,"method")=="REQUEST" {
            let hash=s(&serialized,"content");
            db.execute("INSERT OR REPLACE INTO meeting_content(event,fingerprint) VALUES(?,?)",params![eid,hash])?;
            db.execute("INSERT OR REPLACE INTO meeting_versions(event,address,sequence)
                SELECT event,address,? FROM meeting_members WHERE event=?",params![n(&q,"sequence"),eid])?;
        }
    }
    Ok(())
}

fn incoming_meta(db: &Connection, file: crate::invitations::CalendarFile) -> Result<Value> {
    let id=match file {
        crate::invitations::CalendarFile::Saved(id)=>id,crate::invitations::CalendarFile::Protected(id,_)=>return store::one(db,"SELECT m.account_id,m.sender,f.kind FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=?",[id])
    };
    store::one(db,"SELECT m.account_id,m.sender,f.kind FROM attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id WHERE a.id=?",[id])
}
pub(crate) fn sequence(lines: &[String]) -> Result<i64> {
    let str = value(lines, "SEQUENCE");
    if str.is_empty() {
        return Ok(0);
    }
    let v = str
        .parse::<u32>()
        .context("Ungültige Besprechungsversion.")?;
    Ok(v.into())
}
pub(crate) fn timestamp(lines: &[String]) -> String {
    let v = value(lines, "DTSTAMP");
    if chrono::NaiveDateTime::parse_from_str(v, "%Y%m%dT%H%M%SZ").is_ok() {
        v.into()
    } else {
        String::new()
    }
}
// CN parameters can contain colons, semicolons and text that looks like a role.
fn attendee_fields(l: &str) -> Option<(String, String, bool)> {
    let (head, body) = crate::invitations::property(l)?;
    let mut quoted = false;
    let mut fields = head.split(|c| {
        if c == '"' { quoted = !quoted; }
        c == ';' && !quoted
    });
    if !fields.next()?.eq_ignore_ascii_case("ATTENDEE") { return None; }
    let email = address(body)?.to_lowercase();
    let mut status = String::from("NEEDS-ACTION");
    let mut optional = false;
    for (key, raw) in fields.filter_map(|field| field.split_once('=')) {
        let v = raw.trim_matches('"');
        if key.eq_ignore_ascii_case("PARTSTAT") {
            status = v.to_ascii_uppercase();
        } else if key.eq_ignore_ascii_case("ROLE") {
            optional = v.eq_ignore_ascii_case("OPT-PARTICIPANT");
        }
    }
    Some((email, status, optional))
}
pub(crate) fn attendee(l: &str) -> Option<(String, String)> {
    attendee_fields(l).map(|(email, status, _)| (email,status))
}
pub(crate) fn invited(lines: &[String]) -> Participants {
    let mut out = Participants::new();
    for (email, _, optional) in lines.iter().filter_map(|line| attendee_fields(line)) {
        out.entry(email).and_modify(|v| *v &= optional).or_insert(optional);
    }
    out
}
pub(crate) fn binding(db: &Connection, a: i64, org: &str, uid: &str, slot: &str) -> Result<Option<Value>> {
    Ok(store::rows(
        db,
        "SELECT * FROM meeting_inbox WHERE account=? AND organizer=? AND uid=? AND slot=?",
        params![a, org, uid, slot],
    )?
    .pop())
}
pub(crate) fn newer(prior: &Value, seq: i64, stamp: &str) -> bool {
    seq > n(prior, "sequence")
        || seq == n(prior, "sequence") && !stamp.is_empty() && stamp > s(prior, "stamp")
}
// A later invitation or cancellation can introduce an exception after its series has moved.
pub(crate) fn inherit_calendar(db:&Connection,id:i64,account:i64,organizer:&str,uid:&str) -> Result<()> {
    db.execute("WITH family AS (SELECT e.local_calendar,e.series_origin FROM meeting_inbox i
        JOIN events e ON e.id=i.event WHERE i.account=?2 AND i.organizer=?3 AND i.uid=?4
        ORDER BY (i.slot='') DESC,i.slot LIMIT 1)
        UPDATE events SET (local_calendar,series_origin)=(SELECT * FROM family)
        WHERE id=?1 AND EXISTS(SELECT 1 FROM family)",params![id,account,organizer,uid])?;
    Ok(())
}
pub(crate) fn record_incoming(
    db: &Connection,
    account: i64,
    org: &str,
    uid: &str,
    slot: &str,
    id: i64,
    seq: i64,
    stamp: &str,
    cancel: bool,
) -> Result<()> {
    db.execute("INSERT INTO meeting_inbox(account,organizer,uid,slot,event,sequence,stamp,cancelled) VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(account,organizer,uid,slot) DO UPDATE SET event=excluded.event,sequence=excluded.sequence,stamp=excluded.stamp,cancelled=excluded.cancelled",params![account,org,uid,slot,id,seq,stamp,cancel])?;
    crate::invite_policy::sync_follow(db,account,org,uid,slot,id,cancel)?;
    Ok(())
}
fn legacy_event(db: &Connection, org: &str, uid: &str, slot: &str) -> Result<Option<Value>> {
    let candidates=store::rows(db,"SELECT e.* FROM events e WHERE e.uid=? AND e.ical_raw<>'' AND NOT EXISTS(SELECT 1 FROM dav_links d WHERE d.kind='events' AND d.item=e.id) AND NOT EXISTS(SELECT 1 FROM meeting_hosts h WHERE h.event=e.id) AND NOT EXISTS(SELECT 1 FROM meeting_inbox i WHERE i.event=e.id)",[uid])?;
    let mut found = None;
    for item in candidates {
        let lines = transfer::unfolded(s(&item, "ical_raw"));
        if address(value(&lines, "ORGANIZER")).is_some_and(|v| v.eq_ignore_ascii_case(org))
            && value(&lines, "RECURRENCE-ID") == slot
        {
            if found.is_some() {
                return Ok(None);
            }
            found = Some(
                json!({"event":n(&item,"id"),"sequence":sequence(&lines)?,"stamp":timestamp(&lines),"cancelled":0}),
            );
        }
    }
    Ok(found)
}
pub(crate) fn slot18(start:&str,rule:&str,slot:&str)->Result<()>{
 const MSG:&str="Nur eindeutige tägliche, wöchentliche oder monatliche Termine ohne Zeitzonenwechsel im Serienmuster.";
 let parse=|v:&str|chrono::NaiveDateTime::parse_from_str(v.trim_end_matches('Z'),"%Y%m%dT%H%M%S");
 ensure!(slot.ends_with('Z')==start.ends_with('Z')&&slot.len()==start.len()&&slot.bytes().all(|b|b.is_ascii_digit()||b==b'T'||b==b'Z'),MSG);
 let elapsed=parse(slot)?-parse(start)?;
 let (mut step,mut every,mut count)=(0i64,1i64,100000i64);
 for pair in rule.trim_start_matches("RRULE:").split(';'){
  match pair.split_once('='){
    Some(("FREQ","MONTHLY"))=>step=-1,Some(("FREQ","DAILY"))=>step=1,Some(("FREQ","WEEKLY"))=>step=7,
    Some(("INTERVAL",n))=>every=n.parse()?,Some(("COUNT",n))=>count=n.parse()?,
    Some(("UNTIL",date))=>ensure!(parse(slot)?<=parse(date)?,MSG),
    _=>anyhow::bail!(MSG)
  }
 }
 if step==-1 {
 use chrono::Datelike;
 let (first,last)=(parse(start)?,parse(slot)?);
 ensure!(last>=first && first.time()==last.time()&&first.day()==last.day()&&(1..=10000).contains(&every),MSG);
 let months=i64::from(last.year()-first.year())*12+i64::from(last.month())-i64::from(first.month());
 ensure!(months<=120000 && months%every==0,MSG);
 let index=(0..=months).step_by(every as usize).filter(|m|first.checked_add_months(chrono::Months::new(*m as u32)).is_some_and(|x|x.day()==first.day())).count();
 ensure!(index as i64<=count,MSG);return Ok(())
 }
 ensure!(step>0&&(1..=10000).contains(&every),MSG);
 let interval=step*every*86400;
 ensure!(elapsed.num_seconds()>=0&&elapsed.num_seconds()%interval==0&&elapsed.num_seconds()/interval<count,MSG);Ok(())
}
pub fn apply(
    store: &Store,
    db: &Connection,
    file: impl Into<crate::invitations::CalendarFile>,
    op: &str,
) -> Result<usize> {
    let id = file.into();
    let data = attachment(store, db, id)?;
    let (lines, method) = primary(&data)?;
    apply_calendar(db, id, op, &data, lines, method)
}
pub(crate) fn apply_calendar(
    db: &Connection,
    id: crate::invitations::CalendarFile,
    op: &str,
    data: &str,
    lines: Vec<String>,
    method: String,
) -> Result<usize> {
    let m = incoming_meta(db, id)?;
    let account = n(&m, "account_id");
    let from = s(&m, "sender").to_lowercase();
    let org = address(value(&lines, "ORGANIZER"))
        .context("Eine eindeutige Organisatoradresse fehlt.")?
        .to_lowercase();
    let uid = value(&lines, "UID");
    let seq = sequence(&lines)?;
    let stamp = timestamp(&lines);
    let slot = value(&lines, "RECURRENCE-ID");
    ensure!(
        !uid.is_empty() && uid.len() <= 1024 && !uid.chars().any(char::is_control),
        "Ungültige Termin-ID."
    );
    let tx = db.unchecked_transaction()?;
    if op=="counter17"{
        let guests=invited(&lines);
        ensure!(method=="COUNTER"&&value(&lines,"RRULE").is_empty()&&guests.len()==1&&guests.contains_key(&from)&&!stamp.is_empty()&&account>0&&s(&store::account(&tx,account)?,"email").eq_ignore_ascii_case(&org),"Kein passender Einzeltermin oder Teilnehmer.");
        let matches=store::rows(&tx,"SELECT e.id,e.start,e.end FROM events e JOIN meeting_hosts h ON h.event=e.id JOIN meeting_members m ON m.event=e.id WHERE e.uid=? AND h.account=? AND h.organizer=? AND m.address=? AND h.sequence=? AND h.cancelled=0 AND (e.recurrence<>'')=? AND e.all_day=0 AND e.series_origin IS NULL AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=e.id)",params![uid,account,org,from,seq,!slot.is_empty()])?;
        ensure!(matches.len()==1,"Kein unveränderter lokaler Einzeltermin für diesen Vorschlag.");
        let event=n(&matches[0],"id");
        ensure!(details(&tx,event)?["pending"]==false,"Ein Versand ist noch offen.");
        if let Some(old)=store::rows(&tx,"SELECT fingerprint FROM meeting_content WHERE event=?",[event])?.first(){
          ensure!(s(old,"fingerprint")==targeted::fingerprint(&tx,event)?,"Der Termin wurde lokal geändert. Bitte zuerst die Einladung aktualisieren.");
        }
        let items=dav::parse_items("events",data)?;
        ensure!(items.len()==1,"Terminvorschlag nicht eindeutig.");
        let v=&items[0];
        let (start,end)=(s(v,"start"),s(v,"end"));
        ensure!(start.len()>=16&&end>start,"Ungültige Zeiten.");
        if !slot.is_empty(){
            let master=store::one(&tx,"SELECT * FROM events WHERE id=?",[event])?;
            let raw=s(&master,"ical_raw");
            ensure!(!["EXDATE","RDATE","TZID=","RECURRENCE-ID"].iter().any(|k|raw.contains(k))&&!lines.iter().any(|l|l.starts_with("RECURRENCE-ID;")),"Komplexe Serie im Originalkalender ändern.");
            let mut first=s(&master,"start").replace(['-',':'],"");
            if first.len()==13 {first.push_str("00")}
            slot18(&first,s(&master,"recurrence"),slot)?;
            let rid=format!("RECURRENCE-ID:{slot}");
            ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE uid=? AND (instr(ical_raw,?)>0 OR source_key=?))",params![uid,rid,format!("counter18:{event}:{slot}")],|r|r.get::<_,bool>(0))?,"Dieses Vorkommen hat bereits eine Ausnahme.");
            let mut child=master.clone();child["id"]=json!(0);child["start"]=json!(start);child["end"]=json!(end);child["recurrence"]=json!("");
            let id=crate::organizer::save(&tx,"events",&child)?;
            let raw=format!("BEGIN:VEVENT\r\nUID:{uid}\r\n{rid}\r\nDTSTART:{}\r\nDTEND:{}\r\nSUMMARY:{}\r\nEND:VEVENT\r\n",value(&lines,"DTSTART"),value(&lines,"DTEND"),crate::transfer::esc(s(&master,"title")));
            tx.execute("UPDATE events SET uid=?,ical_raw=?,metadata=?,source_key=?,local_calendar=? WHERE id=?",params![uid,raw,json!({"recurrence_id":slot}).to_string(),format!("counter18:{event}:{slot}"),master["local_calendar"].as_i64(),id])?;
            tx.execute("INSERT INTO meeting_hosts(event,account,organizer,sequence) VALUES(?,?,?,?)",params![id,account,org,seq])?;
            tx.execute("INSERT INTO meeting_members(event,address) SELECT ?,address FROM meeting_members WHERE event=?",params![id,event])?;
            tx.execute("INSERT INTO meeting_optional SELECT ?,address FROM meeting_optional WHERE event=?",params![id,event])?;
            tx.commit()?;return Ok(id as usize)
        }
        tx.execute_batch("CREATE TABLE IF NOT EXISTS counter17(event INTEGER REFERENCES events(id) ON DELETE CASCADE,seq INTEGER,PRIMARY KEY(event,seq))")?;
        ensure!(tx.execute("INSERT OR IGNORE INTO counter17 VALUES(?,?)",params![event,seq])?==1,"Vorschlag bereits verarbeitet.");
        tx.execute("UPDATE events SET start=?,end=?,ical_raw='' WHERE id=?",params![start,end,event])?;
        tx.commit()?;return Ok(event as usize)
    }
    if op == "sent" {
        ensure!(
            method == "REQUEST"
                && s(&m, "kind") == "sent"
                && account > 0
                && from == org
                && s(&store::account(&tx, account)?, "email").eq_ignore_ascii_case(&org),
            "Nur eigene gesendete Einladungen können als Bestand übernommen werden."
        );
        let ids = store::rows(&tx, "SELECT id FROM events WHERE uid=?", [uid])?;
        ensure!(
            ids.len() == 1,
            "Der zugehörige Kalendertermin ist nicht eindeutig vorhanden."
        );
        let event = n(&ids[0], "id");
        ensure!(
            host(&tx, event)?.is_none(),
            "Die Teilnahmeübersicht besteht bereits."
        );
        let members = invited(&lines);
        ensure!(
            !members.is_empty(),
            "Diese Einladung enthält keine Teilnehmer."
        );
        record(
            &tx,
            event,
            account,
            &org,
            seq,
            false,
            &members,
        )?;
    } else if op == "reply" {
        ensure!(
            method == "REPLY" && account > 0 && slot.is_empty(),
            "Diese Antwort lässt sich keiner ganzen Besprechung zuordnen."
        );
        let list: Vec<_> = lines.iter().filter_map(|l| attendee(l)).collect();
        ensure!(
            list.len() == 1
                && list[0].0 == from
                && matches!(list[0].1.as_str(), "ACCEPTED" | "TENTATIVE" | "DECLINED")
                && !stamp.is_empty(),
            "Absender, Teilnehmer, Antwortstatus oder Zeitstempel sind nicht eindeutig."
        );
        let matched=store::rows(&tx,"SELECT h.event,coalesce(v.sequence,h.sequence) sequence,h.cancelled,m.stamp,m.status FROM meeting_hosts h JOIN events e ON e.id=h.event JOIN meeting_members m ON m.event=h.event LEFT JOIN meeting_versions v ON v.event=m.event AND v.address=m.address WHERE e.uid=? AND h.account=? AND h.organizer=? AND m.address=?",params![uid,account,org,from])?;
        ensure!(
            matched.len() == 1,
            "Keine zugehörige Einladung für diesen Absender in diesem Postfach."
        );
        let target = &matched[0];
        ensure!(
            !store::on(&target["cancelled"]) && n(target, "sequence") == seq,
            "Die Antwort gehört zu einer anderen Version oder einer abgesagten Besprechung."
        );
        if stamp.as_str() <= s(target, "stamp") {
            return Ok(0);
        }
        tx.execute(
            "UPDATE meeting_members SET status=?,stamp=? WHERE event=? AND address=?",
            params![list[0].1, stamp, n(target, "event"), from],
        )?;
    } else {
        ensure!(
            matches!(
                (op, method.as_str()),
                ("request", "REQUEST") | ("cancel", "CANCEL")
            ) && org == from,
            "Die Nachricht muss von der Organisatoradresse dieser Einladung kommen."
        );
        let attendees: Vec<_> = lines.iter().filter_map(|l| attendee(l)).collect();
        if account > 0 && !attendees.is_empty() {
            let own = store::account(&tx, account)?;
            ensure!(
                attendees
                    .iter()
                    .any(|(e, _)| e.eq_ignore_ascii_case(s(&own, "email"))),
                "Diese Einladung ist an ein anderes Postfach adressiert."
            );
        }
        let existing = binding(&tx, account, &org, uid, slot)?;
        let is_legacy = existing.is_none();
        let previous = match existing {
            Some(p) => Some(p),
            None => legacy_event(&tx, &org, uid, slot)?,
        };
        if let Some(prev) = &previous {
            if !newer(prev, seq, &stamp)
                || (op == "request" && store::on(&prev["cancelled"]) && seq <= n(prev, "sequence"))
            {
                // Attach an identical pre-0.1.9 import to its receiving mailbox.
                if is_legacy {
                    record_incoming(
                        &tx,
                        account,
                        &org,
                        uid,
                        slot,
                        n(prev, "event"),
                        n(prev, "sequence"),
                        s(prev, "stamp"),
                        false,
                    )?;
                    tx.commit()?;
                }
                return Ok(0);
            }
        }
        if op == "cancel" {
            if let Some(prev) = previous {
                ensure!(
                    n(&prev, "event") > 0,
                    "Der zugehörige Kalendereintrag wurde bereits gelöscht."
                );
                record_incoming(
                    &tx,
                    account,
                    &org,
                    uid,
                    slot,
                    n(&prev, "event"),
                    seq,
                    &stamp,
                    true,
                )?;
                if slot.is_empty() {
                    tx.execute("UPDATE meeting_inbox SET cancelled=1,sequence=?,stamp=? WHERE account=? AND organizer=? AND uid=? AND sequence<=?",params![seq,stamp,account,org,uid,seq])?;
                }
            } else if !slot.is_empty() {
                let master = binding(&tx, account, &org, uid, "")?
                    .context("Die zugehörige Terminserie fehlt.")?;
                ensure!(
                    n(&master, "event") > 0
                        && !store::on(&master["cancelled"])
                        && seq >= n(&master, "sequence"),
                    "Absage einer unbekannten oder älteren Serie."
                );
                let rec_line = lines
                    .iter()
                    .find(|l| l.split([';', ':']).next() == Some("RECURRENCE-ID"))
                    .context("Serienkennung fehlt.")?;
                let start = rec_line.replacen("RECURRENCE-ID", "DTSTART", 1);
                let event = store::one(
                    &tx,
                    "SELECT title FROM events WHERE id=?",
                    [n(&master, "event")],
                )?;
                let raw=format!("BEGIN:VEVENT\r\nUID:{}\r\n{rec_line}\r\n{start}\r\nSUMMARY:{}\r\nSTATUS:CANCELLED\r\nEND:VEVENT\r\n",transfer::esc(uid),transfer::esc(s(&event,"title")));
                let child = organizer::save(
                    &tx,
                    "events",
                    &json!({"title":s(&event,"title"),"start":transfer::idate(slot)}),
                )?;
                let meta: String = tx.query_row(
                    "SELECT metadata FROM events WHERE id=?",
                    [n(&master, "event")],
                    |r| r.get(0),
                )?;
                tx.execute(
                    "UPDATE events SET uid=?,ical_raw=?,metadata=? WHERE id=?",
                    params![uid, raw, meta, child],
                )?;
                inherit_calendar(&tx,child,account,&org,uid)?;
                record_incoming(&tx, account, &org, uid, slot, child, seq, &stamp, true)?;
            } else {
                bail!("Kein passender bereits übernommener Termin in diesem Postfach.");
            }
        } else {
            let parts = dav::parse_items("events", data)?;
            let mut changed = 0;
            for mut item in parts {
                let part = transfer::unfolded(s(&item, "ical_raw"));
                let which = value(&part, "RECURRENCE-ID").to_owned();
                ensure!(
                    s(&item, "uid") == uid
                        && address(value(&part, "ORGANIZER"))
                            .is_some_and(|x| x.eq_ignore_ascii_case(&org)),
                    "Die Datei enthält Termine verschiedener Organisatoren oder Serien."
                );
                let revision = sequence(&part)?;
                let when = timestamp(&part);
                let prior = match binding(&tx, account, &org, uid, &which)? {
                    Some(p) => Some(p),
                    None => legacy_event(&tx, &org, uid, &which)?,
                };
                if prior.as_ref().is_some_and(|p| {
                    !newer(p, revision, &when)
                        || (store::on(&p["cancelled"]) && revision <= n(p, "sequence"))
                }) {
                    continue;
                }
                if !which.is_empty()
                    && binding(&tx, account, &org, uid, "")?.is_some_and(|p| {
                        store::on(&p["cancelled"]) && n(&p, "sequence") >= revision
                    })
                {
                    continue;
                }
                item["id"] = prior.as_ref().map(|v| n(v, "event")).unwrap_or(0).into();
                let eid = organizer::save(&tx, "events", &item)?;
                tx.execute(
                    "UPDATE events SET uid=?,ical_raw=?,source_key=?,metadata=? WHERE id=?",
                    params![
                        uid,
                        s(&item, "ical_raw"),
                        s(&item, "source_key"),
                        s(&item, "metadata"),
                        eid
                    ],
                )?;
                if n(&item,"id")==0 { inherit_calendar(&tx,eid,account,&org,uid)?; }
                crate::invite_policy::restore_availability(&tx,eid)?;
                record_incoming(&tx, account, &org, uid, &which, eid, revision, &when, false)?;
                changed += 1;
            }
            tx.commit()?;
            return Ok(changed);
        }
        tx.execute(
            "UPDATE calendar_revision SET version=version+1 WHERE id=1",
            [],
        )?;
    }
    tx.commit()?;
    Ok(1)
}

pub fn free_busy(path: &std::path::Path, a: &Value) -> Result<()> {
    use std::fmt::Write;
    let start = n(a, "start");
    let end = n(a, "end");
    ensure!(
        start < end && end.saturating_sub(start) <= 366 * 86400,
        "Ungültiger Frei/Gebucht-Zeitraum."
    );
    let date = |n| {
        chrono::DateTime::from_timestamp(n, 0)
            .map(|v| v.format("%Y%m%dT%H%M%SZ").to_string())
            .context("Ungültiger Zeitpunkt.")
    };
    let mut blocks = Vec::<(i64, i64)>::new();
    let rows = a["busy"].as_array().context("Zeitblöcke fehlen.")?;
    ensure!(rows.len() <= 6000, "Zu viele Zeitblöcke.");
    for r in rows {
        let v = r
            .as_array()
            .filter(|p| p.len() == 2)
            .context("Ungültiger Zeitblock.")?;
        let x = v[0].as_i64().context("Beginn fehlt.")?.max(start);
        let y = v[1].as_i64().context("Ende fehlt.")?.min(end);
        if y > x {
            blocks.push((x, y));
        }
    }
    blocks.sort_unstable();
    let mut merged = Vec::<(i64, i64)>::new();
    for (x, y) in blocks {
        if let Some(last) = merged.last_mut() {
            if x <= last.1 {
                last.1 = last.1.max(y);
                continue;
            }
        }
        merged.push((x, y));
    }
    let mut out=format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Sioni//Mail Studio//DE\r\nBEGIN:VFREEBUSY\r\nUID:{}@sioni\r\nDTSTAMP:{}\r\nDTSTART:{}\r\nDTEND:{}\r\n",uuid::Uuid::new_v4(),date(chrono::Utc::now().timestamp())?,date(start)?,date(end)?);
    for (x, y) in merged {
        write!(out, "FREEBUSY;FBTYPE=BUSY:{}/{}\r\n", date(x)?, date(y)?)?;
    }
    out.push_str("END:VFREEBUSY\r\nEND:VCALENDAR\r\n");
    crate::openpgp::write_file(path, out.as_bytes())
}

#[cfg(test)]
mod tests {
    #[test]
    fn counter_roundtrip17()->Result<()>{
        let d=tempfile::tempdir()?;let st=Store::open(d.path())?;let db=st.db()?;
        db.execute("INSERT INTO accounts(id,email,name) VALUES(1,'host@example.test','Host'),(2,'guest@example.test','Gast')",[])?;
        let event=organizer::save(&db,"events",&json!({"title":"Test","start":"2030-12-10T09:00","end":"2030-12-10T10:00"}))?;
        db.execute("UPDATE events SET uid='test17' WHERE id=?",[event])?;
        db.execute("INSERT INTO meeting_hosts(event,account,organizer,sequence) VALUES(?,1,'host@example.test',2)",[event])?;
        db.execute("INSERT INTO meeting_members(event,address) VALUES(?,'guest@example.test')",[event])?;
        let source="BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REQUEST\r\nBEGIN:VEVENT\r\nUID:test17\r\nSUMMARY:Test\r\nSEQUENCE:2\r\nDTSTAMP:20301201T090000Z\r\nDTSTART:20301210T090000Z\r\nDTEND:20301210T100000Z\r\nORGANIZER:mailto:host@example.test\r\nATTENDEE:mailto:guest@example.test\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";
        let aid=incoming(&st,&db,2,"host@example.test",source)?;
        let form=json!({"to":"host@example.test","calendar":{"method":"COUNTER","status":"TENTATIVE","attachment":aid,"start":"2030-12-10T15:00:00+01:00","end":"2030-12-10T16:00:00+01:00"}});
        let (_,v)=crate::invitations::build(&st,&db,&form,&store::account(&db,2)?)?.unwrap();
        assert!(v.contains("DTSTART:20301210T140000Z"));
        let wrong=incoming(&st,&db,1,"guest@example.test",&v.replace("SEQUENCE:2","SEQUENCE:1"))?;
        assert!(apply(&st,&db,wrong,"counter17").is_err());
        let reply=incoming(&st,&db,1,"guest@example.test",&v)?;
        let decline=json!({"to":"guest@example.test","calendar":{"method":"DECLINECOUNTER","attachment":reply}});
        let (_,body)=crate::invitations::build(&st,&db,&decline,&store::account(&db,1)?)?.unwrap();
        assert!(body.contains("METHOD:DECLINECOUNTER")&&body.contains("UID:test17"));
        assert_eq!(apply(&st,&db,reply,"counter17")?,event as usize);
        assert!(apply(&st,&db,reply,"counter17").is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM events",[],|r|r.get::<_,i64>(0))?,1);
        db.execute("UPDATE events SET recurrence='FREQ=WEEKLY;COUNT=4',start='2030-12-10T09:00:00Z' WHERE id=?",[event])?;
        let alt=v.replace("BEGIN:VEVENT","BEGIN:VEVENT\r\nRECURRENCE-ID:20301217T090000Z");
        let rid=incoming(&st,&db,1,"guest@example.test",&alt)?;
        assert_ne!(apply(&st,&db,rid,"counter17")?,event as usize);
        assert!(apply(&st,&db,rid,"counter17").is_err());
        assert!(slot18("20301210T090000Z","FREQ=WEEKLY;COUNT=4","20301218T090000Z").is_err());
        Ok(())
    }
    use super::*;
    use crate::{mime, outbox};
    fn incoming(
        store: &Store,
        db: &Connection,
        account: i64,
        from: &str,
        data: &str,
    ) -> Result<i64> {
        let folder = store::folder(db, Some(account), "Posteingang", "inbox", None)?;
        let raw=format!("From: {from}\r\nSubject: Termin\r\nMIME-Version: 1.0\r\nContent-Type: text/calendar; charset=utf-8\r\n\r\n{data}");
        let mid = mime::store_raw(store, db, raw.as_bytes(), folder, Some(account), None, None)?;
        Ok(n(&store::message(db, mid)?["attachments"][0], "id"))
    }
    #[test]
    fn attendee_roles_survive_delivery_updates_and_replies() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(id,email,name) VALUES(1,'host@example.test','Host'),(2,'guest@example.test','Gast')",[])?;
        let event=organizer::save(&db,"events",&json!({"title":"Planung","start":"2030-12-10T09:00","end":"2030-12-10T10:00"}))?;
        let required="team@example.test";
        let optional="guest@example.test";
        let ship=|method:&str, to:&str, cc:&str| -> Result<String> {
            let now=chrono::Utc::now().timestamp();
            let form=json!({"token":uuid::Uuid::new_v4().to_string(),"due":now,"account_id":1,
                "to":to,"cc":cc,"bcc":"private@example.test","subject":"Termin","text":"Einladung",
                "calendar":{"event":event,"method":method}});
            let id=n(&outbox::enqueue(&store,&form)?,"id");
            let env:String=db.query_row("SELECT envelope FROM scheduled_mail WHERE message_id=?",[id],|r|r.get(0))?;
            for address in [required,optional,"private@example.test"] { assert!(env.contains(address)); }
            assert_eq!(outbox::claim(&db,now+5)?,Some(id));
            outbox::accepted(&db,id,1)?;
            let sent=store::message(&db,id)?;
            assert!(s(&sent,"cc").contains(cc));
            attachment(&store,&db,n(&sent["attachments"][0],"id"))
        };
        let request=ship("REQUEST",required,optional)?;
        assert!(request.contains("ATTENDEE;ROLE=REQ-PARTICIPANT;RSVP=TRUE:mailto:team@example.test"));
        assert!(request.contains("ATTENDEE;ROLE=OPT-PARTICIPANT;RSVP=TRUE:mailto:guest@example.test"));
        assert!(!request.contains("private@example.test"));
        let file=incoming(&store,&db,2,"host@example.test",&request)?;
        assert_eq!(crate::invitations::preview(&store,&db,file)?["participants"][optional],true);
        let reply=json!({"to":"host@example.test","calendar":{"method":"REPLY","attachment":file,"status":"ACCEPTED"}});
        let (_,reply)=crate::invitations::build(&store,&db,&reply,&store::account(&db,2)?)?.unwrap();
        assert!(reply.contains("ATTENDEE;ROLE=OPT-PARTICIPANT;PARTSTAT=ACCEPTED:mailto:guest@example.test"));
        apply(&store,&db,incoming(&store,&db,1,optional,&reply)?,"reply")?;
        let attendees=details(&db,event)?["members"].clone();
        assert_eq!(attendees[0]["address"],required);
        assert_eq!(attendees[1]["optional"],1);
        assert_eq!(attendees[1]["status"],"ACCEPTED");
        ship("REQUEST",optional,required)?;
        let updated=details(&db,event)?["members"].clone();
        assert_eq!(updated[0]["address"],optional);
        assert_eq!(updated[1]["address"],required);
        let cancel=ship("CANCEL",optional,required)?;
        assert!(cancel.contains("ATTENDEE;ROLE=OPT-PARTICIPANT:mailto:team@example.test"));
        assert!(!cancel.contains("RSVP=TRUE"));
        assert!(participants(&json!({"to":optional,"cc":"GUEST@example.test"})).is_err());
        let lines=vec![r#"ATTENDEE;CN="Gast: Name;ROLE=OPT-PARTICIPANT";PARTSTAT=ACCEPTED:mailto:guest@example.test"#.to_owned()];
        assert!(!invited(&lines)[optional]);
        Ok(())
    }

    #[test]
    fn meeting_lifecycle_in_distinct_mailboxes() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let store = Store::open(temp.path())?;
        let db = store.db()?;
        db.execute("INSERT INTO accounts(id,email,name) VALUES(1,'host@example.test','Host'),(2,'guest@example.test','Gast')",[])?;
        let event = organizer::save(
            &db,
            "events",
            &json!({"title":"Planung","start":"2030-12-10T09:00","end":"2030-12-10T10:00"}),
        )?;
        let now = chrono::Utc::now().timestamp();
        let form = |method: &str, to: &str| json!({"token":uuid::Uuid::new_v4().to_string(),"due":now,"account_id":1,"to":to,"subject":"Projekttermin","text":"Anbei die Einladung.","calendar":{"event":event,"method":method}});
        let guest = "guest@example.test";
        let host_mail = "host@example.test";
        let id = n(&outbox::enqueue(&store, &form("REQUEST", guest))?, "id");
        assert!(details(&db, event)?["pending"].as_bool().unwrap());
        assert!(details(&db, event)?["host"].is_null());
        assert!(outbox::enqueue(&store, &form("REQUEST", guest)).is_err());
        outbox::change(&db, id, "cancel", 0)?;
        assert_eq!(details(&db, event)?["pending"], false);
        let ship = |method: &str| -> Result<String> {
            let id = n(&outbox::enqueue(&store, &form(method, guest))?, "id");
            assert_eq!(outbox::claim(&db, now + 5)?, Some(id));
            outbox::accepted(&db, id, 1)?;
            let sent = store::message(&db, id)?;
            attachment(&store, &db, n(&sent["attachments"][0], "id"))
        };
        let first = ship("REQUEST")?;
        let uid = db.query_row("SELECT uid FROM events WHERE id=?", [event], |r| {
            r.get::<_, String>(0)
        })?;
        assert_eq!(details(&db, event)?["members"][0]["status"], "NEEDS-ACTION");
        let f = incoming(&store, &db, 2, host_mail, &first)?;
        assert_eq!(crate::invitations::import(&store, &db, f)?, 1);
        let eid = |db: &Connection| -> Result<i64> {
            Ok(n(&binding(db, 2, host_mail, &uid, "")?.unwrap(), "event"))
        };
        let received = eid(&db)?;
        assert_ne!(received, event);
        assert_eq!(crate::invitations::import(&store, &db, f)?, 0);
        let reply=format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nSEQUENCE:0\r\nDTSTAMP:20301201T090000Z\r\nORGANIZER:mailto:{host_mail}\r\nATTENDEE;CN=\"Gast: Team\";PARTSTAT=ACCEPTED:mailto:{guest}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n");
        let f = incoming(&store, &db, 1, guest, &reply)?;
        assert_eq!(crate::planning::process_replies(&store, &db)?, 0);
        store::set(&db, "auto_meeting_replies", &json!(true))?;
        assert_eq!(crate::planning::process_replies(&store, &db)?, 1);
        assert_eq!(crate::planning::process_replies(&store, &db)?, 0);
        assert_eq!(apply(&store, &db, f, "reply")?, 0);
        assert_eq!(details(&db, event)?["members"][0]["status"], "ACCEPTED");
        assert!(apply(
            &store,
            &db,
            incoming(&store, &db, 2, guest, &reply)?,
            "reply"
        )
        .is_err());
        assert!(apply(
            &store,
            &db,
            incoming(&store, &db, 1, "fake@example.test", &reply)?,
            "reply"
        )
        .is_err());
        assert!(outbox::enqueue(&store, &form("REQUEST", "new@example.test")).is_err());
        organizer::save(
            &db,
            "events",
            &json!({"id":event,"title":"Projekt verschoben","start":"2030-12-12T10:00","end":"2030-12-12T11:00"}),
        )?;
        let updated = ship("REQUEST")?;
        assert!(updated.contains("SEQUENCE:1"));
        assert!(apply(&store, &db, f, "reply").is_err());
        let update = incoming(&store, &db, 2, host_mail, &updated)?;
        assert_eq!(apply(&store, &db, update, "request")?, 1);
        assert_eq!(eid(&db)?, received);
        assert_eq!(
            store::one(&db, "SELECT title FROM events WHERE id=?", [received])?["title"],
            "Projekt verschoben"
        );
        let cancelled = ship("CANCEL")?;
        assert!(cancelled.contains("SEQUENCE:2"));
        assert_eq!(details(&db, event)?["host"]["cancelled"], 1);
        assert_eq!(
            apply(
                &store,
                &db,
                incoming(&store, &db, 2, host_mail, &cancelled)?,
                "cancel"
            )?,
            1
        );
        assert_eq!(apply(&store, &db, update, "request")?, 0);
        assert_eq!(
            binding(&db, 2, host_mail, &uid, "")?.unwrap()["cancelled"],
            1
        );
        assert!(outbox::enqueue(&store, &form("REQUEST", guest)).is_err());
        Ok(())
    }
    #[test]
    fn later_meeting_exceptions_follow_the_moved_series() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let mut db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'guest@example.test');
            INSERT INTO local_calendars(id,name) VALUES(1,'Beruflich')")?;
        let organizer="host@example.test";
        let packet=|method:&str,slot:&str,start:&str,seq:i64|format!(
            "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:series@example.test\r\nSUMMARY:Schicht\r\nORGANIZER:mailto:{organizer}\r\nATTENDEE:mailto:guest@example.test\r\nSEQUENCE:{seq}\r\nDTSTAMP:20261101T120000Z\r\nDTSTART:{start}\r\n{slot}END:VEVENT\r\nEND:VCALENDAR\r\n");
        let master=packet("REQUEST","RRULE:FREQ=DAILY;COUNT=4\r\n","20261120T090000",1);
        apply(&store,&db,incoming(&store,&db,1,organizer,&master)?,"request")?;
        let id=n(&binding(&db,1,organizer,"series@example.test","")?.unwrap(),"event");
        crate::calendar_moves::move_event(&mut db,&json!({"id":id,"from":"main","target":"local:1","audience":[]}))?;
        let update=packet("REQUEST","RECURRENCE-ID:20261121T090000\r\n","20261121T100000",2);
        let cancel=packet("CANCEL","RECURRENCE-ID:20261122T090000\r\n","20261122T090000",3);
        for (raw,op) in [(update,"request"),(cancel,"cancel")] {
            apply(&store,&db,incoming(&store,&db,1,organizer,&raw)?,op)?;
        }
        let rows=store::rows(&db,"SELECT e.local_calendar,e.series_origin,i.cancelled FROM meeting_inbox i JOIN events e ON e.id=i.event ORDER BY i.slot",[])?;
        assert_eq!(rows.len(),3);
        assert!(rows.iter().all(|e|e["local_calendar"]==1 && e["series_origin"]==0));
        assert_eq!(rows[2]["cancelled"],1);
        Ok(())
    }
    #[test]
    fn free_busy_clips_and_merges_without_event_details() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("zeiten.ics");
        free_busy(
            &path,
            &json!({"start":3600,"end":10800,"busy":[[1800,4500],[4200,5400],[7200,7500],[10800,12000]],"title":"Privater Titel","organizer":"private@example.test"}),
        )?;
        let raw = std::fs::read_to_string(path)?;
        assert_eq!(raw.matches("FREEBUSY;FBTYPE=BUSY:").count(), 2);
        assert!(raw.contains("19700101T010000Z/19700101T013000Z"));
        assert!(
            !raw.contains("Titel") && !raw.contains("example.test") && !raw.contains("SUMMARY:")
        );
        Ok(())
    }
}
