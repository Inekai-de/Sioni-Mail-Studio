//! Microsoft 365 group calendar discovery and explicitly delegated editing.
//! Searching never requests write access. The existing per-calendar grant, the
//! chosen group, and Microsoft's current calendar permissions must all agree.
use super::*;

const READ_ONLY: &str = "Dieser Kalender ist schreibgeschützt.";
const DENIED: &str = "Microsoft hat für diesen Gruppenkalender keinen Schreibzugriff bestätigt.";
const CONFIRM: &str = "Bitte den Schreibzugriff auf diesen Gruppenkalender bestätigen.";
const TERM: &str = "Bitte einen Gruppennamen oder eine E-Mail-Adresse eingeben.";
const INVALID: &str = "Ungültige Kalenderauswahl.";

pub(super) fn schema(db:&Connection) -> Result<()> {
    // Pre-1.2.8 groups have no opt-in. Even a stale editable bit is insufficient.
    db.execute_batch("CREATE TABLE IF NOT EXISTS ms_group_write(
        source INTEGER PRIMARY KEY REFERENCES ms_calendars(source) ON DELETE CASCADE,
        calendar_id TEXT NOT NULL, grant_id TEXT NOT NULL)")?;
    Ok(())
}

pub(super) fn requested(a:&Value) -> Result<bool> {
    let edit=a["write"]==true;
    ensure!(edit==(a["group_write_confirmed"]==true), CONFIRM);
    if edit {
        ensure!(!s(a,"group_id").trim().is_empty() && s(a,"group_read_session").is_empty(), CONFIRM);
    }
    Ok(edit)
}

fn valid_group(id:&str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|v| !v.is_nil() && v.to_string().eq_ignore_ascii_case(id))
}

fn query(term:&str) -> Result<Url> {
    let term=term.trim();
    ensure!(!term.is_empty() && term.chars().count()<=100 && !term.chars().any(char::is_control)
        && !crate::protection::sensitive_text(term), TERM);
    let literal=term.replace('\'',"''");
    let filter=format!("groupTypes/any(g:g eq 'Unified') and (startswith(displayName,'{literal}') or startswith(mail,'{literal}'))");
    let mut url=path(&["groups"])?;
    url.query_pairs_mut().append_pair("$select","id,displayName,mail,groupTypes")
        .append_pair("$filter",&filter).append_pair("$count","true").append_pair("$top","50");
    Ok(url)
}

fn lookup(client:&Client, url:&Url) -> Result<Value> {
    let res=response(client.req("GET",url).set("ConsistencyLevel","eventual").call())?;
    let data:Value=Client::json(res)?;
    let mut found=Vec::new();
    let mut ids=HashSet::new();
    for row in data["value"].as_array().context("Unvollständige Microsoft-Antwort.")? {
        let id=s(row,"id").to_ascii_lowercase();
        let name=s(row,"displayName").trim();
        if valid_group(&id) && !name.is_empty()
            && row["groupTypes"].as_array().is_some_and(|k|k.iter().any(|t|t=="Unified"))
            && ids.insert(id.clone()) {
            found.push(json!({"id":id,"name":name,"email":s(row,"mail")}));
        }
    }
    Ok(json!({"groups":found,"more":!s(&data,"@odata.nextLink").is_empty()}))
}

// Reuse the short lived read-only sign-in for refining a search and connecting
// its result. No calendar is installable before the normal ID/access checks.
pub(super) fn grant(store:&Store,a:&Value,c:&AtomicBool) -> Result<Value> {
    let ticket=s(a,"group_read_session");
    if ticket.is_empty() {return oauth::graph_grant(store,a,c)}
    ensure!(a["write"]!=true && a["group_write_confirmed"]!=true
        && (a["group_search"]==true || !s(a,"group_id").trim().is_empty()), INVALID);
    let mut sessions=SESSIONS.lock().unwrap_or_else(|e|e.into_inner());
    let saved=sessions.get(ticket).filter(|q|q.root==store.root && q.books.is_empty()
        && q.account.is_empty() && q.time.elapsed()<Duration::from_secs(600))
        .context("Bitte erneut mit Microsoft anmelden.")?;
    let cfg=&saved.grant["registration"];
    ensure!(cfg["group"]==true && cfg["write"]!=true && s(cfg,"tenant")==s(a,"tenant").trim()
        && (s(a,"client_id").trim().is_empty() || s(cfg,"client_id")==s(a,"client_id").trim()), INVALID);
    Ok(sessions.remove(ticket).unwrap().grant)
}

