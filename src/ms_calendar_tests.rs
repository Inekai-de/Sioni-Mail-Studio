use super::*;
use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, thread};

pub(super) struct Exchange { pub(super) method:&'static str, pub(super) status:u16, pub(super) body:Value }
pub(super) fn fixture(plan:Vec<Exchange>)->(Client,thread::JoinHandle<Vec<(String,String,Value)>>){
    let tcp=TcpListener::bind("127.0.0.1:0").unwrap();
    let url=Url::parse(&format!("http://{}",tcp.local_addr().unwrap())).unwrap();
    let handle=thread::spawn(move||{
        let mut records=Vec::new();
        tcp.set_nonblocking(true).unwrap();
        for exchange in plan {
            let start=Instant::now();
            let mut stream=loop{match tcp.accept(){
                Ok((s,_))=>break s,
                Err(e) if e.kind()==std::io::ErrorKind::WouldBlock && start.elapsed()<Duration::from_secs(15)=>thread::sleep(Duration::from_millis(10)),
                Err(e)=>panic!("fehlende lokale Testanfrage: {e}")
            }};
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
            let mut req=BufReader::new(&stream);
            let mut first=String::new();req.read_line(&mut first).unwrap();
            let method=first.split_whitespace().next().unwrap();
            assert_eq!(method,exchange.method);
            let mut header=String::new();
            loop{let mut line=String::new();req.read_line(&mut line).unwrap();if line=="\r\n" || line.is_empty(){break;}header+=&line;}
            assert!(header.to_lowercase().contains("authorization: bearer fixture"));
            let size=header.lines().filter_map(|line|line.split_once(':')).find(|(k,_)|k.eq_ignore_ascii_case("content-length")).map_or(0,|(_,v)|v.trim().parse().unwrap());
            let mut body=vec![0;size];req.read_exact(&mut body).unwrap();
            records.push((first,header,serde_json::from_slice(&body).unwrap_or(Value::Null)));
            let body=if exchange.status==204 {String::new()}else{exchange.body.to_string()};
            write!(stream,"HTTP/1.1 {} Response\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",exchange.status,body.len(),body).unwrap();
        }
        records
    });
    let mut client=Client::new("fixture".into()).unwrap();client.fixture=Some(url);(client,handle)
}
fn event(id:&str,tag:&str)->Value{
    json!({"id":id,"@odata.etag":format!("W/\"{tag}\""),"changeKey":tag,"subject":"Standortbesprechung",
        "start":{"dateTime":"2026-11-20T09:00:00.0000000","timeZone":"UTC"},"end":{"dateTime":"2026-11-20T10:00:00.0000000","timeZone":"UTC"},
        "type":"singleInstance","isOrganizer":true,"attendees":[],"location":{"displayName":"Raum 1"},"body":{"content":"Text","contentType":"text"},
        "isReminderOn":true,"reminderMinutesBeforeStart":15,"sensitivity":"private","importance":"high","showAs":"free"})
}
fn database()->(tempfile::TempDir,Store,Connection,Value){
    let tmp=tempfile::tempdir().unwrap();let st=Store::open(tmp.path()).unwrap();let db=st.db().unwrap();
    db.execute("INSERT INTO dav_sources(id,kind,name,url) VALUES(1,'events','Beruflich','https://graph.microsoft.com/v1.0/me/calendars/book')",[]).unwrap();
    db.execute("INSERT INTO ms_calendars(source,calendar_id,owner,editable,grant_id) VALUES(1,'book','office@example.test',1,'test')",[]).unwrap();
    let ms=source(&db,1).unwrap().unwrap();(tmp,st,db,ms)
}
fn run_sync(client:&Client,db:&Connection,ms:&Value)->Result<usize>{
    refresh_client(client,db,ms,checked_date("2026-11-01")?,checked_date("2026-12-01")?,&AtomicBool::new(false),&|_|{})
}
#[test]
fn pages_preserve_offline_cache_until_a_complete_calendar_view(){
    let (_dir,_store,db,ms)=database();
    let first=event("A","a");let mut other=event("B","b");other["type"]="exception".into();
    let next="https://graph.microsoft.com/v1.0/me/calendars/book/calendarView?$skip=1";
    let page1=json!({"value":[first],"@odata.nextLink":next});
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:page1.clone()},Exchange{method:"GET",status:200,body:json!({"value":[other]})}]);
    assert_eq!(run_sync(&client,&db,&ms).unwrap(),2);assert_eq!(thread.join().unwrap().len(),2);
    let before=organizer::list(&db,"events").unwrap();assert_eq!(before.len(),2);
    assert!(s(&before[0],"ical_raw").contains("CLASS:PRIVATE"));assert!(s(&before[0],"ical_raw").contains("TRANSP:TRANSPARENT"));
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:page1},Exchange{method:"GET",status:503,body:Value::Null}]);
    assert!(run_sync(&client,&db,&ms).is_err());thread.join().unwrap();
    assert_eq!(before,organizer::list(&db,"events").unwrap());
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:json!({"value":[first]})}]);
    assert_eq!(run_sync(&client,&db,&ms).unwrap(),1);thread.join().unwrap();
    let after=organizer::list(&db,"events").unwrap();assert_eq!(after.len(),1);assert_eq!(after[0]["id"],before[0]["id"]);
    let url=path(&["me","calendars","book","calendarView"]).unwrap();
    assert!(next_page(&url,"https://example.test/v1.0/me/calendars/book/calendarView").is_err());
    assert!(next_page(&url,"http://graph.microsoft.com/v1.0/me/calendars/book/calendarView").is_err());
    assert!(next_page(&url,"https://graph.microsoft.com/v1.0/me/messages").is_err());
}

