//! Side effects of an attendee's REPLY belong to SMTP acceptance, never to
//! opening the composer, saving a draft, queueing a response or retrying it.
use crate::{
    invitations::{self, address, primary, value, CalendarFile},
    meetings, mime, organizer,
    store::{self, n, on, s, Store},
    transfer,
};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

#[path="invite_zones.rs"]
mod zones;
pub(crate) fn zone21(name:&str,wall:i64)->Option<i64>{zones::resolve(name,wall)}
#[path="invite_follow.rs"]
mod following;
pub use following::{follow,preview,sync_follow};

#[path="conflict_rules.rs"]
mod conflict_rules;
pub use conflict_rules::rules_command;

const AUTO: &str = "auto_decline_invites";
const KEEP: &str = "keep_declined_meetings";
const ARCHIVE: &str = "archive_answered_invites";
const FLOOR: &str = "auto_decline_after_id";

fn enabled(db: &Connection, key:&str) -> Result<bool> {
    Ok(store::setting(db,key,Value::Null)? == true)
}

pub fn setting(db:&mut Connection, key:&str, v:&Value) -> Result<Value> {
    ensure!(v.is_boolean() && matches!(key, AUTO | KEEP | ARCHIVE),"Ungültige Auswahl.");
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if key==AUTO && v==true && !enabled(&tx,AUTO)? {
        // Opting in is never retroactive, including mail whose body is still pending.
        let high:i64=tx.query_row("SELECT COALESCE(MAX(id),0) FROM messages",[],|row|row.get(0))?;
        store::set(&tx,FLOOR,&json!(high))?;
    }
    store::set(&tx,key,v)?;
    tx.commit()?;
    Ok(v.clone())
}

pub(crate) fn source(db:&Connection, file:CalendarFile) -> Result<Value> {
    let (query,id)=match file {
        CalendarFile::Saved(id)=>("SELECT m.id,m.account_id,m.sender FROM messages m
            JOIN attachments a ON a.message_id=m.id WHERE a.id=?",id),
        CalendarFile::Protected(id,_)=>("SELECT id,account_id,sender FROM messages WHERE id=?",id),
    };
    store::one(db,query,[id])
}

pub fn reserve(store:&Store,db:&Connection,form:&Value,account:&Value,message:i64) -> Result<()> {
    let spec=&form["calendar"];
    if s(spec,"method")!="REPLY" { return Ok(()); }
    let file=CalendarFile::from_args(spec,"attachment");
    let original=source(db,file)?;
    let owner=n(account,"id");
    let data=invitations::attachment(store,db,file)?;
    let (lines,method)=primary(&data)?;
    let org=address(value(&lines,"ORGANIZER")).context("Die Adresse des Organisators fehlt.")?.to_lowercase();
    let uid=value(&lines,"UID");
    let slot=value(&lines,"RECURRENCE-ID");
    let seq=meetings::sequence(&lines)?;
    let stamp=meetings::timestamp(&lines);
    let status=s(spec,"status");
    let automatic=spec["auto_decline"]==true;
    let direct=owner==n(&original,"account_id") && org.eq_ignore_ascii_case(s(&original,"sender"));
    ensure!(method=="REQUEST" && (!automatic || direct),"Die Teilnahmeantwort passt nicht zur Einladung.");
    // Do not move or create anything for a forwarded invitation or another mailbox.
    if !direct { return Ok(()); }
    let attachment=match file { CalendarFile::Saved(id)=>Some(id),_=>None };
    if automatic {
        ensure!(status=="DECLINED" && attachment.is_some() && s(form,"to")==org
            && s(form,"cc").is_empty() && s(form,"bcc").is_empty()
            && eligible(store,db,n(&original,"id"),0)?.is_some(),
            "Automatische Absage angehalten. Bitte die Einladung prüfen.");
    }
    let already:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM invite_pending
        WHERE account=? AND organizer=? AND uid=? AND slot=? AND sequence=?)",
        params![owner,org,uid,slot,seq],|r|r.get(0))?;
    ensure!(!already,"Eine Antwort auf diese Einladung liegt bereits im Postausgang.");
    // Only keep the event when explicitly requested. Do not copy decrypted
    // calendar attachments to an unprotected queue record.
    let snapshot=if status=="DECLINED" && enabled(db,KEEP)? && attachment.is_some() {
        let events=crate::dav::parse_items("events",&data).unwrap_or_default();
        let data:Vec<_>=events.into_iter().filter(|e|{
            let part=transfer::unfolded(s(e,"ical_raw"));
            s(e,"uid")==uid && address(value(&part,"ORGANIZER")).is_some_and(|v|v.eq_ignore_ascii_case(&org))
                && (slot.is_empty() || value(&part,"RECURRENCE-ID")==slot)
                && !s(e,"title").trim().is_empty() && !s(e,"start").is_empty()
                && (s(e,"end").is_empty() || s(e,"end")>=s(e,"start"))
        }).collect();
        Some(serde_json::to_string(&data)?)
    } else { None };
    db.execute("INSERT INTO invite_pending(message,account,source,organizer,uid,slot,sequence,stamp,status,automatic,attachment,snapshot)
        VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",params![message,owner,n(&original,"id"),org,uid,slot,seq,stamp,status,automatic,attachment,snapshot])?;
    Ok(())
}

