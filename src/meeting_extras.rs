//! Conference presets and private post-meeting records. Never serialize the
//! latter into invitations, synchronised descriptions or shared calendars.
use crate::{organizer,store::{s,n,rows}};
use anyhow::{Context,Result,ensure};
use rusqlite::{Connection,params};
use serde_json::{Value,json};
use std::collections::HashSet;
use url::Url;

pub fn validate_rooms(v:&Value)->Result<()> {
    let bad="Bitte einen eindeutigen Namen und einen gültigen HTTPS-Link eintragen.";
    let rooms=v["rooms"].as_array().context(bad)?;
    let mut names=HashSet::new();
    for room in rooms {
        let name=s(room,"name");
        let text=s(room,"url");
        let url=Url::parse(text).ok().context(bad)?;
        ensure!(room.as_object().is_some_and(|o|o.keys().all(|k|matches!(k.as_str(),"url"|"name"|"provider"))) &&
            room.get("provider").is_none_or(|p|matches!(p.as_str(),Some(""|"zoom"|"teams"|"meet"|"jitsi"))) &&
            name==name.trim() &&
            !name.is_empty() && !name.contains('·') && !name.chars().any(char::is_control) &&
            names.insert(name.to_lowercase()) && text.starts_with("https://") &&
            url.has_host() && url.scheme()=="https" && url.username().is_empty() &&
            url.password().is_none() && !text.contains('\\') &&
            !text.chars().any(|c|c.is_control()||c.is_whitespace()),bad);
    }
    let allowed=|d:&Value| d.as_str().is_some_and(|value|value.is_empty()||rooms.iter().any(|r|s(r,"name")==value));
    ensure!(v.as_object().is_some_and(|o|o.keys().all(|k|matches!(k.as_str(),"rooms"|"default"|"by_calendar"|"fresh_jitsi"|"by_people"))) &&
        allowed(&v["default"]),bad);
    if let Some(overrides)=v.get("by_calendar") {
        for (key,name) in overrides.as_object().context(bad)? {
            let valid=key=="main" || key.split_once(':').is_some_and(|(book,id)|matches!(book,"local"|"dav")
                && id.parse::<i64>().is_ok_and(|n|n>0 && n.to_string()==id));
            ensure!(valid&&(allowed(name)||name==true),bad);
        }
    }
    if let Some(fresh)=v.get("fresh_jitsi") {
        ensure!(fresh.is_boolean() && (fresh!=true || s(v,"default").is_empty()),bad);
    }
    if let Some(routes)=v.get("by_people"){
        let error="Bitte gültige interne Domains und Konferenzräume auswählen.";
        let domains=routes["domains"].as_array().context(error)?;
        ensure!(routes.as_object().is_some_and(|o|o.len()==3) && !domains.is_empty() &&
            domains.iter().all(|domain|domain.as_str().is_some_and(|d|d.len()<=253 && d.contains('.') &&
                d.split('.').all(|label|!label.is_empty() && label.len()<=63 && !label.starts_with('-') &&
                    !label.ends_with('-') && label.bytes().all(|b|b.is_ascii_lowercase()||b.is_ascii_digit()||b==b'-')))),error);
        for k in ["internal","external"]{
            let preset=routes.get(k).context(error)?;
            ensure!(preset.is_null() || preset==true || allowed(preset),error);
        }
    }
    Ok(())
}

const JITSI:&str="Online · Jitsi · https://meet.jit.si/Sioni-";
fn generated_room(line:&str)->bool{
    line.strip_prefix(JITSI).is_some_and(|id|id.len()==32 && id.bytes().all(|b|b.is_ascii_hexdigit()))
}
pub(crate) fn for_duplicate(text:&str)->String{
    let mut result=String::new();
    for piece in text.split_inclusive('\n'){
        let line=piece.trim_end_matches(['\r','\n']);
        if generated_room(line){
            result.push_str(JITSI);
            result.push_str(&uuid::Uuid::new_v4().simple().to_string());
            result.push_str(&piece[line.len()..]);
        }else{result.push_str(piece);}
    }
    result
}

