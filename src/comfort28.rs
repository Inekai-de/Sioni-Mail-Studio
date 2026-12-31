// Local-only operations. Message content and flags are never changed by the receipt list.
use crate::store::{n,s,rows,setting,set};
use anyhow::{ensure,Context,Result};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use chrono::{NaiveDate,Datelike};
use std::sync::atomic::{AtomicBool,Ordering};
static DIAG:AtomicBool=AtomicBool::new(false);
pub fn diagnostic()->bool{DIAG.load(Ordering::Relaxed)}
#[cfg(windows)]
pub fn init(){
 #[link(name="user32")] extern "system" { fn GetAsyncKeyState(key:i32)->i16; }
 // The switch lasts only for this process.
 let shift=unsafe{GetAsyncKeyState(0x10)<0};
 DIAG.store(shift||std::env::args_os().any(|a|a=="--diagnose"),Ordering::Relaxed);
}
pub fn index(db:&Connection,id:i64,h:&Value)->Result<()> {
 if h["receipt_notice"].is_object(){
 db.execute("INSERT OR REPLACE INTO receipts28 VALUES(?,?)",params![id,h["receipt_notice"].to_string()])?;
 }
 Ok(())
}
pub fn hold(db:&Connection,now:i64)->Result<()>{
 let grace=setting(db,"late28",json!(0))?.as_i64().unwrap_or(0);
 if (1..=10080).contains(&grace){
 db.execute("UPDATE scheduled_mail SET state='failed',error='Versandtermin überschritten. Bitte neu planen, jetzt senden oder zurück in Entwürfe.' WHERE state='ready' AND due<? AND message_id IN (SELECT mid FROM plans28)",[now-grace*60])?;
 }
 Ok(())
}
pub fn day(db:&Connection,mut date:NaiveDate,dir:i64)->Result<NaiveDate>{
 if dir==0{return Ok(date)}
 let grid=setting(db,"planner_grid",Value::Null)?;
 let skip=setting(db,"holidays28",json!([]))?;
 let mut q=db.prepare_cached("SELECT EXISTS(SELECT 1 FROM events WHERE start=? AND all_day=1 AND source_key LIKE 'hol:%' AND coalesce(local_calendar,0) IN (SELECT value FROM json_each(?)))")?;
 for _ in 0..370{
 let i=date.weekday().num_days_from_monday() as usize;
 if grid["days"][i]["active"].as_bool().unwrap_or(i<5)&& !q.query_row(params![date.to_string(),skip.to_string()],|r|r.get::<_,bool>(0))?{return Ok(date)}
 date=date.checked_add_signed(chrono::Duration::days(dir.signum())).context("Datum ungültig.")?;
 }
 anyhow::bail!("Kein Arbeitstag gefunden. Bitte Arbeitszeiten prüfen.")
}
pub fn upcoming(db:&Connection,task:i64,cur:NaiveDate,anchor:NaiveDate,repeat:&str,dir:i64,count:usize)->Result<Vec<(NaiveDate,NaiveDate)>>{
 let row=rows(db,"SELECT nominal FROM board28 WHERE task=?",[task])?;
 let mut base=row.first().and_then(|v|s(v,"nominal").parse().ok()).unwrap_or(cur);
 let mut last=cur;
 let mut today=chrono::Local::now().date_naive();
 let mut out=vec![];
 for _ in 0..400{
 let next=crate::planning::next_date(base,anchor,repeat,today)?;
 let actual=day(db,next,dir)?;
 base=next;
 if actual>last&&actual>=today{out.push((next,actual));last=actual;if out.len()==count{return Ok(out)}}
 today=today.max(next);
 }
 anyhow::bail!("Wiederholung prüfen.")
}
fn notices(db:&Connection,before:i64,a:&Value)->Result<Value>{
 let mut data=rows(db,"SELECT (SELECT email FROM accounts WHERE id=m.account_id) AS owner29,m.id,m.subject,m.sender,m.account_id,m.message_id,m.body_state,f.kind AS folder_kind,x.info
 FROM receipts28 x JOIN messages m ON m.id=x.mid JOIN folders f ON m.folder_id=f.id WHERE x.mid<? AND f.kind NOT IN ('sent','drafts','outbox','trash','junk') AND f.trash_root IS NULL
 AND NOT EXISTS(SELECT 1 FROM mdn_decisions d WHERE d.account=m.account_id AND d.original=m.message_id AND d.target=m.sender COLLATE NOCASE)
 AND (?2=0 OR m.account_id=?2)
 AND (?3=0 OR (coalesce(json_extract(x.info,'$.blocked'),'')<>'' OR coalesce(m.account_id,0)=0)=(?3=2))
 ORDER BY x.mid DESC LIMIT 100",[if before>0{before}else{i64::MAX},n(a,"account"),n(a,"filter") ])?;
 for v in &mut data{v["info"]=serde_json::from_str(s(v,"info"))?;}
 Ok(data.into())
}
pub fn run(db:&Connection,a:&Value)->Result<Value>{
 let id=n(a,"id");
 match s(a,"op"){
 "decisions"=>return Ok(rows(db,"SELECT d.rowid AS rid,d.action,d.stamp,d.target,t.state,a.email FROM decisions28 d JOIN accounts a ON a.id=d.account LEFT JOIN scheduled_mail t ON t.message_id=d.outgoing WHERE (?1=0 OR d.account=?1) AND d.stamp>=?2 AND (?3='' OR d.action=?3) AND (?4=0 OR d.rowid<?4) AND instr(lower(d.target),lower(?5))>0 ORDER BY d.rowid DESC LIMIT 100",params![n(a,"account"),n(a,"since"),s(a,"action"),n(a,"before"),s(a,"q")])?.into()),
 "options29"=>{
    let key=match s(a,"kind"){
        "limits"=>"limits29",
        _=>anyhow::bail!("Option fehlt")
    };
    if let Some(value)=a.get("value"){ensure!(value.to_string().len()<65536,"Auswahl zu groß.");set(db,&key,value)?;}
    return setting(db,&key,Value::Null)
 }
 "board29"=>{
    let lane=n(a,"lane");
    let filter=" FROM tasks t LEFT JOIN board28 b ON b.task=t.id WHERE NOT EXISTS(SELECT 1 FROM dav_links l WHERE l.kind='tasks' AND l.item=t.id) AND (CASE WHEN t.done THEN 3 ELSE coalesce(b.lane,0) END)=?1";
    let pred=" AND instr(lower(t.title),lower(?2))>0 AND CASE ?3 WHEN 1 THEN t.due<>'' AND substr(t.due,1,10)<?4 AND NOT t.done WHEN 2 THEN substr(t.due,1,10)=?4 WHEN 3 THEN t.due='' ELSE 1 END";
    let total:i64=db.query_row(&format!("SELECT count(*){filter}"),[lane],|r|r.get(0))?;
    let count:i64=db.query_row(&format!("SELECT count(*){filter}{pred}"),params![lane,s(a,"q"),n(a,"filter"),s(a,"today")],|r|r.get(0))?;
    let items=rows(db,&format!("SELECT t.id,t.title,t.done,t.due{filter}{pred} ORDER BY t.id LIMIT 50 OFFSET ?5"),params![lane,s(a,"q"),n(a,"filter"),s(a,"today"),n(a,"offset")])?;
    return Ok(json!({"items":items,"total":total,"count":count}))
 }
 "watchlist"=>return Ok(rows(db,"SELECT key,json_extract(value,'$.mid') AS mid,json_extract(value,'$.stamp') AS stamp,json_extract(value,'$.days') AS days FROM settings WHERE key LIKE 'news28:%' AND json_type(value)='object' ORDER BY stamp DESC",[])?.into()),
 "news"=>{
 let rec=crate::store::one(db,"SELECT m.account_id,m.sender,coalesce(sioni_list22(coalesce(substr(h.content,1,65536),x'')),'') AS list FROM messages m LEFT JOIN original_message_headers h ON h.message_id=m.id WHERE m.id=?",[id])?;
 let key=format!("news28:{}:{}",n(&rec,"account_id"),if s(&rec,"list").is_empty(){format!("sender:{}",s(&rec,"sender"))}else{format!("list:{}",s(&rec,"list"))});
 if a["days"].is_i64(){let grace=n(a,"days");ensure!((-1..=90).contains(&grace),"Frist prüfen.");
 let now=chrono::Utc::now().timestamp();
 let stamp=if a["stamp"].is_i64(){n(a,"stamp")}else{now};
 ensure!((0..=now).contains(&stamp),"Kein zukünftiges Datum.");
 let v=if grace<0{Value::Null}else{json!({"mid":id,"days":grace,"stamp":stamp,"last":if stamp<now {0}else{db.query_row("SELECT coalesce(max(id),0) FROM messages",[],|r|r.get::<_,i64>(0))?}})};
 set(db,&key,&v)?;}
 let mut v=setting(db,&key,Value::Null)?;
 if v.is_object(){let matches=rows(db,"SELECT m.id,m.subject FROM messages m JOIN folders f ON m.folder_id=f.id LEFT JOIN original_message_headers h ON h.message_id=m.id WHERE m.id>? AND m.account_id=? AND f.kind='inbox' AND unixepoch(m.created)>=? AND ((?4<>'' AND sioni_list22(coalesce(substr(h.content,1,65536),x''))=?4) OR (?4='' AND m.sender=?5 AND coalesce(sioni_list22(coalesce(substr(h.content,1,65536),x'')),'')=''))",params![n(&v,"last"),n(&rec,"account_id"),n(&v,"stamp")+n(&v,"days")*86400,s(&rec,"list"),s(&rec,"sender")])?;v["amount"]=matches.len().into();v["matches"]=matches.into();}
 return Ok(json!({"list":rec["list"],"value":v}))
 }
 "reports"=>return Ok(rows(db,"SELECT DISTINCT r.id,r.subject,r.sender,EXISTS(SELECT 1 FROM reply_links l WHERE l.message_id=r.id AND l.owner=m.account_id AND l.parent=lower(m.message_id) AND m.message_id<>'') AS linked FROM messages m JOIN messages r ON m.account_id=r.account_id JOIN folders f ON f.id=r.folder_id WHERE m.id=? AND f.kind NOT IN ('trash','sent','drafts','outbox','junk') AND r.id<>m.id AND (linked OR lower(r.subject) LIKE '%recall%' OR lower(r.subject) LIKE '%rückruf%') ORDER BY linked DESC,r.id DESC LIMIT 50",[id])?.into()),
 "diag"=>return Ok(diagnostic().into()),
 "watch"=>{if a["value"].is_boolean(){set(db,"watch_only28",&a["value"])?;}return setting(db,"watch_only28",json!(false))}
 "notices"=>return notices(db,n(a,"before"),a),
 "scan"=>{
 // Read existing local headers in bounded pages, only on explicit request.
 let tx=db.unchecked_transaction()?;
 let mut last=n(a,"after");
 let mut count=0;
 {
 let mut st=tx.prepare("SELECT h.message_id,h.content,m.sender FROM original_message_headers h JOIN messages m ON h.message_id=m.id WHERE h.message_id>? ORDER BY h.message_id LIMIT 250")?;
 let mut it=st.query([last])?;
 while let Some(r)=it.next()?{last=r.get(0)?;count+=1;
 let bytes:Vec<u8>=r.get(1)?;
 if let Ok((head,_))=mailparse::parse_headers(&bytes){if let Some(mut info)=crate::mail_receipts::notice(&head,&r.get::<_,String>(2)?){
 info["blocked"]=crate::mail_receipts::reason28(&head,&r.get::<_,String>(2)?).into();
 tx.execute("INSERT OR IGNORE INTO receipts28 VALUES(?,?)",params![last,info.to_string()])?;
 }}
 }}
 tx.commit()?;return Ok(json!({"after":last,"more":count==250}))
 }
 "title"=>{let title=s(a,"title").trim();ensure!(title.chars().count()<=180&&!title.chars().any(|c|c.is_control()||crate::protection::bidi(c)),"Ungültiger Titel.");
 if title.is_empty(){db.execute("DELETE FROM titles28 WHERE mid=?",[id])?;}else{db.execute("INSERT OR REPLACE INTO titles28 VALUES(?,?)",params![id,title])?;}}
 "alert"=>{let tx=db.unchecked_transaction()?;
 let group:i64=tx.query_row("SELECT thread_id FROM thread_members WHERE message_id=?",[id],|r|r.get(0)).context("Unterhaltung noch nicht indiziert.")?;
 tx.execute("DELETE FROM alerts28 WHERE mid IN (SELECT message_id FROM thread_members WHERE thread_id=?)",[group])?;
 let until=n(a,"until");
 if until!=0{ensure!(until==-1||until>chrono::Utc::now().timestamp(),"Bitte zukünftiges Datum wählen.");tx.execute("INSERT INTO alerts28 VALUES(?,?)",params![id,until])?;}
 tx.commit()?;}
 "alerts"=>return Ok(rows(db,"SELECT a.mid AS id,m.subject,a.until_time FROM alerts28 a JOIN messages m ON a.mid=m.id WHERE a.until_time=-1 OR a.until_time>unixepoch() ORDER BY a.mid DESC",[])?.into()),
 "plans"=>return Ok(json!({"late":setting(db,"late28",json!(0))?,"items":rows(db,"SELECT m.id,m.subject,t.due,t.state,t.error FROM scheduled_mail t JOIN messages m ON m.id=t.message_id WHERE t.state='ready' OR t.error LIKE 'Versandtermin überschritten.%' ORDER BY t.due",[])?})),
 "late"=>{ensure!((0..=10080).contains(&id),"Ungültige Minuten.");let tx=db.unchecked_transaction()?;
 if id>0{
 tx.execute("INSERT OR IGNORE INTO plans28(mid) SELECT message_id FROM scheduled_mail WHERE state='ready'",[])?;
 if a["hold29"]==true {tx.execute("UPDATE scheduled_mail SET state='failed',error='Versandtermin überschritten. Bitte neu planen.' WHERE state='ready' AND due<=unixepoch()",[])?;}
 }
 set(&tx,"late28",&json!(id))?;tx.commit()?;}
 "shift"=>{let tx=db.unchecked_transaction()?;let delta=n(a,"delta");
 ensure!(delta.abs_diff(0)<=315360000 && delta!=0,"Ungültiger Zeitraum.");
 for item in a["items"].as_array().context("Auswahl fehlt")?{
 let mid=n(item,"id");let due=n(item,"due");
 ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=? AND due=? AND (state='ready' OR error LIKE 'Versandtermin überschritten.%'))",params![mid,due],|r|r.get::<_,bool>(0))?,"Versandstatus geändert. Bitte neu laden.");
 let target=item["target"].as_i64().unwrap_or(due.checked_add(delta).context("Ungültiges Datum")?);
 ensure!(target>chrono::Utc::now().timestamp(),"Versand muss in der Zukunft liegen.");
 crate::outbox::change(&tx,mid,"schedule",target)?;
 }tx.commit()?;}
 "holidays"=>return Ok(json!({"selected":setting(db,"holidays28",json!([]))?,"items":rows(db,"SELECT DISTINCT coalesce(e.local_calendar,0) AS id,coalesce(l.name,'Mein Kalender') AS name FROM events e LEFT JOIN local_calendars l ON e.local_calendar=l.id WHERE e.source_key LIKE 'hol:%'",[])?})),
 "select"=>{ensure!(a["ids"].is_array(),"Auswahl fehlt");set(db,"holidays28",&a["ids"])?;}
 "day"=>return Ok(day(db,s(a,"date").parse()?,1)?.to_string().into()),
 "move29"=>{
    let lane=n(a,"lane");ensure!((0..=3).contains(&lane),"Ungültige Spalte.");
    let tx=db.unchecked_transaction()?;
    let old:i64=tx.query_row("SELECT CASE WHEN t.done THEN 3 ELSE coalesce(b.lane,0) END FROM tasks t LEFT JOIN board28 b ON b.task=t.id WHERE t.id=? AND NOT EXISTS(SELECT 1 FROM dav_links WHERE kind='tasks' AND item=t.id)",[id],|r|r.get(0))?;
    ensure!(old==n(a,"from"),"Aufgabe wurde inzwischen geändert.");
    if lane!=3{tx.execute("INSERT INTO board28(task,lane) VALUES(?,?) ON CONFLICT(task) DO UPDATE SET lane=excluded.lane",params![id,lane])?;}
    if (lane==3)!=(old==3){crate::planning::save_task29(&tx,&json!({"id":id,"done":lane==3}))?;}
    tx.commit()?;
 }
 "lane"=>{ensure!((0..=2).contains(&n(a,"lane")),"Ungültiger Status.");db.execute("INSERT INTO board28(task,lane) VALUES(?,?) ON CONFLICT(task) DO UPDATE SET lane=excluded.lane",params![id,n(a,"lane")])?;}
 "future"=>{let task=crate::planning::task_rows(db,id)?.into_iter().next().context("Aufgabe fehlt")?;
 let dir=n(a,"shift");ensure!(id>0&&(-1..=1).contains(&dir)&&task["dav_source"].is_null()&&!s(&task,"repeat").is_empty(),"Lokale Serie erforderlich.");
 let due=s(&task,"due").parse()?;
 let list=upcoming(db,id,due,s(&task,"anchor").parse().unwrap_or(due),s(&task,"repeat"),dir,3)?;
 if a["save"]==true{db.execute("INSERT INTO board28(task,shift) VALUES(?,?) ON CONFLICT(task) DO UPDATE SET shift=excluded.shift",params![id,dir])?;}
 return Ok(json!(list.into_iter().map(|(_,d)|d.to_string()).collect::<Vec<_>>()))}
 _=>anyhow::bail!("Unbekannte Aktion.")
 }
 Ok(Value::Null)
}