#[test]
fn simple_events_create_patch_conflict_and_delete_by_server_version(){
    let (_dir,_store,db,ms)=database();
    let v=event("new","one");let mut edited=v.clone();edited["subject"]="Bearbeitet".into();edited["@odata.etag"]="W/\"two\"".into();edited["changeKey"]="two".into();
    let mut data=fields(&v).unwrap();data["resource_token"]=uuid::Uuid::new_v4().to_string().into();
    let (client,thread)=fixture(vec![Exchange{method:"POST",status:201,body:json!({"id":"new"})},Exchange{method:"GET",status:200,body:v}]);
    let id=write_event(&client,&db,&ms,&data,None).unwrap();let http=thread.join().unwrap();
    assert_eq!(http[0].2["transactionId"],data["resource_token"]);
    let lookup=||rows(&db,"SELECT * FROM dav_objects WHERE source=1 AND href='new'",[]).unwrap().remove(0);
    let old=lookup();data["title"]="Bearbeitet".into();data["dav_etag"]=old["etag"].clone();
    let (client,thread)=fixture(vec![Exchange{method:"PATCH",status:412,body:Value::Null}]);
    assert!(write_event(&client,&db,&ms,&data,Some(&old)).is_err());thread.join().unwrap();
    assert_eq!(old,lookup());
    let (client,thread)=fixture(vec![Exchange{method:"PATCH",status:200,body:edited.clone()},Exchange{method:"GET",status:200,body:edited}]);
    assert_eq!(write_event(&client,&db,&ms,&data,Some(&old)).unwrap(),id);
    let http=thread.join().unwrap();assert!(http[0].1.to_lowercase().contains("if-match: w/\"one\""));
    assert!(http[0].2.get("body").is_none() && http[0].2.get("start").is_none());
    let current=lookup();
    let (client,thread)=fixture(vec![Exchange{method:"DELETE",status:204,body:Value::Null}]);
    let mut read=ms.clone();read["editable"]=0.into();assert!(delete_event(&client,&db,&read,&current,s(&current,"etag")).is_err());
    assert!(delete_event(&client,&db,&ms,&current,"W/\"one\"").is_err());
    delete_event(&client,&db,&ms,&current,s(&current,"etag")).unwrap();thread.join().unwrap();assert!(organizer::list(&db,"events").unwrap().is_empty());
}
#[test]
fn all_day_original_zone_and_shared_read_only_occurrences_are_preserved(){
    let (_dir,_store,db,ms)=database();
    let mut day=event("day","one");day["type"]="occurrence".into();day["isAllDay"]=true.into();
    day["originalStartTimeZone"]="W. Europe Standard Time".into();
    day["start"]["dateTime"]="2026-11-19T23:00:00.0000000".into();day["end"]["dateTime"]="2026-11-20T23:00:00.0000000".into();
    let wall=json!({"changeKey":"one","start":{"dateTime":"2026-11-20T00:00:00","timeZone":"W. Europe Standard Time"},"end":{"dateTime":"2026-11-21T00:00:00","timeZone":"W. Europe Standard Time"}});
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:json!({"value":[day]})},Exchange{method:"GET",status:200,body:wall}]);
    run_sync(&client,&db,&ms).unwrap();let http=thread.join().unwrap();assert!(http[1].1.contains("W. Europe Standard Time"));
    let stored=organizer::list(&db,"events").unwrap().remove(0);assert_eq!(stored["start"],"2026-11-20");assert_eq!(stored["end"],"2026-11-21");
    let original=rows(&db,"SELECT * FROM dav_objects",[]).unwrap().remove(0);
    assert!(ensure_edit(&ms,&original,s(&original,"etag")).is_err());
    let (a,b):(String,String)=db.query_row("SELECT start_utc,end_utc FROM ms_event_times",[],|r|Ok((r.get(0)?,r.get(1)?))).unwrap();
    assert_eq!((a.as_str(),b.as_str()),("2026-11-19T23:00:00Z","2026-11-20T23:00:00Z"));
}
#[cfg(windows)]
#[test]
fn windows_calendar_selection_reconnects_and_releases_one_shared_grant(){
    let tmp=tempfile::tempdir().unwrap();let st=Store::open(tmp.path()).unwrap();let db=st.db().unwrap();
    let offer=||{
        let token=uuid::Uuid::new_v4().to_string();
        let grant=json!({"registration":{"provider":"MicrosoftCalendar"},"access_token":"grant-fixture","refresh_token":"renew-fixture","expires":Utc::now().timestamp()+3600});
        let books=vec![json!({"id":"private","name":"Privat","owner":"a@example.test","editable":true,"color":"lightGreen"}),
            json!({"id":"office","name":"Büro","owner":"b@example.test","editable":false,"color":"lightBlue"})];
        SESSIONS.lock().unwrap().insert(token.clone(),Pending{root:st.root.clone(),time:Instant::now(),account:"a@example.test".into(),grant,books});token
    };
    let result=install(&st,&json!({"session":offer(),"ids":["private","office"]})).unwrap();
    let first=result[0].as_i64().unwrap();let second=result[1].as_i64().unwrap();
    let a=source(&db,first).unwrap().unwrap();let b=source(&db,second).unwrap().unwrap();
    assert_eq!(a["grant_id"],b["grant_id"]);assert_eq!(b["editable"],0);
    let previous=s(&a,"grant_id");assert_eq!(oauth::graph_access(&st,previous).unwrap(),"grant-fixture");
    assert!(!std::fs::read_to_string(st.root.join("credentials.dpapi.json")).unwrap().contains("renew-fixture"));
    let new=install(&st,&json!({"session":offer(),"ids":["private"]})).unwrap();assert_eq!(new[0],first);
    let a=source(&db,first).unwrap().unwrap();let current=s(&a,"grant_id");assert_ne!(current,previous);
    assert!(profile::secret(&st.root,&format!("ms-calendar:{previous}")).unwrap().is_some());
    dav::disconnect(&st,second).unwrap();
    assert!(profile::secret(&st.root,&format!("ms-calendar:{previous}")).unwrap().is_none());
    assert_eq!(oauth::graph_access(&st,current).unwrap(),"grant-fixture");
    dav::disconnect(&st,first).unwrap();assert!(profile::secret(&st.root,&format!("ms-calendar:{current}")).unwrap().is_none());
}

