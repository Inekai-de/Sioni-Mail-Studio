// Group calendars use a separate delegated grant. The group ID comes from the
// validated lookup, never from a caller-supplied URL.
use super::*;
use sha2::{Digest,Sha256};
#[path="ms_guests.rs"]
mod invitation;
pub(crate) use invitation::{guests,check_action};


pub fn meeting_schema(db:&Connection)->Result<()> {
    group_edit::schema(db)?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS ms_meeting_options(
        source INTEGER PRIMARY KEY REFERENCES ms_calendars(source) ON DELETE CASCADE,
        capable INTEGER NOT NULL,enabled INTEGER NOT NULL DEFAULT 0);
        CREATE TABLE IF NOT EXISTS ms_guest_actions(
        source INTEGER NOT NULL REFERENCES ms_calendars(source) ON DELETE CASCADE,
        href TEXT NOT NULL,etag TEXT NOT NULL,PRIMARY KEY(source,href,etag));
        CREATE TABLE IF NOT EXISTS ms_created_meetings(
        source INTEGER NOT NULL REFERENCES ms_calendars(source) ON DELETE CASCADE,
        token TEXT NOT NULL,href TEXT NOT NULL,fingerprint TEXT NOT NULL,
        created INTEGER NOT NULL DEFAULT (unixepoch()),PRIMARY KEY(source,token));")?;
    Ok(())
}
pub(super) fn group_requested(a:&Value)->Result<Option<String>> {
    let raw=s(a,"group_id").trim();
    if raw.is_empty(){
        ensure!(a["group_write_confirmed"]!=true,"Bitte die Gruppen-ID prüfen.");
        return Ok(None)
    }
    group_edit::requested(a)?;
    let tenant=s(a,"tenant").to_ascii_lowercase();
    ensure!(!matches!(tenant.as_str(),"consumers"|"9188040d-6c67-4c5b-b112-36a304b66dad"),
        "Gruppenkalender erfordern ein Geschäfts- oder Schulkonto mit Lesezugriff.");
    let id=uuid::Uuid::parse_str(raw).context("Bitte die Gruppen-ID prüfen.")?;
    ensure!(!id.is_nil() && id.to_string().eq_ignore_ascii_case(raw),"Bitte die Gruppen-ID prüfen.");
    Ok(Some(id.to_string()))
}
pub(super) fn group_book(client:&Client,id:&str)->Result<Value>{
    let mut url=path(&["groups",id])?;
    url.query_pairs_mut().append_pair("$select","id,displayName,mail,groupTypes");
    let g=client.get(&url)?;
    ensure!(s(&g,"id").eq_ignore_ascii_case(id) && !s(&g,"displayName").trim().is_empty()
        && g["groupTypes"].as_array().is_some_and(|ts|ts.iter().any(|t|t=="Unified")),
        "Keine Microsoft-365-Gruppe mit dieser ID gefunden.");
    let now=Utc::now().date_naive();
    let mut check=path(&["groups",id,"calendarView"])?;
    check.query_pairs_mut().append_pair("startDateTime",&format!("{now}T00:00:00Z"))
        .append_pair("endDateTime",&format!("{}T00:00:00Z",now+Days::new(1)))
        .append_pair("$select","id").append_pair("$top","1");
    ensure!(client.get(&check)?["value"].is_array(),"Unvollständige Microsoft-Antwort.");
    Ok(json!({"id":format!("group:{id}"),"name":g["displayName"],"owner":s(&g,"mail"),
        "editable":false,"teams":false,"color":"lightPurple"}))
}
pub(super) fn group(ms:&Value)->Option<&str>{s(ms,"calendar_id").strip_prefix("group:")}
pub(crate) fn writable(ms:&Value)->bool{group_edit::writable(ms)}
pub(super) fn offers_teams(v:&Value)->bool{
    v["canEdit"]==true && v["allowedOnlineMeetingProviders"].as_array().is_some_and(|a|a.iter().any(|p|p=="teamsForBusiness"))
}
pub(super) fn capability(db:&Connection,id:i64,capable:bool)->Result<()> {
    db.execute("INSERT INTO ms_meeting_options(source,capable) VALUES(?,?)
        ON CONFLICT(source) DO UPDATE SET capable=excluded.capable,
        enabled=CASE WHEN excluded.capable=1 THEN enabled ELSE 0 END",params![id,capable])?;
    Ok(())
}
pub(super) fn discover(db:&Connection,ms:&Value,client:&Client)->Result<()> {
    let id=n(ms,"source");
    if group(ms).is_some() || !writable(ms) || db.query_row("SELECT EXISTS(SELECT 1 FROM ms_meeting_options WHERE source=?)",[id],|r|r.get::<_,bool>(0))? {return Ok(());}
    let mut url=path(&["me","calendars",s(ms,"calendar_id")])?;
    url.query_pairs_mut().append_pair("$select","canEdit,allowedOnlineMeetingProviders");
    // Upgrades from earlier versions: missing capability metadata must not
    // prevent the calendar itself from syncing on a restricted account.
    if let Ok(book)=client.get(&url){capability(db,id,offers_teams(&book))?;}
    Ok(())
}
fn eligible(db:&Connection,id:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM ms_meeting_options o JOIN ms_calendars m USING(source)
        WHERE o.source=? AND m.editable=1 AND m.calendar_id NOT LIKE 'group:%' AND o.capable=1)",[id],|r|r.get(0))?)
}
pub fn teams_default(db:&Connection,a:&Value)->Result<Value> {
    let id=n(a,"id");
    let enabled=a["enabled"].as_bool().context("Ungültige Einstellung.")?;
    let tx=db.unchecked_transaction()?;
    ensure!(eligible(&tx,id)?,"Dieser Kalender unterstützt keine Teams-Besprechungen.");
    tx.execute("UPDATE ms_meeting_options SET enabled=? WHERE source=?",params![enabled,id])?;
    tx.commit()?;
    Ok(json!(enabled))
}
pub(super) fn join_url(v:&Value)->&str{
    let raw=s(&v["onlineMeeting"],"joinUrl");
    let Ok(url)=Url::parse(raw) else {return ""};
    if url.scheme()!="https" || url.port().is_some() || !url.username().is_empty() || url.password().is_some() {return "";}
    let host=url.domain().unwrap_or("");
    if ["teams.microsoft.com","teams.live.com","teams.cloud.microsoft","teams.microsoft.us","teams.microsoft.usgovcloudapi.net"]
        .iter().any(|d|host==*d || host.ends_with(&format!(".{d}"))) {raw} else {""}
}
pub(super) fn prepare_teams(db:&Connection,id:i64,v:&Value,data:&mut Value)->Result<()> {
    ensure!(eligible(db,id)?,"Dieser Kalender unterstützt keine Teams-Besprechungen.");
    let linked=["description","location"].iter().any(|k|{
        let text=s(v,k).to_lowercase();
        text.contains("https://") || text.contains("http://")
    });
    ensure!(!linked && !store::on(&v["all_day"]) && !store::on(&v["in_person"]) && s(v,"meeting_type")!="onsite" &&
        !v["attendees"].as_array().is_some_and(|a|!a.is_empty()),"Bitte einen Einzeltermin ohne vorhandenen Link und ohne Gäste wählen.");
    data["isOnlineMeeting"]=true.into();
    data["onlineMeetingProvider"]="teamsForBusiness".into();
    Ok(())
}
// A Graph transactionId protects a retry when the POST itself times out.
// Remember successful replies before the separate read, so a failed read
// can be retried even across restarts without making another POST.
pub(super) fn create_event(client:&Client,db:&Connection,ms:&Value,data:Value)->Result<Value>{
    let id=n(ms,"source");
    let token=s(&data,"transactionId").to_owned();
    let teams=data["isOnlineMeeting"]==true;
    let fingerprint=format!("{:x}",Sha256::digest(serde_json::to_vec(&data)?));
    let receipt:Option<(String,String)>=db.query_row("SELECT href,fingerprint FROM ms_created_meetings WHERE source=? AND token=?",
        params![id,token],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let key=if let Some((href,sig))=receipt{
        ensure!(sig==fingerprint,"Termin bereits erstellt. Bitte den Kalender aktualisieren und den Termin erneut öffnen.");
        href
    }else{
        let url=group_edit::collection(ms)?;
        let created=Client::json(response(client.req("POST",&url).send_json(data))?)?;
        let key=s(&created,"id").to_owned();
        ensure!(!key.is_empty(),"Unvollständige Microsoft-Antwort.");
        if teams {
            db.execute("INSERT INTO ms_created_meetings(source,token,href,fingerprint) VALUES(?,?,?,?)",params![id,token,key,fingerprint])?;
            db.execute("DELETE FROM ms_created_meetings WHERE created<unixepoch()-2592000",[])?;
        }
        key
    };
    let mut selected=event_url(ms,&key)?;
    selected.query_pairs_mut().append_pair("$select",SELECT);
    let result=client.get(&selected)?;
    ensure!(s(&result,"id")==key,"Unvollständige Microsoft-Antwort.");
    Ok(result)
}
