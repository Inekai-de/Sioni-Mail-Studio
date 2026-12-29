//! Atomic edits to local iCalendar families. A slot is identified by its
//! original RECURRENCE-ID, including when its visible DTSTART has moved.
use crate::{organizer, planning, store::{n,s}, transfer};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;

const CHANGED: &str = "Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.";
const LOCAL: &str = "Einzelne Vorkommen lassen sich nur in lokalen Terminserien ohne Einladungen bearbeiten.";
const INVALID: &str = "Bitte die Daten der Terminserie prüfen.";

fn slot(row: &Value) -> String {
    transfer::unfolded(s(row,"ical_raw")).into_iter().find_map(|line|{
        let (key,value)=line.split_once(':')?;
        key.split(';').next()?.eq_ignore_ascii_case("RECURRENCE-ID").then(||value.to_owned())
    }).unwrap_or_default()
}

fn family(db:&Connection, id:i64) -> Result<Vec<Value>> {
    let events=organizer::list(db,"events")?;
    let master=events.iter().find(|r| n(r,"id")==id).context(CHANGED)?;
    ensure!(!s(master,"recurrence").is_empty() && slot(master).is_empty(), INVALID);
    let origin=|r:&Value| r["series_origin"].as_i64().unwrap_or(n(r,"local_calendar"));
    let mut group=Vec::new();
    for row in &events {
        if n(row,"id")!=id && (s(master,"uid").is_empty() || row["uid"]!=master["uid"]
            || row["local_calendar"]!=master["local_calendar"] || origin(row)!=origin(master)
            || row["dav_source"]!=master["dav_source"]
            || row["invitation_account"]!=master["invitation_account"]
            || row["invitation_organizer"]!=master["invitation_organizer"]) {continue;}
        ensure!(row["dav_source"].is_null() && row["invitation_account"].is_null()
            && !db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_hosts WHERE event=?1)
                OR EXISTS(SELECT 1 FROM meeting_queue WHERE event=?1)
                OR EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=?1)",
                [n(row,"id")],|r|r.get::<_,bool>(0))?,LOCAL);
        ensure!(n(row,"id")==id || !slot(row).is_empty(),INVALID);
        group.push(row.clone());
    }
    Ok(group)
}

fn save(db:&Connection, value:&Value, base:&Value) -> Result<i64> {
    let mut data=value.clone();
    data["local_calendar"]=base["local_calendar"].clone();
    let raw=s(&data,"ical_raw");
    let meta:Value=serde_json::from_str(s(&data,"metadata"))?;
    let rid=slot(&data);
    ensure!(raw.starts_with("BEGIN:VEVENT") && raw.trim_end().ends_with("END:VEVENT")
        && meta.is_object() && s(&meta,"recurrence_id")==rid
        && (rid.is_empty()!=s(&data,"recurrence").is_empty())
        && !s(&data,"recurrence").contains(['\r','\n'])
        && !s(&data,"uid").is_empty() && !s(&data,"uid").contains(['\r','\n']), INVALID);
    let first=planning::event_minutes(&data)?;
    let second=data["second_minutes"].as_i64();
    if let Some(value)=second {
        ensure!((0..=10080).contains(&value) && first!=second,"Bitte zwei verschiedene Erinnerungszeiten wählen.");
    }
    let id=organizer::save(db,"events",&data)?;
    db.execute("UPDATE events SET uid=?,ical_raw=?,metadata=?,series_origin=? WHERE id=?",
        params![s(&data,"uid"),raw,meta.to_string(),base["series_origin"].as_i64(),id])?;
    planning::save_event_reminder(db,id,first)?;
    db.execute("INSERT INTO event_details(event,source_message,second_minutes)
        VALUES(?1,(SELECT id FROM messages WHERE id=?2),?3)
        ON CONFLICT(event) DO UPDATE SET source_message=excluded.source_message,second_minutes=excluded.second_minutes",
        params![id,data["source_message"].as_i64(),second])?;
    Ok(id)
}