#[test]
fn offline_calendar_graph_replay_preserves_id_privacy_and_read_only_guards() -> Result<()> {
    let (_dir,store,db,ms)=database();
    store::set(&db,"work_offline",&json!(true))?;
    let token=uuid::Uuid::new_v4().to_string();
    let mut data=json!({"title":"Privat","start":"2026-11-20T09:00:00Z","end":"2026-11-20T10:00:00Z","resource_token":token,"dav_source":1,"calendar_private":true,"meeting_type":"hybrid"});
    db.execute("UPDATE ms_calendars SET editable=0",[])?;
    assert!(dav::save_item(&store,"events",&data).is_err());
    db.execute("UPDATE ms_calendars SET editable=1",[])?;
    let id=dav::save_item(&store,"events",&data)?;
    let queued=||->Result<Value>{store::one(&db,"SELECT * FROM offline_calendar",[])};
    let read=||->Result<Value>{Ok(organizer::list(&db,"events")?.remove(0))};
    let mut edit=read()?;
    edit["title"]="Termin".into();edit["resource_token"]=uuid::Uuid::new_v4().to_string().into();
    assert_eq!(dav::save_item(&store,"events",&edit)?,id);
    assert!(dav::save_item(&store,"events",&edit).is_err());
    let q=queued()?;
    let object=n(&q,"object");
    let payload:Value=serde_json::from_str(s(&q,"payload"))?;
    assert_eq!(payload["resource_token"],token);
    let mut v=event("actual","one");v["subject"]="Termin".into();
    let (client,thread)=fixture(vec![Exchange{method:"POST",status:201,body:json!({"id":"actual"})},Exchange{method:"GET",status:200,body:v.clone()}]);
    assert_eq!(upload(&client,&db,&ms,&payload,None,Some(object))?,id);
    let http=thread.join().unwrap();
    assert_eq!(http[0].2["sensitivity"],"private");
    assert_eq!(http[0].2["transactionId"],token);
    assert!(queued().is_err());
    let prior=read()?;
    assert_eq!(prior["meeting_type"],"hybrid");
    assert!(s(&prior,"ical_raw").contains("CLASS:PRIVATE"));
    assert!(data_for(&prior,Some(&v))?.get("sensitivity").is_none());
    data=prior;
    data["calendar_private"]=false.into();
    assert_eq!(dav::save_item(&store,"events",&data)?,id);
    let q=queued()?;
    assert_eq!(q["expected"],"W/\"one\"");
    let payload:Value=serde_json::from_str(s(&q,"payload"))?;
    let mut old=store::one(&db,"SELECT * FROM dav_objects WHERE id=?",[object])?;
    old["etag"]=q["expected"].clone();
    let (client,thread)=fixture(vec![Exchange{method:"PATCH",status:412,body:Value::Null}]);
    assert!(upload(&client,&db,&ms,&payload,Some(&old),Some(object)).is_err());
    let http=thread.join().unwrap();
    assert_eq!(http[0].2["sensitivity"],"normal");
    assert!(http[0].1.to_lowercase().contains("if-match: w/\"one\""));
    assert_eq!(queued()?,q);
    let handle=dav::offline::list(&db)?[0].clone();
    dav::offline::cancel(&db,&handle)?;
    let restored=read()?;
    assert!(organizer::is_private(&restored));
    dav::delete_item(&store,"events",id,s(&restored,"dav_etag"))?;
    assert_eq!(queued()?["op"],"delete");
    assert!(organizer::list(&db,"events")?.is_empty());
    let (client,thread)=fixture(vec![Exchange{method:"DELETE",status:204,body:Value::Null}]);
    delete_event(&client,&db,&ms,&old,s(&old,"etag"))?;
    assert!(thread.join().unwrap()[0].1.to_lowercase().contains("if-match: w/\"one\""));
    assert!(queued().is_err());
    let mut meeting=event("meeting","two");
    meeting["attendees"]=json!([{"type":"required"}]);
    let (id,_)=put(&db,1,&meeting)?;
    assert!(dav::delete_item(&store,"events",id,"W/\"two\"").is_err());
    assert!(queued().is_err());
    Ok(())
}

