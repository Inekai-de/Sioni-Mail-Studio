use crate::{dav, oauth, organizer, profile, store::{self, n, rows, s, Store}};
use anyhow::{anyhow, bail, ensure, Context, Result};
use chrono::{Days, NaiveDate, NaiveDateTime, Utc};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{collections::{HashMap,HashSet}, io::{BufRead,BufReader,Read,Seek,Write}, path::PathBuf, sync::{atomic::{AtomicBool,Ordering}, Arc, LazyLock, Mutex}, time::{Duration,Instant}};
use url::Url;

#[path="ms_calendar_meet.rs"]
pub(crate) mod meet;
pub use meet::{meeting_schema,teams_default};
pub(crate) use meet::writable;

const GRAPH:&str="https://graph.microsoft.com/v1.0/";
const SELECT:&str="id,subject,start,end,originalStartTimeZone,originalEndTimeZone,isAllDay,isCancelled,showAs,sensitivity,importance,location,body,isOrganizer,organizer,attendees,type,isReminderOn,reminderMinutesBeforeStart,changeKey,isOnlineMeeting,onlineMeetingProvider,onlineMeeting";
const UTC_PREFER:&str="outlook.timezone=\"UTC\", outlook.body-content-type=\"text\", IdType=\"ImmutableId\"";
struct Client { agent:ureq::Agent, access:String, #[cfg(test)] fixture:Option<Url> }
fn path(segments:&[&str])->Result<Url>{
    let mut url=Url::parse(GRAPH)?;
    let mut path=url.path_segments_mut().map_err(|_|anyhow!("Ungültige Microsoft-Adresse."))?;
    path.pop_if_empty();
    for seg in segments {
        ensure!(!seg.is_empty() && !matches!(*seg,"."|"..") && seg.len()<=2048,"Ungültige Microsoft-Adresse.");
        path.push(seg);
    }
    drop(path);
    Ok(url)
}
fn next_page(first:&Url,raw:&str)->Result<Url>{
    let url=Url::parse(raw)?;
    ensure!(url.origin()==first.origin() && url.path().starts_with("/v1.0/") && url.path().rsplit('/').next().unwrap_or("").eq_ignore_ascii_case(first.path().rsplit('/').next().unwrap_or("")) && url.username().is_empty() && url.password().is_none() && url.fragment().is_none(),"Ungültige Microsoft-Folgeseite.");
    if first.path().starts_with("/v1.0/groups/") {ensure!(first.path().eq_ignore_ascii_case(url.path()),"Ungültige Microsoft-Folgeseite.");}
    Ok(url)
}
fn response(result:std::result::Result<ureq::Response,ureq::Error>)->Result<ureq::Response>{
    match result {
        Ok(r) if (200..300).contains(&r.status())=>Ok(r),
        Err(ureq::Error::Status(401|403,_))=>bail!("Microsoft hat den Zugriff abgelehnt. Bitte die Freigabe und die Anmeldung prüfen."),
        Err(ureq::Error::Status(409|412,_))=>bail!("Die Serverversion wurde geändert. Bitte die Sammlung aktualisieren und die Änderung erneut prüfen."),
        Err(ureq::Error::Status(429,_))=>bail!("Microsoft begrenzt gerade die Anfragen. Bitte später erneut abgleichen."),
        Err(ureq::Error::Status(code,_))=>bail!("Microsoft Graph (HTTP {code})."),
        _=>bail!("Microsoft Graph ist derzeit nicht erreichbar.")
    }
}
impl Client {
    fn new(access:String)->Result<Self>{
        let agent=ureq::AgentBuilder::new().tls_connector(Arc::new(native_tls::TlsConnector::new()?))
            .redirects(0).timeout(Duration::from_secs(30)).build();
        Ok(Self{agent,access,#[cfg(test)] fixture:None})
    }
    fn req(&self,method:&str,url:&Url)->ureq::Request{
        #[cfg(test)]
        let url=self.fixture.as_ref().map(|base|{let mut target=base.clone();target.set_path(url.path());target.set_query(url.query());target}).unwrap_or_else(||url.clone());
        self.agent.request(method,url.as_str()).set("Authorization",&format!("Bearer {}",self.access))
            .set("Accept","application/json").set("Prefer",UTC_PREFER)
    }
    fn get(&self,url:&Url)->Result<Value>{ Self::json(response(self.req("GET",url).call())?) }
    fn json<T: serde::de::DeserializeOwned>(r:ureq::Response)->Result<T>{
        let mut bytes=Vec::new();
        r.into_reader().take(16*1024*1024+1).read_to_end(&mut bytes)?;
        ensure!(bytes.len()<=16*1024*1024,"Die Serverantwort ist zu groß.");
        Ok(serde_json::from_slice(&bytes)?)
    }
    fn pages(&self,first:Url,cancel:&AtomicBool,mut visit:impl FnMut(Value)->Result<()>)->Result<()>{
        let mut url=first.clone();
        let mut visited=HashSet::new();
        loop {
            ensure!(!cancel.load(Ordering::Relaxed),"Abgebrochen.");
            ensure!(visited.len()<4096 && visited.insert(url.to_string()),"Ungültige Microsoft-Folgeseite.");
            let mut page=self.get(&url)?;
            let data=page["value"].as_array_mut().context("Unvollständige Microsoft-Antwort.")?;
            for entry in std::mem::take(data){visit(entry)?;}
            let Some(next)=page.get("@odata.nextLink") else {break};
            url=next_page(&first,next.as_str().context("Ungültige Microsoft-Folgeseite.")?)?;
        }
        ensure!(!cancel.load(Ordering::Relaxed),"Abgebrochen.");Ok(())
    }
}
struct Pending { root:PathBuf, time:Instant, account:String, grant:Value, books:Vec<Value> }
static SESSIONS:LazyLock<Mutex<HashMap<String,Pending>>>=LazyLock::new(||Mutex::new(HashMap::new()));
pub fn login(store:&Store,a:&Value,c:&AtomicBool)->Result<Value>{
    if a["group_search"]==true {return group_edit::search(store,a,c)}
    let group=meet::group_requested(a)?;
    let grant=group_edit::grant(store,a,c)?;
    let client=Client::new(s(&grant,"access_token").into())?;
    let mut default=path(&["me","calendar"])?;default.query_pairs_mut().append_pair("$select","owner");
    let identity=client.get(&default)?;
    let account=s(&identity["owner"],"address").trim().to_lowercase();
    ensure!(!account.is_empty(),"Microsoft hat kein Kalenderkonto gemeldet.");
    let mut books=Vec::new();
    if let Some(id)=group {
        let mut book=meet::group_book(&client,&id)?;
        if a["write"]==true {group_edit::select(&mut book,&client,&id,&grant)?;}
        books.push(book);
    }else{
        let mut list=path(&["me","calendars"])?;
        list.query_pairs_mut().append_pair("$select","id,name,owner,canEdit,color,allowedOnlineMeetingProviders").append_pair("$top","100");
        client.pages(list,c,|v|{
            ensure!(books.len()<10000 && !s(&v,"id").is_empty() && !s(&v,"id").starts_with("group:") && !s(&v,"name").is_empty(),"Unvollständige Microsoft-Antwort.");
            books.push(json!({"id":v["id"],"name":v["name"],"owner":s(&v["owner"],"address"),"editable":a["write"]==true && v["canEdit"]==true,
                "teams":a["write"]==true && meet::offers_teams(&v),"color":v["color"]}));Ok(())
        })?;
    }
    let key=uuid::Uuid::new_v4().to_string();
    let result=json!({"session":key,"account":account,"calendars":books});
    let mut sessions=SESSIONS.lock().unwrap_or_else(|e|e.into_inner());
    sessions.retain(|_,q|q.time.elapsed()<Duration::from_secs(600) && q.root!=store.root);
    sessions.insert(key,Pending{root:store.root.clone(),time:Instant::now(),account,grant,books});Ok(result)
}
pub fn install(store:&Store,a:&Value)->Result<Value>{
    install_with_vault(store,a,profile::save_secret)
}
fn install_with_vault(store:&Store,a:&Value,save_grant:impl Fn(&std::path::Path,&str,Option<&str>)->Result<()>)->Result<Value>{
    let _guard=dav::DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    let mut sessions=SESSIONS.lock().unwrap_or_else(|e|e.into_inner());
    let session=s(a,"session");sessions.retain(|_,p|p.time.elapsed()<Duration::from_secs(600));
    let p=sessions.get(session).filter(|p|p.root==store.root).context("Bitte erneut mit Microsoft anmelden.")?;
    let ids=a["ids"].as_array().context("Bitte mindestens einen Kalender auswählen.")?;
    ensure!(!ids.is_empty() && ids.len()<=p.books.len(),"Bitte mindestens einen Kalender auswählen.");
    let selected:HashSet<_>=ids.iter().map(|v|v.as_str().unwrap_or("")).collect();
    let books:Vec<_>=p.books.iter().filter(|b|selected.contains(s(b,"id"))).collect();
    ensure!(books.len()==selected.len(),"Ungültige Kalenderauswahl.");
    let mut db=store.db()?;let tx=db.transaction()?;
    let grant_id=uuid::Uuid::new_v4().to_string();
    let mut replaced=HashSet::new();let mut sources=Vec::new();
    for book in books {
        let key=s(book,"id");
        let url=if let Some(g)=key.strip_prefix("group:"){
            let mut u=path(&["groups",g,"calendar"])?;
            u.query_pairs_mut().append_pair("account",&p.account);
            u
        }else{path(&["users",&p.account,"calendars",key])?};
        ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM dav_sources s WHERE s.kind='events' AND s.url=? AND NOT EXISTS(SELECT 1 FROM ms_calendars m WHERE m.source=s.id))",[url.as_str()],|r|r.get::<_,bool>(0))?,"Für eine andere Sammlung eine neue Verbindung anlegen.");
        let id:i64=tx.query_row("INSERT INTO dav_sources(kind,name,url,username) VALUES('events',?,?,?) ON CONFLICT(kind,url) DO UPDATE SET name=excluded.name,username=excluded.username RETURNING id",params![s(book,"name"),url.as_str(),p.account],|r|r.get(0))?;
        if let Some(old)=source(&tx,id)? {replaced.insert(s(&old,"grant_id").to_owned());}
        tx.execute("INSERT INTO ms_calendars(source,calendar_id,owner,editable,grant_id) VALUES(?,?,?,?,?) ON CONFLICT(source) DO UPDATE SET owner=excluded.owner,editable=excluded.editable,grant_id=excluded.grant_id",params![id,key,s(book,"owner"), book["editable"]==true,grant_id])?;
        if key.starts_with("group:") {group_edit::install(&tx,id,book,&grant_id,&p.grant)?;}
        meet::capability(&tx,id,book["teams"]==true && book["editable"]==true)?;
        if book["editable"]!=true && store::setting(&tx,"calendar_default",json!("main"))?==format!("dav:{id}") {
            store::set(&tx,"calendar_default",&json!("main"))?;
        }
        let tone=match s(book,"color") {"lightGreen"=>"#58bda4","lightOrange"=>"#e7ac65","lightYellow"=>"#dec66a","lightTeal"=>"#75bddb","lightPink"=>"#df8f9f","lightBrown"=>"#bc987f","lightRed"=>"#dd7e83","lightPurple"=>"#c58edf",_=>"#68a8f6"};
        tx.execute("INSERT OR IGNORE INTO calendar_appearance(key,color) VALUES(?,?)",params![format!("dav:{id}"),tone])?;
        sources.push(id);
    }
    let key=format!("ms-calendar:{grant_id}");
    save_grant(&store.root,&key,Some(&p.grant.to_string()))?;
    if let Err(e)=tx.commit(){let _=save_grant(&store.root,&key,None);return Err(e.into());}
    sessions.remove(session);
    for old in replaced{release_grant(store,&db,&old)?;}
    Ok(json!(sources))
}
pub fn release_grant(store:&Store,db:&Connection,id:&str)->Result<()>{
    let used:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM ms_calendars WHERE grant_id=?)",[id],|r|r.get(0))?;
    if !used{profile::save_secret(&store.root,&format!("ms-calendar:{id}"),None)?;}
    Ok(())
}
pub fn source(db:&Connection,id:i64)->Result<Option<Value>>{
    Ok(rows(db,"SELECT m.*,EXISTS(SELECT 1 FROM ms_group_write g WHERE g.source=m.source
        AND g.calendar_id=m.calendar_id AND g.grant_id=m.grant_id) AS group_write
        FROM ms_calendars m WHERE m.source=?",[id])?.pop())
}
fn checked_date(v:&str)->Result<NaiveDate>{
    ensure!(v.len()==10,"Ungültiger Kalenderzeitraum.");
    Ok(NaiveDate::parse_from_str(v,"%Y-%m-%d")?)
}
fn stamp(v:&Value,all:bool)->Result<String>{
    let raw=s(v,"dateTime").trim_end_matches('Z');
    let dt=NaiveDateTime::parse_from_str(raw,"%Y-%m-%dT%H:%M:%S%.f")?;
    if all {return Ok(dt.date().to_string());}
    ensure!(matches!(s(v,"timeZone"),"UTC"|"Etc/UTC"),"Unerwartete Zeitzone in der Microsoft-Antwort.");
    Ok(dt.format("%Y-%m-%dT%H:%M:%SZ").to_string())
}
fn version(v:&Value)->String{
    v["@odata.etag"].as_str().map(str::to_owned).unwrap_or_else(||{
        let key=s(v,"changeKey");
        if key.is_empty(){String::new()}else{format!("W/\"{key}\"")}
    })
}
fn fields(v:&Value)->Result<Value>{
    let all=v["isAllDay"]==true;
    let start=stamp(&v["start"],all)?;let end=stamp(&v["end"],all)?;
    ensure!(end>=start,"Titel, Beginn und Ende prüfen.");
    let sensitivity=if matches!(s(v,"sensitivity"),"private"|"confidential"|"personal"){"PRIVATE"}else{"PUBLIC"};
    let status=match s(v,"showAs") {
        value @ ("busy"|"free"|"oof"|"tentative"|"workingElsewhere")=>value,
        _=>""
    };
    let trans=if matches!(status,"free"|"workingElsewhere") {"TRANSPARENT"}else{"OPAQUE"};
    let mut ical=format!("BEGIN:VEVENT\r\nCLASS:{sensitivity}\r\nTRANSP:{trans}\r\n");
    if v["isReminderOn"]==true{
        if let Some(m)=v["reminderMinutesBeforeStart"].as_i64().filter(|m|(0..=525600).contains(m)){
            ical.push_str(&format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nDESCRIPTION:Reminder\r\nTRIGGER:-PT{m}M\r\nEND:VALARM\r\n"));
        }
    }
    ical.push_str("END:VEVENT");
    Ok(json!({"title":if s(v,"subject").trim().is_empty(){"—"}else{s(v,"subject")},"start":start,"end":end,
        "location":s(&v["location"],"displayName"),"description":s(&v["body"],"content"),"all_day":all,
         "show_as":status,"priority":match s(v,"importance"){"high"=>3,"low"=>9,_=>5},"ical_raw":ical}))
}
fn read_only(v:&Value)->bool{
    s(v,"type")!="singleInstance" || v["isOrganizer"]!=true || v["attendees"].as_array().is_none_or(|a|!a.is_empty())
}
fn put(db:&Connection,source:i64,v:&Value)->Result<(i64,bool)>{
    let key=s(v,"id");let etag=version(v);
    ensure!(!key.is_empty() && !etag.is_empty(),"Unvollständige Microsoft-Antwort.");
    let old:Option<(i64,i64,String)>=db.query_row("SELECT o.id,l.item,o.etag FROM dav_objects o JOIN dav_links l ON l.object=o.id AND l.kind='events' WHERE o.source=? AND o.href=?",params![source,key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
    if let Some((object,id,tag))=&old {
        if *tag==etag {
            // Provisioning sometimes completes without a new changeKey. Keep the
            // existing row and its reminder settings; update the conference only.
            let link=meet::join_url(v);
            if !link.is_empty() && db.execute("UPDATE events SET metadata=json_set(metadata,'$.ms_join_url',?1,'$.ms_online',json('true'))
                    WHERE id=?2 AND coalesce(json_extract(metadata,'$.ms_join_url'),'')<>?1",params![link,id])?==1{
                db.execute("UPDATE dav_objects SET body=? WHERE id=?",params![v.to_string(),object])?;
                return Ok((*id,true));
            }
            return Ok((*id,false));
        }
    }
    let mut data=fields(v)?;
    data["id"]=old.map(|(_,i,_)|i).unwrap_or(0).into();
    let id=organizer::save(db,"events",&data)?;
    db.execute("UPDATE events SET uid=?,ical_raw=?,metadata=?,calendar_private=NULL WHERE id=?",params![format!("ms-{source}-{key}"),s(&data,"ical_raw"),json!({"ms_readonly":read_only(v) || v["_sioni_group"]==true,"ms_online":v["isOnlineMeeting"]==true,"ms_join_url":meet::join_url(v),"participant_search":v["attendees"].as_array().into_iter()
        .flatten().chain(v.get("organizer")).map(|entry| {
            let addr=&entry["emailAddress"];
            format!("{} {}",s(addr,"name"),s(addr,"address"))
        }).collect::<Vec<_>>().join(" ")}).to_string(),id])?;
    let object:i64=db.query_row("INSERT INTO dav_objects(source,href,etag,body) VALUES(?,?,?,?) ON CONFLICT(source,href) DO UPDATE SET etag=excluded.etag,body=excluded.body RETURNING id",params![source,key,etag,v.to_string()],|r|r.get(0))?;
    let utc=|key:&str|->Result<String>{
        if let Some(raw)=v.get(format!("_sioni_{key}")).and_then(Value::as_str){return Ok(raw.to_owned());}
        stamp(&v[key],false)
    };
    db.execute("INSERT OR REPLACE INTO ms_event_times VALUES(?,?,?)",params![object,utc("start")?,utc("end")?])?;
    db.execute("INSERT OR IGNORE INTO dav_links(object,kind,item,slot) VALUES(?,'events',?,'event')",params![object,id])?;
    Ok((id,true))
}
fn event_url(ms:&Value,id:&str)->Result<Url>{
    if let Some(g)=meet::group(ms){return path(&["groups",g,"events",id]);}
    path(&["me","calendars",s(ms,"calendar_id"),"events",id])
}
fn wall_days(client:&Client,ms:&Value,v:&mut Value)->Result<()>{
    if v["isAllDay"]!=true {return Ok(());}
    for key in ["start","end"]{v[format!("_sioni_{key}")]=stamp(&v[key],false)?.into();}
    // When Graph renders an all-day appointment in UTC its boundary can be on the previous date.
    if ["start","end"].iter().all(|field|s(&v[*field],"dateTime").get(11..19)==Some("00:00:00")) {return Ok(());}
    let zone=s(v,"originalStartTimeZone");
    ensure!(!zone.is_empty() && zone.len()<=100 && zone.bytes().all(|b|b.is_ascii_alphanumeric() || b" /_+-.():".contains(&b)),"Ungültige Kalenderzeitzone.");
    let mut url=event_url(ms,s(v,"id"))?;url.query_pairs_mut().append_pair("$select","start,end,changeKey");
    let req=client.req("GET",&url).set("Prefer",&format!("outlook.timezone=\"{zone}\", IdType=\"ImmutableId\""));
    let original=Client::json(response(req.call())?)?;
    ensure!(s(&original,"changeKey")==s(v,"changeKey"),"Die Serverversion wurde geändert. Bitte die Sammlung aktualisieren und die Änderung erneut prüfen.");
    for field in ["start","end"]{
        ensure!(s(&original[field],"dateTime").get(11..19)==Some("00:00:00"),"Ungültige Kalenderzeitzone.");
        v[field]=original[field].clone();
    }
    Ok(())
}
fn refresh(store:&Store,db:&Connection,ms:&Value,from:NaiveDate,until:NaiveDate,c:&AtomicBool,progress:&dyn Fn(Value))->Result<usize>{
    let client=Client::new(oauth::graph_access(store,s(ms,"grant_id"))?)?;
    meet::discover(db,ms,&client)?;
    refresh_client(&client,db,ms,from,until,c,progress)
}
fn refresh_client(client:&Client,db:&Connection,ms:&Value,from:NaiveDate,until:NaiveDate,c:&AtomicBool,progress:&dyn Fn(Value))->Result<usize>{
    let id=n(ms,"source");
    let mut url=if let Some(g)=meet::group(ms){path(&["groups",g,"calendarView"])?}else{path(&["me","calendars",s(ms,"calendar_id"),"calendarView"])?};
    let lo=format!("{from}T00:00:00Z");let hi=format!("{until}T00:00:00Z");
    url.query_pairs_mut().append_pair("startDateTime",&lo).append_pair("endDateTime",&hi).append_pair("$select",SELECT).append_pair("$top","250");
    let mut previous=HashMap::new();
    for entry in rows(db,"SELECT o.href,o.etag,CASE WHEN json_valid(e.metadata) THEN json_extract(e.metadata,'$.ms_join_url') END AS join_url
        FROM dav_objects o LEFT JOIN dav_links l ON l.object=o.id AND l.kind='events'
        LEFT JOIN events e ON e.id=l.item WHERE o.source=?",[id])? {
        previous.insert(s(&entry,"href").to_owned(),(s(&entry,"etag").to_owned(),s(&entry,"join_url").to_owned()));
    }
    let mut items=tempfile::tempfile()?;
    let mut keep=HashSet::new();
    let mut total=0usize;
    client.pages(url,c,|mut v|{
        total+=1;ensure!(total<=80000,"Zu viele Termine im gewählten Zeitraum.");
        if v["isCancelled"]!=true{
            let key=s(&v,"id");
            ensure!(!key.is_empty() && keep.insert(key.to_owned()),"Unvollständige Microsoft-Antwort.");
            let join=meet::join_url(&v);
            if previous.get(key).is_none_or(|(tag,old_link)|*tag!=version(&v) || !join.is_empty() && old_link!=join) {
                if meet::group(ms).is_some(){v["_sioni_group"]=(!writable(ms)).into();}
                wall_days(client,ms,&mut v)?;
                serde_json::to_writer(&mut items,&v)?;
                items.write_all(b"\n")?;
            }
        }
        if total%250==0{progress(json!({"label":format!("Microsoft · {total}")}));}
        Ok(())
    })?;
    let tx=db.unchecked_transaction()?;let mut count=0;
    items.rewind()?;
    for line in BufReader::new(items).lines(){
        ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
        if put(&tx,id,&serde_json::from_str(&line?)?)?.1{count+=1;}
    }
    let known=rows(&tx,"SELECT o.id,o.href FROM dav_objects o JOIN ms_event_times t ON t.object=o.id WHERE o.source=? AND t.start_utc<? AND (t.end_utc>? OR t.start_utc>=?)",params![id,hi,lo,lo])?;
    for old in known{
        if !keep.contains(s(&old,"href")){dav::remove_object(&tx,n(&old,"id"))?;count+=1;}
    }
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    tx.execute("UPDATE dav_sources SET last_sync=? WHERE id=?",params![store::now(),id])?;
    tx.execute("DELETE FROM ms_windows WHERE source=? AND stamp<unixepoch()-300",[id])?;
    tx.execute("INSERT OR REPLACE INTO ms_windows VALUES(?,?,?,unixepoch())",params![id,from.to_string(),until.to_string()])?;
    tx.commit()?;Ok(count)
}
pub fn sync(store:&Store,db:&Connection,ms:&Value,c:&AtomicBool,progress:&dyn Fn(Value))->Result<Value>{
    let today=Utc::now().date_naive();
    let count=refresh(store,db,ms,today-Days::new(35),today+Days::new(190),c,progress)?;
    Ok(json!({"count":count,"remaining":0,"issues":[]}))
}
pub fn range(store:&Store,a:&Value,c:&AtomicBool)->Result<Value>{
    let _guard=dav::DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    let db=store.db()?;
    let start=checked_date(s(a,"from"))?;let end=checked_date(s(a,"until"))?;
    ensure!(end>start && (end-start).num_days()<=125,"Ungültiger Kalenderzeitraum.");
    let from=start.checked_sub_days(Days::new(1)).context("Ungültiger Kalenderzeitraum.")?;
    let until=end.checked_add_days(Days::new(1)).context("Ungültiger Kalenderzeitraum.")?;
    let id=n(a,"id");let ms=source(&db,id)?.context("Kalenderquelle fehlt.")?;
    if dav::offline::queued(&db,id)? {return Ok(json!(0));}
    let cached:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM ms_windows WHERE source=? AND day_from<=? AND day_until>=? AND stamp BETWEEN unixepoch()-300 AND unixepoch())",params![id,from.to_string(),until.to_string()],|r|r.get(0))?;
    if cached{return Ok(json!(0));}
    Ok(json!(refresh(store,&db,&ms,from,until,c,&|_|{})?))
}
pub(crate) fn ensure_edit(ms:&Value,old:&Value,expected:&str)->Result<Value>{
    ensure!(writable(ms),"Dieser Kalender ist schreibgeschützt.");
    ensure!(!expected.is_empty() && expected==s(old,"etag"),"Die Version hat sich geändert oder ist schreibgeschützt. Bitte neu öffnen.");
    let body:Value=serde_json::from_str(s(old,"body"))?;
    ensure!(!read_only(&body),"Serien und Besprechungen bitte in Outlook bearbeiten.");
    Ok(body)
}
pub(crate) fn data_for(v:&Value,original:Option<&Value>)->Result<Value>{
    ensure!(!s(v,"title").trim().is_empty() && s(v,"recurrence").is_empty(),"Einzeltermin und Titel prüfen.");
    let all=store::on(&v["all_day"]);
    let time=|key:&str|->Result<Value>{
        let raw=s(v,key);let zone=if !all {"UTC"} else {
            original.filter(|old|old["isAllDay"]==true).map(|old|s(old,"originalStartTimeZone")).filter(|z|!z.is_empty()).unwrap_or(s(v,"ms_zone"))
        };
        let iso=if all {format!("{}T00:00:00",checked_date(raw)?)}else{
            chrono::DateTime::parse_from_rfc3339(raw)?.to_utc().format("%Y-%m-%dT%H:%M:%S").to_string()
        };
        Ok(json!({"dateTime":iso,"timeZone":if zone.is_empty(){"UTC"}else{zone}}))
    };
    let start=time("start")?;let end=time("end")?;
    ensure!(s(&end,"dateTime")>=s(&start,"dateTime") && (!all || end!=start),"Titel, Beginn und Ende prüfen.");
    let mut data=json!({"subject":s(v,"title"),"location":{"displayName":s(v,"location")},"start":start,"end":end,"isAllDay":all,
        "importance":match n(v,"priority"){1..=4=>"high",6..=9=>"low",_=>"normal"}});
    organizer::validate_status(v)?;
    if let Some(private)=v.get("calendar_private").filter(|p| !p.is_null()) {
        let private=store::on(private);
        let was_private=original.is_some_and(|o|matches!(s(o,"sensitivity"),"private"|"personal"|"confidential"));
        if private!=was_private {data["sensitivity"]=if private {"private".into()}else{"normal".into()};}
    }
    let show=s(v,"show_as");
    if !show.is_empty() && original.is_none_or(|old|s(old,"showAs")!=show) {
        data["showAs"]=show.into();
    }
    if let Some(old)=original{
        // Avoid rewriting a formatted body, a resolved location or an unchanged all-day time zone.
        let previous=fields(old)?;
        for (input,remote) in [("title","subject"),("location","location")]{
            if s(v,input)==s(&previous,input){data.as_object_mut().unwrap().remove(remote);}
        }
        if s(v,"start")==s(&previous,"start") && s(v,"end")==s(&previous,"end") && all==previous["all_day"]{
            for k in ["start","end","isAllDay"]{data.as_object_mut().unwrap().remove(k);}
        }
    }
    if let Some(old)=original.filter(|old|old["isOnlineMeeting"]==true) {
        // Graph embeds the actual conference in the HTML body. Never replace
        // it with Graph's plain-text projection when editing another field.
        ensure!(s(v,"description").replace("\r\n","\n")==s(&old["body"],"content").replace("\r\n","\n"),"Online-Besprechungstexte bitte in Outlook bearbeiten.");
    } else if original.is_none_or(|old|s(v,"description")!=s(&old["body"],"content")){
        data["body"]=json!({"contentType":"text","content":s(v,"description")});
    }
    if let Some(m)=v["reminder_minutes"].as_i64(){
        data["isReminderOn"]=(m>=0).into();
        if m>=0 {data["reminderMinutesBeforeStart"]=m.into();}
    }
    Ok(data)
}
pub fn save(store:&Store,db:&Connection,ms:&Value,v:&Value,old:Option<&Value>)->Result<i64>{
    ensure!(writable(ms),"Dieser Kalender ist schreibgeschützt.");
    let client=Client::new(oauth::graph_access(store,s(ms,"grant_id"))?)?;
    write_event(&client,db,ms,v,old)
}
fn write_event(client:&Client,db:&Connection,ms:&Value,v:&Value,old:Option<&Value>)->Result<i64>{
    ensure!(writable(ms),"Dieser Kalender ist schreibgeschützt.");
    upload(client,db,ms,v,old,None)
}
pub(crate) fn queued_save(store:&Store,db:&Connection,ms:&Value,v:&Value,old:Option<&Value>,object:i64)->Result<i64>{
    let client=Client::new(oauth::graph_access(store,s(ms,"grant_id"))?)?;
    upload(&client,db,ms,v,old,Some(object))
}
fn upload(client:&Client,db:&Connection,ms:&Value,v:&Value,old:Option<&Value>,queued:Option<i64>)->Result<i64>{
    ensure!(writable(ms),"Dieser Kalender ist schreibgeschützt.");
    if let Some(o)=old{meet::check_action(db,ms,o)?;}
    let original=old.map(|o|ensure_edit(ms,o,s(v,"dav_etag"))).transpose()?;
    let mut data=data_for(v,original.as_ref())?;
    group_edit::prepare(client,ms,v,&mut data)?;
    let id=n(ms,"source");
    if v["ms_teams_create"]==true {
        ensure!(old.is_none() && queued.is_none(),"Teams-Links lassen sich nur online für neue Termine erstellen.");
        meet::prepare_teams(db,id,v,&mut data)?;
    }
    let mut updated=if let Some(o)=old{
        let url=event_url(ms,s(o,"href"))?;
        let req=client.req("PATCH",&url).set("If-Match",s(o,"etag"));
        response(req.send_json(data))?;
        let mut selected=url;selected.query_pairs_mut().append_pair("$select",SELECT);
        let saved=client.get(&selected)?;
        ensure!(s(&saved,"id")==s(o,"href"),"Unvollständige Microsoft-Antwort.");
        saved
    }else{
        let token=uuid::Uuid::parse_str(s(v,"resource_token"))?;data["transactionId"]=token.to_string().into();
        meet::create_event(client,db,ms,data)?
    };
    wall_days(&client,ms,&mut updated)?;
    let tx=db.unchecked_transaction()?;
    if let Some(oid)=queued {
        if old.is_none() {
            ensure!(tx.execute("UPDATE dav_objects SET href=? WHERE id=? AND source=?",params![s(&updated,"id"),oid,id])?==1,"Kalenderquelle fehlt.");
        } else {ensure!(old.is_some_and(|o|s(o,"href")==s(&updated,"id")),"Unvollständige Microsoft-Antwort.");}
        ensure!(tx.execute("DELETE FROM offline_calendar WHERE object=?",[oid])?==1,"Bitte die Sammlung aktualisieren.");
    }
    let (local,_)=put(&tx,id,&updated)?;
    if queued.is_some(){crate::planning::save_event_reminder(&tx,local,None)?;}
    organizer::save_event_appearance(&tx,local,v)?;
    tx.commit()?;Ok(local)
}
pub fn delete(store:&Store,db:&Connection,ms:&Value,o:&Value,expected:&str)->Result<()>{
    ensure!(writable(ms),"Dieser Kalender ist schreibgeschützt.");
    let client=Client::new(oauth::graph_access(store,s(ms,"grant_id"))?)?;
    delete_event(&client,db,ms,o,expected)
}
fn delete_event(client:&Client,db:&Connection,ms:&Value,o:&Value,expected:&str)->Result<()>{
    meet::check_action(db,ms,o)?;
    ensure_edit(ms,o,expected)?;
    if let Some(group)=meet::group(ms){group_edit::verify(client,group)?;}
    response(client.req("DELETE",&event_url(ms,s(o,"href"))?).set("If-Match",expected).call())?;
    let tx=db.unchecked_transaction()?;dav::remove_object(&tx,n(o,"id"))?;tx.commit()?;Ok(())
}

#[path="ms_schedule.rs"]
pub(crate) mod schedule;

#[cfg(test)]
#[path="ms_calendar_tests.rs"]
mod tests;

#[cfg(test)]
mod availability_tests {
    use super::*;
    #[test]
    fn maps_provider_availability_both_ways() -> Result<()> {
        for status in ["free","busy","tentative","workingElsewhere","oof"] {
            let from=json!({"subject":"Team","showAs":status,"start":{"dateTime":"2028-04-04T09:00:00","timeZone":"UTC"},
                "end":{"dateTime":"2028-04-04T10:00:00","timeZone":"UTC"}});
            let record=fields(&from)?;
            assert_eq!(record["show_as"],status);
            assert_eq!(data_for(&record,None)?["showAs"],status);
            assert!(data_for(&record,Some(&from))?.get("showAs").is_none());
        }
        Ok(())
    }
}

#[path="ms_group_edit.rs"]
pub mod group_edit;
