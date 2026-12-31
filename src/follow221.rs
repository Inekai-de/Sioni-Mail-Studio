use super::*;

pub(super) fn create(db:&Connection,a:&Value)->Result<Value>{
    let version:i64=db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get(0))?;
    ensure!(version==n(a,"revision"),CHANGED);
    let id=n(a,"source221");
    let mut row=if id>0 { get(db,id)?.context(CHANGED)? } else { a["draft221"].clone() };
    ensure!(row.is_object() && n(&row,"dav_source")==0 && (id>0 || n(&row,"id")==0),LOCAL);
    ensure!(s(&row,"recurrence").is_empty() && !s(&row,"ical_raw").lines().any(|l|["RRULE","RDATE","RECURRENCE-ID"].iter().any(|k|l.starts_with(k))),"Bitte einen Einzeltermin auswählen.");
    verify_target(db,&row,&a["audience"])?;
    if store::on(&row["all_day"]){row["all_day"]=json!(1);}
    check_time(&row)?;
    let timing=&a["timing28"];
    if id>0 && !timing.is_null(){
        ensure!(timing["all_day"].is_boolean() && timing["start"].is_string() && timing["end"].is_string(),CHANGED);
        row["all_day"]=json!(if store::on(&timing["all_day"]){1}else{0});
        for key in ["start","end","location"] {if timing[key].is_string(){row[key]=timing[key].clone();}}
        check_time(&row)?;
    }
    let dates=a["dates221"].as_array().context(CHANGED)?;
    ensure!(!dates.is_empty(),"Bitte mindestens einen weiteren Tag wählen.");
    let mut after=vec![];
    let mut before=vec![];
    if a["original29"]==true {
        ensure!(id>0 && !timing.is_null() && a["guests221"]!=true,CHANGED);
        let old=get(db,id)?.context(CHANGED)?;
        editable29(db,&old)?;
        ensure!(store::on(&row["all_day"]) || s(&row,"end")>s(&row,"start"),CHANGED);
        before.push(old);
        organizer::save(db,"events",&row)?;
        after.push(get(db,id)?.context(CHANGED)?);
    }
    let mut starts=BTreeSet::new();
    if id>0 {starts.insert(s(&row,"start").to_string());}
    let guests=if id>0 && a["guests221"]==true{
        let info=crate::meetings::details(db,id)?;
        let guests=if info["host"].is_null(){&info["drafts221"]}else{&info["members"]};
        let list:Vec<_>=guests.as_array().context(CHANGED)?.iter().map(|g|json!({"address":g["address"],"optional":g["optional"]})).collect();
        ensure!(json!(list)==a["preview221"],CHANGED);
        list
    }else{vec![]};
    row["source_message"]=Value::Null;
    row["description"]=crate::meeting_extras::for_duplicate(s(&row,"description")).into();
    if id>0 {
        row["calendar_private"]=json!(organizer::is_private(&row));
        row["meeting_type"]=json!(organizer::meeting_type(&row));
    }
    row["id"]=Value::Null;
    let location=row["location"].clone();
    for date in dates {
        row["location"]=date.get("location").filter(|v|v.is_string()).cloned().unwrap_or_else(||location.clone());
        row["start"]=date["start"].clone();
        row["end"]=date["end"].clone();
        check_time(&row)?;
        ensure!(starts.insert(s(&row,"start").to_owned()),"Dieser Tag wurde bereits gewählt.");
        ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM events WHERE start=?1 AND title=?2 AND local_calendar IS ?3 AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='events' AND item=events.id))",
                params![s(&row,"start"),s(&row,"title"),row["local_calendar"].as_i64()],|r|r.get::<_,bool>(0))?,
                "Ein gleichnamiger Termin mit dieser Startzeit ist schon vorhanden.");
        let saved=organizer::save(db,"events",&row)?;
        detail(db,saved,&row)?;
        db.execute("UPDATE events SET uid=? WHERE id=?",params![uuid::Uuid::new_v4().to_string(),saved])?;
        for guest in &guests{
            db.execute("INSERT INTO followup_guests221(event,address,optional) VALUES(?,?,?)",
             params![saved,s(guest,"address"),store::on(&guest["optional"])])?;
        }
        after.push(get(db,saved)?.context(CHANGED)?);
    }
    Ok(json!({"before":before,"after":after}))
}
#[test]
fn followup221_atomic()->Result<()>{
    let home=tempfile::tempdir()?;
    let store=crate::store::Store::open(home.path())?;
    let mut db=store.db()?;
    let id=organizer::save(&db,"events",&json!({"title":"Probe","start":"2026-03-01T19:00","end":"2026-03-01T22:00","calendar_private":true,"category":"Verein","location":"Raum A"}))?;
    detail(&db,id,&json!({"reminder_minutes":15,"second_minutes":60}))?;
    db.execute("INSERT INTO followup_guests221 VALUES(?,'a@example.test',1)",[id])?;
    let ver:i64=db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get(0))?;
    let first=json!({"start":"2026-04-04T19:00","end":"2026-04-04T22:00"});
    let mut args=json!({"revision":ver,"source221":id,"audience":[],"dates221":[first,first],"guests221":true,"preview221":[{"address":"a@example.test","optional":1}]});
    assert!(command(&mut db,"calendarBatch",&args).is_err());
    assert_eq!(db.query_row("SELECT COUNT(*) FROM events",[],|r|r.get::<_,i64>(0))?,1);
    args["dates221"][1]=json!({"start":"2026-05-09T19:00","end":"2026-05-09T22:00","location":"Raum B"});
    let history=command(&mut db,"calendarBatch",&args)?;
    assert!(command(&mut db,"calendarBatch",&args).is_err());
    let rows=history["after"].as_array().unwrap();
    assert_eq!(rows.len(),2);assert_eq!(rows[1]["location"],"Raum B");assert_eq!(rows[0]["location"],"Raum A");
    assert_ne!(rows[0]["uid"],rows[1]["uid"]);
    for r in rows{
        assert_eq!(r["category"],"Verein");assert_eq!(r["calendar_private"],1);
        assert_eq!(r["reminder_minutes"],15);assert_eq!(r["second_minutes"],60);
        let info=crate::meetings::details(&db,n(r,"id"))?;
        assert_eq!(info["drafts221"][0]["optional"],1);assert!(info["host"].is_null());
    }
    command(&mut db,"calendarUndo",&history)?;
    assert_eq!(db.query_row("SELECT COUNT(*) FROM followup_guests221",[],|r|r.get::<_,i64>(0))?,1);
    assert_eq!(get(&db,id)?.unwrap()["start"],"2026-03-01T19:00");
    Ok(())
}