#[test]
fn offline_calendar_revoked_authority_stops_before_transport() -> Result<()> {
    let (_dir,store,db,_)=database();
    store::set(&db,"work_offline",&json!(true))?;
    let item=json!({"title":"Privat","start":"2026-11-20T09:00:00Z","end":"2026-11-20T10:00:00Z",
                    "resource_token":uuid::Uuid::new_v4().to_string(),"dav_source":1});
    let id=dav::save_item(&store,"events",&item)?;
    db.execute("UPDATE ms_calendars SET editable=0",[])?;
    store::set(&db,"work_offline",&json!(false))?;
    let cancel=AtomicBool::new(false);
    assert_eq!(dav::offline::resume(&store,&cancel,&json!({}))?["applied"],0);
    let queued=dav::offline::list(&db)?[0].clone();
    assert_eq!(queued["item"],id);
    assert_eq!(queued["error"],"Dieser Kalender ist schreibgeschützt.");
    assert_eq!(queued["attempted"],1);
    assert!(dav::disconnect(&store,1).is_err());
    dav::offline::cancel(&db,&queued)?;
    assert!(!dav::offline::queued(&db,1)?);
    Ok(())
}

#[test]
fn group_calendar_checks_id_and_unified_group_then_reads_only_its_view()->Result<()> {
    let guid="1998ac76-fc3e-454d-8030-a732fe84d122";
    let args=json!({"tenant":"organizations","write":false,"group_id":guid});
    assert_eq!(meet::group_requested(&args)?.as_deref(),Some(guid));
    for (field,wrong) in [("tenant",json!("consumers")),("write",json!(true)),("group_id",json!("../me")),("group_id",json!(uuid::Uuid::nil().to_string()))] {
        let mut bad=args.clone();bad[field]=wrong;
        assert!(meet::group_requested(&bad).is_err());
    }
    let (_dir,_store,db,mut ms)=database();
    let (client,thread)=fixture(vec![
        Exchange{method:"GET",status:200,body:json!({"id":guid,"displayName":"Team Nord","groupTypes":["Unified"],"mail":"north@example.test"})},
        Exchange{method:"GET",status:200,body:json!({"value":[]})},
        Exchange{method:"GET",status:200,body:json!({"value":[event("group_event","g1")]})}]);
    let book=meet::group_book(&client,guid)?;
    assert_eq!(book["editable"],false);
    assert_eq!(book["name"],"Team Nord");
    ms["calendar_id"]=book["id"].clone();
    assert_eq!(run_sync(&client,&db,&ms)?,1);
    let reqs=thread.join().unwrap();
    assert!(reqs[0].0.contains(&format!("/groups/{guid}?")));
    for req in &reqs[1..] {assert!(req.0.contains(&format!("/groups/{guid}/calendarView?")));}
    // Marker blocks writes even if an old/imported editable flag is inconsistent.
    assert!(write_event(&client,&db,&ms,&json!({}),None).is_err());
    let first=path(&["groups",guid,"calendarView"])?;
    assert!(next_page(&first,"https://graph.microsoft.com/v1.0/me/calendarView?skip=1").is_err());
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:json!({"id":guid,"displayName":"Security","groupTypes":[]})}]);
    assert!(meet::group_book(&client,guid).is_err());thread.join().unwrap();
    Ok(())
}

