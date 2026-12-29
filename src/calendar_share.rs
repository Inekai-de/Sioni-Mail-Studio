use crate::store::{self, n, on, rows, s, Store};
use aes_gcm::{aead::{Aead, KeyInit, Payload}, Aes256Gcm, Nonce};
use anyhow::{anyhow, bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use chrono::NaiveDate;
use mailparse::MailHeaderMap;
use rand::{rngs::OsRng, RngCore};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use uuid::Uuid;

pub const MIME: &str = "application/vnd.sioni.calendar+json";
pub const WIRE_LIMIT: usize = 10 * 1024 * 1024;
const DATA_LIMIT: usize = 4 * 1024 * 1024;
const PUBLIC_FIELDS: &str = "id,account,side,peer,spec,phase,visible,stamp,problem,invite_message";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Spec {
    pub group: String,
    pub calendar: String,
    pub period: String,
    pub from: String,
    pub until: String,
}
impl Spec {
    fn validate(&self) -> Result<()> {
        ensure!(matches!(self.group.as_str(), "Privat" | "Arbeit") && (1..=160).contains(&self.calendar.len()), "Ungültige Kalenderfreigabe.");
        if self.period == "laufend" {
            ensure!(self.from.is_empty() && self.until.is_empty(), "Ungültiger Zeitraum.");
        } else {
            let a = NaiveDate::parse_from_str(&self.from,"%Y-%m-%d")?;
            let b = NaiveDate::parse_from_str(&self.until,"%Y-%m-%d")?;
            use chrono::{Datelike, Weekday};
            let days = (b-a).num_days();
            ensure!(match self.period.as_str() {
                "Tag" => days==1, "Woche" => days==7 && a.weekday()==Weekday::Mon,
                "Monat" => (28..=31).contains(&days) && a.day()==1 && b.day()==1, _ => false
            }, "Der gewählte Kalenderzeitraum ist ungültig.");
        }
        Ok(())
    }
}
#[derive(Serialize,Deserialize)]
struct Packet {
    v: u8, channel: String, op: String, from: String, to: String, body: String,
}
fn token() -> String {
    let mut bytes=[0;32]; OsRng.fill_bytes(&mut bytes); STANDARD.encode(bytes)
}
fn key(k: &str) -> Result<Aes256Gcm> {
    let bytes = STANDARD.decode(k)?;
    Aes256Gcm::new_from_slice(&bytes).map_err(|_| anyhow!("Ungültiger Freigabeschlüssel."))
}
impl Packet {
    fn aad(&self) -> Vec<u8> {
        serde_json::to_vec(&(self.v, &self.channel, &self.op, &self.from, &self.to)).unwrap()
    }
    fn seal(&mut self, secret:&str, value:&Value) -> Result<()> {
        let mut nonce=[0u8;12]; OsRng.fill_bytes(&mut nonce);
        let mut bytes = nonce.to_vec();
        bytes.extend(key(secret)?.encrypt(Nonce::from_slice(&nonce), Payload{msg:&serde_json::to_vec(value)?,aad:&self.aad()})
            .map_err(|_| anyhow!("Kalenderabgleich konnte nicht verpackt werden."))?);
        self.body = STANDARD.encode(bytes);
        Ok(())
    }
    fn open(&self, secret:&str) -> Result<Value> {
        let raw=STANDARD.decode(&self.body)?;
        ensure!(raw.len()>=28,"Unvollständiger Kalenderabgleich.");
        let bytes=key(secret)?.decrypt(Nonce::from_slice(&raw[..12]), Payload{msg:&raw[12..],aad:&self.aad()})
            .map_err(|_|anyhow!("Unbestätigter Kalenderabgleich."))?;
        Ok(serde_json::from_slice(&bytes)?)
    }
}
fn get(db:&Connection,id:i64) -> Result<Value> { store::one(db,"SELECT * FROM calendar_shares WHERE id=?",[id]) }
fn enqueue(db:&Connection, share:&Value, op:&str, value:Value) -> Result<()> {
    let mut packet=Packet{v:1,channel:s(share,"channel").into(),op:op.into(),from:s(share,"local_email").into(),to:s(share,"peer").into(),body:String::new()};
    if op=="invite" {packet.body=serde_json::to_string(&value)?;} else {packet.seal(s(share,"secret"),&value)?;}
    db.execute("INSERT OR REPLACE INTO calendar_share_queue(share,op,packet) VALUES(?,?,?)",params![n(share,"id"),op,serde_json::to_string(&packet)?])?;
    Ok(())
}
fn addr(s:&str) -> Result<String> {
    let address=s.trim().parse::<lettre::Address>().context("Bitte eine gültige E-Mail-Adresse wählen.")?;
    Ok(address.to_string().to_ascii_lowercase())
}
pub fn invite(db:&Connection, a:&Value) -> Result<i64> {
    let tx=db.unchecked_transaction()?;
    let aid=n(a,"account");
    let account=store::account(&tx,aid)?;
    ensure!(on(&account["enabled"]),"Für diese Freigabe ein aktives Postfach wählen.");
    let from=addr(s(&account,"email"))?; let to=addr(s(a,"peer"))?;
    ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE lower(email)=?)",[&to],|r|r.get::<_,bool>(0))?, "Bitte die Adresse der anderen Person wählen.");
    let source=n(a,"source");
    let calendar=if source==0 {"Mein Kalender".to_string()} else if source<0 {
        let local_id=source.checked_neg().context("Kalenderquelle fehlt.")?;
        tx.query_row("SELECT name FROM local_calendars WHERE id=?",[local_id],|r|r.get::<_,String>(0)).context("Kalenderquelle fehlt.")?
    } else {tx.query_row("SELECT name FROM dav_sources WHERE id=? AND kind='events' AND NOT EXISTS(SELECT 1 FROM ms_calendars m WHERE m.source=dav_sources.id)",[source],|r|r.get::<_,String>(0)).context("Kalenderquelle fehlt.")?};
    let mut spec:Spec=serde_json::from_value(a["spec"].clone())?;spec.calendar=calendar;spec.validate()?;
    let serialized=serde_json::to_string(&spec)?;
    if let Some(id)=tx.query_row("SELECT id FROM calendar_shares WHERE account=? AND side='owner' AND peer=? AND source=? AND spec=? AND phase IN ('offered','active')",params![aid,to,source,serialized],|r|r.get(0)).optional()? {
        return Ok(id);
    }
    let secret=token();
    tx.execute("INSERT INTO calendar_shares(account,channel,side,local_email,peer,spec,source,secret,phase) VALUES(?,?,'owner',?,?,?,?,?,'offered')",
        params![aid,Uuid::new_v4().to_string(),from,to,serialized,source,secret])?;
    let id=tx.last_insert_rowid();
    enqueue(&tx,&get(&tx,id)?,"invite",json!({"spec":spec,"secret":secret}))?;
    store::set(&tx,"share_group",&json!(spec.group))?;
    tx.commit()?; Ok(id)
}
pub fn change(db:&Connection,id:i64,op:&str,visible:bool) -> Result<()> {
    let tx=db.unchecked_transaction()?;let share=get(&tx,id)?;
    let phase=s(&share,"phase");let owner=s(&share,"side")=="owner";
    match op {
        "accept" if !owner && phase=="pending" => {
            let challenge=token();
            enqueue(&tx,&share,"accept",json!({"challenge":challenge}))?;
            tx.execute("UPDATE calendar_shares SET phase='joining',challenge=? WHERE id=?",params![challenge,id])?;
        }
        "end" if phase!="ended" => {
            end(&tx,&share)?;
        }
        "visibility" if !owner && phase=="active" => {
            tx.execute("UPDATE calendar_shares SET visible=? WHERE id=?",params![visible,id])?;
        }
        _ => bail!("Diese Kalenderfreigabe hat sich inzwischen geändert."),
    }
    tx.commit()?; Ok(())
}
pub(crate) fn end_source(db:&Connection,source:i64) -> Result<()> {
    for share in rows(db,"SELECT * FROM calendar_shares WHERE side='owner' AND phase IN ('offered','active') AND source=?",[source])? {
        end(db,&share)?;
    }
    Ok(())
}
fn end(db:&Connection,share:&Value) -> Result<()> {
    let id=n(share,"id");
    db.execute("DELETE FROM calendar_share_queue WHERE share=?",[id])?;
    enqueue(db,share,if s(share,"side")=="owner" {"revoke"} else {"leave"},json!({}))?;
    close(db,id)
}
fn close(db:&Connection,id:i64) -> Result<()> {
    db.execute("DELETE FROM calendar_share_cache WHERE share=?",[id])?;
    db.execute("UPDATE calendar_shares SET phase='ended',visible=0,problem='',stamp=unixepoch() WHERE id=?",[id])?;
    Ok(())
}
pub fn status(db:&Connection) -> Result<Value> {
    let mut shares=rows(db,&format!("SELECT {PUBLIC_FIELDS},(SELECT extent FROM calendar_share_cache WHERE share=c.id) AS extent,EXISTS(SELECT 1 FROM calendar_share_cache WHERE share=c.id) AS cached,(SELECT name FROM contacts WHERE trim(name)!='' AND lower(email)=c.peer ORDER BY id LIMIT 1) AS contact_name,EXISTS(SELECT 1 FROM calendar_share_queue q WHERE q.share=c.id) queued FROM calendar_shares c WHERE phase!='ended' OR EXISTS(SELECT 1 FROM calendar_share_queue WHERE share=c.id) ORDER BY id"),[])?;
    for x in &mut shares {
        x["spec"]=serde_json::from_str(s(x,"spec"))?;
        if let Some(encoded)=x["extent"].as_str() { x["extent"]=serde_json::from_str(encoded)?; }
    }
    let revision:i64=db.query_row("SELECT version FROM calendar_share_clock",[],|r|r.get(0))?;
    Ok(json!({"shares":shares,"group":store::setting(db,"share_group",json!("Privat"))?,"revision":revision}))
}
pub fn work(db:&Connection) -> Result<Value> {
    let rev:i64=db.query_row("SELECT version FROM calendar_revision",[],|r|r.get(0))?;
    let mut jobs=rows(db,"SELECT id,source,spec FROM calendar_shares WHERE side='owner' AND phase='active' AND prepared_revision!=?",[rev])?;
    for j in &mut jobs {j["spec"]=serde_json::from_str(s(j,"spec"))?;}
    Ok(json!({"revision":rev,"jobs":jobs}))
}
pub fn publish(db:&Connection,a:&Value) -> Result<bool> {
    let tx=db.unchecked_transaction()?;let share=get(&tx,n(a,"id"))?;
    let rev:i64=tx.query_row("SELECT version FROM calendar_revision",[],|r|r.get(0))?;
    if s(&share,"side")!="owner" || s(&share,"phase")!="active" || rev!=n(a,"revision") {return Ok(false);}
    validate_records(&a["records"])?;
    let serialized=serde_json::to_vec(&a["records"])?;
    ensure!(serialized.len()<=DATA_LIMIT,"Diese Freigabe übersteigt 4 MiB. Bitte einen kürzeren Zeitraum wählen.");
    let spec:Spec=serde_json::from_str(s(&share,"spec"))?;
    checked_extent(&spec,&a["extent"])?;
    let digest=crate::mime::digest(&serde_json::to_vec(&(&a["extent"],&a["records"]))?);
    if s(&share,"digest")!=digest {
        let seq=chrono::Utc::now().timestamp_millis().max(n(&share,"seq")+1);
        enqueue(&tx,&share,"update",json!({"challenge":share["challenge"],"seq":seq,"records":a["records"],"extent":a["extent"]}))?;
        tx.execute("UPDATE calendar_shares SET seq=?,digest=? WHERE id=?",params![seq,digest,n(a,"id")])?;
    }
    tx.execute("UPDATE calendar_shares SET prepared_revision=?,problem='' WHERE id=?",params![rev,n(a,"id")])?;
    tx.commit()?; Ok(true)
}
// Older clients send dates without an exact UTC window. Keep that state distinct.
fn checked_extent(spec:&Spec, value:&Value) -> Result<Option<String>> {
    if value.is_null() {return Ok(None);}
    let pair: [i64;2]=serde_json::from_value(value.clone())?;
    ensure!(spec.period!="laufend" && pair[0]<pair[1],"Ungültige Freigabegrenzen.");
    for (limit,date) in pair.iter().zip([&spec.from,&spec.until]) {
        let midnight=NaiveDate::parse_from_str(date,"%Y-%m-%d")?.and_hms_opt(0,0,0).unwrap().and_utc().timestamp_millis();
        ensure!((midnight-14*3_600_000..=midnight+12*3_600_000).contains(limit),"Ungültige Freigabegrenze.");
    }
    Ok(Some(serde_json::to_string(&pair)?))
}
fn validate_records(v:&Value) -> Result<()> {
    let a=v.as_array().context("Terminliste fehlt.")?;
    ensure!(a.len()<=16000,"Zu viele Termine für diese Freigabe.");
    for row in a {
        ensure!(row.is_object() && row["title"].is_string() && row["start"].is_string() && (1..=32).contains(&s(row,"start").len()) && s(row,"end").len()<=32 && s(row,"title").len()<=8192 && s(row,"location").len()<=8192 && s(row,"timezone").len()<=100,"Ungültiger gemeinsamer Termin.");
    }
    Ok(())
}
pub fn records(db:&Connection) -> Result<Vec<Value>> {
    shared_records(db, None)
}
fn shared_records(db:&Connection, chosen:Option<&str>) -> Result<Vec<Value>> {
    let shares=rows(db,"SELECT c.id,c.peer,c.spec,k.extent,k.records FROM calendar_share_cache k
        JOIN calendar_shares c ON c.id=k.share WHERE c.side='reader' AND c.phase='active'
        AND ((?1 IS NULL AND c.visible=1) OR -c.id IN (SELECT value FROM json_each(?1))) ORDER BY c.id",[chosen])?;
    let mut data=Vec::new();
    for share in shares {
        let mut items:Vec<Value>=serde_json::from_str(s(&share,"records"))?;
        let spec:Spec=serde_json::from_str(s(&share,"spec"))?;
        for (i,row) in items.iter_mut().enumerate() {
            let id=n(&share,"id");
            row["id"]=json!(format!("s{id}-{i}"));row["dav_source"]=json!(-id);
            row["dav_name"]=share["peer"].clone();row["shared"]=json!(true);
            row["reminder_minutes"]=json!(-1);
            row["legacy_dates"]=json!(spec.period!="laufend" && share["extent"].is_null());
        }
        data.extend(items);
    }
    Ok(data)
}

pub fn availability(db:&Connection, args:&Value) -> Result<Value> {
    use std::collections::BTreeSet;
    let ids:BTreeSet<i64>=serde_json::from_value(args["ids"].clone())?;
    let local:BTreeSet<i64>=serde_json::from_value(args.get("local_ids").cloned().unwrap_or(json!([])))?;
    ensure!(!ids.is_empty() || !local.is_empty(),"Bitte mindestens einen Kalender wählen.");
    let tx=db.unchecked_transaction()?;
    let mut sources=Vec::new();
    for id in &local {
        ensure!(*id>0 && tx.query_row("SELECT EXISTS(SELECT 1 FROM local_calendars WHERE id=?)",[id],|r|r.get::<_,bool>(0))?,"Kalenderquelle fehlt.");
        sources.push(json!({"local":id}));
    }
    if ids.contains(&0) {sources.push(json!({"id":0}));}
    for row in crate::dav::sources(&tx)? {
        if ids.contains(&n(&row,"id")) && s(&row,"kind")=="events" {
            ensure!(!s(&row,"last_sync").is_empty(),"Für {} fehlt der erste Kalenderabgleich.",s(&row,"name"));
            if !row["ms_calendar"].is_null() {
                let covered:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM ms_windows WHERE source=? AND day_from<=? AND day_until>=? AND stamp BETWEEN unixepoch()-300 AND unixepoch())",params![n(&row,"id"),s(args,"from"),s(args,"until")],|r|r.get(0))?;
                ensure!(covered && !s(args,"from").is_empty() && s(args,"until")>s(args,"from"),"Für diesen Zeitraum fehlt der Kalenderabgleich.");
            }
            sources.push(json!({"id":row["id"]}));
        }
    }
    let shared=status(&tx)?;
    for row in shared["shares"].as_array().unwrap() {
        let id=-n(row,"id");
        if ids.contains(&id) && s(row,"phase")=="active" && s(row,"side")=="reader" && on(&row["cached"]) {
            sources.push(json!({"id":id,"peer":row["peer"],"account":row["account"],"spec":row["spec"],"extent":row["extent"]}));
        }
    }
    ensure!(sources.len()==ids.len()+local.len(),"Eine gewählte Freigabe oder Kalenderquelle ist nicht mehr verfügbar. Bitte die Zeitsuche neu öffnen.");
    let mut records=Vec::new();
    if ids.iter().any(|id|*id>=0) || !local.is_empty() {
        records=crate::organizer::list(&tx,"events")?;
        records.retain(|row| match row["local_calendar"].as_i64() {
            Some(id) if args.get("local_ids").is_some() => local.contains(&id),
            _ => ids.contains(&n(row,"dav_source"))
        });
    }
    if ids.iter().any(|id|*id<0) {
        records.extend(shared_records(&tx,Some(&serde_json::to_string(&ids)?))?);
    }
    let version:i64=tx.query_row("SELECT version FROM calendar_revision",[],|r|r.get(0))?;
    tx.commit()?;
    Ok(json!({"sources":sources,"records":records,"version":[version,shared["revision"]]}))
}
// Invalid or unrelated mail remains ordinary mail. Only a recognized, authenticated
// control message may disappear from the mail list. Invitations stay readable there.
fn decoded(raw:&[u8])->Option<(Packet,String)> {
    if raw.len()>WIRE_LIMIT {return None;}
    let mail=mailparse::parse_mail(raw).ok()?;
    if mail.headers.get_first_value("X-Sioni-Kalender").as_deref()!=Some("1") {return None;}
    let part=mail.subparts.iter().find(|p|p.ctype.mimetype.eq_ignore_ascii_case(MIME))?;
    let packet:Packet=serde_json::from_slice(&part.get_body_raw().ok()?).ok()?;
    let address=|field|crate::mime::address(&mail.headers.get_first_value(field).unwrap_or_default()).0.to_ascii_lowercase();
    if packet.v!=1 || Uuid::parse_str(&packet.channel).is_err() || address("From")!=packet.from
        || address("To")!=packet.to || packet.from==packet.to || addr(&packet.from).is_err() {return None;}
    Some((packet,mail.headers.get_first_value("Message-ID").unwrap_or_default()))
}
// Providers may mirror the same envelope into Sent and All Mail. Verify it
// without importing invitations or running state transitions from archive folders.
pub fn known_copy(db:&Connection,account:&Value,raw:&[u8])->Result<bool> {
    let Some((p,_))=decoded(raw) else {return Ok(false)};
    let local=s(account,"email").to_ascii_lowercase();
    let (peer,outbound)=if p.from==local{(&p.to,true)}else if p.to==local{(&p.from,false)}else{return Ok(false)};
    let row=rows(db,"SELECT side,secret FROM calendar_shares WHERE account=? AND channel=? AND peer=? AND local_email=?",
        params![n(account,"id"),p.channel,peer,local])?.pop();
    let Some(row)=row else {return Ok(false)};
    let from_owner=(s(&row,"side")=="owner")==outbound;
    let control=matches!((from_owner,p.op.as_str()),(true,"update"|"revoke")|(false,"accept"|"leave"));
    Ok(control && p.open(s(&row,"secret")).is_ok())
}
pub fn receive(db:&Connection, account:&Value, raw:&[u8]) -> Result<bool> {
    let Some((packet,message_id))=decoded(raw) else {return Ok(false)};
    let local=s(account,"email").trim().to_ascii_lowercase();
    if packet.to!=local{return Ok(false);}
    let sender=packet.from.clone();
    let tx=db.unchecked_transaction()?;
    let aid=n(account,"id");let ch=packet.channel.to_string();
    let share=rows(&tx,"SELECT * FROM calendar_shares WHERE account=? AND channel=?",params![aid,ch])?.pop();
    if packet.op=="invite" {
        if share.is_some() || packet.body.len()>4096 || crate::rules::sender_status(&tx,aid,&sender)?==Some(true) {return Ok(false);}
        let Ok(body)=serde_json::from_str::<Value>(&packet.body) else {return Ok(false)};
        let Ok(spec)=serde_json::from_value::<Spec>(body["spec"].clone()) else {return Ok(false)};
        if spec.validate().is_err() || key(s(&body,"secret")).is_err() {return Ok(false);}
        tx.execute("INSERT INTO calendar_shares(account,channel,side,local_email,peer,spec,secret,phase,invite_message) VALUES(?,?,'reader',?,?,?,?,'pending',?)",params![aid,ch,local,sender,serde_json::to_string(&spec)?,s(&body,"secret"),message_id])?;
        let id=tx.last_insert_rowid();
        let early=tx.query_row("SELECT packet FROM calendar_early_end WHERE account=? AND channel=? AND peer=?",params![aid,ch,sender],|r|r.get::<_,String>(0)).optional()?;
        if let Some(previous)=early {
            if serde_json::from_str::<Packet>(&previous).ok().is_some_and(|p|p.open(s(&body,"secret")).is_ok()) {close(&tx,id)?;}
            tx.execute("DELETE FROM calendar_early_end WHERE account=? AND channel=? AND peer=?",params![aid,ch,sender])?;
        }
        tx.commit()?;return Ok(false);
    }
    let Some(share)=share else {
        // Different mail servers can deliver a revocation before its invitation.
        if packet.op=="revoke" && packet.body.len()<2048 {
            tx.execute("DELETE FROM calendar_early_end WHERE expires<unixepoch()",[])?;
            tx.execute("INSERT OR IGNORE INTO calendar_early_end SELECT ?,?,?,?,unixepoch()+2592000 WHERE (SELECT count(*) FROM calendar_early_end WHERE account=?)<256",params![aid,ch,sender,serde_json::to_string(&packet)?,aid])?;
            tx.commit()?;
        }
        return Ok(false);
    };
    if s(&share,"peer")!=sender || s(&share,"local_email")!=local {return Ok(false);}
    let Ok(body)=packet.open(s(&share,"secret")) else {return Ok(false)};
    let owner=s(&share,"side")=="owner";let phase=s(&share,"phase");let id=n(&share,"id");
    match (owner,packet.op.as_str()) {
        (true,"accept") if phase=="offered" && key(s(&body,"challenge")).is_ok() => {
            tx.execute("UPDATE calendar_shares SET phase='active',challenge=?,prepared_revision=-1 WHERE id=?",params![s(&body,"challenge"),id])?;
        }
        (false,"update") if matches!(phase,"joining"|"active") => {
            if s(&body,"challenge")!=s(&share,"challenge") || s(&share,"challenge").is_empty() {return Ok(false);}
            if n(&body,"seq")>n(&share,"seq") {
                if validate_records(&body["records"]).is_err(){return Ok(false);}
                let data=serde_json::to_string(&body["records"])?;
                if data.len()>DATA_LIMIT{return Ok(false);}
                let spec:Spec=serde_json::from_str(s(&share,"spec"))?;
                let Ok(extent)=checked_extent(&spec,&body["extent"]) else {return Ok(false)};
                tx.execute("INSERT OR REPLACE INTO calendar_share_cache(share,records,extent) VALUES(?,?,?)",params![id,data,extent])?;
                tx.execute("UPDATE calendar_shares SET seq=?,phase='active',stamp=unixepoch(),problem='' WHERE id=?",params![n(&body,"seq"),id])?;
            }
        }
        (true,"leave")|(false,"revoke") if phase!="ended" => {
            tx.execute("DELETE FROM calendar_share_queue WHERE share=?",[id])?;close(&tx,id)?;
        }
        (true,"accept") if phase=="ended" => {enqueue(&tx,&share,"revoke",json!({}))?;}
        (true,"accept"|"leave")|(false,"update"|"revoke") => {}
        _ => return Ok(false),
    }
    tx.commit()?;Ok(true)
}
pub fn remember_problem(db:&Connection,id:i64,message:&str) -> Result<()> {
    db.execute("UPDATE calendar_shares SET problem=?1 WHERE id=?2 AND problem!=?1",params![message.chars().take(350).collect::<String>(),id])?;
    Ok(())
}
pub fn run(store:&Store,cmd:&str,a:&Value) -> Result<Value> {
    let db=store.db()?; let id=n(a,"id");
    Ok(match cmd {
        "shareStatus"=>status(&db)?, "shareWork"=>work(&db)?, "shareRecords"=>json!(records(&db)?),
        "shareInvite"=>json!(invite(&db,a)?), "shareChange"=>{change(&db,id,s(a,"op"),on(&a["visible"]))?;Value::Null}
        "sharePublish"=>json!(publish(&db,a)?),
        "shareProblem"=>{remember_problem(&db,id,s(a,"message"))?;Value::Null}
        _=>bail!("Unbekannte Kalenderaktion."),
    })
}