#[cfg(test)]
mod tests{
 use super::*;
 #[test]fn actions28()->Result<()>{
 let tmp=tempfile::tempdir()?;let profile=crate::store::Store::open(tmp.path())?;let db=profile.db()?;
 db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'me@example.test');INSERT INTO folders(id,name,kind,account_id) VALUES(9001,'Eingang','inbox',1);
 INSERT INTO messages(id,account_id,folder_id,subject,source_key,message_id) VALUES(1,1,9001,'Original','a','<a@host.test>'),(2,1,9001,'Original','b','<b@host.test>');
 INSERT INTO thread_members VALUES(1,1,1),(2,2,1);")?;
 run(&db,&json!({"op":"title","id":1,"title":"Drucker"}))?;
 assert_eq!(crate::store::selection_ids(&db,&json!({"kind":"all","query":"Drucker"}))?,vec![1]);
 assert_eq!(crate::store::selection_ids(&db,&json!({"kind":"all","query":"Original"}))?.len(),2);
 run(&db,&json!({"op":"watch","value":true}))?;
 run(&db,&json!({"op":"alert","id":1,"until":-1}))?;
 assert_eq!(crate::desktop_settings::Arrival::from_messages(&db,&[1,2])?.ids.len(),1);
 run(&db,&json!({"op":"alert","id":1,"until":chrono::Utc::now().timestamp()+300}))?;
 assert!(crate::desktop_settings::Arrival::from_messages(&db,&[1,2])?.ids.is_empty());
 db.execute_batch("INSERT INTO scheduled_mail(message_id,due,token,envelope) VALUES(1,1,'x','[]'),(2,2,'y','[]');INSERT INTO plans28 VALUES(1),(2)")?;
 run(&db,&json!({"op":"late","id":30}))?;assert!(crate::outbox::claim(&db,2000)?.is_none());
 let now=chrono::Utc::now().timestamp();
 db.execute("UPDATE scheduled_mail SET due=due+?",[now])?;let mut shift=json!({"op":"shift","delta":300,"items":[{"id":1,"due":now+1},{"id":2,"due":now+3}]});
 assert!(run(&db,&shift).is_err());
 assert_eq!(run(&db,&json!({"op":"plans"}))?["items"][0]["due"],now+1);
 shift["items"][1]["due"]=(now+2).into();run(&db,&shift)?;
 assert_eq!(run(&db,&json!({"op":"plans"}))?["items"][1]["due"],now+302);
 Ok(())
 }
 #[test]fn calendar28()->Result<()>{
 let tmp=tempfile::tempdir()?;let p=crate::store::Store::open(tmp.path())?;let db=p.db()?;
 db.execute_batch("INSERT INTO events(title,start,end,all_day,source_key) VALUES('Frei','2027-01-05','2027-01-06',1,'hol:test');")?;
 set(&db,"planner_grid",&json!({"days":[{"active":false}]}))?;
 set(&db,"holidays28",&json!([0]))?;
 assert_eq!(day(&db,"2027-01-02".parse()?,1)?.to_string(),"2027-01-06");
 assert_eq!(day(&db,"2027-01-03".parse()?,-1)?.to_string(),"2027-01-01");
 Ok(())
 }
}