#[test]
fn teams_default_requires_provider_and_edit_rights_and_survives_reopen()->Result<()> {
    let (_dir,store,db,ms)=database();
    let config=json!({"id":1,"enabled":true});
    assert!(teams_default(&db,&config).is_err());
    let book=json!({"canEdit":true,"allowedOnlineMeetingProviders":["teamsForBusiness"]});
    assert!(!meet::offers_teams(&json!({"canEdit":false,"allowedOnlineMeetingProviders":["teamsForBusiness"]})));
    assert!(!meet::offers_teams(&json!({"canEdit":true,"allowedOnlineMeetingProviders":["skypeForBusiness"]})));
    let (client,thread)=fixture(vec![Exchange{method:"GET",status:200,body:book}]);
    meet::discover(&db,&ms,&client)?;meet::discover(&db,&ms,&client)?;
    assert!(thread.join().unwrap()[0].0.contains("allowedOnlineMeetingProviders"));
    assert_eq!(teams_default(&db,&config)?,true);
    let current=||->Result<bool>{Ok(store.db()?.query_row("SELECT enabled FROM ms_meeting_options WHERE source=1",[],|r|r.get(0))?)};
    assert!(current()?);
    meet::capability(&db,1,true)?;assert!(current()?);
    meet::capability(&db,1,false)?;assert!(!current()?);
    meet::capability(&db,1,true)?;
    db.execute("UPDATE ms_calendars SET editable=0",[])?;
    assert!(teams_default(&db,&config).is_err());
    db.execute("UPDATE ms_calendars SET editable=1,calendar_id='group:foo'",[])?;
    assert!(teams_default(&db,&config).is_err());
    Ok(())
}

