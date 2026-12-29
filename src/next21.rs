use super::*;
use mailparse::MailHeaderMap;
pub(super) fn run(db: &mut Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    match s(a,"op"){
 "reminder21"=>{
    let time=chrono::NaiveDateTime::parse_from_str(s(a,"time"),"%Y-%m-%dT%H:%M:%S")?;
    Ok(crate::invite_policy::zone21(s(a,"zone"),time.and_utc().timestamp()).context("Zeitzone der Erinnerung unklar. Bitte in Microsoft To Do prüfen.")?.into())
 }
 "zone21"=>{
 let stamp=|k:&str|->Result<i64>{
 let raw=s(a,k);let t=chrono::NaiveDateTime::parse_from_str(raw,if raw.len()==16{"%Y-%m-%dT%H:%M"}else{"%Y-%m-%dT%H:%M:%S"})?;
 crate::invite_policy::zone21(s(a,"zone"),t.and_utc().timestamp()).context("Zeitzone unbekannt oder Ortszeit doppelt bzw. nicht vorhanden.")
 };
 let begin=stamp("start")?;let end=stamp("end")?;ensure!(end>begin,"Ende prüfen.");Ok(json!({"start":begin,"end":end}))
 }
 "export21"=>{
    let (ext,text)=if s(a,"kind")=="csv"{
      ensure!(s(a,"text").len()<=32000000,"Tabelle zu groß");("csv",s(a,"text").to_string())
    }else{
      let v=one(db,"SELECT sender,subject,date,body_text FROM messages WHERE id=? AND body_state='full'",[id])?;
      ensure!(!s(&v,"body_text").trim().is_empty(),"Kein lokaler Nachrichtentext verfügbar");
      let mut text=format!("Textkopie ohne Anhänge\r\n{}\r\n{} · {}\r\n\r\n{}\r\n\r\nAnlagenverzeichnis\r\n",s(&v,"subject"),s(&v,"sender"),s(&v,"date"),s(&v,"body_text"));
      for f in rows(db,"SELECT filename,size FROM attachments WHERE message_id=? AND is_attachment=1",[id])?{text.push_str(&format!("{} · {} Byte\r\n",s(&f,"filename"),n(&f,"size")))}
      ("txt",text)
    };
    #[cfg(windows)]{
      use std::io::Write;
      if let Some(path)=rfd::FileDialog::new().set_title("Unverschlüsselte Kopie speichern").set_file_name(format!("Sioni-Kopie.{ext}")).add_filter(ext,&[ext]).save_file(){
       ensure!(path.extension().is_some_and(|v|v.eq_ignore_ascii_case(ext)),"Dateiendung prüfen.");
       let mut f=std::fs::OpenOptions::new().write(true).create_new(true).open(path)?;
       f.write_all(b"\xef\xbb\xbf")?;f.write_all(text.as_bytes())?;f.sync_all()?;
      }
      Ok(true.into())
    }
    #[cfg(not(windows))]{Ok(json!({"ext":ext,"text":text}))}
 }
 "bookings21"=>Ok(rows(db,"SELECT e.id,e.title,e.start,e.end,e.recurrence,h.sequence,h.organizer,(SELECT group_concat(address,',') FROM meeting_members b WHERE b.event=e.id) members,m.status,m.address FROM meeting_members m JOIN events e ON e.id=m.event JOIN meeting_hosts h ON h.event=e.id JOIN settings k ON k.key='work21_rooms_'||e.id AND lower(json_extract(k.value,'$.email'))=lower(m.address) WHERE h.account=? AND h.cancelled=0 ORDER BY e.start DESC LIMIT 100",[id])?.into()),
 "load21"|"save21"=>{
 let key=match s(a,"key"){"scan24"|"files22"|"wait22"|"tabs"|"todo"|"links"|"aside"|"signature"|"rooms"|"gal"|"lists"=>format!("work21_{}_{}",s(a,"key"),id),_=>bail!("Ungültiger Bereich")};
 if s(a,"op")=="save21"{
 let data=a["data"].to_string();ensure!(data.len()<256000,"Zu viele Einträge");
 db.execute("INSERT OR REPLACE INTO settings(key,value) VALUES(?,?)",params![key,data])?;
 return Ok(true.into())}
 let v:String=db.query_row("SELECT coalesce((SELECT value FROM settings WHERE key=?),'null')",[key],|r|r.get(0))?;
 Ok(serde_json::from_str(&v)?)
 }
 "asideCount21"=>Ok(db.query_row("SELECT count(*) FROM aside19 a JOIN messages m ON m.id=a.mid JOIN folders f ON m.folder_id=f.id WHERE f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')",[],|r|r.get::<_,i64>(0))?.into()),
 "restore21"|"aside21"=>{
 let ids=a["ids"].as_array().context("Auswahl fehlt")?; ensure!(ids.len()<=10000,"Zu viele Nachrichten");
 let data=a["ids"].to_string();
 if s(a,"op")=="aside21"{db.execute("DELETE FROM aside19 WHERE mid IN (SELECT value FROM json_each(?))",[data])?;return Ok(true.into())}
 if a["meta24"]!=true{return Ok(rows(db,"SELECT m.id FROM json_each(?) j JOIN messages m ON m.id=j.value ORDER BY j.key",[data])?.into())}
 Ok(rows(db,"SELECT m.id,m.subject,m.sender,m.account_id FROM json_each(?) j JOIN messages m ON m.id=j.value ORDER BY j.key",[data])?.into())
 }
 "contacts21"=>{
 let list=a["emails"].as_array().context("Keine Auswahl")?;ensure!(id>0&&list.len()<=100,"Auswahl prüfen");
 let tx=db.transaction()?;let mut added=Vec::new();
 for v in list{
 let email=v.as_str().context("Adresse fehlt")?;
 if a["undo"]==true{tx.execute("DELETE FROM known18 WHERE owner=? AND email=?",params![id,email])?;}
 else if tx.execute("INSERT OR IGNORE INTO known18 SELECT account_id,sender_key FROM mail_sender_keys WHERE account_id=? AND sender_key=? LIMIT 1",params![id,email])?>0{added.push(email)}
 }
 tx.commit()?;Ok(json!(added))
 }
 "travel21"=>{
 let days=n(a,"days");ensure!(id>0&&(0..=36500).contains(&days),"Ordner und Zeitraum prüfen");
 let mut v=one(db,"SELECT count(*) total,count(*) FILTER(WHERE m.body_state='full') originals,count(*) FILTER(WHERE m.body_state='headers' AND t.mid IS NOT NULL) texts,count(*) FILTER(WHERE m.body_state='headers' AND t.mid IS NULL) missing,coalesce(sum(max(m.size,0)) FILTER(WHERE m.body_state='headers'),0) bytes,count(*) FILTER(WHERE m.body_state='headers' AND coalesce(m.size,0)<=0) unknown FROM messages m LEFT JOIN travel_text18 t ON t.mid=m.id WHERE m.folder_id=?1 AND (?2=0 OR date(m.date,'localtime') BETWEEN date('now','localtime','-'||(?2-1)||' days') AND date('now','localtime'))",params![id,days])?;
 let owner=db.query_row("SELECT account_id FROM folders WHERE id=?",[id],|r|r.get::<_,i64>(0))?;
 let budget=db.query_row("SELECT coalesce((SELECT CAST(json_extract(data,'$.budget') AS INTEGER) FROM prefs19 WHERE owner=?),0)",[owner],|r|r.get::<_,i64>(0))?.clamp(0,10000000)*1048576;
 if budget>0{let used=db.query_row("SELECT coalesce(sum(CASE WHEN m.body_state='full' THEN max(m.size,0) ELSE length(cast(t.content AS blob)) END),0) FROM messages m LEFT JOIN travel_text18 t ON t.mid=m.id WHERE m.account_id=?",[owner],|r|r.get::<_,i64>(0))?;v["remaining"]=json!((budget-used).max(0))}
 Ok(v)
 }
 "lists21"=>{
 let mut stmt=db.prepare("SELECT h.message_id,substr(h.content,1,65536),m.subject FROM original_message_headers h JOIN messages m ON m.id=h.message_id JOIN folders f ON f.id=m.folder_id WHERE m.account_id=? AND f.kind='inbox' AND h.message_id<? ORDER BY h.message_id DESC LIMIT 500")?;
 let mut rs=stmt.query(params![id,if n(a,"before")>0{n(a,"before")}else{i64::MAX}])?;
 let mut list=Vec::new();let mut last=0;let mut count=0;
 while let Some(r)=rs.next()?{
 count+=1;last=r.get::<_,i64>(0)?;
 let raw=r.get::<_,Vec<u8>>(1)?;
 if let Ok((h,_))=mailparse::parse_headers(&raw){
 if let Some(name)=h.get_first_value("List-Id"){
 let code=name.rsplit('<').next().unwrap_or("").trim_end_matches('>').trim().to_ascii_lowercase();
 if !code.is_empty()&&code.len()<256{ list.push(json!({"id":last,"name":code,"subject":r.get::<_,String>(2)?}))}
 }}
 }
 Ok(json!({"rows":list,"before":if count==500{last}else{0}}))
 }
 _=>bail!("Unbekannte Aktion")
 }
}