pub(crate) fn edit(db:&mut Connection, a:&Value) -> Result<Value> {
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let version=tx.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|row|row.get::<_,i64>(0))?;
    ensure!(version==n(a,"revision"),CHANGED);
    let id=n(a,"id");
    let mut before=family(&tx,id)?;
    let op=s(a,"op");
    if op=="read" {return Ok(json!(before));}
    if op=="removeAll" {
        for row in &mut before {
            crate::calendar_actions::deletion::remove_row(&tx,row)?;
        }
        crate::calendar_actions::history::archive(&tx,id,&before)?;
        tx.commit()?;
        return Ok(json!({"id":id,"before":before,"after":[]}));
    }
    ensure!(matches!(op,"one"|"future"|"remove"|"truncate"),INVALID);
    let master=before.iter().find(|r|n(r,"id")==id).context(CHANGED)?;
    let uid=if s(master,"uid").is_empty(){format!("event-{id}@sioni")}else{s(master,"uid").to_owned()};
    let selected=s(a,"slot");
    ensure!(!selected.is_empty(),INVALID);
    let existing=before.iter().find(|r|slot(r)==selected).map(|r|n(r,"id"));
    let mut changed=HashSet::new();
    let mut result=id;
    let mut ids=before.iter().map(|r|n(r,"id")).collect::<HashSet<_>>();
    let parts=a["parts"].as_array().context(INVALID)?;
    let split=parts.iter().find(|r|n(r,"id")==0 && slot(r).is_empty());
    let future_uid=split.map_or(uid.as_str(),|r|s(r,"uid"));
    if split.is_some() {
        ensure!(op=="future" && future_uid!=uid &&
            !tx.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE uid=?)",[future_uid],|r|r.get::<_,bool>(0))?,INVALID);
    }
    ensure!(parts.iter().filter(|r|n(r,"id")==0).count()<=1,INVALID);
    for part in parts {
        let target=n(part,"id");
        ensure!(target==0 || (ids.contains(&target) && changed.insert(target)),CHANGED);
        let rid=slot(part);
        if target==id {
            ensure!(s(part,"uid")==uid && rid.is_empty(),INVALID);
        } else if op=="one" {
            ensure!(s(part,"uid")==uid && rid==selected && existing.unwrap_or(0)==target,INVALID);
        } else {
            ensure!(op=="future" && s(part,"uid")==future_uid && (target==0)==rid.is_empty(),INVALID);
        }
        let saved=save(&tx,part,master)?;
        ids.insert(saved);
        if op=="one" && !rid.is_empty() || op=="future" && rid.is_empty() {result=saved;}
    }
    ensure!(changed.contains(&id) && (op!="one" || result!=id), INVALID);
    if op!="one" {
        // Compare original recurrence IDs, not rescheduled display dates. This
        // preserves moved instances on the retained side of the series.
        for row in &mut before {
            let old=n(row,"id");
            if old==id {continue;}
            if op=="future" && existing==Some(old){
                // The selected exception starts the new segment. Preserve its
                // identity and reject a stale split that would erase a review.
                if changed.contains(&old) {continue;}
                ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM meeting_review WHERE event=?1)
                    OR EXISTS(SELECT 1 FROM meeting_minutes WHERE event=?1)
                    OR EXISTS(SELECT 1 FROM meeting_actions WHERE event=?1)",[old],|r|r.get::<_,bool>(0))?,CHANGED);
            }
            if existing==Some(old) || (op=="truncate" && slot(row).as_str()>=selected) {
                ensure!(!changed.contains(&old), INVALID);
                crate::calendar_actions::deletion::remove_row(&tx,row)?;
                ids.remove(&old);
            }
        }
    }
    let after=organizer::list(&tx,"events")?.into_iter().filter(|row|ids.contains(&n(row,"id"))).collect::<Vec<_>>();
    let mut unique=HashSet::new();
    for row in &after {
        ensure!(unique.insert((s(row,"uid"),slot(row))),INVALID);
    }
    tx.commit()?;
    Ok(json!({"id":result,"before":before,"after":after}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Store;

    fn revision(db:&Connection) -> Result<i64> {
        Ok(db.query_row("SELECT version FROM calendar_revision",[],|r|r.get(0))?)
    }

    #[test]
    fn exception_is_local_atomic_and_preserves_reminders() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=Store::open(home.path())?;
        let mut db=store.db()?;
        let id=organizer::save(&db,"events",&json!({"title":"Kurs","start":"2027-01-02","end":"2027-01-03",
            "recurrence":"FREQ=WEEKLY;COUNT=4","all_day":true,"priority":3,"category":"Sport"}))?;
        let rev=revision(&db)?;
        let rows=edit(&mut db,&json!({"id":id,"op":"read","revision":rev}))?;
        let uid=format!("event-{id}@sioni");
        let mut head=rows[0].clone();
        head["uid"]=json!(uid);
        head["ical_raw"]=json!(format!("BEGIN:VEVENT\r\nUID:{uid}\r\nDTSTART;VALUE=DATE:20270102\r\nRRULE:FREQ=WEEKLY;COUNT=4\r\nEND:VEVENT"));
        let mut child=head.clone();
        child["id"]=json!(0);
        child["title"]=json!("Ersatz");
        child["start"]=json!("2027-01-10");
        child["end"]=json!("2027-01-11");
        child["recurrence"]=json!("");
        child["metadata"]=json!(r#"{"recurrence_id":"20270109"}"#);
        child["ical_raw"]=json!(format!("BEGIN:VEVENT\r\nUID:{uid}\r\nRECURRENCE-ID;VALUE=DATE:20270109\r\nDTSTART;VALUE=DATE:20270110\r\nEND:VEVENT"));
        child["reminder_minutes"]=json!(10);
        child["second_minutes"]=json!(30);
        let mut args=json!({"id":id,"op":"one","revision":rev,"slot":"20270109","parts":[head,child]});
        args["parts"][1]["second_minutes"]=json!(10);
        assert!(edit(&mut db,&args).is_err());
        assert_eq!(revision(&db)?,rev);
        args["parts"][1]["second_minutes"]=json!(30);
        let outcome=edit(&mut db,&args)?;
        assert_eq!(outcome["before"].as_array().unwrap().len(),1);
        assert_eq!(outcome["after"].as_array().unwrap().len(),2);
        let item=&outcome["after"][1];
        assert_eq!(item["category"],"Sport");
        assert_eq!(item["priority"],3);
        assert_eq!(item["reminder_minutes"],10);
        assert_eq!(item["second_minutes"],30);
        assert!(edit(&mut db,&args).is_err());
        db.execute("INSERT INTO meeting_inbox(account,organizer,uid,slot,event,sequence,stamp)
            VALUES(1,'external@example.test','invite','',?,1,'')",[id])?;
        args["revision"]=json!(revision(&db)?);
        args["op"]=json!("read");
        assert!(edit(&mut db,&args).is_err());
        Ok(())
    }
}