pub fn restore_availability(db:&Connection,event:i64)->Result<()> {
    db.execute("UPDATE events SET show_as=(SELECT previous_show FROM declined_invites WHERE event=?1)
        WHERE id=?1 AND show_as='free' AND EXISTS(SELECT 1 FROM declined_invites WHERE event=?1)",[event])?;
    db.execute("DELETE FROM declined_invites WHERE event=?",[event])?;
    Ok(())
}

fn calendar_after_answer(db:&Connection,p:&Value)->Result<()> {
    let owner=n(p,"account");
    let (org,uid,slot)=(s(p,"organizer"),s(p,"uid"),s(p,"slot"));
    let seq=n(p,"sequence");
    let decline=s(p,"status")=="DECLINED";
    for row in store::rows(db,"SELECT i.event FROM meeting_inbox i JOIN followed_invites f ON i.event=f.event
        WHERE i.account=?1 AND i.organizer=?2 AND i.uid=?3 AND (?4='' OR i.slot=?4) AND i.sequence<=?5",
        params![owner,org,uid,slot,seq])? {following::clear(db,n(&row,"event"))?;}
    if decline && !enabled(db,KEEP)? {return Ok(());}
    if !decline {
        for row in store::rows(db,"SELECT event FROM meeting_inbox WHERE account=?1 AND organizer=?2 AND uid=?3
            AND (?4='' OR slot=?4) AND sequence<=?5 AND cancelled=0",params![owner,org,uid,slot,seq])? {
            restore_availability(db,n(&row,"event"))?;
        }
        return Ok(());
    }
    let snapshot:Vec<Value>=serde_json::from_str(s(p,"snapshot")).unwrap_or_default();
    for mut item in snapshot {
        let lines=transfer::unfolded(s(&item,"ical_raw"));
        let which=value(&lines,"RECURRENCE-ID");
        let revision=meetings::sequence(&lines).unwrap_or(seq);
        let stamp=meetings::timestamp(&lines);
        let existing=meetings::binding(db,owner,org,uid,which)?;
        if existing.as_ref().is_some_and(|e| n(e,"event")==0 || !meetings::newer(e,revision,&stamp)
            || (on(&e["cancelled"]) && revision<=n(e,"sequence"))) {continue;}
        if !which.is_empty() && meetings::binding(db,owner,org,uid,"")?.is_none_or(|m|
            on(&m["cancelled"]) || n(&m,"event")==0 || n(&m,"sequence")>revision) { continue; }
        // Never attach an unbound invitation to an unrelated local event by UID.
        item["id"]=json!(existing.as_ref().map(|e|n(e,"event")).unwrap_or(0));
        item.as_object_mut().unwrap().remove("local_calendar");
        item.as_object_mut().unwrap().remove("show_as");
        let eid=organizer::save(db,"events",&item)?;
        db.execute("UPDATE events SET uid=?,ical_raw=?,source_key=?,metadata=? WHERE id=?",
            params![uid,s(&item,"ical_raw"),s(&item,"source_key"),s(&item,"metadata"),eid])?;
        if existing.is_none() {meetings::inherit_calendar(db,eid,owner,org,uid)?;}
        meetings::record_incoming(db,owner,org,uid,which,eid,revision,&stamp,false)?;
    }
    for row in store::rows(db,"SELECT event FROM meeting_inbox WHERE account=?1 AND organizer=?2 AND uid=?3
        AND (?4='' OR slot=?4) AND sequence<=?5 AND cancelled=0 AND event IS NOT NULL",params![owner,org,uid,slot,seq])? {
        let event=n(&row,"event");
        db.execute("INSERT OR IGNORE INTO declined_invites(event,previous_show) SELECT id,show_as FROM events WHERE id=?",[event])?;
        db.execute("UPDATE events SET show_as='free' WHERE id=?",[event])?;
    }
    Ok(())
}

pub fn accepted(db:&Connection,message:i64,owner:i64)->Result<()> {
    let Some(p)=store::rows(db,"SELECT * FROM invite_pending WHERE message=? AND account=?",params![message,owner])?.pop()
        else { return Ok(()); };
    let changed=db.execute("INSERT INTO invite_answers(account,organizer,uid,slot,sequence,status) VALUES(?,?,?,?,?,?)
        ON CONFLICT(account,organizer,uid,slot) DO UPDATE SET sequence=excluded.sequence,status=excluded.status
        WHERE excluded.sequence>=invite_answers.sequence",
        params![owner,s(&p,"organizer"),s(&p,"uid"),s(&p,"slot"),n(&p,"sequence"),s(&p,"status")])?;
    if changed==0 {return Ok(());}
    calendar_after_answer(db,&p)?;
    let id=n(&p,"source");
    if on(&p["automatic"]) {following::sent(db,id)?;}
    if id>0 && enabled(db,ARCHIVE)? && db.query_row("SELECT EXISTS(SELECT 1 FROM messages m
        JOIN folders f ON m.folder_id=f.id WHERE m.id=? AND m.account_id=? AND f.kind='inbox' AND f.trash_root IS NULL)",
        params![id,owner],|row|row.get::<_,bool>(0))? {
        store::action(db,id,"archive",&Value::Null)?;
    }
    Ok(())
}

pub fn before_send(store:&Store,db:&Connection,id:i64)->Result<()> {
    let source:Option<Option<i64>>=db.query_row("SELECT source FROM invite_pending WHERE message=? AND automatic=1",
        [id],|r|r.get(0)).optional()?;
    if let Some(mid)=source {
        let source=mid.unwrap_or(0);
        let mut reason=MANUAL;
        if !matches!(evaluate(store,db,source,id,&mut reason),Ok(Some(_))) {
            following::log(db,source,reason)?;
            anyhow::bail!("Automatische Absage angehalten. Bitte die Einladung prüfen.");
        }
    }
    Ok(())
}

pub(crate) fn is_automatic(db:&Connection,id:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM invite_pending WHERE message=? AND automatic=1)",
        [id],|r|r.get(0))?)
}

// Only the dispatcher that claimed this generated reply may discard it. Never
// convert it to an editable/sendable draft. Keep the inbox message, decision
// log and invite_checked marker, so later scans cannot send a second reply.
pub(crate) fn permit_dispatch(store:&Store,db:&Connection,id:i64)->Result<bool>{
    let tx=rusqlite::Transaction::new_unchecked(db,TransactionBehavior::Immediate)?;
    let claimed:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail q
        JOIN invite_pending p ON q.message_id=p.message WHERE q.message_id=?
        AND q.state='sending' AND p.automatic=1 AND p.status='DECLINED')",[id],|r|r.get(0))?;
    if !claimed{return Ok(false);}
    if before_send(store,&tx,id).is_ok(){
        tx.commit()?;
        return Ok(true);
    }
    let files=mime::file_references(&tx,id)?;
    tx.execute("DELETE FROM settings WHERE key=?",[format!("draft_extra_{id}")])?;
    tx.execute("DELETE FROM messages WHERE id=?",[id])?;
    tx.commit()?;
    let _=mime::remove_unreferenced(store,db,&files);
    Ok(false)
}

// Incoming requests must still be unambiguous individual invitations.
fn instant(raw:&str)->Option<i64> {
    if let Ok(date)=DateTime::parse_from_rfc3339(raw) {return Some(date.timestamp());}
    let stamp=NaiveDateTime::parse_from_str(raw,"%Y-%m-%dT%H:%M:%S")
        .or_else(|_|NaiveDateTime::parse_from_str(raw,"%Y-%m-%dT%H:%M")).ok()?;
    Local.from_local_datetime(&stamp).single().map(|d|d.timestamp())
}