pub(super) fn search(store:&Store,a:&Value,c:&AtomicBool)->Result<Value>{
    ensure!(a["write"]!=true && a["group_write_confirmed"]!=true && s(a,"group_id").is_empty()
        && !matches!(s(a,"tenant").to_ascii_lowercase().as_str(),"consumers"|"9188040d-6c67-4c5b-b112-36a304b66dad"),INVALID);
    let url=query(s(a,"term"))?;
    let grant=grant(store,a,c)?;
    let client=Client::new(s(&grant,"access_token").to_owned())?;
    let mut result=lookup(&client,&url)?;
    ensure!(!c.load(Ordering::Relaxed),"Abgebrochen.");
    let session=uuid::Uuid::new_v4().to_string();
    result["session"]=session.clone().into();
    let mut sessions=SESSIONS.lock().unwrap_or_else(|e|e.into_inner());
    sessions.retain(|_,q|q.time.elapsed()<Duration::from_secs(600)
        && (q.root!=store.root || !q.account.is_empty()));
    sessions.insert(session,Pending{root:store.root.clone(),time:Instant::now(),
        account:String::new(),grant,books:vec![]});
    Ok(result)
}

pub(super) fn verify(client:&Client,id:&str)->Result<()> {
    ensure!(valid_group(id),INVALID);
    let mut url=path(&["groups",id,"calendar"])?;
    url.query_pairs_mut().append_pair("$select","id,canEdit");
    let answer=client.get(&url)?;
    ensure!(answer["canEdit"]==true && !s(&answer,"id").is_empty(),DENIED);
    Ok(())
}

pub(super) fn select(book:&mut Value,client:&Client,id:&str,grant:&Value) -> Result<()> {
    let cfg=&grant["registration"];
    ensure!(cfg["group"]==true && cfg["write"]==true && cfg["group_write_confirmed"]==true,CONFIRM);
    verify(client,id)?;
    book["editable"]=true.into();
    Ok(())
}

pub(super) fn install(db:&Connection, source:i64, book:&Value, grant_id:&str, grant:&Value) -> Result<()> {
    db.execute("DELETE FROM ms_group_write WHERE source=?",[source])?;
    if book["editable"]==true {
        let cfg=&grant["registration"];
        ensure!(cfg["group"]==true && cfg["write"]==true && cfg["group_write_confirmed"]==true
            && s(book,"id").strip_prefix("group:").is_some_and(valid_group),CONFIRM);
        db.execute("INSERT INTO ms_group_write(source,calendar_id,grant_id) VALUES(?,?,?)",
            params![source,s(book,"id"),grant_id])?;
    }
    // Existing 1.2.7 events may have identical ETags after a change of access.
    // Update just the lock marker, leaving personal notes and reminders intact.
    for row in rows(db,"SELECT l.item,o.body FROM dav_objects o JOIN dav_links l ON l.object=o.id
        WHERE l.kind='events' AND o.source=?",[source])? {
        let locked=book["editable"]!=true || serde_json::from_str::<Value>(s(&row,"body"))
            .map(|body|read_only(&body)).unwrap_or(true);
        db.execute("UPDATE events SET metadata=json_set(CASE WHEN json_valid(metadata) THEN metadata ELSE '{}' END,
            '$.ms_readonly',json(?)) WHERE id=?",params![locked.to_string(),n(&row,"item")])?;
    }
    Ok(())
}

pub(super) fn writable(ms:&Value)->bool{
    n(ms,"editable")==1 && meet::group(ms).is_none_or(|id|valid_group(id) && n(ms,"group_write")==1)
}