#[cfg(test)]
mod tests29{
 use super::*;
 #[test]
 fn dates29()->Result<()>{
    let dir=tempfile::tempdir()?;
    let profile=crate::store::Store::open(dir.path())?;
    let mut db=profile.db()?;
    let mut changes=vec![];
    for day in ["2027-03-15","2027-04-19","2027-05-26"]{
      let id=crate::organizer::save(&db,"events",&json!({"title":"Stammtisch","start":day,"end":"","all_day":true}))?;
      changes.push(json!({"id":id,"clock29":true,"start":format!("{day}T19:00"),"end":format!("{day}T23:00"),"audience":[]}));
    }
    let ver=|db:&Connection|db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0));
    let args=json!({"revision":ver(&db)?,"changes":changes});
    let mut history=crate::calendar_actions::command(&mut db,"calendarBatch",&args)?;history["audiences"]=json!({"main":[]});
    drop(db);let mut db=profile.db()?;
    assert_eq!(db.query_row("SELECT count(*) FROM events WHERE all_day=0 AND start LIKE '%T19:00' AND end LIKE '%T23:00'",[],|r|r.get::<_,i64>(0))?,3);
    crate::calendar_actions::command(&mut db,"calendarUndo",&history)?;
    assert_eq!(db.query_row("SELECT count(*) FROM events WHERE all_day=1",[],|r|r.get::<_,i64>(0))?,3);
    let id=n(&changes[0],"id");
    let follow=json!({"source221":id,"original29":true,"revision":ver(&db)?,"audience":[],"timing28":{"start":"2027-03-15T19:00","end":"2027-03-15T23:00","all_day":false},"dates221":[{"start":"2027-06-07T19:00","end":"2027-06-07T23:00"}]});
    let mut history=crate::calendar_actions::command(&mut db,"calendarBatch",&follow)?;history["audiences"]=json!({"main":[]});
    assert_eq!(history["after"].as_array().unwrap().len(),2);
    crate::calendar_actions::command(&mut db,"calendarUndo",&history)?;
    db.execute("INSERT INTO followup_guests221 VALUES(?,'test@example.org',0)",[n(&changes[2],"id")])?;
    let args=json!({"revision":ver(&db)?,"changes":changes});
    assert!(crate::calendar_actions::command(&mut db,"calendarBatch",&args).is_err());
    assert_eq!(db.query_row("SELECT count(*) FROM events WHERE all_day=1",[],|r|r.get::<_,i64>(0))?,3);
    Ok(())
 }
 #[test]
 fn data29()->Result<()>{
    let dir=tempfile::tempdir()?;let profile=crate::store::Store::open(dir.path())?;let mut db=profile.db()?;
    db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'me@example.test');
    INSERT INTO folders(id,name,kind,account_id) VALUES(9001,'Eingang','inbox',1);
    WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<201)
    INSERT INTO messages(id,account_id,folder_id,subject,source_key,message_id,sender,size,date) SELECT i,1,9001,'Test','id'||i,'msg'||i,'a@test.invalid',i%3,'2027-01-01' FROM seq;
    INSERT INTO receipts28 SELECT id,json_object('blocked',CASE WHEN id=1 THEN '' ELSE 'Gesperrt' END) FROM messages;
    WITH RECURSIVE seq(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM seq WHERE i<10000) INSERT INTO tasks(title) SELECT 'Aufgabe '||i FROM seq;")?;
    let notices=run(&db,&json!({"op":"notices","account":1,"filter":1}))?;
    assert_eq!(notices[0]["id"],1);assert_eq!(notices.as_array().unwrap().len(),1);
    assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
    for old in [true,false]{
       let mut cursor=Value::Null;let mut seen=std::collections::BTreeSet::new();
       loop{
         let page=crate::studio16::run(&profile,&mut db,&json!({"op":"top","id":-1,"page27":true,"cursor29":cursor,"old":old}))?;
         let list=page["items"].as_array().unwrap();
         for item in list{assert!(seen.insert(n(item,"id")))}
         if page["more"]!=true{break}
         cursor=list.last().unwrap().clone();
       }
       assert_eq!(seen.len(),201)
    }
    let board=run(&db,&json!({"op":"board29","lane":0,"offset":150}))?;
    assert_eq!(board["total"],10000);assert_eq!(board["items"].as_array().unwrap().len(),50);
    for (from,to) in [(0,1),(1,3),(3,2)]{
       let op=json!({"op":"move29","id":151,"from":from,"lane":to});
       run(&db,&op)?;assert!(run(&db,&op).is_err());
       assert_eq!(run(&db,&json!({"op":"board29","lane":to,"q":"Aufgabe 151"}))?["items"][0]["id"],151)
    }
    run(&db,&json!({"op":"news","id":1,"days":0,"stamp":1}))?;
    assert_eq!(run(&db,&json!({"op":"watchlist"}))?[0]["mid"],1);
    assert!(run(&db,&json!({"op":"news","id":1,"days":1,"stamp":i64::MAX})).is_err());
    Ok(())
 }
}