#[test]
fn teams_new_event_retry_only_reads_back_the_existing_graph_link()->Result<()> {
    let (_dir,store,db,ms)=database();
    meet::capability(&db,1,true)?;
    let link="https://teams.microsoft.com/l/meetup-join/test?key=one";
    let mut ev=event("confirmed","one");
    ev["isOnlineMeeting"]=true.into();
    ev["onlineMeetingProvider"]="teamsForBusiness".into();
    ev["onlineMeeting"]=json!({"joinUrl":link});
    let mut input=fields(&ev)?;
    input["ms_teams_create"]=true.into();
    input["resource_token"]=uuid::Uuid::new_v4().to_string().into();
    let (client,thread)=fixture(vec![
        Exchange{method:"POST",status:201,body:json!({"id":"confirmed"})},
        Exchange{method:"GET",status:503,body:Value::Null},
        Exchange{method:"GET",status:200,body:ev}]);
    assert!(write_event(&client,&db,&ms,&input,None).is_err());
    let mut modified=input.clone();modified["title"]="Something else".into();
    assert!(write_event(&client,&db,&ms,&modified,None).is_err());
    let id=write_event(&client,&store.db()?,&ms,&input,None)?;
    let http=thread.join().unwrap();
    assert_eq!(http.len(),3);
    assert_eq!(http[0].2["transactionId"],input["resource_token"]);
    assert_eq!(http[0].2["isOnlineMeeting"],true);
    assert_eq!(http[0].2["onlineMeetingProvider"],"teamsForBusiness");
    assert!(http[0].2.get("attendees").is_none());
    assert!(http[2].0.contains("/events/confirmed?") && http[2].0.contains("onlineMeeting"));
    let items=organizer::list(&db,"events")?;
    assert_eq!(items.len(),1);assert_eq!(items[0]["id"],id);
    let meta:Value=serde_json::from_str(s(&items[0],"metadata"))?;
    assert_eq!(meta["ms_join_url"],link);
    Ok(())
}