#[test]
fn profile21() -> Result<()> {
 let tmp=tempfile::tempdir()?;let store=Store::open(tmp.path())?;let mut db=store.db()?;
 db.execute_batch("INSERT INTO accounts(id,email,enabled) VALUES(1,'qa@example.test',1);
 INSERT INTO folders(id,name,kind,account_id) VALUES(101,'In','inbox',1);
 INSERT INTO messages(id,account_id,folder_id,sender,subject,source_key,body_state,recipient,size,body_text) VALUES(1,1,101,'test@example.org','Hello','a','full','Name <alias@example.org>',50,'Nur Text'),(2,1,101,'a@example.org','Other','b','headers','qa@example.test',0,''),(3,1,101,'b@example.org','Empty','c','headers','no@example.test',20,'');
 INSERT INTO travel_text18(mid,content) VALUES(2,'Test');
 INSERT INTO prefs19 VALUES(1,'{\"direct\":true,\"aliases\":[\"alias@example.org\"],\"budget\":1}');
 INSERT INTO aside19 VALUES(1);INSERT INTO aside19 VALUES(2);")?;
 assert_eq!(db.query_row("SELECT count(*) FROM direct21",[],|r|r.get::<_,i64>(0))?,2);
 db.execute("INSERT INTO original_message_headers VALUES(1,?)",[b"List-Id: Demo <sample.example.org>\r\n\r\n".as_slice()])?;
 assert_eq!(run(&mut db,&json!({"op":"lists21","id":1}))?["rows"][0]["name"],"sample.example.org");
 let travel=run(&mut db,&json!({"op":"travel21","id":101}))?;
 for k in ["originals","texts","missing","unknown"]{assert_eq!(travel[k],1)}
 assert_eq!(travel["bytes"],20);
 let known=run(&mut db,&json!({"op":"contacts21","id":1,"emails":["test@example.org","a@example.org"]}))?;
 assert_eq!(known.as_array().unwrap().len(),2);
 run(&mut db,&json!({"op":"contacts21","id":1,"emails":known,"undo":true}))?;
 assert_eq!(run(&mut db,&json!({"op":"asideCount21"}))?,2);
 run(&mut db,&json!({"op":"aside21","ids":[1,2]}))?;
 assert_eq!(run(&mut db,&json!({"op":"asideCount21"}))?,0);
 assert_eq!(run(&mut db,&json!({"op":"restore21","ids":[2,9,1]}))?,json!([{"id":2},{"id":1}]));
 run(&mut db,&json!({"op":"save21","key":"tabs","data":[1,2]}))?;
 drop(db);let mut db=store.db()?;
 assert_eq!(run(&mut db,&json!({"op":"load21","key":"tabs"}))?,json!([1,2]));
 assert!(run(&mut db,&json!({"op":"zone21","zone":"Europe/Berlin","start":"2026-03-29T02:30","end":"2026-03-29T04:30"})).is_err());
 assert!(run(&mut db,&json!({"op":"zone21","zone":"Europe/Berlin","start":"2026-10-25T02:30","end":"2026-10-25T04:30"})).is_err());
 let x=run(&mut db,&json!({"op":"zone21","zone":"Europe/Berlin","start":"2026-03-29T01:30","end":"2026-03-29T03:30"}))?;
 assert_eq!(n(&x,"end")-n(&x,"start"),3600);
 for (i,name) in ["a.zip","x.ZIP","word.DOCX","old.doc","test.zip.exe","img.JPG","y.xlsx","Bild.png","test.pdf"].iter().enumerate(){
 db.execute("INSERT INTO attachments(id,message_id,filename,content_type,size,path,is_attachment) VALUES(?,1,?,'application/octet-stream',11,?,1)",params![i+1,name,format!("attachments/{i}")])?;
 }
 for (k,cnt) in [("ext:docx+png",2),("ext:zip",2),("ext:zip' OR 1=1",0),("ext:zip.exe",0),("zip",2),("word",2),("jpg",1),("png",1),("excel",1),("pdf",1),("rar",0)]{
 let q=json!({"desk15":true,"fileType":k,"account":1});
 assert_eq!(crate::pdf_search::find(&db,&q,true,100)?.len(),cnt,"{k}");
 }
 db.execute("UPDATE messages SET has_attachments=1,date='2026-03-31T23:59:59Z' WHERE id=1",[])?;
 assert_eq!(crate::store::selection_ids(&db,&json!({"kind":"all","attachment_type":"word,ext:zip","all_types24":true}))?,vec![1]);
 assert!(crate::store::selection_ids(&db,&json!({"kind":"all","attachment_type":"word,ext:stl","all_types24":true}))?.is_empty());
 let q=json!({"desk15":true,"fileType":"pdf,word,zip","account":1,"min22":11,"max22":11,"from22":1772323200,"to22":1775001600});
 assert_eq!(crate::pdf_search::find(&db,&q,true,100)?.len(),5);
 let mut q=q;q["max22"]=10.into();assert!(crate::pdf_search::find(&db,&q,true,100)?.is_empty());
 assert_eq!(crate::store::selection_ids(&db,&json!({"kind":"all","attachment_type":"word,zip"}))?,vec![1]);
 assert_eq!(crate::store::selection_ids(&db,&json!({"kind":"all","list_id22":"sample.example.org"}))?,vec![1]);
 assert!(crate::store::selection_ids(&db,&json!({"kind":"all","list_id22":"other.example.org"}))?.is_empty());
 #[cfg(not(windows))]assert!(s(&run(&mut db,&json!({"op":"export21","id":1}))?,"text").contains("word.DOCX"));
 Ok(())
}