// The first invitation is often where participants are first entered. Only
// attach an explicitly accepted preset to an unchanged, unshared local event.
// The saved description feeds both the calendar and the generated ICS.
fn conference(db:&Connection,a:&Value)->Result<Value>{
    use crate::store;
    let id=n(a,"id");
    let row=store::one(db,"SELECT id,title,start,end,uid,location,description,in_person,meeting_type,metadata,
        ical_raw,local_calendar,all_day,
        (NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=e.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=e.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_hosts WHERE event=e.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_queue WHERE event=e.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_deliveries WHERE event=e.id)) AS local_only
        FROM events e WHERE id=?",[id])?;
    let kind=organizer::meeting_type(&row);
    let presence=organizer::in_person(&row);
    let links=[s(&row,"description"),s(&row,"location")].iter().any(|text|{
        let lower=text.to_ascii_lowercase();lower.contains("https://") || lower.contains("http://")
    });
    let writable=store::on(&row["local_only"]) && !links && !presence && kind!="onsite" &&
        !store::on(&row["all_day"]) && s(&row,"ical_raw").is_empty();
    let mut result=json!({"id":id,"title":row["title"],"uid":row["uid"],"start":row["start"],"end":row["end"],
        "meeting_type":kind,"in_person":presence,"description":row["description"],"location":row["location"],
        "local_calendar":row["local_calendar"],"writable":writable});
    if s(a,"op")=="add_room" {
        let stale="Die Besprechung hat sich geändert. Bitte neu öffnen.";
        ensure!(writable && a["before"]==result,stale);
        let line=s(a,"line");
        let prefs=store::setting(db,"online_rooms",json!({}))?;
        let known=prefs["rooms"].as_array().is_some_and(|rooms|rooms.iter()
            .any(|r|line==format!("Online · {} · {}",s(r,"name"),s(r,"url"))));
        let generated=generated_room(line);
        ensure!(generated || (known && validate_rooms(&prefs).is_ok()),stale);
        let mut description=s(&row,"description").to_string();
        if !description.is_empty() && !description.ends_with('\n'){description.push('\n')}
        description.push_str(line);
        ensure!(db.execute("UPDATE events SET description=? WHERE id=?",params![description,id])?==1,stale);
        result["description"]=description.into();result["writable"]=false.into();
    }
    Ok(result)
}

fn linked_tasks(db:&Connection,id:i64)->Result<Vec<Value>>{
    rows(db,"SELECT t.id,t.title,t.done,t.due FROM tasks t JOIN meeting_actions a
        ON t.id=a.task WHERE a.event=? ORDER BY t.done,t.id",[id])
}

fn future_start(value:&str)->bool{
    use chrono::{DateTime,Local,NaiveDate,NaiveDateTime,TimeZone};
    let now=Local::now();
    if let Ok(date)=DateTime::parse_from_rfc3339(value){return date>now;}
    if let Ok(day)=NaiveDate::parse_from_str(value,"%Y-%m-%d"){return day>now.date_naive();}
    NaiveDateTime::parse_from_str(value,"%Y-%m-%dT%H:%M")
        .or_else(|_|NaiveDateTime::parse_from_str(value,"%Y-%m-%dT%H:%M:%S"))
        .ok().and_then(|time|Local.from_local_datetime(&time).single()).is_some_and(|date|date>now)
}

// Called inside the same immediate transaction as the new event or the
// existing-target check. Private notes and minutes never leave the source.
pub(crate) fn attach_followup(tx:&rusqlite::Transaction<'_>,source:&Value,target:i64,expected:&Value)->Result<usize>{
    let stale="Termin oder Aufgabe geändert. Bitte die Auswahl erneut prüfen.";
    let original=n(source,"id");
    ensure!(original>0 && target!=original && source["revision"].as_i64().is_some(),stale);
    let valid:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM events e
        LEFT JOIN meeting_review r ON r.event=e.id WHERE e.id=?1 AND e.start=?2 AND e.title=?3 AND coalesce(r.revision,0)=?4)",
        params![original,s(source,"start"),s(source,"title"),n(source,"revision")],|r|r.get(0))?;
    ensure!(valid,stale);
    let dest=rows(tx,"SELECT e.title,e.start,e.ical_raw,e.recurrence FROM events e
        WHERE e.id=?1 AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=e.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_hosts WHERE event=e.id AND cancelled<>0)
        AND NOT EXISTS(SELECT 1 FROM meeting_inbox WHERE event=e.id AND cancelled<>0)",[target])?
        .pop().context(stale)?;
    ensure!(s(expected,"title")==s(&dest,"title") && s(expected,"start")==s(&dest,"start"),stale);
    ensure!(future_start(s(&dest,"start")) && s(&dest,"recurrence").is_empty() &&
        !crate::transfer::unfolded(s(&dest,"ical_raw")).iter().any(|line|
            matches!(line.split([';',':']).next().unwrap_or("").to_ascii_uppercase().as_str(),"RRULE"|"RDATE"|"RECURRENCE-ID")),
        "Bitte einen künftigen lokalen Einzeltermin wählen.");
    let selected=source["tasks"].as_array().filter(|v|!v.is_empty()).context(stale)?;
    let mut ids=HashSet::new();
    let mut added=0;
    for task in selected{
        let id=n(task,"id");
        ensure!(id>0&&ids.insert(id),stale);
        let matches:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM tasks t JOIN meeting_actions a ON a.task=t.id
            WHERE a.event=?1 AND t.id=?2 AND t.done=0 AND t.title=?3 AND t.due=?4)",
            params![original,id,s(task,"title"),s(task,"due")],|r|r.get(0))?;
        ensure!(matches,stale);
        added+=tx.execute("INSERT OR IGNORE INTO meeting_actions(event,task) VALUES(?,?)",params![target,id])?;
    }
    if added>0 {
        tx.execute("INSERT INTO meeting_review(event,revision) VALUES(?,1)
            ON CONFLICT(event) DO UPDATE SET revision=meeting_review.revision+1",[target])?;
    }
    Ok(added)
}

