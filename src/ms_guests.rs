// Invitations, organizer updates and cancellations have externally visible
// effects. No action below is part of an ordinary event save or offline replay.
use super::*;

const HOST:&str="Nur eigene Teams-Einzeltermine in einem beschreibbaren Microsoft-Kalender sind zulässig.";
const STALE:&str="Die Besprechung hat sich geändert. Bitte den Kalender aktualisieren und die Vorschau erneut öffnen.";
const INVALID:&str="Bitte gültige, eindeutige Gastadressen ohne die eigene Adresse eingeben.";
const SENT:&str="Für diese Terminversion wurde bereits ein Versand versucht. Bitte den Status in Microsoft prüfen und den Kalender aktualisieren.";
const CONFIRM:&str="Bitte zuerst die aktuelle Versandvorschau bestätigen.";
const TIME:&str="Bitte einen geänderten Zeitraum mit Ende nach Beginn wählen.";

struct Preview {
    root:PathBuf, at:Instant, id:i64, source:i64, object:i64,
    grant:String, old:Value, patch:Value, cancel:bool,
}
static PENDING:LazyLock<Mutex<HashMap<String,Preview>>>=LazyLock::new(||Mutex::new(HashMap::new()));
struct Event {ms:Value, obj:Value, info:Value, pending:bool}
fn summary(ms:&Value,v:&Value,fresh:bool)->Result<Value>{
    let owner=s(ms,"owner").trim().to_lowercase();
    let organizer=s(&v["organizer"]["emailAddress"],"address").trim().to_lowercase();
    ensure!(writable(ms) && group(ms).is_none() && !owner.is_empty() && owner==s(ms,"username").to_lowercase()
        && (organizer==owner || !fresh && organizer.is_empty())
        && v["isOrganizer"]==true && v["isCancelled"]!=true && s(v,"type")=="singleInstance"
        && v["isAllDay"]!=true && v["isOnlineMeeting"]==true && s(v,"onlineMeetingProvider")=="teamsForBusiness"
        && !join_url(v).is_empty() && !version(v).is_empty(),HOST);
    let mut result=json!({"href":s(v,"id"),"etag":version(v),"owner":owner,
        "subject":s(v,"subject"),"start":stamp(&v["start"],false)?,"end":stamp(&v["end"],false)?,
        "link":join_url(v),"location":s(&v["location"],"displayName"),
        "description":s(&v["body"],"content").replace("\r\n","\n"),
        "required":[],"optional":[],"resource":[]});
    for p in v["attendees"].as_array().context(HOST)? {
        let role=s(p,"type");
        let address=s(&p["emailAddress"],"address").trim().to_lowercase();
        ensure!(matches!(role,"required"|"optional"|"resource") && address.parse::<lettre::Address>().is_ok(),HOST);
        result[role].as_array_mut().unwrap().push(address.into());
    }
    for role in ["required","optional","resource"] {
        result[role].as_array_mut().unwrap().sort_by(|a,b|a.as_str().cmp(&b.as_str()));
    }
    Ok(result)
}
fn attempted(db:&Connection,ms:&Value,obj:&Value)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM ms_guest_actions WHERE source=? AND href=? AND etag=?)",
        params![n(ms,"source"),s(obj,"href"),s(obj,"etag")],|r|r.get(0))?)
}
pub(crate) fn check_action(db:&Connection,ms:&Value,obj:&Value)->Result<()> {
    ensure!(!attempted(db,ms,obj)?,SENT);
    Ok(())
}
fn local(db:&Connection,id:i64)->Result<Event>{
    let obj=rows(db,"SELECT o.id,o.source,o.href,o.etag,o.body FROM dav_objects o JOIN dav_links l ON l.object=o.id
        WHERE l.item=? AND l.kind='events' AND NOT EXISTS(SELECT 1 FROM offline_calendar q WHERE q.object=o.id)",[id])?.pop().context(HOST)?;
    let ms=rows(db,"SELECT m.*,s.username FROM ms_calendars m JOIN dav_sources s ON s.id=m.source WHERE m.source=?",
        [n(&obj,"source")])?.pop().context(HOST)?;
    let info=summary(&ms,&serde_json::from_str(s(&obj,"body"))?,false)?;
    ensure!(info["href"]==obj["href"] && info["etag"]==obj["etag"],STALE);
    let pending=attempted(db,&ms,&obj)?;
    Ok(Event{ms,obj,info,pending})
}
fn attended(info:&Value)->bool{
    ["required","optional","resource"].iter().any(|k|info[*k].as_array().is_some_and(|a|!a.is_empty()))
}
fn plan(info:&Value,a:&Value)->Result<(Value,Value)>{
    let mut review=info.clone();
    review["action"]=a["action"].clone();
    let mut patch=json!({});
    match s(a,"action") {
        "invite" if !attended(info)=>{
            let mut used=HashSet::from([s(info,"owner").to_lowercase()]);
            let mut guests=Vec::new();
            for role in ["required","optional"] {
                for raw in a[role].as_array().context(INVALID)? {
                    let addr=raw.as_str().context(INVALID)?.trim().to_lowercase();
                    ensure!(addr.parse::<lettre::Address>().is_ok() && !addr.chars().any(|c|c.is_control()) && used.insert(addr.clone()),INVALID);
                    guests.push(json!({"type":role,"emailAddress":{"address":addr}}));
                    review[role].as_array_mut().unwrap().push(addr.into());
                }
            }
            ensure!(!guests.is_empty(),INVALID);
            patch["attendees"]=Value::Array(guests);
        }
        "move" if attended(info)=>{
            review["old_start"]=info["start"].clone();review["old_end"]=info["end"].clone();
            for key in ["start","end"] {
                let t=chrono::DateTime::parse_from_rfc3339(s(a,key)).context(TIME)?.to_utc();
                let raw=t.format("%Y-%m-%dT%H:%M:%S").to_string();
                patch[key]=json!({"dateTime":raw,"timeZone":"UTC"});
                review[key]=format!("{raw}Z").into();
            }
            ensure!(s(&review,"start")<s(&review,"end") && (info["start"]!=review["start"] || info["end"]!=review["end"]),TIME);
        }
        "cancel" if attended(info)=>{
            let comment=s(a,"comment").trim();
            review["comment"]=comment.into();patch["comment"]=comment.into();
        }
        _=>bail!(HOST)
    }
    Ok((review,patch))
}
fn preview(store:&Store,db:&Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    let e=local(db,id)?;
    ensure!(!e.pending,SENT);
    ensure!(s(a,"etag")==s(&e.info,"etag"),STALE);
    let (mut review,patch)=plan(&e.info,a)?;
    let token=uuid::Uuid::new_v4().to_string();
    let mut cache=PENDING.lock().unwrap_or_else(|e|e.into_inner());
    cache.retain(|_,p|p.at.elapsed()<Duration::from_secs(600) && (p.root!=store.root || p.id!=id));
    cache.insert(token.clone(),Preview{root:store.root.clone(),at:Instant::now(),id,source:n(&e.ms,"source"),
        object:n(&e.obj,"id"),grant:s(&e.ms,"grant_id").to_owned(),old:e.info,patch,cancel:s(a,"action")=="cancel"});
    review["ticket"]=token.into();
    Ok(review)
}
fn take(store:&Store,a:&Value)->Result<Preview>{
    ensure!(a["confirmed"]==true,CONFIRM);
    let p=PENDING.lock().unwrap_or_else(|e|e.into_inner()).remove(s(a,"ticket")).context(CONFIRM)?;
    ensure!(p.root==store.root && p.id==n(a,"id") && p.at.elapsed()<Duration::from_secs(600),CONFIRM);
    Ok(p)
}
fn current(db:&Connection,p:&Preview)->Result<Event>{
    ensure!(!crate::inbox_focus::offline(db)?,"Bitte zuerst die Internetverbindung herstellen.");
    let e=local(db,p.id)?;
    ensure!(!e.pending,SENT);
    ensure!(n(&e.obj,"id")==p.object && e.info==p.old && n(&e.ms,"source")==p.source && s(&e.ms,"grant_id")==p.grant,STALE);
    Ok(e)
}
fn send(client:&Client,db:&Connection,p:&Preview)->Result<Value>{
    let ev=current(db,p)?;
    let href=s(&p.old,"href");let tag=s(&p.old,"etag");
    let mut url=event_url(&ev.ms,href)?;
    let mut selected=url.clone();selected.query_pairs_mut().append_pair("$select",SELECT);
    // Always check the live organizer, guest list, link and exact server version.
    let live=client.get(&selected)?;
    ensure!(summary(&ev.ms,&live,true)?==p.old,STALE);
    if p.cancel{url.path_segments_mut().map_err(|_|anyhow!(HOST))?.push("cancel");}
    ensure!(!crate::inbox_focus::offline(db)?,"Bitte zuerst die Internetverbindung herstellen.");
    // Commit before network I/O. Transport failures may occur after Graph
    // processes the request. Never resend an ambiguous action on restart.
    ensure!(db.execute("INSERT OR IGNORE INTO ms_guest_actions VALUES(?,?,?)",params![p.source,href,tag])?==1,SENT);
    let reply=client.req(if p.cancel{"POST"}else{"PATCH"},&url).set("If-Match",tag).send_json(p.patch.clone());
    if let Err(ureq::Error::Status(400|401|403|404|409|412|422|429,_))=&reply {
        db.execute("DELETE FROM ms_guest_actions WHERE source=? AND href=? AND etag=?",params![p.source,href,tag])?;
    } else if reply.is_err() {
        bail!(SENT);
    }
    response(reply)?;
    let update=||->Result<()>{
        if p.cancel {
            let tx=db.unchecked_transaction()?;
            dav::remove_object(&tx,p.object)?;tx.commit()?;
        } else {
            let changed=client.get(&selected)?;
            ensure!(s(&changed,"id")==href && version(&changed)!=tag && changed["isCancelled"]!=true,STALE);
            let confirmed=summary(&ev.ms,&changed,true)?;
            ensure!(attended(&confirmed),STALE);
            if p.patch.get("start").is_some(){
                for k in ["start","end"] {ensure!(stamp(&p.patch[k],false)?==s(&confirmed,k),STALE);}
            }
            let tx=db.unchecked_transaction()?;
            put(&tx,p.source,&changed)?;tx.commit()?;
        }
        Ok(())
    };
    Ok(json!({"accepted":true,"pending":update().is_err()}))
}
pub(crate) fn guests(store:&Store,db:&Connection,a:&Value)->Result<Value>{
    let _guard=dav::DAV_IO.lock().unwrap_or_else(|e|e.into_inner());
    match s(a,"op"){
        "details"=>{
            let mut e=local(db,n(a,"id"))?;
            e.info["pending"]=e.pending.into();
            Ok(e.info)
        }
        "preview"=>preview(store,db,a),
        "send"=>{
            let p=take(store,a)?;
            current(db,&p)?;
            let client=Client::new(oauth::graph_access(store,&p.grant)?)?;
            send(&client,db,&p)
        }
        _=>bail!(CONFIRM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ms_calendar::tests::{fixture,Exchange};
    const HOST_ADDR:&str="office@example.test";
    fn db()->Result<(tempfile::TempDir,Store,Connection)>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO dav_sources(id,kind,name,url,username) VALUES(1,'events','Work','https://graph.microsoft.com/v1.0/me/calendars/book',?)",[HOST_ADDR])?;
        db.execute("INSERT INTO ms_calendars VALUES(1,'book',?,1,'test')",[HOST_ADDR])?;
        Ok((dir,store,db))
    }
    fn event(tag:&str,guests:bool)->Value{
        let mut v=json!({"id":"private","changeKey":tag,"subject":"Standort","isOnlineMeeting":true,
            "onlineMeetingProvider":"teamsForBusiness","onlineMeeting":{"joinUrl":"https://teams.microsoft.com/l/meetup-join/test"},
            "isOrganizer":true,"organizer":{"emailAddress":{"address":HOST_ADDR}},"type":"singleInstance",
            "start":{"dateTime":"2028-07-26T09:00:00","timeZone":"UTC"},
            "end":{"dateTime":"2028-07-26T10:00:00","timeZone":"UTC"},"attendees":[]});
        if guests{
            v["attendees"]=json!([{"type":"required","emailAddress":{"address":"one@example.test"}},
                {"type":"optional","emailAddress":{"address":"two@example.test"}}]);
        }
        v
    }
    fn invite(id:i64,v:&Value)->Value{
        json!({"op":"preview","id":id,"etag":version(v),"action":"invite","required":["ONE@EXAMPLE.TEST"],"optional":["two@example.test"]})
    }
    fn confirmed(store:&Store,db:&Connection,a:&Value)->Result<Preview>{
        let view=preview(store,db,a)?;
        take(store,&json!({"id":a["id"],"ticket":view["ticket"],"confirmed":true}))
    }
    fn get(body:Value)->Exchange{Exchange{method:"GET",body,status:200}}

    #[test]
    fn only_a_confirmed_preview_can_patch_an_empty_guest_list_once()->Result<()>{
        let (_dir,store,db)=db()?;
        let v=event("one",false);
        let id=put(&db,1,&v)?.0;
        let view=guests(&store,&db,&invite(id,&v))?;
        assert_eq!(view["link"],v["onlineMeeting"]["joinUrl"]);
        assert_eq!(view["start"],"2028-07-26T09:00:00Z");
        assert_eq!(view["optional"][0],"two@example.test");
        let mut args=json!({"id":id,"ticket":view["ticket"],"required":["bad@example.test"]});
        assert!(take(&store,&args).is_err());
        args["confirmed"]=true.into();
        let p=take(&store,&args)?;
        assert!(take(&store,&args).is_err());
        let next=event("invited",true);
        let (client,thread)=fixture(vec![get(v),Exchange{method:"PATCH",status:200,body:next.clone()},get(next.clone())]);
        assert_eq!(send(&client,&db,&p)?,json!({"accepted":true,"pending":false}));
        let http=thread.join().unwrap();
        assert_eq!(http[1].2,json!({"attendees":next["attendees"]}));
        assert!(http[1].1.to_lowercase().contains("if-match: w/\"one\""));
        assert!(current(&db,&p).is_err());
        assert!(preview(&store,&db,&invite(id,&next)).is_err());
        assert!(read_only(&next));
        Ok(())
    }

    #[test]
    fn move_preserves_body_guests_and_link_then_cancel_notifies_all()->Result<()>{
        let (_dir,store,db)=db()?;
        let v=event("initial",true);
        let id=put(&db,1,&v)?.0;
        let args=json!({"id":id,"etag":version(&v),"action":"move","start":"2028-07-27T18:00:00+02:00","end":"2028-07-27T19:00:00+02:00"});
        let view=preview(&store,&db,&args)?;
        assert_eq!(view["start"],"2028-07-27T16:00:00Z");
        assert_eq!(view["old_end"],"2028-07-26T10:00:00Z");
        let p=confirmed(&store,&db,&args)?;
        let mut changed=event("moved",true);
        changed["start"]=p.patch["start"].clone();changed["end"]=p.patch["end"].clone();
        let (client,thread)=fixture(vec![get(v),Exchange{method:"PATCH",status:200,body:changed.clone()},get(changed.clone()),
             get(changed.clone()),Exchange{method:"POST",status:202,body:Value::Null}]);
        assert_eq!(send(&client,&db,&p)?["pending"],false);
        let cancel=confirmed(&store,&db,&json!({"id":id,"etag":version(&changed),"action":"cancel","comment":"Entfällt"}))?;
        assert_eq!(send(&client,&db,&cancel)?["pending"],false);
        let http=thread.join().unwrap();
        assert_eq!(http[1].2,json!({"start":changed["start"],"end":changed["end"]}));
        assert!(http[4].0.contains("/me/calendars/book/events/private/cancel "));
        assert_eq!(http[4].2,json!({"comment":"Entfällt"}));
        assert!(organizer::list(&db,"events")?.is_empty());
        Ok(())
    }

    #[test]
    fn unverified_or_stale_organizer_invalid_recipients_and_offline_cannot_send()->Result<()>{
        let (_dir,store,db)=db()?;
        let v=event("one",false);
        let id=put(&db,1,&v)?.0;
        for addr in [HOST_ADDR,"invalid","One@example.test","bad\naddr@example.test"] {
            let mut a=invite(id,&v);a["optional"]=json!([addr]);
            assert!(preview(&store,&db,&a).is_err());
        }
        let p=confirmed(&store,&db,&invite(id,&v))?;
        store::set(&db,"work_offline",&json!(true))?;
        assert!(current(&db,&p).is_err());
        store::set(&db,"work_offline",&json!(false))?;
        for (key,bad) in [("isOrganizer",json!(false)),("organizer",json!({"emailAddress":{"address":"other@example.test"}})),
            ("changeKey",json!("later")),("type",json!("occurrence")),("isCancelled",json!(true))] {
            let mut live=v.clone();live[key]=bad;
            let (client,thread)=fixture(vec![get(live)]);
            assert!(send(&client,&db,&p).is_err());
            assert_eq!(thread.join().unwrap().len(),1);
        }
        db.execute("UPDATE ms_calendars SET editable=0",[])?;
        assert!(current(&db,&p).is_err());
        db.execute("UPDATE ms_calendars SET editable=1,calendar_id='group:test'",[])?;
        assert!(current(&db,&p).is_err());
        Ok(())
    }

    #[test]
    fn failed_readback_or_ambiguous_network_result_never_retries_guest_write()->Result<()>{
        for status in [200,503] {
            let (_dir,store,db)=db()?;
            let v=event("one",false);
            let id=put(&db,1,&v)?.0;
            let p=confirmed(&store,&db,&invite(id,&v))?;
            let mut steps=vec![get(v.clone()),Exchange{method:"PATCH",status,body:Value::Null}];
            if status==200 {steps.push(Exchange{method:"GET",status:503,body:Value::Null});}
            let (client,thread)=fixture(steps);
            let result=send(&client,&db,&p);
            if status==200{assert_eq!(result?["pending"],true);}else{assert!(result.is_err());}
            assert_eq!(thread.join().unwrap().iter().filter(|r|r.0.starts_with("PATCH")).count(),1);
            assert!(preview(&store,&store.db()?,&invite(id,&v)).is_err());
            let e=local(&db,id)?;
            assert!(e.pending && check_action(&db,&e.ms,&e.obj).is_err());
        }
        Ok(())
    }
}