fn simple(lines:&[String])->bool {
    !lines.iter().any(|line| {
        let field=line.split([';',':']).next().unwrap_or("").to_ascii_uppercase();
        matches!(field.as_str(),"RRULE"|"RDATE"|"EXDATE"|"RECURRENCE-ID"|"DURATION")
    }) && !matches!(value(lines,"STATUS").to_ascii_uppercase().as_str(),"CANCELLED"|"TENTATIVE")
}

#[path="invite_occurrences.rs"]
mod occurrences;
use occurrences::collision;

fn floor(db:&Connection)->Result<Option<i64>> {
    if !enabled(db,AUTO)? || enabled(db,"demo_mode")? || enabled(db,"work_offline")? {
        return Ok(None);
    }
    Ok(store::setting(db,FLOOR,Value::Null)?.as_i64())
}

// Ignore duplicates and updates even if the second copy arrived while the
// answer was waiting for SMTP. The invitation's own UID never proves a clash.
fn another_copy(store:&Store,db:&Connection,m:&Value,uid:&str,pending:i64)->Result<bool> {
    let owner=n(m,"account_id");
    let sender=s(m,"sender");
    let known:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM invite_answers WHERE account=?1 AND uid=?2)
        OR EXISTS(SELECT 1 FROM invite_pending WHERE account=?1 AND uid=?2 AND message<>?3)
        OR EXISTS(SELECT 1 FROM meeting_inbox WHERE account=?1 AND uid=?2)
        OR EXISTS(SELECT 1 FROM events WHERE uid=?2)",params![owner,uid,pending],|r|r.get(0))?;
    if known {return Ok(true);}
    let mut q=db.prepare("SELECT a.id FROM messages m JOIN attachments a ON a.message_id=m.id
        WHERE m.id<>? AND m.account_id=? AND m.sender=? COLLATE NOCASE
        AND (a.content_type='text/calendar' OR lower(a.filename) LIKE '%.ics')")?;
    let mut rows=q.query(params![n(m,"id"),owner,sender])?;
    while let Some(row)=rows.next()? {
        let id:i64=row.get(0)?;
        if let Ok(data)=invitations::attachment(store,db,id) {
            if transfer::unfolded(&data).iter().any(|l|invitations::property(l).is_some_and(|(k,v)|
                k.eq_ignore_ascii_case("UID") && v==uid)) {return Ok(true);}
        }
    }
    Ok(false)
}

// Only parameters outside quoted CN values can request a response.
fn requests_reply(line:&str)->bool {
    let Some((head,_))=invitations::property(line) else {return false;};
    let mut quoted=false;
    let mut rsvp=false;
    let fields=head.split(|ch|{
        if ch=='"' {quoted=!quoted;}
        ch==';' && !quoted
    });
    for param in fields.skip(1) {
        let Some((key,raw))=param.split_once('=') else {return false;};
        let val=raw.trim_matches('"').to_ascii_uppercase();
        match key.to_ascii_uppercase().as_str() {
            "RSVP" if val=="TRUE" && !rsvp => rsvp=true,
            "ROLE" if val=="REQ-PARTICIPANT" => (),
            "PARTSTAT" if val=="NEEDS-ACTION" => (),
            "CUTYPE" if val=="INDIVIDUAL" => (),
            "RSVP"|"ROLE"|"PARTSTAT"|"CUTYPE"|"DELEGATED-TO"|"DELEGATED-FROM"|"SENT-BY" => return false,
            _=>(),
        }
    }
    rsvp
}

fn invitation_time(raw:&str)->Option<i64> {
    let wall=raw.strip_suffix('Z').unwrap_or(raw);
    if wall.len()!=15 {return None;}
    let date=NaiveDateTime::parse_from_str(wall,"%Y%m%dT%H%M%S").ok()?;
    if raw.ends_with('Z') {Some(date.and_utc().timestamp())}
    else {Local.from_local_datetime(&date).single().map(|d|d.timestamp())}
}

fn eligible(store:&Store,db:&Connection,mid:i64,pending:i64)->Result<Option<Value>> {
    let mut reason=MANUAL;
    evaluate(store,db,mid,pending,&mut reason)
}