pub fn review(db:&mut Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    if s(a,"op")=="linked"{return Ok(linked_tasks(db,id)?.into());}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    if s(a,"op")=="followup" {
        ensure!(a["confirmed"]==true,"Ungültige Auswahl.");
        let count=attach_followup(&tx,a,n(&a["target"],"id"),&a["target"])?;
        tx.commit()?;
        return Ok(json!({"added":count}));
    }
    if matches!(s(a,"op"),"conference"|"add_room"){
        let result=conference(&tx,a)?;
        tx.commit()?;
        return Ok(result);
    }
    let event=rows(&tx,"SELECT id,title,start,end,location,ical_raw FROM events WHERE id=?",[id])?
        .pop().context("Der Termin ist nicht mehr vorhanden.")?;
    if s(a,"op")=="save" {
        let note=a["notes"].as_str().context("Ungültige Auswahl.")?;
        let revision=a["revision"].as_i64().context("Ungültige Auswahl.")?;
        let old:i64=tx.query_row("SELECT COALESCE((SELECT revision FROM meeting_review WHERE event=?),0)",[id],|r|r.get(0))?;
        ensure!(old==revision&&s(a,"start")==s(&event,"start")&&s(a,"title")==s(&event,"title"),
            "Der Termin oder der Rückblick wurde geändert. Bitte erneut öffnen.");
        tx.execute("INSERT INTO meeting_review(event,notes,revision) VALUES(?,?,1)
            ON CONFLICT(event) DO UPDATE SET notes=excluded.notes,revision=meeting_review.revision+1",params![id,note])?;
        if let Some(minutes)=a.get("minutes"){
            let text=minutes.as_str().context("Ungültige Auswahl.")?;
            tx.execute("INSERT INTO meeting_minutes(event,content) VALUES(?,?)
                ON CONFLICT(event) DO UPDATE SET content=excluded.content",params![id,text])?;
        }
        let title=s(a,"newTask").trim();
        let due=s(a,"due");
        if !due.is_empty(){
            ensure!(!title.is_empty(),"Bitte einen Aufgabentitel angeben.");
            ensure!(due.len()==10 && !due.starts_with("0000") &&
                chrono::NaiveDate::parse_from_str(due,"%Y-%m-%d").is_ok_and(|d| d.to_string()==due),
                "Ungültiges Datum.");
        }
        if !title.is_empty() {
            ensure!(title.len()<=4096,"Bitte einen Aufgabentitel angeben.");
            let task=organizer::save(&tx,"tasks",&json!({"title":title,"due":due,"priority":1,"done":false}))?;
            tx.execute("INSERT INTO meeting_actions(event,task) VALUES(?,?)",params![id,task])?;
        }
        if let Some(task)=a.get("link").and_then(Value::as_i64){
            let found=tx.execute("INSERT OR IGNORE INTO meeting_actions(event,task) SELECT ?1,id FROM tasks WHERE id=?2",params![id,task])?;
            ensure!(found==1,"Ungültige Auswahl.");
        }
        if let Some(task)=a.get("unlink").and_then(Value::as_i64){
            tx.execute("DELETE FROM meeting_actions WHERE event=? AND task=?",params![id,task])?;
        }
    } else {ensure!(s(a,"op")=="load","Ungültige Auswahl.");}
    let mut result=rows(&tx,"SELECT notes,revision FROM meeting_review WHERE event=?",[id])?
        .pop().unwrap_or(json!({"notes":"","revision":0}));
    let minutes:Option<String>=tx.query_row("SELECT (SELECT content FROM meeting_minutes WHERE event=?)",[id],|row|row.get(0))?;
    result["minutes"]=minutes.into();
    result["tasks"]=linked_tasks(&tx,id)?.into();
    let guests=crate::meetings::details(&tx,id)?;
    result["members"]=guests["members"].clone();
    if result["members"].as_array().is_none_or(|m|m.is_empty()){
        let mut addresses=HashSet::new();
        let mut people=Vec::new();
        for line in crate::transfer::unfolded(s(&event,"ical_raw")){
            if let Some((addr,_))=crate::meetings::attendee(&line){
                if addresses.insert(addr.clone()) {people.push(json!({"address":addr}));}
            }
        }
        result["members"]=Value::Array(people);
    }
    tx.commit()?;
    Ok(result)
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn audience_rule_and_explicit_room_assignment()->Result<()>{
        let valid=json!({"rooms":[],"default":"","by_calendar":{"main":true},"fresh_jitsi":true,
            "by_people":{"domains":["company.test"],"internal":true,"external":null}});
        validate_rooms(&valid)?;
        for invalid in [json!({"domains":["wrong@test"],"internal":"","external":true}),
            json!({"domains":["company.test"],"internal":"unknown","external":null})]{
            let mut rule=valid.clone();
            rule["by_people"]=invalid;
            assert!(validate_rooms(&rule).is_err());
        }
        let dir=tempfile::tempdir()?;
        let store=crate::store::Store::open(dir.path())?;
        let mut db=store.db()?;
        db.execute("INSERT INTO events(id,title,description) VALUES(88,'Meeting','First')",[])?;
        let mut args=json!({"id":88,"op":"conference"});
        args["before"]=review(&mut db,&args)?;
        args["op"]="add_room".into();
        args["line"]="Online · Jitsi · https://outside.test/demo".into();
        assert!(review(&mut db,&args).is_err());
        args["line"]="Online · Jitsi · https://meet.jit.si/Sioni-123456789012345678901234567890ab".into();
        db.execute("UPDATE events SET description='Other' WHERE id=88",[])?;
        assert!(review(&mut db,&args).is_err());
        db.execute("UPDATE events SET description='First' WHERE id=88",[])?;
        let changed=review(&mut db,&args)?;
        assert!(s(&changed,"description").starts_with("First\nOnline · Jitsi"));
        let original=s(&changed,"description");
        let copy=for_duplicate(original);
        assert_ne!(original,copy);
        assert!(generated_room(copy.lines().nth(1).unwrap()));
        let custom="https://another.example/abc\r\nOnline · Jitsi · https://meet.jit.si/Private\r\n";
        assert_eq!(for_duplicate(custom),custom);
        assert!(review(&mut db,&args).is_err());
        Ok(())
    }
    #[test]
    fn valid_rooms_only() {
        let mut v=json!({"default":"Raum A","rooms":[{"name":"Raum A","url":"https://example.test/a?x=5&lang=de"}]});
        assert!(validate_rooms(&v).is_ok());
        v["rooms"][0]["provider"]="jitsi".into();
        v["by_calendar"]=json!({"local:2":"Raum A","main":"","dav:1":""});
        assert!(validate_rooms(&v).is_ok());
        v["by_calendar"]["main"]="Unbekannt".into();
        assert!(validate_rooms(&v).is_err());
        v["by_calendar"]=json!({"share:1":"Raum A"});
        assert!(validate_rooms(&v).is_err());
        v["by_calendar"]=json!({});
        for url in ["file:///a","javascript:alert(1)","https://user:pass@example.org","https://t.test/a\nnext","http://t.test"]{
            v["rooms"][0]["url"]=url.into();assert!(validate_rooms(&v).is_err());
        }
    }
    #[test]
    fn minutes_due_dates_and_open_tasks_are_atomic()->Result<()>{
        let tmp=tempfile::tempdir()?;
        let store=crate::store::Store::open(tmp.path())?;
        let mut db=store.db()?;
        let start="2025-01-07T08:30";
        let id=organizer::save(&db,"events",&json!({"title":"Projekt","start":start}))?;
        let load=json!({"op":"load","id":id});
        let mut req=json!({"op":"save","id":id,"start":start,"title":"Projekt",
            "notes":"Privat","minutes":"Ergebnis","revision":0,"newTask":"Angebot","due":"2026-02-29"});
        assert!(review(&mut db,&req).is_err());
        assert_eq!(review(&mut db,&load)?["revision"],0);
        req["due"]="2028-02-29".into();
        let data=review(&mut db,&req)?;
        let task=data["tasks"][0].clone();
        assert_eq!(task["due"],"2028-02-29");
        assert_eq!(data["minutes"],"Ergebnis");
        drop(db);
        let mut db=store.db()?;
        assert_eq!(review(&mut db,&load)?,data);
        let data=review(&mut db,&json!({"op":"save","id":id,"start":start,"title":"Projekt",
            "notes":"Geheim","revision":1,"newTask":"Versand"}))?;
        assert_eq!(data["minutes"],"Ergebnis");
        assert_eq!(data["notes"],"Geheim");
        let done=n(&data["tasks"][1],"id");
        db.execute("UPDATE tasks SET done=1 WHERE id=?",[done])?;
        let mut target=json!({"title":"Weiter","start":"2091-01-14T08:30",
            "review_followup":{"id":id,"start":start,"title":"Projekt","revision":2,"tasks":data["tasks"]}});
        assert!(crate::calendar_moves::save_local(&db,&target).is_err());
        assert!(rows(&db,"SELECT id FROM events WHERE title='Weiter'",[])?.is_empty());
        target["review_followup"]["tasks"]=json!([task]);
        let next=crate::calendar_moves::save_local(&db,&target)?;
        let result=review(&mut db,&json!({"id":next,"op":"load"}))?;
        assert_eq!(result["tasks"],json!([task]));
        assert_eq!(result["notes"],"");
        assert!(result["minutes"].is_null());
        let mut link=target["review_followup"].clone();
        link["op"]="followup".into();link["confirmed"]=true.into();
        link["target"]=json!({"id":next,"title":"Weiter","start":"2091-01-14T08:30"});
        assert_eq!(review(&mut db,&link)?["added"],0);
        let target2=organizer::save(&db,"events",&json!({"title":"Weiter","start":"2091-01-14T08:30"}))?;
        link["target"]["id"]=target2.into();
        link["tasks"][0]["due"]="2028-02-28".into();
        assert!(review(&mut db,&link).is_err());
        link["tasks"][0]=task.clone();
        assert_eq!(review(&mut db,&link)?["added"],1);
        assert_eq!(review(&mut db,&json!({"op":"linked","id":target2}))?,json!([task]));
        let invalid=json!({"title":"Alt","start":start,"review_followup":target["review_followup"]});
        assert!(crate::calendar_moves::save_local(&db,&invalid).is_err());
        target["recurrence"]="FREQ=WEEKLY".into();
        assert!(crate::calendar_moves::save_local(&db,&target).is_err());
        assert_eq!(rows(&db,"SELECT id FROM tasks",[])?.len(),2);
        db.execute("DELETE FROM events WHERE id=?",[id])?;
        assert!(rows(&db,"SELECT * FROM meeting_minutes",[])?.is_empty());
        assert_eq!(review(&mut db,&json!({"op":"linked","id":next}))?,json!([task]));
        Ok(())
    }
    #[test]
    fn private_and_transactional_review()->Result<()>{
        let tmp=tempfile::tempdir()?;
        let store=crate::store::Store::open(tmp.path())?;
        let mut db=store.db()?;
        let id=organizer::save(&db,"events",&json!({"title":"Probe","start":"2025-02-02T10:00"}))?;
        let mut req=json!({"op":"save","id":id,"start":"2025-02-02T10:00","title":"Probe","notes":"Privat123","revision":0,"newTask":"Anrufen"});
        let first=review(&mut db,&req)?;
        assert_eq!(first["tasks"][0]["title"],"Anrufen");
        assert!(review(&mut db,&req).is_err());
        req["revision"]=1.into();req["link"]=(-1).into();
        assert!(review(&mut db,&req).is_err());
        let res=review(&mut db,&json!({"op":"load","id":id}))?;
        assert_eq!(res,first);
        assert!(rows(&db,"SELECT * FROM events WHERE description LIKE '%Privat123%'",[])?.is_empty());
        db.execute("DELETE FROM events WHERE id=?",[id])?;
        for (table,total) in [("meeting_review",0),("meeting_actions",0),("tasks",1)]{
            assert_eq!(db.query_row(&format!("SELECT count(*) FROM {table}"),[],|r|r.get::<_,i64>(0))?,total);
        }
        Ok(())
    }
}
