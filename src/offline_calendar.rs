//! Single-event outbox. The last confirmed server body and ETag are preserved
//! independently from the local optimistic copy. Every write is conditional.
//! A lost response or process crash requires an explicit decision before retry.
use super::*;
use crate::{inbox_focus, ms_calendar, store::on};

const REVIEW:&str="Bitte zuerst die vorgemerkten Kalenderänderungen klären.";
const STALE:&str="Die Kalenderdaten haben sich geändert. Bitte öffne den Dialog erneut.";
const SINGLE:&str="Offline lassen sich nur einzelne Termine ohne Teilnehmer bearbeiten.";
const CONFLICT:&str="Die Serverversion wurde geändert. Bitte die Sammlung aktualisieren und die Änderung erneut prüfen.";
const UNCERTAIN:&str="Der Server hat die Änderung nicht bestätigt.";

pub fn queued(db:&Connection,source:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM offline_calendar q JOIN dav_objects o ON o.id=q.object WHERE o.source=?)",[source],|r|r.get(0))?)
}
pub fn pending(db:&Connection,o:Option<&Value>)->Result<bool>{
    let Some(o)=o else{return Ok(false)};
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM offline_calendar WHERE object=?)",[n(o,"id")],|r|r.get(0))?)
}
fn current(db:&Connection,id:i64)->Result<Value>{
    one(db,"SELECT e.*,d.source_message,d.second_minutes,p.minutes AS reminder_minutes FROM events e
      LEFT JOIN event_details d ON d.event=e.id LEFT JOIN event_reminder_preferences p ON p.event=e.id WHERE e.id=?",[id])
}
fn simple(body:&str)->bool{
    !body.lines().filter_map(|line|line.split([';',':']).next())
       .any(|k|matches!(k.to_ascii_uppercase().as_str(),"ATTENDEE"|"ORGANIZER"|"RECURRENCE-ID"|"RRULE"|"RDATE"|"EXRULE"))
}
pub fn stage(db:&Connection,source:i64,id:i64,old:Option<&Value>,expected:&str,change:Option<&Value>)->Result<i64>{
    let tx=db.unchecked_transaction()?;
    let src=one(&tx,"SELECT * FROM dav_sources WHERE id=? AND kind='events'",[source])?;
    ensure!(!change.is_some_and(|v|v["ms_teams_create"]==true),"Teams-Links lassen sich nur online für neue Termine erstellen.");
    let ms=ms_calendar::source(&tx,source)?;
    if let Some(ms)=&ms {ensure!(ms_calendar::writable(ms),"Dieser Kalender ist schreibgeschützt.");}
    let mut previous=Value::Null;
    let mut payload=Value::Null;
    let mut remote_tag=expected.to_owned();
    let mut object=0;
    let mut create=id==0;
    if let Some(o)=old{
        ensure!(n(o,"parts")==1 && !expected.is_empty() && s(o,"etag")==expected,STALE);
        object=n(o,"id");
        if let Some(q)=rows(&tx,"SELECT * FROM offline_calendar WHERE object=?",[object])?.pop(){
            ensure!(!on(&q["attempted"]) && s(&q,"op")!="delete",REVIEW);
            create=s(&q,"op")=="create";
            previous=serde_json::from_str(s(&q,"previous"))?;
            payload=serde_json::from_str(s(&q,"payload"))?;
            remote_tag=s(&q,"expected").into();
        }else{
            previous=current(&tx,id)?;
            ensure!(s(&previous,"recurrence").is_empty() && simple(s(&previous,"ical_raw")),SINGLE);
        }
        // A tentative appointment which never left this device needs no DELETE.
        if create && change.is_none(){remove_object(&tx,object)?;tx.commit()?;return Ok(id);}
    }else{ensure!(create && change.is_some() && expected.is_empty(),STALE);}
    let mut original=old.cloned().unwrap_or(Value::Null);
    if !create{original["etag"]=remote_tag.clone().into();}
    let graph_original=if let Some(ms)=&ms{
        if create{None}else{Some(ms_calendar::ensure_edit(ms,&original,&remote_tag)?)}
    }else{
        ensure!(create || (!remote_tag.starts_with("W/") && !remote_tag.is_empty() && simple(s(&original,"body"))),SINGLE);
        None
    };
    let revision=format!("pending:{}",uuid::Uuid::new_v4());
    let mut event=id;
    if let Some(v)=change{
        ensure!(s(v,"recurrence").is_empty() && simple(s(v,"ical_raw")) && v["local_calendar"].is_null(),SINGLE);
        let token=if create && id!=0{s(&payload,"resource_token").to_owned()}
           else if create{uuid::Uuid::parse_str(s(v,"resource_token"))?.to_string()}
           else{uuid::Uuid::new_v4().to_string()};
        let mut data=v.clone();
        data["resource_token"]=token.clone().into();
        data["dav_etag"]=remote_tag.clone().into();
        data["id"]=id.into();
        if data.get("calendar_private").is_none() && !payload["calendar_private"].is_null(){
            data["calendar_private"]=payload["calendar_private"].clone();
        }
        let raw=if ms.is_some(){
            ms_calendar::data_for(&data,graph_original.as_ref())?;
            None
        }else{
            Some(render("events",&data,s(&original,"body"),&token)?)
        };
        event=organizer::save(&tx,"events",&data)?;
        if id==0{
            let href=if ms.is_some(){format!("pending:{token}")}else{child(&base_url(s(&src,"url"))?,&format!("{token}.ics"))?.to_string()};
            tx.execute("INSERT INTO dav_objects(source,href,etag,body) VALUES(?,?,?,'')",params![source,href,revision])?;
            object=tx.last_insert_rowid();
            let slot=if ms.is_some(){"event".to_owned()}else{format!("{token}|")};
            tx.execute("INSERT INTO dav_links(object,kind,item,slot) VALUES(?,'events',?,?)",params![object,event,slot])?;
            tx.execute("UPDATE events SET uid=? WHERE id=?",params![token,event])?;
        }
        if let Some(raw)=raw{
            let parsed=parse_items("events",&raw)?;
            ensure!(parsed.len()==1,SINGLE);
            tx.execute("UPDATE events SET ical_raw=?,metadata=? WHERE id=?",params![s(&parsed[0],"ical_raw"),s(&parsed[0],"metadata"),event])?;
        }
        payload=data;
    }else{
        tx.execute("UPDATE calendar_revision SET version=version+1 WHERE id=1",[])?;
    }
    tx.execute("UPDATE dav_objects SET etag=? WHERE id=?",params![revision,object])?;
    let op=if change.is_none(){"delete"}else if create{"create"}else{"edit"};
    tx.execute("INSERT INTO offline_calendar(object,op,expected,payload,previous) VALUES(?,?,?,?,?)
        ON CONFLICT(object) DO UPDATE SET op=excluded.op,payload=excluded.payload",
        params![object,op,remote_tag,payload.to_string(),previous.to_string()])?;
    tx.commit()?;
    Ok(event)
}

pub fn list(db:&Connection)->Result<Value>{
    Ok(rows(db,"SELECT q.object,q.op,q.attempted,q.error,o.etag,o.source,s.name,l.item,e.title,e.start,e.end,e.location,e.description
      FROM offline_calendar q JOIN dav_objects o ON o.id=q.object JOIN dav_sources s ON s.id=o.source
      JOIN dav_links l ON l.object=q.object AND l.kind='events' JOIN events e ON e.id=l.item ORDER BY s.name,e.start,e.id",[])?.into())
}

// A retry always reuses the original transaction id, URL and conditional headers.
// Never rebase the local change on a different remote version on our own.
fn deliver(store:&Store,db:&Connection,source:i64,object:i64)->Result<()> {
    let q=one(db,"SELECT q.*,o.href,o.body,l.item FROM offline_calendar q JOIN dav_objects o ON o.id=q.object
       JOIN dav_links l ON l.object=o.id WHERE q.object=? AND o.source=? AND l.kind='events'",params![object,source])?;
    let id=n(&q,"item");
    let mut old=linked(db,"events",id)?.context(STALE)?;
    ensure!(n(&old,"parts")==1 && n(&old,"id")==object,STALE);
    let tag=s(&q,"expected");
    old["etag"]=tag.into();
    let v:Value=serde_json::from_str(s(&q,"payload"))?;
    let create=s(&q,"op")=="create";
    if let Some(ms)=ms_calendar::source(db,source)?{
        ensure!(ms_calendar::writable(&ms),"Dieser Kalender ist schreibgeschützt.");
        if s(&q,"op")=="delete"{return ms_calendar::delete(store,db,&ms,&old,tag);}
        ms_calendar::queued_save(store,db,&ms,&v,(!create).then_some(&old),object)?;
        return Ok(());
    }
    let (_,client)=client(store,db,source)?;
    let url=child(&client.base,s(&q,"href"))?;
    if s(&q,"op")=="delete"{
        checked_response(client.request("DELETE",&url).set("If-Match",tag).call())?;
        let tx=db.unchecked_transaction()?;
        remove_object(&tx,object)?;
        tx.commit()?;return Ok(());
    }
    let body=render("events",&v,s(&q,"body"),s(&v,"resource_token"))?;
    let req=client.request("PUT",&url).set("Content-Type","text/calendar; charset=utf-8");
    let req=if create{req.set("If-None-Match","*")}else{req.set("If-Match",tag)};
    let r=checked_response(req.send_string(&body))?;
    let (etag,body)=if let Some(tag)=r.header("ETag").filter(|s|!s.is_empty()){(tag.to_owned(),body)}else{client.fetch(url.as_str())?};
    let mut parsed=parse_items("events",&body)?;
    ensure!(parsed.len()==1 && !etag.is_empty(),UNCERTAIN);
    let mut result=parsed.remove(0);
    ensure!(!s(&result,"uid").is_empty() && s(&result,"uid")==s(&current(db,id)?,"uid"),UNCERTAIN);
    result["id"]=id.into();
    let tx=db.unchecked_transaction()?;
    organizer::save(&tx,"events",&result)?;
    organizer::save_event_appearance(&tx,id,&v)?;
    tx.execute("UPDATE events SET ical_raw=?,metadata=?,calendar_private=NULL WHERE id=?",params![s(&result,"ical_raw"),s(&result,"metadata"),id])?;
    tx.execute("UPDATE dav_objects SET etag=?,body=? WHERE id=?",params![etag,body,object])?;
    tx.execute("DELETE FROM offline_calendar WHERE object=?",[object])?;
    tx.commit()?;Ok(())
}

pub fn flush(store:&Store,db:&Connection,source:i64,c:&AtomicBool,only:Option<&Value>)->Result<usize>{
    inbox_focus::require_online(db)?;
    ensure!(!on(&store::setting(db,"demo_mode",json!(false))?),"Demoprofil ist offline.");
    let mut done=0;
    let items=rows(db,"SELECT q.object,q.attempted,o.etag FROM offline_calendar q JOIN dav_objects o ON q.object=o.id WHERE o.source=? ORDER BY q.object",[source])?;
    for q in items{
        if c.load(Ordering::Relaxed) || inbox_focus::offline(db)?{break;}
        let oid=n(&q,"object");
        if let Some(arg)=only{
            if n(arg,"object")!=oid{continue;}
            ensure!(s(arg,"etag")==s(&q,"etag"),STALE);
        }else if on(&q["attempted"]){continue;}
        let tx=db.unchecked_transaction()?;
        tx.execute("UPDATE offline_calendar SET attempted=1,error=? WHERE object=?",params![UNCERTAIN,oid])?;
        tx.execute("UPDATE dav_objects SET etag=? WHERE id=?",params![format!("pending:{}",uuid::Uuid::new_v4()),oid])?;
        tx.commit()?;
        match deliver(store,db,source,oid){
            Ok(())=>done+=1,
            Err(e)=>{
                // Never expose a URL, credentials or calendar content through an error.
                let message=e.to_string();
                let reason=if message.contains("Serverversion") || message.contains("404") || message.contains("409"){CONFLICT}
                    else if message.contains("schreibgeschützt") || message.contains("403") || message.contains("Zugriff abgelehnt"){"Dieser Kalender ist schreibgeschützt."}
                    else{UNCERTAIN};
                db.execute("UPDATE offline_calendar SET error=? WHERE object=?",params![reason,oid])?;
            }
        }
    }
    Ok(done)
}
pub fn resume(store:&Store,c:&AtomicBool,a:&Value)->Result<Value>{
    let _guard=DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    let db=store.db()?;
    let mut done=0;
    for entry in rows(&db,"SELECT DISTINCT o.source FROM offline_calendar q JOIN dav_objects o ON o.id=q.object",[])?{
        done+=flush(store,&db,n(&entry,"source"),c,(n(a,"object")>0).then_some(a))?;
    }
    Ok(json!({"applied":done}))
}

pub fn cancel(db:&Connection,a:&Value)->Result<Value>{
    let _guard=DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    let tx=db.unchecked_transaction()?;
    let object=n(a,"object");
    let q=one(&tx,"SELECT q.*,o.etag,o.source,l.item FROM offline_calendar q JOIN dav_objects o ON o.id=q.object
      JOIN dav_links l ON l.object=o.id AND l.kind='events' WHERE q.object=?",[object])?;
    ensure!(s(a,"etag")==s(&q,"etag"),STALE);
    let id=n(&q,"item");
    let mut copy=None;
    if on(&a["copy"]){
        // Keep a separate local event. Never reuse the server UID or an invitation.
        let mut saved=current(&tx,id)?;
        saved["id"]=0.into();saved["local_calendar"]=Value::Null;
        saved["calendar_private"]=organizer::is_private(&saved).into();
        saved["meeting_type"]=organizer::meeting_type(&saved).into();
        saved["in_person"]=organizer::in_person(&saved).into();
        let new_id=organizer::save(&tx,"events",&saved)?;
        crate::planning::save_event_reminder(&tx,new_id,saved["reminder_minutes"].as_i64())?;
        if let Some(minutes)=saved["second_minutes"].as_i64(){
            tx.execute("INSERT INTO event_details(event,second_minutes) VALUES(?,?)",params![new_id,minutes])?;
        }
        copy=Some(new_id);
    }
    if s(&q,"op")=="create"{
        remove_object(&tx,object)?;
    }else{
        let prev:Value=serde_json::from_str(s(&q,"previous"))?;
        organizer::save(&tx,"events",&prev)?;
        tx.execute("UPDATE events SET ical_raw=?,metadata=? WHERE id=?",params![s(&prev,"ical_raw"),s(&prev,"metadata"),id])?;
        crate::planning::save_event_reminder(&tx,id,prev["reminder_minutes"].as_i64())?;
        tx.execute("UPDATE event_details SET second_minutes=? WHERE event=?",params![prev["second_minutes"].as_i64(),id])?;
        tx.execute("UPDATE dav_objects SET etag=? WHERE id=?",params![s(&q,"expected"),object])?;
        tx.execute("DELETE FROM offline_calendar WHERE object=?",[object])?;
    }
    tx.execute("DELETE FROM ms_windows WHERE source=?",[n(&q,"source")])?;
    tx.commit()?;
    Ok(json!({"local":copy,"source":n(&q,"source")}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_calendar_restart_and_cancelling_a_new_entry_need_no_transport()->Result<()> {
        let temp=tempfile::tempdir()?;
        let root=temp.path();
        let event=json!({"dav_source":1,"title":"Termin","resource_token":uuid::Uuid::new_v4().to_string(),
           "start":"2028-07-14T08:30:00","end":"2028-07-14T09:00:00","calendar_private":true,"meeting_type":"hybrid"});
        let id={
            let store=Store::open(root)?;
            let db=store.db()?;
            db.execute("INSERT INTO dav_sources(id,kind,name,url) VALUES(1,'events','Kalender','https://fixture.invalid/test/')",[])?;
            store::set(&db,"work_offline",&json!(true))?;
            let mut series=event.clone();series["recurrence"]="FREQ=DAILY".into();
            assert!(save_item(&store,"events",&series).is_err());
            assert!(!queued(&db,1)?);
            save_item(&store,"events",&event)?
        };
        let store=Store::open(root)?;
        let db=store.db()?;
        let initial=list(&db)?[0].clone();
        assert_eq!(initial["item"],id);
        assert!(queued(&db,1)?);
        assert!(resume(&store,&AtomicBool::new(false),&json!({})).is_err());
        let mut v=organizer::list(&db,"events")?.remove(0);
        v["title"]="Termin neu".into();
        assert_eq!(save_item(&store,"events",&v)?,id);
        assert!(cancel(&db,&initial).is_err());
        let edited=list(&db)?;
        assert_eq!(edited[0]["title"],"Termin neu");
        delete_item(&store,"events",id,s(&edited[0],"etag"))?;
        assert!(!queued(&db,1)?);
        assert!(organizer::list(&db,"events")?.is_empty());
        assert_eq!(db.query_row("SELECT count(*) FROM dav_objects",[],|r|r.get::<_,usize>(0))?,0);
        Ok(())
    }
}