const MANUAL:&str="Keine automatische Absage. Bitte prüfe die Einladung selbst.";
fn evaluate(store:&Store,db:&Connection,mid:i64,pending:i64,why:&mut &'static str)->Result<Option<Value>> {
    *why=MANUAL;
    if !floor(db)?.is_some_and(|high|mid>high) { return Ok(None); }
    let Some(m)=store::rows(db,"SELECT m.id,m.account_id,m.sender,m.raw_path,m.body_state,a.email,a.id AS owner
        FROM messages m JOIN accounts a ON a.id=m.account_id JOIN folders f ON m.folder_id=f.id
        JOIN mail_screening g ON g.message=m.id
        WHERE m.id=? AND f.kind='inbox' AND f.account_id=a.id AND f.trash_root IS NULL
        AND m.body_state='full' AND m.protected_parts=0 AND a.enabled=1 AND trim(a.smtp_host)<>''
        AND m.sender<>a.email COLLATE NOCASE AND g.inbound=1 AND g.complete IN(2,-2)
        AND g.server_mark<=0 AND g.reviewed<=0 AND g.flags=0 AND g.filed='' AND g.engine NOT IN('spam','pending')
        AND NOT EXISTS(SELECT 1 FROM mail_file_notices f WHERE f.message=m.id)",[mid])?.pop()
        else {return Ok(None)};
    *why="Keine automatische Absage. Die Absenderfreigabe oder die Domainbestätigung fehlt.";
    let sender=s(&m,"sender").to_lowercase();
    let own=s(&m,"email").to_lowercase();
    if !crate::safe_senders::lookup(db,n(&m,"owner"),&sender)?.full_grant()
        || crate::sender_identity::provider_outcome(db,mid)?!="pass" { return Ok(None); }
    *why="Keine automatische Absage. Empfänger oder Antwortadresse sind nicht eindeutig.";
    let raw=mime::bytes(store,&m)?;
    let headers=mime::headers(&raw)?;
    if on(&headers["automated_reply"]) || !s(&headers,"sender").eq_ignore_ascii_case(&sender)
        || !s(&headers,"reply_to").is_empty() && !s(&headers,"reply_to").eq_ignore_ascii_case(&sender)
        || !crate::compose::recipients(s(&headers,"recipient"))?.iter()
            .any(|box_|box_.email.to_string().eq_ignore_ascii_case(&own)) {return Ok(None);}
    *why="Serien, Änderungen und mehrdeutige Einladungen beantwortest du selbst.";
    let files=store::rows(db,"SELECT id FROM attachments WHERE message_id=?
        AND (content_type='text/calendar' OR lower(filename) LIKE '%.ics')",[mid])?;
    let [file]=files.as_slice() else { return Ok(None) };
    let attachment=n(file,"id");
    let data=invitations::attachment(store,db,attachment)?;
    let (lines,method)=primary(&data)?;
    let all=transfer::unfolded(&data);
    if method!="REQUEST" || !simple(&lines) || meetings::sequence(&lines)?!=0
        || lines.iter().filter(|l|l.to_ascii_uppercase().starts_with("SEQUENCE:")).count()>1
        || all.iter().filter(|l|l.eq_ignore_ascii_case("BEGIN:VEVENT")).count()!=1
        || all.iter().filter(|l|l.to_ascii_uppercase().starts_with("METHOD:")).count()!=1
        || ["UID","ORGANIZER","DTSTART","DTEND","DTSTAMP"].iter().any(|key|
            lines.iter().filter(|l|l.split([';',':']).next().is_some_and(|k|k.eq_ignore_ascii_case(key))).count()!=1)
        || address(value(&lines,"ORGANIZER")).is_none_or(|email|!email.eq_ignore_ascii_case(&sender))
        || value(&lines,"TRANSP").eq_ignore_ascii_case("TRANSPARENT") {return Ok(None);}
    *why="Keine automatische Absage. Es liegt keine eindeutige Antwortanforderung vor.";
    let intended:Vec<_>=lines.iter().filter(|l|meetings::attendee(l).is_some_and(|(e,_)|e==own)).collect();
    let [line]=intended.as_slice() else {return Ok(None)};
    if !requests_reply(line) || lines.iter().any(|l|l.to_ascii_uppercase().contains(";SENT-BY=")) {
        return Ok(None);
    }
    let uid=value(&lines,"UID");
    *why="Keine automatische Absage. Zeitstempel oder Gültigkeit sind unklar.";
    let stamp=meetings::timestamp(&lines);
    let Some(issued)=instant(&transfer::idate(&stamp)) else {return Ok(None)};
    let now=Utc::now().timestamp();
    if uid.is_empty() || uid.len()>1024 || uid.chars().any(char::is_control)
        || !(now-86400..=now+300).contains(&issued) {return Ok(None);}
    *why="Keine automatische Absage. Uhrzeit oder Zeitzone sind nicht eindeutig.";
    // The local rules cannot authenticate a sender-defined VTIMEZONE override.
    if all.iter().any(|l|l.eq_ignore_ascii_case("BEGIN:VTIMEZONE")) &&
        lines.iter().any(|l|l.to_ascii_uppercase().contains(";TZID=")){return Ok(None);}
    let Some((begin,end))=zones::interval(&lines) else {return Ok(None)};
    if begin<=now {return Ok(None);}
    *why="Keine automatische Absage. Kein sicherer Konflikt mit einem belegten lokalen Termin.";
    let rules=conflict_rules::Rules::load(db)?;
    if rules.excludes(&sender) {
        *why="Keine automatische Absage. Der Organisator gehört zu deinen Ausnahmen.";
        return Ok(None);
    }
    if !collision(db,begin,end,&rules)? {return Ok(None);}
    *why="Keine automatische Absage. Der Termin ist bereits bekannt.";
    if another_copy(store,db,&m,uid,pending)? {return Ok(None);}
    *why=MANUAL;
    if pending>0 && !db.query_row("SELECT EXISTS(SELECT 1 FROM invite_pending
        WHERE message=? AND account=? AND source=? AND organizer=? AND uid=? AND attachment=? AND stamp=?)",
        params![pending,n(&m,"owner"),mid,sender,uid,attachment,stamp],|r|r.get::<_,bool>(0))? { return Ok(None); }
    let language=crate::language::Language::saved(db)?;
    let declined=language.label("Abgelehnt");
    let subject=transfer::prop(value(&lines,"SUMMARY"));
    Ok(Some(json!({"account_id":n(&m,"owner"),"to":sender,
        "subject":format!("{declined} · {subject}"),"text":declined,"mail_format":"plain",
        "due":now,"token":uuid::Uuid::new_v4().to_string(),
        "calendar":{"method":"REPLY","attachment":attachment,"status":"DECLINED","auto_decline":true}})))
}

pub fn scan(store:&Store,db:&Connection)->Result<usize> {
    let updated=following::refresh(store,db)?;
    let Some(high)=floor(db)? else {return Ok(updated)};
    let candidates=store::rows(db,"SELECT m.id FROM messages m JOIN folders f ON f.id=m.folder_id
        JOIN mail_screening g ON g.message=m.id WHERE m.id>? AND g.inbound=1 AND g.engine<>'pending'
        AND f.kind='inbox' AND m.body_state='full' AND NOT EXISTS(SELECT 1 FROM invite_checked c WHERE c.source=m.id)
        AND EXISTS(SELECT 1 FROM attachments a WHERE a.message_id=m.id AND a.content_type='text/calendar')
        ORDER BY m.id LIMIT 20",[high])?;
    let mut queued=0;
    for message in candidates {
        let id=n(&message,"id");
        // Claim once across windows, including ambiguous input and cancelled
        // sends. A manual retry must never spawn a second automated response.
        if db.execute("INSERT OR IGNORE INTO invite_checked(source) SELECT id FROM messages WHERE id=?",[id])?!=1 {continue;}
        let mut reason=MANUAL;
        if let Ok(Some(form))=evaluate(store,db,id,0,&mut reason) {
            if crate::outbox::enqueue(store,&form).is_ok() {
                following::queued(db,id)?;
                queued+=1;
            }else{following::stopped(db,id)?;}
        }else{following::log(db,id,reason)?;}
    }
    Ok(queued+updated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outbox;

    #[test]
    fn ambiguous_invitation_fields_stay_manual() {
        assert!(requests_reply(r#"ATTENDEE;CN="Gast: Team";RSVP=TRUE:mailto:guest@example.test"#));
        assert!(!requests_reply(r#"ATTENDEE;CN="Gast;RSVP=TRUE;Team":mailto:guest@example.test"#));
        assert!(!requests_reply("ATTENDEE;RSVP=TRUE;ROLE=OPT-PARTICIPANT:mailto:guest@example.test"));
        assert!(!requests_reply("ATTENDEE;RSVP=TRUE;RSVP=FALSE:mailto:guest@example.test"));
        assert!(invitation_time("20910229T140000Z").is_none());
        assert!(invitation_time("20900704T140000XX").is_none());
    }

    fn fixture()->Result<(tempfile::TempDir, Store, Connection)> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(id,email,name,imap_host,smtp_host)
            VALUES(1,'guest@example.test','Guest','imap.gmail.com','smtp.invalid')",[])?;
        Ok((temp,store,db))
    }

    fn invite(store:&Store,db:&Connection,uid:&str,seq:i64,extra:&str)->Result<(i64,i64)> {
        invite_as(store,db,uid,seq,extra,"REQUEST","DTSTART:20900704T140000Z\r\nDTEND:20900704T150000Z")
    }
    fn invite_as(store:&Store,db:&Connection,uid:&str,seq:i64,extra:&str,method:&str,times:&str)->Result<(i64,i64)>{
        let folder=store::folder(db,Some(1),"Posteingang","inbox",None)?;
        let stamp=Utc::now().format("%Y%m%dT%H%M%SZ");
        let raw=format!("From: host@example.test\r\nTo: guest@example.test\r\nMessage-ID: <{}@example.test>\r\nSubject: Termin\r\nMIME-Version: 1.0\r\nContent-Type: text/calendar; charset=utf-8\r\n\r\nBEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:{method}\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nSEQUENCE:{seq}\r\nDTSTAMP:{stamp}\r\nSUMMARY:Planung\r\nORGANIZER:mailto:host@example.test\r\nATTENDEE;RSVP=TRUE:mailto:guest@example.test\r\n{times}\r\n{extra}END:VEVENT\r\nEND:VCALENDAR\r\n",uuid::Uuid::new_v4());
        let mid=mime::store_raw(store,db,raw.as_bytes(),folder,Some(1),None,None)?;
        db.execute("INSERT OR REPLACE INTO mail_screening(message,flags,complete,inbound) VALUES(?,0,-2,1)",[mid])?;
        db.execute("INSERT OR REPLACE INTO provider_auth_results(message,outcome,host) VALUES(?,'pass','mx.google.com')",[mid])?;
        Ok((mid,n(&store::message(db,mid)?["attachments"][0],"id")))
    }

    fn reply(store:&Store,attachment:i64,status:&str)->Result<i64> {
        let form=json!({"account_id":1,"token":uuid::Uuid::new_v4().to_string(),"due":Utc::now().timestamp(),
            "to":"host@example.test","subject":"Termin","text":"Antwort",
            "calendar":{"method":"REPLY","status":status,"attachment":attachment}});
        Ok(n(&outbox::enqueue(store,&form)?,"id"))
    }
    fn accept(db:&Connection,id:i64)->Result<()> {
        assert_eq!(outbox::claim(db,Utc::now().timestamp()+120)?,Some(id));
        outbox::accepted(db,id,1)
    }
    fn kind(db:&Connection,source:i64)->Result<String> {
        Ok(db.query_row("SELECT f.kind FROM messages m JOIN folders f ON m.folder_id=f.id WHERE m.id=?",
            [source], |r|r.get(0))?)
    }

    #[test]
    fn answer_actions_only_after_positive_delivery_and_reversible() -> Result<()> {
        let (_dir,store,mut db)=fixture()?;
        let (source,attachment)=invite(&store,&db,"preserved",0,"")?;
        setting(&mut db,KEEP,&json!(true))?;
        setting(&mut db,ARCHIVE,&json!(true))?;
        let id=reply(&store,attachment,"DECLINED")?;
        assert_eq!(kind(&db,source)?,"inbox");
        assert!(organizer::list(&db,"events")?.is_empty());
        outbox::change(&db,id,"cancel",0)?;
        assert_eq!(kind(&db,source)?,"inbox");
        let id=reply(&store,attachment,"DECLINED")?;
        db.execute("UPDATE scheduled_mail SET state='uncertain' WHERE message_id=?",[id])?;
        assert_eq!(kind(&db,source)?,"inbox");
        assert!(organizer::list(&db,"events")?.is_empty());
        outbox::change(&db,id,"schedule",Utc::now().timestamp())?;
        accept(&db,id)?;
        assert_eq!(kind(&db,source)?,"archive");
        let rows=organizer::list(&db,"events")?;
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0]["show_as"],"free");
        assert_eq!(rows[0]["invitation_declined"],1);
        let id=reply(&store,attachment,"ACCEPTED")?;
        accept(&db,id)?;
        let rows=organizer::list(&db,"events")?;
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0]["invitation_declined"],0);
        assert_eq!(rows[0]["show_as"],"");
        Ok(())
    }

    #[test]
    fn automation_needs_explicit_consent_verified_sender_and_confirmed_clash() -> Result<()> {
        let (_dir,store,mut db)=fixture()?;
        invite(&store,&db,"old",0,"")?;
        assert_eq!(scan(&store,&db)?,0);
        setting(&mut db,AUTO,&json!(true))?;
        let (mid,_)=invite(&store,&db,"current",0,"")?;
        let eid=organizer::save(&db,"events",&json!({"title":"Privat","start":"2090-07-04T14:00:00Z","end":"2090-07-04T15:00:00Z"}))?;
        assert!(eligible(&store,&db,mid,0)?.is_none());
        db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(1,'domain','example.test')",[])?;
        assert!(eligible(&store,&db,mid,0)?.is_some());
        db.execute("UPDATE provider_auth_results SET outcome='fail' WHERE message=?",[mid])?;
        assert!(eligible(&store,&db,mid,0)?.is_none());
        db.execute("UPDATE provider_auth_results SET outcome='pass' WHERE message=?",[mid])?;
        db.execute("UPDATE mail_screening SET engine='spam' WHERE message=?",[mid])?;
        assert!(eligible(&store,&db,mid,0)?.is_none());
        db.execute("UPDATE mail_screening SET engine='' WHERE message=?",[mid])?;
        invite(&store,&db,"series",0,"RRULE:FREQ=WEEKLY\r\n")?;
        invite(&store,&db,"amended",1,"")?;
        invite(&store,&db,"duplicate",0,"")?;
        invite(&store,&db,"duplicate",0,"")?;
        assert_eq!(scan(&store,&db)?,1);
        assert_eq!(scan(&store,&db)?,0);
        let id:i64=db.query_row("SELECT message FROM invite_pending WHERE source=?",[mid],|r|r.get(0))?;
        before_send(&store,&db,id)?;
        let raw=String::from_utf8_lossy(&mime::bytes(&store,&store::message(&db,id)?)?).into_owned();
        assert!(raw.contains("Auto-Submitted: auto-replied") && !raw.contains("Privat"));
        db.execute("UPDATE events SET show_as='free' WHERE id=?",[eid])?;
        assert!(before_send(&store,&db,id).is_err());
        db.execute("UPDATE events SET show_as='busy' WHERE id=?",[eid])?;
        before_send(&store,&db,id)?;
        invite(&store,&db,"current",1,"")?;
        assert!(before_send(&store,&db,id).is_err());
        outbox::change(&db,id,"cancel",0)?;
        assert_eq!(scan(&store,&db)?,0);
        assert_eq!(kind(&db,mid)?,"inbox");
        Ok(())
    }

    #[test]
    fn follow_no_rsvp_update_cancel_stop_and_manual_reply()->Result<()>{
        let (_dir,store,db)=fixture()?;
        let (_,file)=invite(&store,&db,"watch",0,"")?;
        assert_eq!(follow(&store,&db,&json!({"id":file,"enabled":true}))?["following"],true);
        assert_eq!(organizer::list(&db,"events")?[0]["show_as"],"free");
        assert_eq!(invitations::preview(&store,&db,file)?["policy"]["following"],true);
        let (update,_)=invite_as(&store,&db,"watch",1,"","REQUEST","DTSTART:20900704T160000Z\r\nDTEND:20900704T170000Z")?;
        assert_eq!(scan(&store,&db)?,1);
        assert_eq!(scan(&store,&db)?,0);
        let items=organizer::list(&db,"events")?;
        assert_eq!(items.len(),1);
        assert!(s(&items[0],"start").contains("16:00"));
        assert_eq!(items[0]["show_as"],"free");
        assert_eq!(items[0]["invitation_following"],1);
        assert_eq!(kind(&db,update)?,"inbox");
        let (bad,_)=invite_as(&store,&db,"watch",2,"","CANCEL","DTSTART:20900704T160000Z")?;
        db.execute("UPDATE provider_auth_results SET outcome='fail' WHERE message=?",[bad])?;
        assert_eq!(scan(&store,&db)?,0);
        assert_eq!(organizer::list(&db,"events")?[0]["invitation_following"],1);
        invite_as(&store,&db,"watch",3,"","CANCEL","DTSTART:20900704T160000Z")?;
        assert_eq!(scan(&store,&db)?,1);
        assert!(on(&meetings::binding(&db,1,"host@example.test","watch","")?.unwrap()["cancelled"]));
        assert_eq!(db.query_row("SELECT count(*) FROM followed_invites",[],|r|r.get::<_,usize>(0))?,0);
        assert_eq!(db.query_row("SELECT count(*) FROM invite_pending",[],|r|r.get::<_,usize>(0))?,0);
        assert_eq!(db.query_row("SELECT count(*) FROM invite_answers",[],|r|r.get::<_,usize>(0))?,0);
        let (_,other)=invite(&store,&db,"stop",0,"")?;
        for enabled in [true,false,true] {
            follow(&store,&db,&json!({"id":other,"enabled":enabled}))?;
            assert_eq!(invitations::preview(&store,&db,other)?["policy"]["following"],enabled);
        }
        let id=reply(&store,other,"ACCEPTED")?;
        assert_eq!(invitations::preview(&store,&db,other)?["policy"]["following"],true);
        accept(&db,id)?;
        assert_eq!(invitations::preview(&store,&db,other)?["policy"]["following"],false);
        assert!(follow(&store,&db,&json!({"id":other,"enabled":true})).is_err());
        Ok(())
    }
    #[test]
    fn auto_decline_matches_zone_and_explains_manual_cases()->Result<()>{
        let (_dir,store,mut db)=fixture()?;
        let (_,old)=invite(&store,&db,"before",0,"")?;
        setting(&mut db,AUTO,&json!(true))?;
        assert!(s(&invitations::preview(&store,&db,old)?["policy"],"reason").contains("Aktivierung"));
        db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(1,'domain','example.test')",[])?;
        organizer::save(&db,"events",&json!({"title":"Privat","start":"2090-07-04T14:00:00Z","end":"2090-07-04T15:00:00Z"}))?;
        let (_,good)=invite_as(&store,&db,"zoned",0,"","REQUEST","DTSTART;TZID=Europe/Berlin:20900704T160000\r\nDTEND;TZID=Europe/Berlin:20900704T170000")?;
        let (_,bad)=invite_as(&store,&db,"unknown",0,"","REQUEST","DTSTART;TZID=Unclear:20900704T160000\r\nDTEND;TZID=Unclear:20900704T170000")?;
        assert_eq!(scan(&store,&db)?,1);
        assert!(s(&invitations::preview(&store,&db,bad)?["policy"],"reason").contains("Zeitzone"));
        assert!(s(&invitations::preview(&store,&db,good)?["policy"],"reason").contains("Postausgang"));
        Ok(())
    }
    #[test]
    fn conflict_preferences_preserve_guardrails_and_recheck_queue()->Result<()>{
        let (_dir,store,mut db)=fixture()?;
        let eid=organizer::save(&db,"events",&json!({"title":"Privat","start":"2090-07-04T15:15:00Z","end":"2090-07-04T16:00:00Z"}))?;
        db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(1,'domain','example.test')",[])?;
        let rule=|before:u16,after:u16,absence_only:bool,except:Vec<&str>|json!({"rules":{"before":before,"after":after,"absence_only":absence_only,"except":except}});
        for bad in [rule(241,0,false,vec![]),rule(0,0,false,vec!["*@domain.com"]),rule(0,0,false,vec!["@com"])]{
            assert!(rules_command(&mut db,"saveInviteRules",&bad).is_err());
        }
        rules_command(&mut db,"saveInviteRules",&rule(15,0,false,vec![]))?;
        assert!(!enabled(&db,AUTO)?);
        setting(&mut db,AUTO,&json!(true))?;
        let (first,_)=invite(&store,&db,"edge",0,"")?;
        assert!(eligible(&store,&db,first,0)?.is_none());
        rules_command(&mut db,"saveInviteRules",&rule(16,0,true,vec![]))?;
        let (second,_)=invite(&store,&db,"only-absence",0,"")?;
        assert!(eligible(&store,&db,second,0)?.is_none());
        db.execute("UPDATE events SET show_as='oof' WHERE id=?",[eid])?;
        assert!(eligible(&store,&db,second,0)?.is_some());
        assert!(eligible(&store,&db,first,0)?.is_none());
        for excluded in ["@example.test","HOST@example.test"]{
            rules_command(&mut db,"saveInviteRules",&rule(16,0,false,vec![excluded]))?;
            let (id,_)=invite(&store,&db,&format!("except-{excluded}"),0,"")?;
            assert!(eligible(&store,&db,id,0)?.is_none());
        }
        db.execute("UPDATE events SET start='2090-07-04T12:15:00Z',end='2090-07-04T13:59:00Z',show_as='busy' WHERE id=?",[eid])?;
        rules_command(&mut db,"saveInviteRules",&rule(0,2,false,vec!["@other.test"]))?;
        let (latest,_)=invite(&store,&db,"after",0,"")?;
        assert!(eligible(&store,&db,latest,0)?.is_some());
        assert_eq!(scan(&store,&db)?,1);
        let pending=db.query_row("SELECT message FROM invite_pending WHERE source=?",[latest],|r|r.get(0))?;
        before_send(&store,&db,pending)?;
        rules_command(&mut db,"saveInviteRules",&rule(0,2,false,vec!["@example.test"]))?;
        assert!(before_send(&store,&db,pending).is_err());
        Ok(())
    }

    fn clash(db:&Connection,time:&str,rules:&conflict_rules::Rules)->Result<bool>{
        let t=instant(time).unwrap();
        collision(db,t,t+60,rules)
    }
    fn recurring(db:&Connection)->Result<i64>{
        let id=organizer::save(db,"events",&json!({"title":"Kurs","start":"2090-06-27T14:00:00Z",
            "end":"2090-06-27T15:00:00Z","recurrence":"FREQ=WEEKLY;BYDAY=TU;COUNT=3","show_as":"busy"}))?;
        db.execute("UPDATE events SET uid='class@test.invalid' WHERE id=?",[id])?;
        Ok(id)
    }
    fn edit_slot(db:&Connection,extra:&str)->Result<i64>{
        let id=organizer::save(db,"events",&json!({"title":"Ersatz","start":"2090-06-29T11:00:00Z",
            "end":"2090-06-29T12:00:00Z","show_as":"busy"}))?;
        let raw=format!("BEGIN:VEVENT\r\nUID:class@test.invalid\r\nRECURRENCE-ID:20900704T140000Z\r\nDTSTART:20900629T110000Z\r\nDTEND:20900629T120000Z\r\n{extra}END:VEVENT\r\n");
        db.execute("UPDATE events SET uid='class@test.invalid',ical_raw=? WHERE id=?",params![raw,id])?;
        Ok(id)
    }

    #[test]
    fn local_series_moves_cancel_exclude_and_preserve_counts()->Result<()>{
        let (_dir,_store,db)=fixture()?;
        let master=recurring(&db)?;
        let mut rules=conflict_rules::Rules::default();
        let original="2090-07-04T14:15:00Z";
        let moved="2090-06-29T11:15:00Z";
        assert!(clash(&db,original,&rules)?);
        assert!(!clash(&db,"2090-07-04T15:00:00Z",&rules)?);
        rules.after=1;
        assert!(clash(&db,"2090-07-04T15:00:00Z",&rules)?);
        assert!(!clash(&db,"2090-07-04T15:01:00Z",&rules)?);
        let child=edit_slot(&db,"")?;
        assert!(!clash(&db,original,&rules)?);
        assert!(clash(&db,moved,&rules)?);
        db.execute("UPDATE events SET show_as='free' WHERE id=?",[child])?;
        assert!(!clash(&db,moved,&rules)?);
        assert!(!clash(&db,original,&rules)?);
        db.execute("UPDATE events SET series_origin=77 WHERE id=?",[child])?;
        assert!(clash(&db,original,&rules)?);
        db.execute("DELETE FROM events WHERE id=?",[child])?;
        let child=edit_slot(&db,"STATUS:CANCELLED\r\n")?;
        assert!(!clash(&db,moved,&rules)?);
        assert!(!clash(&db,original,&rules)?);
        db.execute("DELETE FROM events WHERE id=?",[child])?;
        let raw="BEGIN:VEVENT\r\nUID:class@test.invalid\r\nDTSTART:20900627T140000Z\r\nRRULE:FREQ=WEEKLY;BYDAY=TU;COUNT=3\r\nEXDATE:20900704T140000Z,20900627T140000Z\r\nRDATE:20900712T140000Z\r\nEND:VEVENT";
        db.execute("UPDATE events SET ical_raw=? WHERE id=?",params![raw,master])?;
        assert!(!clash(&db,original,&rules)?);
        assert!(!clash(&db,"2090-06-27T14:15:00Z",&rules)?);
        assert!(clash(&db,"2090-07-11T14:10:00Z",&rules)?);
        assert!(clash(&db,"2090-07-12T14:10:00Z",&rules)?);
        assert!(!clash(&db,"2090-07-18T14:15:00Z",&rules)?);
        Ok(())
    }

    #[test]
    fn local_daily_monthly_yearly_limits_and_unknown_patterns()->Result<()>{
        let (_dir,_store,db)=fixture()?;
        let id=recurring(&db)?;
        let rules=conflict_rules::Rules::default();
        let check=|rule:&str,date:&str,expected:bool|->Result<()>{
            db.execute("UPDATE events SET recurrence=? WHERE id=?",params![rule,id])?;
            assert_eq!(clash(&db,&format!("{date}T14:01:00Z"),&rules)?,expected,"{rule}, {date}");
            Ok(())
        };
        check("FREQ=DAILY;INTERVAL=2","2090-06-29",true)?;
        check("FREQ=DAILY;INTERVAL=2","2090-06-30",false)?;
        check("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR","2090-07-03",true)?;
        check("FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR","2090-07-02",false)?;
        check("FREQ=WEEKLY;UNTIL=20900704T140000Z","2090-07-04",true)?;
        check("FREQ=WEEKLY;UNTIL=20900704T135959Z","2090-07-04",false)?;
        check("FREQ=MONTHLY;BYDAY=-1TU","2090-07-25",true)?;
        check("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=-1","2090-07-18",false)?;
        check("FREQ=MONTHLY;BYDAY=TU;BYSETPOS=-1","2090-07-25",true)?;
        check("FREQ=YEARLY;BYMONTH=6;BYMONTHDAY=27","2091-06-27",true)?;
        for rule in ["FREQ=WEEKLY;COUNT=0","FREQ=DAILY;BYHOUR=10","FREQ=DAILY;INTERVAL=0","FREQ=DAILY;FREQ=DAILY"]{
            check(rule,"2090-07-04",false)?;
        }
        Ok(())
    }

    #[test]
    fn whole_day_requires_explicit_booking_and_uses_exclusive_end()->Result<()>{
        let (_dir,_store,db)=fixture()?;
        let mut rules=conflict_rules::Rules::default();
        let id=organizer::save(&db,"events",&json!({"title":"Urlaub","start":"2090-07-03","end":"2090-07-05",
            "all_day":true,"recurrence":"FREQ=WEEKLY;COUNT=2"}))?;
        let today="2090-07-04T23:59";
        for (status,expected) in [("",false),("free",false),("workingElsewhere",false),("tentative",false),("busy",true)]{
            db.execute("UPDATE events SET show_as=? WHERE id=?",params![status,id])?;
            assert_eq!(clash(&db,today,&rules)?,expected);
        }
        assert!(!clash(&db,"2090-07-05T00:00",&rules)?);
        rules.absence_only=true;
        assert!(!clash(&db,today,&rules)?);
        db.execute("UPDATE events SET show_as='oof' WHERE id=?",[id])?;
        assert!(clash(&db,today,&rules)?);
        assert!(clash(&db,"2090-07-11T03:00",&rules)?);
        let raw="BEGIN:VEVENT\r\nUID:leave@test\r\nDTSTART;VALUE=DATE:20900703\r\nX-MICROSOFT-CDO-BUSYSTATUS:OOF\r\nEXDATE;VALUE=DATE:20900710\r\nEND:VEVENT";
        db.execute("UPDATE events SET show_as='',ical_raw=? WHERE id=?",params![raw,id])?;
        assert!(clash(&db,today,&rules)?);
        assert!(!clash(&db,"2090-07-11T03:00",&rules)?);
        db.execute("UPDATE events SET show_as='free' WHERE id=?",[id])?;
        assert!(!clash(&db,today,&rules)?);
        Ok(())
    }

    #[test]
    fn local_zoned_series_tracks_dst_and_zoned_exceptions()->Result<()>{
        let (_dir,_store,db)=fixture()?;
        let rules=conflict_rules::Rules::default();
        let id=organizer::save(&db,"events",&json!({"title":"Kurs","start":"2026-03-23T11:00:00",
            "end":"2026-03-23T12:00:00","recurrence":"FREQ=WEEKLY;COUNT=3"}))?;
        let raw="BEGIN:VEVENT\r\nUID:test@host\r\nDTSTART;TZID=Europe/Berlin:20260323T110000\r\nDTEND;TZID=Europe/Berlin:20260323T120000\r\nRRULE:FREQ=WEEKLY;COUNT=3\r\nEXDATE;TZID=Europe/Berlin:20260406T110000\r\nEND:VEVENT";
        db.execute("UPDATE events SET ical_raw=? WHERE id=?",params![raw,id])?;
        assert!(clash(&db,"2026-03-23T10:15:00Z",&rules)?);
        assert!(clash(&db,"2026-03-30T09:15:00Z",&rules)?);
        assert!(!clash(&db,"2026-03-30T10:15:00Z",&rules)?);
        assert!(!clash(&db,"2026-04-06T09:15:00Z",&rules)?);
        Ok(())
    }

    #[test]
    fn change_after_claim_discards_only_generated_reply_and_keeps_source()->Result<()>{
        let (_dir,store,mut db)=fixture()?;
        setting(&mut db,AUTO,&json!(true))?;
        setting(&mut db,ARCHIVE,&json!(true))?;
        db.execute("INSERT INTO mail_trusted_sources(owner,kind,source) VALUES(1,'domain','example.test')",[])?;
        let master=recurring(&db)?;
        let (source,attachment)=invite(&store,&db,"fresh",0,"")?;
        invite(&store,&db,"incoming-series",0,"RRULE:FREQ=DAILY\r\n")?;
        assert_eq!(scan(&store,&db)?,1);
        let id=outbox::claim(&db,Utc::now().timestamp()+120)?.unwrap();
        assert!(is_automatic(&db,id)?);
        assert!(permit_dispatch(&store,&db,id)?);
        // Calendar changed in another window while credentials were acquired.
        let other=store.db()?;
        let child=edit_slot(&other,"")?;
        assert!(!permit_dispatch(&store,&db,id)?);
        assert_eq!(kind(&db,source)?,"inbox");
        let empty:bool=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM messages WHERE id=?)
            AND NOT EXISTS(SELECT 1 FROM invite_pending) AND NOT EXISTS(SELECT 1 FROM scheduled_mail)
            AND NOT EXISTS(SELECT 1 FROM invite_answers)",[id],|r|r.get(0))?;
        assert!(empty);
        assert!(s(&invitations::preview(&store,&db,attachment)?["policy"],"reason").contains("Kein sicherer Konflikt"));
        db.execute("DELETE FROM events WHERE id=?",[child])?;
        assert_eq!(scan(&store,&db)?,0);
        let (next,_)=invite(&store,&db,"fresh-two",0,"")?;
        assert_eq!(scan(&store,&db)?,1);
        db.execute("UPDATE events SET show_as='free' WHERE id=?",[master])?;
        db.execute("UPDATE scheduled_mail SET due=unixepoch()",[])?;
        let result=outbox::dispatch_with_credentials(&store,|_|panic!("credentials must not be accessed"))?;
        assert_eq!(result["discarded"],true);
        assert_eq!(kind(&db,next)?,"inbox");
        assert_eq!(scan(&store,&db)?,0);
        let manual=reply(&store,attachment,"DECLINED")?;
        assert!(!is_automatic(&db,manual)?);
        before_send(&store,&db,manual)?;
        outbox::change(&db,manual,"cancel",0)?;
        Ok(())
    }
}
