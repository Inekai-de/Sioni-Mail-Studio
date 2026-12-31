// Local time-grid changes are committed as one unit. Each undo verifies the exact
// records the user saw, including reminder settings and calendar membership.
use crate::{calendar_books, calendar_moves, organizer, planning, store::{self, n, s, sql}};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, params_from_iter, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

#[path="calendar_delete.rs"]
pub(crate) mod deletion;
#[path="event_history.rs"]
pub(crate) mod history;

const CHANGED: &str = "Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.";
const LOCAL: &str = "Bitte einen lokalen Kalender wählen.";
const FIELDS: &[&str] = &["id","title","start","end","location","description","priority",
    "color","category","show_as","in_person","calendar_private","meeting_type","travel_before","privacy133","followup_minutes","travel_after","preparation","all_day","uid","local_calendar","series_origin","ical_raw","recurrence","source_key","metadata"];
fn idmap(v:&Value) -> Result<BTreeMap<i64, &Value>> {
    let mut m=BTreeMap::new();
    for r in v.as_array().context(CHANGED)? {
        let id=n(r,"id");
        ensure!(id>0 && m.insert(id,r).is_none() && n(r,"dav_source")==0,CHANGED);
    }
    Ok(m)
}
fn get(db:&Connection,id:i64) -> Result<Option<Value>> {
    let mut rows=store::rows(db,"SELECT e.*,p.minutes AS reminder_minutes,d.source_message,d.second_minutes,
        (SELECT item FROM dav_links WHERE kind='events' AND item=e.id LIMIT 1) AS external_id
        FROM events e LEFT JOIN event_reminder_preferences p ON p.event=e.id
        LEFT JOIN event_details d ON d.event=e.id WHERE e.id=?",[id])?;
    ensure!(rows.first().is_none_or(|v|v["external_id"].is_null()), LOCAL);
    Ok(rows.pop())
}
fn check_time(v:&Value) -> Result<()> {
    let start=s(v,"start");let end=s(v,"end");
    let valid=|text:&str| {
        if n(v,"all_day")==1 {chrono::NaiveDate::parse_from_str(text,"%Y-%m-%d").is_ok()}
        else {let stamp=text.trim_end_matches('Z');
            ["%Y-%m-%dT%H:%M","%Y-%m-%dT%H:%M:%S%.f"].iter().any(|f|chrono::NaiveDateTime::parse_from_str(stamp,f).is_ok())}
    };
    ensure!(valid(start) && (end.is_empty() || (valid(end) && end>=start)), "Titel, Beginn und Ende prüfen.");
    Ok(())
}
fn detail(db:&Connection,id:i64,data:&Value) -> Result<()> {
    let minutes=planning::event_minutes(data)?;
    let extra=data["second_minutes"].as_i64();
    ensure!(extra.is_none() || (minutes!=extra && matches!(extra,Some(0..=10080))),CHANGED);
    planning::save_event_reminder(db,id,minutes)?;
    if extra.is_none() && data["source_message"].is_null() {
        db.execute("DELETE FROM event_details WHERE event=?",[id])?;
    } else {
        db.execute("INSERT INTO event_details(event,source_message,second_minutes) VALUES(?,?,?)
            ON CONFLICT(event) DO UPDATE SET source_message=excluded.source_message,second_minutes=excluded.second_minutes",
            params![id,data["source_message"].as_i64(),extra])?;
    }
    Ok(())
}
fn verify_target(db:&Connection,r:&Value,expected:&Value)->Result<()> {
    calendar_books::validate_assignment(db,r)?;
    let target=r["local_calendar"].as_i64();
    calendar_moves::check_audience(db,target,expected)?;
    Ok(())
}
#[path="follow221.rs"] mod follow221;
fn editable29(db:&Connection,row:&Value)->Result<()> {
    let id=n(row,"id");
    let guests=crate::meetings::details(db,id)?;
    ensure!(guests["host"].is_null() && guests["pending"]!=true &&
      ["members","drafts221"].iter().all(|k|guests[*k].as_array().is_some_and(Vec::is_empty)) &&
      !db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=?)",[id],|r|r.get::<_,bool>(0))? &&
      !s(row,"ical_raw").lines().any(|l|["ATTENDEE","ORGANIZER","RRULE","RDATE","RECURRENCE-ID"].iter().any(|k|l.to_ascii_uppercase().starts_with(*k))) &&
      s(row,"recurrence").is_empty() && row["series_origin"].is_null() && s(row,"source_key").is_empty(),
      "Nur eigene lokale Einzeltermine ohne Teilnehmer gemeinsam ändern.");
    Ok(())
}
fn batch(db:&Connection,a:&Value)->Result<Value>{
    if a.get("dates221").is_some(){return follow221::create(db,a);}
    let changes=a["changes"].as_array().context(CHANGED)?;
    ensure!(!changes.is_empty(),CHANGED);
    let version:i64=db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get(0))?;
    ensure!(version==n(a,"revision"),CHANGED);
    let mut ids=BTreeSet::new();
    let mut before=vec![]; let mut after=vec![];
    for change in changes {
        let id=n(change,"id");
        ensure!(ids.insert(id),CHANGED);
        let old=get(db,id)?.context(CHANGED)?;
        ensure!(s(&old,"recurrence").is_empty() &&
            !s(&old,"ical_raw").lines().any(|l|["RRULE","RDATE","RECURRENCE-ID"].iter().any(|k|l.starts_with(k))),
            "Bitte diesen Serientermin einzeln bearbeiten.");
        let copy=change["copy"]==true;
        let mut row=old.clone();
        for k in ["start","end","local_calendar","color","category","priority"] {
            if let Some(v)=change.get(k) {row[k]=v.clone();}
        }
        if change["clock29"]==true {
            editable29(db,&old)?;
            ensure!(!copy && s(&row,"end")>s(&row,"start"),CHANGED);
            row["all_day"]=json!(0);
        }
        check_time(&row)?;
        verify_target(db,&row,&change["audience"])?;
        if copy {
            row["id"]=Value::Null;
            // Do not copy invitation identity, original e-mail or the other
            // participants' iCalendar data into an independent appointment.
            row["source_message"]=Value::Null;
            row["description"]=crate::meeting_extras::for_duplicate(s(&old,"description")).into();
            row["calendar_private"]=json!(organizer::is_private(&old));
            row["meeting_type"]=json!(organizer::meeting_type(&old));
        }else{before.push(old.clone());}
        let saved=organizer::save(db,"events",&row)?;
        if copy {
            detail(db,saved,&row)?;
            db.execute("UPDATE events SET uid=? WHERE id=?",params![uuid::Uuid::new_v4().to_string(),saved])?;
        } else if old["local_calendar"]!=row["local_calendar"] {
            db.execute("UPDATE events SET series_origin=coalesce(series_origin,?,0) WHERE id=?",params![old["local_calendar"].as_i64(),id])?;
        }
        if !copy {history::changed(db,Some(old),&row)?;}
        after.push(get(db,saved)?.context(CHANGED)?);
    }
    Ok(json!({"before":before,"after":after}))
}
fn undo(db:&Connection,a:&Value)->Result<Value>{
    let prev=idmap(&a["before"])?;let next=idmap(&a["after"])?;
    let all:BTreeSet<_>=prev.keys().chain(next.keys()).copied().collect();
    ensure!(!all.is_empty(),CHANGED);
    let fields=FIELDS.join(",");
    let updates=FIELDS[1..].iter().map(|k|format!("{k}=excluded.{k}")).collect::<Vec<_>>().join(",");
    let insert=format!("INSERT INTO events({fields}) VALUES({}) ON CONFLICT(id) DO UPDATE SET {updates}",vec!["?";FIELDS.len()].join(","));
    for id in all {
        let current=get(db,id)?;
        if let Some(expected)=next.get(&id) {
            let actual=current.as_ref().context(CHANGED)?;
            for k in FIELDS.iter().copied().chain(["reminder_minutes","source_message","second_minutes"]) {
                ensure!(actual[k]==expected[k],CHANGED);
            }
        } else {ensure!(current.is_none(),CHANGED);}
        if let Some(old)=prev.get(&id) {
            let key=old["local_calendar"].as_i64().map(|id|format!("local:{id}")).unwrap_or("main".to_owned());
            verify_target(db,old,&a["audiences"][key])?;
            ensure!(!s(old,"title").trim().is_empty() && !s(old,"start").is_empty(),CHANGED);
            crate::time_buffers::validate(old)?;
            db.execute(&insert,params_from_iter(FIELDS.iter().map(|k|sql(&old[*k]))))?;
            if old["removed"].is_object() {
                ensure!(current.is_none(),CHANGED);
                let mut item:Value=(*old).clone();
                if let Some(message)=item["source_message"].as_i64() {
                    if !db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)",[message],|r|r.get::<_,bool>(0))? {
                        item["source_message"]=Value::Null;
                    }
                }
                detail(db,id,&item)?;
                deletion::restore(db,id,&item)?;
            } else { detail(db,id,old)?; }
        } else {
            ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=?1)
                OR EXISTS(SELECT 1 FROM meeting_hosts WHERE event=?1)
                OR EXISTS(SELECT 1 FROM meeting_queue WHERE event=?1)
                OR EXISTS(SELECT 1 FROM meeting_minutes WHERE event=?1)
                OR EXISTS(SELECT 1 FROM meeting_review WHERE event=?1 AND notes<>'')",
                [id],|r|r.get::<_,bool>(0))?,CHANGED);
            db.execute("DELETE FROM events WHERE id=?",[id])?;
        }
    }
    Ok(json!(true))
}
pub fn command(db:&mut Connection,cmd:&str,a:&Value)->Result<Value>{
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let res=match cmd {
        "eventHistory"=>history::command(&tx,a)?,
        "calendarBatch"=>batch(&tx,a)?,
        "calendarDelete"=>deletion::remove(&tx,a)?,
        "calendarUndo"=>undo(&tx,a)?,
        _=>anyhow::bail!(CHANGED)
    };
    tx.commit()?;
    Ok(res)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn undo_copy_does_not_remove_later_minutes_or_private_notes() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=crate::store::Store::open(home.path())?;
        let mut db=store.db()?;
        let id=organizer::save(&db,"events",&json!({"title":"Probe","start":"2025-01-15T10:00"}))?;
        db.execute("INSERT INTO meeting_minutes(event,content) VALUES(?,'Original')",[id])?;
        for private in [false,true] {
            let revision=db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0))?;
            let history=command(&mut db,"calendarBatch",&json!({"revision":revision,
                "changes":[{"id":id,"copy":true,"audience":[]}]}))?;
            let copy=n(&history["after"][0],"id");
            let load=json!({"id":copy,"op":"load"});
            assert!(crate::meeting_extras::review(&mut db,&load)?["minutes"].is_null());
            let mut save=json!({"id":copy,"op":"save","title":"Probe","start":"2025-01-15T10:00","notes":"","revision":0});
            if private {save["notes"]=json!("Privat");} else {save["minutes"]=json!("Ergebnis");}
            let saved=crate::meeting_extras::review(&mut db,&save)?;
            assert!(command(&mut db,"calendarUndo",&history).is_err());
            assert_eq!(crate::meeting_extras::review(&mut db,&load)?,saved);
        }
        Ok(())
    }

    #[test]
    fn grouped_edits_copy_undo_and_concurrent_changes() -> Result<()> {
        let dir=tempfile::tempdir()?;let store=crate::store::Store::open(dir.path())?;
        let mut db=store.db()?;
        let id=organizer::save(&db,"events",&json!({"title":"Probe","start":"2027-01-28T08:30","end":"2027-01-28T09:30"}))?;
        let rev=|db:&Connection|db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0));
        let shift=json!({"id":id,"start":"2027-01-29T11:30","end":"2027-01-29T12:30","audience":[]});
        let mut args=json!({"revision":rev(&db)?,"changes":[shift,{"id":-5}]});
        assert!(command(&mut db,"calendarBatch",&args).is_err());
        assert_eq!(get(&db,id)?.unwrap()["start"],"2027-01-28T08:30");
        args["changes"]=json!([shift]);
        let mut history=command(&mut db,"calendarBatch",&args)?;
        assert!(command(&mut db,"calendarBatch",&args).is_err());
        history["audiences"]=json!({"main":[]});
        command(&mut db,"calendarUndo",&history)?;
        args["revision"]=rev(&db)?.into();args["changes"][0]["copy"]=true.into();
        let dup=command(&mut db,"calendarBatch",&args)?;
        let second=n(&dup["after"][0],"id");
        assert_ne!(id,second);
        command(&mut db,"calendarUndo",&dup)?;
        assert!(get(&db,second)?.is_none());
        args["revision"]=rev(&db)?.into();args["changes"][0]["copy"]=false.into();
        let mut changed=command(&mut db,"calendarBatch",&args)?;
        changed["audiences"]=json!({"main":[]});
        db.execute("UPDATE events SET title='Geändert' WHERE id=?",[id])?;
        assert!(command(&mut db,"calendarUndo",&changed).is_err());
        Ok(())
    }
}