// Microsoft group calendars have no event reminders. Do not send unsupported
// reminder parameters, invitations or a request to create a Teams meeting.
pub(super) fn prepare(client:&Client,ms:&Value,v:&Value,data:&mut Value)->Result<()> {
    let Some(id)=meet::group(ms) else {return Ok(())};
    ensure!(writable(ms),READ_ONLY);
    ensure!(v["ms_teams_create"]!=true && !v["attendees"].as_array().is_some_and(|v|!v.is_empty()),
        "Für Gruppen bitte einen Einzeltermin ohne Gäste wählen.");
    let obj=data.as_object_mut().context(INVALID)?;
    obj.remove("isReminderOn");
    obj.remove("reminderMinutesBeforeStart");
    verify(client,id)
}

pub(super) fn collection(ms:&Value)->Result<Url>{
    if let Some(id)=meet::group(ms){
        ensure!(writable(ms),READ_ONLY);
        path(&["groups",id,"events"])
    }else{
        path(&["me","calendars",s(ms,"calendar_id"),"events"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ms_calendar::tests::{fixture,Exchange};

    const ID:&str="621faa3b-770f-48cc-86d5-ce56fe076401";
    fn access(allowed:bool)->Exchange{
        Exchange{method:"GET",status:200,body:json!({"id":"cal","canEdit":allowed})}
    }
    fn event(tag:&str,hour:u8)->Value{
        json!({"id":"EXAMPLE","subject":"Planung","changeKey":tag,"type":"singleInstance",
            "start":{"dateTime":format!("2026-12-20T{hour:02}:00:00"),"timeZone":"UTC"},
            "end":{"dateTime":format!("2026-12-20T{:02}:00:00",hour+1),"timeZone":"UTC"},
            "attendees":[],"isOrganizer":true,"isAllDay":false,"location":{"displayName":"Hamburg"}})
    }
    fn registration()->Value{
        json!({"registration":{"group":true,"group_write_confirmed":true,"write":true}})
    }
    #[test]
    fn search_is_read_only_escaped_and_unified_only()->Result<()> {
        assert!(query(" ").is_err());
        let url=query("O'Brien & Nord")?;
        assert!(url.query_pairs().any(|(k,f)|k=="$filter" && f.contains("O''Brien & Nord")));
        let item=json!({"id":ID,"displayName":"O'Brien","mail":"group@example.test","groupTypes":["Unified"]});
        let (client,thread)=fixture(vec![
            Exchange{method:"GET",status:200,body:json!({"value":[item,item,
                {"id":uuid::Uuid::new_v4().to_string(),"displayName":"Security","groupTypes":[]},
                {"id":"../x","displayName":"Wrong","groupTypes":["Unified"]}],"@odata.nextLink":"hidden"})}
        ]);
        let data=lookup(&client,&url)?;
        let calls=thread.join().unwrap();
        assert_eq!(calls.len(),1);
        assert!(calls[0].0.starts_with("GET /v1.0/groups?"));
        assert!(calls[0].1.to_lowercase().contains("consistencylevel: eventual"));
        assert_eq!(data["groups"].as_array().unwrap().len(),1);
        assert_eq!(data["groups"][0]["id"],ID);
        assert_eq!(data["more"],true);
        assert!(!data.to_string().contains("hidden"));
        Ok(())
    }

    #[test]
    fn confirmation_and_current_calendar_permission_are_both_required()->Result<()>{
        let mut a=json!({"group_id":ID,"tenant":"organizations","write":true});
        assert!(meet::group_requested(&a).is_err());
        a["group_write_confirmed"]=true.into();
        assert_eq!(meet::group_requested(&a)?.as_deref(),Some(ID));
        a["group_read_session"]="old-read-only".into();
        assert!(meet::group_requested(&a).is_err());
        let mut book=json!({"id":format!("group:{ID}"),"editable":false});
        let (client,thread)=fixture(vec![access(false),access(true)]);
        assert!(select(&mut book,&client,ID,&json!({"registration":{"group":true}})).is_err());
        assert!(select(&mut book,&client,ID,&registration()).is_err());
        assert_eq!(book["editable"],false);
        select(&mut book,&client,ID,&registration())?;
        assert_eq!(book["editable"],true);
        for call in thread.join().unwrap(){
            assert!(call.0.starts_with(&format!("GET /v1.0/groups/{ID}/calendar?")));
        }
        Ok(())
    }

    #[test]
    fn group_create_move_conflict_delete_revoke_and_no_reminders()->Result<()>{
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let db=store.db()?;
        let key=format!("group:{ID}");
        db.execute("INSERT INTO dav_sources(id,kind,name,url) VALUES(1,'events','Nord','https://graph.microsoft.com/v1.0/groups/example/calendar')",[])?;
        db.execute("INSERT INTO ms_calendars(source,calendar_id,owner,editable,grant_id) VALUES(1,?,'group@example.test',1,'grant')",[&key])?;
        assert!(!writable(&source(&db,1)?.unwrap())); // editable alone cannot grant access
        let book=json!({"id":key,"editable":true});
        install(&db,1,&book,"grant",&registration())?;
        let ms=source(&db,1)?.unwrap();
        assert!(writable(&ms));
        let first=event("one",9);
        let mut v=fields(&first)?;
        v["reminder_minutes"]=15.into();
        v["resource_token"]=uuid::Uuid::new_v4().to_string().into();
        let (client,thread)=fixture(vec![access(true),
            Exchange{method:"POST",status:201,body:json!({"id":"EXAMPLE"})},
            Exchange{method:"GET",status:200,body:first.clone()}]);
        let id=write_event(&client,&db,&ms,&v,None)?;
        let calls=thread.join().unwrap();
        let base=format!("/v1.0/groups/{ID}/events");
        assert!(calls[1].0.starts_with(&format!("POST {base} ")));
        assert!(calls[1].2.get("isReminderOn").is_none() && calls[1].2.get("reminderMinutesBeforeStart").is_none());
        assert_eq!(calls[1].2["transactionId"],v["resource_token"]);
        assert!(calls[2].0.starts_with(&format!("GET {base}/EXAMPLE?")));
        let lookup=||rows(&db,"SELECT * FROM dav_objects WHERE source=1",[]).unwrap().remove(0);
        let old=lookup();
        let mut moved=event("two",12);moved["subject"]="Später".into();
        let mut draft=fields(&moved)?;
        draft["dav_etag"]=old["etag"].clone();
        let (client,thread)=fixture(vec![access(false),access(true),
            Exchange{method:"PATCH",status:412,body:Value::Null}]);
        for _ in 0..2 {
            assert!(write_event(&client,&db,&ms,&draft,Some(&old)).is_err());
            assert_eq!(old,lookup());
        }
        thread.join().unwrap();
        let (client,thread)=fixture(vec![access(true),
            Exchange{method:"PATCH",status:200,body:moved.clone()},
            Exchange{method:"GET",status:200,body:moved.clone()}]);
        assert_eq!(write_event(&client,&db,&ms,&draft,Some(&old))?,id);
        let calls=thread.join().unwrap();
        assert!(calls[1].0.starts_with(&format!("PATCH {base}/EXAMPLE ")));
        assert!(calls[1].1.to_lowercase().contains("if-match: w/\"one\""));
        assert_eq!(calls[1].2["subject"],"Später");
        assert_eq!(calls[1].2["start"]["dateTime"],"2026-12-20T12:00:00");

        let current=lookup();
        let locked=||db.query_row("SELECT json_extract(metadata,'$.ms_readonly') FROM events WHERE id=?",[id],|row|row.get::<_,bool>(0)).unwrap();
        install(&db,1,&json!({"id":key,"editable":false}),"grant",&Value::Null)?;
        assert!(locked() && !writable(&source(&db,1)?.unwrap()));
        install(&db,1,&book,"grant",&registration())?;
        assert!(!locked());
        let (client,thread)=fixture(vec![access(true),Exchange{method:"DELETE",status:204,body:Value::Null}]);
        assert!(delete_event(&client,&db,&ms,&current,s(&old,"etag")).is_err());
        delete_event(&client,&db,&ms,&current,s(&current,"etag"))?;
        let calls=thread.join().unwrap();
        assert!(calls[1].0.starts_with(&format!("DELETE {base}/EXAMPLE ")));
        assert!(calls[1].1.to_lowercase().contains("if-match: w/\"two\""));
        assert!(organizer::list(&db,"events")?.is_empty());
        Ok(())
    }
}
