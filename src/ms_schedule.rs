//! Microsoft 365 free/busy for people and resources. Only the time grid crosses
//! the UI boundary. The service may also send private appointment details.
use super::{path, response, source, Client};
use crate::{oauth, store::{n, rows, s, Store}};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Datelike};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const STEP: i64 = 5 * 60;
const INVALID_RANGE: &str = "Ungültiger Kalenderzeitraum.";
const INVALID_RECIPIENTS: &str = "Bitte 1 bis 20 gültige E-Mail-Adressen für Personen oder Räume eingeben.";
const BUSINESS_ONLY: &str = "Für die Verfügbarkeitsabfrage wird ein Microsoft-365-Geschäfts- oder Schulkonto benötigt.";

pub(crate) fn accounts(store: &Store, db: &Connection) -> Result<Value> {
    // A grant can cover several subscribed calendars, including another owner's.
    let entries = rows(db, "SELECT max(s.id) AS id,s.username,m.grant_id FROM dav_sources s
        JOIN ms_calendars m ON m.source=s.id GROUP BY lower(s.username),m.grant_id ORDER BY id DESC", [])?;
    let mut names = HashSet::new();
    let mut accounts = Vec::new();
    let mut reconnect = false;
    for entry in entries {
        let address = s(&entry, "username").trim().to_lowercase();
        if address.is_empty() || names.contains(&address) { continue; }
        match oauth::graph_work_account(store, s(&entry,"grant_id")) {
            Ok(true) => {
                accounts.push(json!({"id":n(&entry,"id"),"address":address}));
                names.insert(address);
            }
            Ok(false) => (),
            Err(_) => reconnect = true,
        }
    }
    Ok(json!({"accounts":accounts,"reconnect":reconnect}))
}

struct Query {
    addresses: Vec<String>,
    start: i64,
    end: i64,
    payload: Value,
}
impl Query {
    fn new(args: &Value) -> Result<Self> {
        let values = args["addresses"].as_array().context(INVALID_RECIPIENTS)?;
        ensure!(!values.is_empty() && values.len()<=100, INVALID_RECIPIENTS);
        let mut seen = HashSet::new();
        let mut addresses = Vec::new();
        for value in values {
            let raw = value.as_str().context(INVALID_RECIPIENTS)?;
            ensure!(raw.len()<=320 && !raw.chars().any(char::is_control), INVALID_RECIPIENTS);
            let addr = raw.trim().parse::<lettre::Address>().context(INVALID_RECIPIENTS)?.to_string().to_lowercase();
            if seen.insert(addr.clone()) { addresses.push(addr); }
        }
        ensure!(addresses.len()<=20, INVALID_RECIPIENTS);
        let start = args["start"].as_i64().context(INVALID_RANGE)?;
        let end = args["end"].as_i64().context(INVALID_RANGE)?;
        let span = end.checked_sub(start).context(INVALID_RANGE)?;
        // A fortnight of local civil dates can cross a daylight-saving change.
        ensure!((STEP..=15*86400).contains(&span) && span%STEP==0, INVALID_RANGE);
        let utc = |sec| -> Result<Value> {
            let t = DateTime::from_timestamp(sec,0).context(INVALID_RANGE)?;
            ensure!((1..=9999).contains(&t.year()), INVALID_RANGE);
            Ok(json!({"dateTime":t.format("%Y-%m-%dT%H:%M:%S").to_string(),"timeZone":"UTC"}))
        };
        let payload = json!({"schedules":addresses,"startTime":utc(start)?,"endTime":utc(end)?,"availabilityViewInterval":5});
        Ok(Self{addresses,start,end,payload})
    }
}

#[derive(Deserialize)]
struct Reply { value: Vec<Schedule> }
#[derive(Deserialize)]
#[serde(rename_all="camelCase")]
struct Schedule {
    #[serde(default)] schedule_id: String,
    availability_view: Option<String>,
    error: Option<serde::de::IgnoredAny>,
}
fn fetch(client: &Client, query: &Query) -> Result<Value> {
    let url = path(&["me","calendar","getSchedule"])?;
    let result = client.req("POST",&url).send_json(&query.payload);
    if matches!(&result,Err(ureq::Error::Status(403,_))) {
        bail!("Microsoft hat die Verfügbarkeit nicht freigegeben. Prüfe die Freigabe oder verbinde das Geschäftskonto erneut.");
    }
    let reply: Reply = Client::json(response(result)?).context("Microsoft hat keine vollständige Verfügbarkeit geliefert.")?;
    let mut schedules = HashMap::new();
    for entry in reply.value {
        let key = entry.schedule_id.trim().to_lowercase();
        // Even two individually valid rows with the same identity are ambiguous.
        schedules.entry(key).and_modify(|prior| *prior=None).or_insert(Some(entry));
    }
    let mut occupied = vec![false;((query.end-query.start)/STEP) as usize];
    let mut unavailable = Vec::new();
    for address in &query.addresses {
        let view = schedules.remove(address).flatten().filter(|r| r.error.is_none())
            .and_then(|r| r.availability_view)
            .filter(|v| v.len()==occupied.len() && v.bytes().all(|b| matches!(b,b'0'..=b'3')));
        if let Some(view) = view {
            for (busy, status) in occupied.iter_mut().zip(view.bytes()) { *busy |= status!=b'0'; }
        } else { unavailable.push(address); }
    }
    let mut busy = Vec::new();
    if unavailable.is_empty() {
        let mut begin = None;
        for (slot, used) in occupied.into_iter().chain([false]).enumerate() {
            let time = (query.start+slot as i64*STEP)*1000;
            if used { begin.get_or_insert(time); }
            else if let Some(start) = begin.take() { busy.push([start,time]); }
        }
    }
    Ok(json!({"unavailable":unavailable,"busy":busy}))
}
pub(crate) fn lookup(store: &Store, args: &Value) -> Result<Value> {
    let query = Query::new(args)?;
    let db = store.db()?;
    let connection = source(&db,n(args,"id"))?.context(BUSINESS_ONLY)?;
    let grant = s(&connection,"grant_id");
    ensure!(oauth::graph_work_account(store,grant)?,BUSINESS_ONLY);
    fetch(&Client::new(oauth::graph_access(store,grant)?)?,&query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tests::{fixture, Exchange};
    const T: i64 = 1_800_000_000;
    fn args() -> Value {
        json!({"addresses":[" TEAM@example.test ","room@example.test","team@example.test"],"start":T,"end":T+1800})
    }
    fn run(reply: Value) -> Value {
        let (client,server)=fixture(vec![Exchange{method:"POST",status:200,body:reply}]);
        let answer=fetch(&client,&Query::new(&args()).unwrap()).unwrap();
        let requests=server.join().unwrap();
        assert_eq!(requests.len(),1);
        assert_eq!(requests[0].0.split_whitespace().nth(1),Some("/v1.0/me/calendar/getSchedule"));
        assert_eq!(requests[0].2,json!({"schedules":["team@example.test","room@example.test"],
            "startTime":{"dateTime":"2027-01-15T08:00:00","timeZone":"UTC"},
            "endTime":{"dateTime":"2027-01-15T08:30:00","timeZone":"UTC"},"availabilityViewInterval":5}));
        answer
    }
    #[test]
    fn live_grid_unions_users_and_rooms_without_exposing_event_details() {
        let answer=run(json!({"value":[{"scheduleId":"ROOM@example.test","availabilityView":"002003","error":null},
            {"scheduleId":"team@example.test","availabilityView":"010000","scheduleItems":[{"subject":"private","location":"secret"}]},
            {"scheduleId":"outsider@example.test","availabilityView":"222222"}]}));
        assert_eq!(answer,json!({"unavailable":[],"busy":[[(T+300)*1000,(T+900)*1000],[(T+1500)*1000,(T+1800)*1000]]}));
    }
    #[test]
    fn incomplete_denied_unknown_or_duplicate_schedules_never_look_free() {
        for broken in [vec![],vec![json!({"scheduleId":"room@example.test","availabilityView":"000000","error":{"responseCode":"Error"}})],
            vec![json!({"scheduleId":"room@example.test","availabilityView":"00000?"})],
            vec![json!({"scheduleId":"room@example.test","availabilityView":"00000"})],
            vec![json!({"scheduleId":"room@example.test","availabilityView":"000000"});2]] {
            let mut entries=vec![json!({"scheduleId":"team@example.test","availabilityView":"000000"})];
            entries.extend(broken);
            assert_eq!(run(json!({"value":entries})),json!({"unavailable":["room@example.test"],"busy":[]}));
        }
        let (client,server)=fixture(vec![Exchange{method:"POST",status:403,body:Value::Null}]);
        assert!(fetch(&client,&Query::new(&args()).unwrap()).unwrap_err().to_string().contains("erneut"));
        server.join().unwrap();
    }
    #[test]
    fn bounds_and_recipient_validation_precede_any_request() {
        for addresses in [json!([]),json!(["not an address"]),json!(["a@example.test\nb@example.test"]),
            json!((0..21).map(|i|format!("room{i}@example.test")).collect::<Vec<_>>())] {
            let mut arg=args();arg["addresses"]=addresses;assert!(Query::new(&arg).is_err());
        }
        for (a,b) in [(T,T),(T,T+301),(T,T+16*86400),(i64::MIN,i64::MAX)] {
            let mut arg=args();arg["start"]=a.into();arg["end"]=b.into();assert!(Query::new(&arg).is_err());
        }
        let mut arg=args();arg["end"]=(T+14*86400+3600).into();assert!(Query::new(&arg).is_ok());
    }
    #[cfg(windows)]
    #[test]
    fn only_business_signins_are_offered_even_if_several_books_share_a_grant() {
        let tmp=tempfile::tempdir().unwrap();let store=Store::open(tmp.path()).unwrap();let db=store.db().unwrap();
        let mut id=0;
        for (tenant,account,count) in [("consumers","home@example.test",1),("organizations","work@example.test",2)] {
            let grant=uuid::Uuid::new_v4().to_string();
            let value=json!({"registration":{"provider":"MicrosoftCalendar","tenant":tenant},"access_token":"schedule-fixture-token"});
            crate::profile::save_secret(&store.root,&format!("ms-calendar:{grant}"),Some(&value.to_string())).unwrap();
            for _ in 0..count {
                id+=1;
                db.execute("INSERT INTO dav_sources(id,kind,name,url,username) VALUES(?,'events','Test',?,?)",rusqlite::params![id,format!("https://example.test/{id}"),account]).unwrap();
                db.execute("INSERT INTO ms_calendars VALUES(?,?,?,0,?)",rusqlite::params![id,id.to_string(),"other-owner@example.test",grant]).unwrap();
            }
        }
        assert_eq!(accounts(&store,&db).unwrap(),json!({"accounts":[{"id":3,"address":"work@example.test"}],"reconnect":false}));
        let mut a=args();a["id"]=1.into();assert!(lookup(&store,&a).unwrap_err().to_string().contains("Schulkonto"));
    }
}