#[test]
fn teams_link_safety_and_static_room_preservation()->Result<()> {
    let (_dir,_store,db,_ms)=database();
    meet::capability(&db,1,true)?;
    for v in [json!({"description":"Mein Raum https://example.test/1"}),json!({"location":"https://example.test/2"}),
        json!({"attendees":["someone"]}),json!({"all_day":true}),json!({"in_person":true}),json!({"meeting_type":"onsite"})] {
        assert!(meet::prepare_teams(&db,1,&v,&mut json!({})).is_err());
    }
    for link in ["http://teams.microsoft.com/a","https://teams.microsoft.com.example.test/a","https://example@teams.microsoft.com","javascript:void(0)"] {
        assert_eq!(meet::join_url(&json!({"onlineMeeting":{"joinUrl":link}})),"");
    }
    let mut original=event("online","etag");
    original["isOnlineMeeting"]=true.into();
    original["body"]["content"]="Join\r\nmeeting".into();
    let mut v=fields(&original)?;
    v["description"]="Join\nmeeting".into();
    assert!(data_for(&v,Some(&original))?.get("body").is_none());
    v["description"]="unrelated".into();
    assert!(data_for(&v,Some(&original)).is_err());
    Ok(())
}

#[test]
fn group_install_is_read_only_and_rejects_unoffered_calendar_keys()->Result<()> {
    let (_dir,store,db,_ms)=database();
    let session=uuid::Uuid::new_v4().to_string();
    let group="group:fd9a9fc4-5cb7-4e51-89c8-8d81dc59cc27";
    let book=json!({"name":"Marketing","id":group,"owner":"marketing@example.test","editable":false,"teams":false});
    SESSIONS.lock().unwrap().insert(session.clone(),Pending{
        root:store.root.clone(),time:Instant::now(),account:"office@example.test".into(),
        grant:json!({"registration":{"group":true}}),books:vec![book]});
    assert!(install(&store,&json!({"session":session,"ids":["other"]})).is_err());
    // The test runner may use Linux. Supply a fixture instead of Windows DPAPI.
    let sources=install_with_vault(&store,&json!({"session":session,"ids":[group],"editable":true}),|root,key,grant|{
        assert_eq!(root,store.root.as_path());
        assert!(key.starts_with("ms-calendar:"));
        assert_eq!(serde_json::from_str::<Value>(grant.unwrap())?["registration"]["group"],true);
        Ok(())
    })?;
    assert_eq!(sources.as_array().unwrap().len(),1);
    let id=sources[0].as_i64().unwrap();
    let src=source(&db,id)?.unwrap();
    assert_eq!(src["calendar_id"],group);
    assert_eq!(src["editable"],0);
    assert!(teams_default(&db,&json!({"id":id,"enabled":true})).is_err());
    assert!(install(&store,&json!({"session":session,"ids":[group]})).is_err());
    Ok(())
}

#[test]
fn late_join_url_arrives_without_new_graph_etag_and_preserves_existing_row()->Result<()> {
    let (_dir,_store,db,ms)=database();
    let mut ev=event("pending","stable");
    ev["isOnlineMeeting"]=true.into();
    let (id,created)=put(&db,1,&ev)?;
    assert!(created);
    let link="https://teams.microsoft.com/l/meetup-join/later";
    ev["onlineMeeting"]=json!({"joinUrl":link});
    let (client,thread)=fixture((0..2).map(|_|Exchange{method:"GET",status:200,body:json!({"value":[ev]})}).collect());
    assert_eq!(run_sync(&client,&db,&ms)?,1);
    assert_eq!(run_sync(&client,&db,&ms)?,0);
    thread.join().unwrap();
    let items=organizer::list(&db,"events")?;
    assert_eq!(items.len(),1);assert_eq!(items[0]["id"],id);
    let meta:Value=serde_json::from_str(s(&items[0],"metadata"))?;
    assert_eq!(meta["ms_join_url"],link);
    Ok(())
}
