//! Private, per-recipient ballots. No tracking URL, read receipt or web service.
//! Processing is local and explicitly requested when opening poll results.
use crate::{compose, language::Language, store::{self, n, s, Store}};
use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Local, Utc, Duration, TimeZone};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::{collections::HashSet,sync::atomic::AtomicBool};
use uuid::Uuid;

#[path="poll_controls.rs"]
mod controls;
pub(crate) use controls::before_send;

pub(crate) const SCHEMA:&str="
CREATE TABLE IF NOT EXISTS mail_polls (
    id TEXT PRIMARY KEY, owner INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    spec TEXT NOT NULL, since INTEGER NOT NULL, closed INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS mail_poll_replies (
    poll TEXT NOT NULL REFERENCES mail_polls(id) ON DELETE CASCADE,
    sender TEXT NOT NULL, mid TEXT NOT NULL, seq INTEGER NOT NULL, choices TEXT NOT NULL,
    PRIMARY KEY (poll,sender,mid));
CREATE TABLE IF NOT EXISTS poll_queue_check (
    message INTEGER PRIMARY KEY REFERENCES scheduled_mail(message_id) ON DELETE CASCADE,
    poll TEXT NOT NULL, reminder INTEGER NOT NULL, deadline INTEGER NOT NULL);";

// Called from the mail-merge transaction, so cancellation rolls back the poll too.
pub(crate) fn record(db:&Connection,spec:&Value)->Result<()> {
    if controls::validate_batch(db,spec)?{return Ok(());}
    db.execute("INSERT INTO mail_polls(id,owner,spec,since) VALUES(?,?,?,(SELECT COALESCE(MAX(id),0) FROM messages))",
        params![s(spec,"id"),n(spec,"owner"),spec.to_string()])?;
    Ok(())
}
fn esc(v:&str)->String {
    v.replace('&',"&amp;").replace('<',"&lt;").replace('>',"&gt;").replace('"',"&quot;")
}
fn encode(v:&str)->String{utf8_percent_encode(v,NON_ALPHANUMERIC).to_string()}
// Only queue addresses the sender saw in the selected lists. A change to a
// category, linked contact or nested list invalidates that preview as well.
fn poll_addresses(db:&Connection,a:&Value)->Result<Vec<String>> {
    let mut addresses: Vec<_> = compose::recipients(s(a,"to"))
        .context("Bitte prüfe die Adressen im Feld „An“.")?
        .into_iter().map(|m|m.email.to_string()).collect();
    let Some(selection)=a.get("lists") else { return Ok(addresses); };
    let choices=selection.as_array().context("Ungültige Empfängerliste.")?;
    if choices.is_empty(){return Ok(addresses);}
    for address in &mut addresses {
        *address=crate::productivity::list_email(address)?;
    }
    let current=crate::productivity::lists(db)?;
    let mut ids=HashSet::new();
    for choice in choices {
        let id=n(choice,"id");
        ensure!(id>0 && ids.insert(id),"Ungültige Empfängerliste.");
        let changed="Kontaktliste geändert. Bitte die Listen neu laden und die Auswahl erneut prüfen.";
        let list=current.iter().find(|row|n(row,"id")==id).context(changed)?;
        ensure!(list["name"]==choice["name"] && list["members"]==choice["members"],"{}",changed);
        let members=list["members"].as_array().context(changed)?;
        ensure!(!members.is_empty(),"{}",changed);
        for member in members {
            let addr=member.as_str().context("Ungültige Empfängerliste.")?;
            ensure!(store::valid_email(addr),"Ungültige Empfängerliste.");
            addresses.push(addr.to_owned());
        }
    }
    let mut seen=HashSet::new();
    addresses.retain(|email|seen.insert(email.to_lowercase()));
    Ok(addresses)
}
fn make_poll(db:&Connection,a:&Value)->Result<(Value,Value)> {
    let owner=n(a,"account");
    let sender=store::account(db,owner)?;
    let address=s(&sender,"email");
    ensure!(store::valid_email(address),"Ungültige Absenderadresse.");
    let id=Uuid::parse_str(s(a,"token"))?.to_string();
    let question=s(a,"question").trim();
    ensure!(!question.is_empty() && !question.chars().any(char::is_control) && !question.contains("[SioniPoll "),"Bitte eine Frage eingeben.");
    let deadline=controls::deadline(a)?;
    let dates=a["dates"]==true;
    let minutes=n(a,"minutes");
    if dates{ensure!((1..=1440).contains(&minutes),"Ungültige Dauer.");}
    let mut seen=HashSet::new();
    let mut options=vec![];
    for v in a["options"].as_array().into_iter().flatten(){
        let text=v.as_str().unwrap_or("").trim();
        ensure!(!text.is_empty() && !text.chars().any(char::is_control),"Bitte alle Optionen ausfüllen.");
        let option=if dates {
            let start=DateTime::parse_from_rfc3339(text)?.with_timezone(&Local);
            ensure!(start>Utc::now(),"Bitte einen künftigen Termin wählen.");
            ensure!(deadline==0 || deadline<start.timestamp(),"Die Frist muss vor dem ersten Termin liegen.");
            let end=start.checked_add_signed(Duration::minutes(minutes)).context("Ungültige Dauer.")?;
            let mut label=format!("{} – {}",start.format("%d.%m.%Y %H:%M %:z"),end.format("%d.%m.%Y %H:%M %:z"));
            let place=a["places25"].get(options.len()).and_then(Value::as_str).unwrap_or("").trim();
            ensure!(place.chars().count()<=160 && !place.chars().any(char::is_control),"Ort prüfen.");
            if !place.is_empty(){label.push_str(" · ");label.push_str(place);}
            json!({"start":start.to_utc(),"end":end.to_utc(),"label":label,"location":place})
        } else {json!({"label":text})};
        ensure!(seen.insert(s(&option,"label").to_lowercase()),"Bitte unterschiedliche Optionen wählen.");
        options.push(option);
    }
    ensure!(options.len()>=2,"Mindestens zwei Optionen erforderlich.");
    let lang=Language::saved(db)?;
    let mut spec=json!({"id":id,"owner":owner,"question":question,"dates":dates,"options":options,"deadline":deadline});
    let mut letters=vec![];
    let mut ballots=vec![];
    let recipients=poll_addresses(db,a)?;
    if dates {
        let optional:Vec<String>=a["optional"].as_array().into_iter().flatten().map(|x|x.as_str().unwrap_or("").trim().to_lowercase()).collect();
        ensure!(optional.iter().all(|x|recipients.iter().any(|r|r.eq_ignore_ascii_case(x))),"Bitte die optionalen Teilnehmer prüfen.");
        let when=n(a,"remindAt");
        let first=options.iter().map(|o|DateTime::parse_from_rfc3339(s(o,"start")).unwrap().timestamp()).min().unwrap();
        ensure!(when==0 || (when>Utc::now().timestamp() && when<first && (deadline==0 || when<deadline)),"Bitte die Erinnerungszeit prüfen.");
        spec["optional"]=json!(optional);
        spec["reserve"]=json!(a["reserve"]==true);
        spec["remindAt"]=json!(when);
    }
    for recipient in recipients {
        let ballot=json!({"address":recipient,"token":Uuid::new_v4().simple().to_string()});
        letters.push(letter(lang,address,&spec,&ballot,false)?);
        ballots.push(ballot);
    }
    spec["ballots"]=json!(ballots);
    let batch=json!({"template":{"account_id":owner,"mail_format":"html"},"token":id,"action":"queue","confirmed":a["confirmed"],"delay":a["delay"],"letters":letters});
    Ok((spec,batch))
}
fn letter(lang:Language,address:&str,spec:&Value,ballot:&Value,reminder:bool)->Result<Value>{
    let dates=spec["dates"]==true;
    let question=s(spec,"question");
    let token=s(ballot,"token");
    let options=spec["options"].as_array().context("Ungültige Umfrage.")?;
    let hint=lang.label(if dates {"Pro Termin wählen oder in der ersten Zeile antworten, z. B. 1+, 2?, 3- (Zusage, vielleicht, Absage). 0 sagt alle Termine ab. Die letzte Antwort je Termin zählt."}
        else {"Eine Option anklicken oder mit ihrer Nummer in der ersten Zeile antworten."});
    let note=lang.label(if dates {"Betreff beibehalten. Erst die gesendete Antwort zählt."}else{"Bitte den Betreff beibehalten. Erst das Senden der Antwort gibt die Stimme ab. Die letzte Antwort zählt."});
        let heading=if reminder {format!("{} · {question}",lang.label("Erinnerung"))}else{question.to_owned()};
        let subject=format!("[SioniPoll {token}] {heading}");
        let mut html=format!("<p><strong>{}</strong></p><p>{}</p>",esc(&heading),esc(hint));
        let mut text=format!("{heading}\n\n{hint}\n\n");
        let stamp=controls::stamp(n(spec,"deadline"));
        if !stamp.is_empty(){
            let line=format!("{} · {stamp}",lang.label("Abstimmungsfrist"));
            html.push_str(&format!("<p>{}</p>",esc(&line)));
            text.push_str(&format!("{line}\n\n"));
        }
        let target=encode(address).replace("%40","@").replace("%2E",".");
        let link=|choice:&str,label:&str|{
            let href=format!("mailto:{}?subject={}&body={}",target,encode(&format!("[SioniPoll {token}]")),encode(choice));
            format!("<a href=\"{}\" style=\"display:inline-block;padding:6px 10px;border:1px solid currentColor;border-radius:4px\">{}</a>",esc(&href),esc(label))
        };
        for (i,opt) in options.iter().enumerate(){
            let line=format!("{}. {}",i+1,s(opt,"label"));
            text.push_str(&format!("{line}\n"));
            if dates {
                html.push_str(&format!("<p><strong>{}</strong><br>",esc(&line)));
                for (symbol,label) in [("+","Zusagen"),("?","Vielleicht"),("-","Absagen")]{
                    let choice=format!("{}{}",i+1,symbol);
                    let label=lang.label(label);
                    html.push_str(&link(&choice,label));
                    html.push(' ');
                    text.push_str(&format!("{choice} {label}   "));
                }
                html.push_str("</p>");text.push_str("\n\n");
            }else{
                html.push_str(&format!("<p>{}</p>",link(&(i+1).to_string(),&line)));
            }
        }
        if dates {
            let none=lang.label("Kein Termin passt");
            html.push_str(&format!("<p>{}</p>",link("0",none)));
            text.push_str(&format!("0 {none}\n"));
        }
        html.push_str(&format!("<p>{}</p>",esc(note)));
        text.push_str(&format!("\n{note}"));
    Ok(json!({"to":ballot["address"],"subject":subject,"text":text,"html":html}))
}
// Legacy number-only replies replace the entire ballot. Explicit +/-/? codes
// update only their named slots, so separate mailto clicks do not erase votes.
#[derive(Debug,PartialEq,serde::Serialize,serde::Deserialize)]
#[serde(untagged)]
enum Vote {
    Full(Vec<usize>),
    Slots { changes: Vec<(usize,usize)> },
}
fn parse_choices(text:&str,len:usize,multiple:bool)->Option<Vote> {
    let line=text.trim_start().lines().next()?.trim();
    if multiple && line=="0"{
        return Some(Vote::Slots{changes:(0..len).map(|i|(i,2)).collect()});
    }
    let mut changes=vec![];
    let mut explicit=false;
    let mut seen=HashSet::new();
    for field in line.split([',',';']){
        let v=field.trim();
        let (digits,state)=match v.as_bytes().last() {
            Some(b'+'|b'?'|b'-') if multiple=>{
                explicit=true;
                (&v[..v.len()-1],if v.ends_with('+'){0}else if v.ends_with('?'){1}else{2})
            }
            _=>(v,0)
        };
        if !digits.bytes().all(|b|b.is_ascii_digit()){return None;}
        let idx=digits.parse::<usize>().ok()?.checked_sub(1)?;
        if idx>=len || (!multiple && !changes.is_empty()) || !seen.insert(idx){return None;}
        changes.push((idx,state));
    }
    if explicit{Some(Vote::Slots{changes})}
    else{Some(Vote::Full(changes.into_iter().map(|(i,_)|i).collect()))}
}
fn tally(db:&Connection,p:&mut Value,since:i64,closed:bool)->Result<()>{
    let id=s(p,"id").to_owned();
    let len=p["options"].as_array().context("Ungültige Umfrage.")?.len();
    let ballots=p["ballots"].take();
    let voters=ballots.as_array().context("Ungültige Umfrage.")?;
    let deadline=n(p,"deadline");
    let expired=deadline>0 && Utc::now().timestamp()>=deadline;
    if !closed {
        let mut st=db.prepare("SELECT m.id,m.sender,m.message_id,m.subject,substr(m.body_text,1,4097),h.content
         FROM messages m JOIN folders f ON m.folder_id=f.id LEFT JOIN original_message_headers h ON h.message_id=m.id
         WHERE m.account_id=? AND m.id>? AND m.body_state='full' AND trim(m.message_id)<>''
         AND f.kind NOT IN ('trash','junk','spam','sent','drafts','outbox') AND f.trash_root IS NULL
         AND instr(m.subject,'[SioniPoll ')>0 AND (?3=0 OR COALESCE(unixepoch(m.created),unixepoch())<?3) ORDER BY m.id")?;
        let mut rows=st.query(params![n(p,"owner"),since,deadline])?;
        while let Some(r)=rows.next()? {
            let from=r.get::<_,String>(1)?.trim().to_lowercase();
            let subject:String=r.get(3)?;
            let Some((_,tail))=subject.split_once("[SioniPoll ") else {continue};
            let Some((token,rest))=tail.split_once(']') else {continue};
            if rest.contains("[SioniPoll ") || !voters.iter().any(|b|s(b,"token")==token && s(b,"address").to_lowercase()==from){continue;}
            if let Some(raw)=r.get::<_,Option<Vec<u8>>>(5)? {
                if crate::mime::headers(&raw).map_or(true,|h| h["automated_reply"]==true){continue;}
            }
            let body:String=r.get(4)?;
            if body.chars().take_while(|c|*c!='\n').count()>=4096{continue;}
            let Some(choices)=parse_choices(&body,len,p["dates"]==true) else {continue};
            db.execute("INSERT OR IGNORE INTO mail_poll_replies(poll,sender,mid,seq,choices) VALUES(?,?,?,?,?)",
                params![id,from,r.get::<_,String>(2)?.trim(),r.get::<_,i64>(0)?,json!(choices).to_string()])?;
        }
    }
    let mut votes=std::collections::BTreeMap::new();
    for v in store::rows(db,"SELECT sender,choices FROM mail_poll_replies WHERE poll=? ORDER BY seq",[&id])?{
        let ballot=votes.entry(s(&v,"sender").to_owned()).or_insert_with(||vec![None;len]);
        match serde_json::from_str::<Vote>(s(&v,"choices"))? {
            Vote::Full(indices)=>{
                ballot.fill(None);
                for i in indices{*ballot.get_mut(i).context("Ungültige Umfrage.")?=Some(0);}
            }
            Vote::Slots{changes}=>{
                for (i,choice) in changes{*ballot.get_mut(i).context("Ungültige Umfrage.")?=Some(choice);}
            }
        }
    }
    let mut waiting=vec![];
    let mut available=vec![];
    let pending=controls::queued(db,p)?;
    for ballot in voters {
        let email=s(ballot,"address");
        if !votes.contains_key(&email.to_lowercase()){
            waiting.push(email);
            if !closed && !expired && !pending.contains_key(s(ballot,"token")) {available.push(email);}
        }
    }
    p["waiting"]=json!(waiting);
    p["available"]=json!(available);
    for i in 0..len {
        if p["dates"]==true {
        let missing:Vec<_>=voters.iter().map(|v|s(v,"address")).filter(|email|
            votes.get(&email.to_lowercase()).is_none_or(|responses| responses[i].is_none())).collect();
        p["options"][i]["missing"]=json!(missing);
        }
        for (state,key) in ["people","maybe","declined"].iter().enumerate(){
            let names:Vec<_>=votes.iter().filter(|(_,answers)|answers[i]==Some(state)).map(|(sender,_)|sender).collect();
            p["options"][i][*key]=json!(names);
        }
    }
    p.as_object_mut().unwrap().remove("ballots");
    p["answered"]=json!(votes.len());
    p["total"]=json!(voters.len());
    p["closed"]=json!(closed || expired);
    p["expired"]=json!(expired);
    p["event"]=json!(db.query_row("SELECT COALESCE(MAX(id),0) FROM events WHERE source_key=?",[format!("planner:{id}")],|r|r.get::<_,i64>(0))?);
    Ok(())
}

pub(crate) fn run(store:&Store,db:&mut Connection,cmd:&str,a:&Value,c:&AtomicBool,progress:&dyn Fn(Value))->Result<Value>{
    if cmd=="mailPollCreate"{
        let (spec,batch)=make_poll(db,a)?;
        return crate::mail_merge::run_batch(store,"mailMerge",&batch,c,progress,Some(&spec));
    }
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let id=s(a,"token");
    if cmd=="mailPollDelete"{
        tx.execute("DELETE FROM mail_polls WHERE id=?",[id])?;
        tx.commit()?;
        return Ok(Value::Null);
    }
    if matches!(cmd,"mailPollRemind"|"mailPollExport"){
        let row=store::one(&tx,"SELECT spec,since,closed FROM mail_polls WHERE id=?",[id])?;
        let original:Value=serde_json::from_str(s(&row,"spec"))?;
        let mut poll=original.clone();
        tally(&tx,&mut poll,n(&row,"since"),store::on(&row["closed"]))?;
        tx.commit()?;
        if cmd=="mailPollRemind"{return controls::remind(store,db,&poll,&original,a,c,progress);}
        return controls::export(db,&poll,a);
    }
    let mut list=vec![];
    for row in store::rows(&tx,"SELECT id,spec,since,closed FROM mail_polls WHERE ?1='' OR id=?1 ORDER BY rowid DESC",[id])?{
        let mut poll:Value=serde_json::from_str(s(&row,"spec"))?;
        tally(&tx,&mut poll,n(&row,"since"),store::on(&row["closed"]))?;
        list.push(poll);
    }
    if cmd=="mailPollClose"{tx.execute("UPDATE mail_polls SET closed=1 WHERE id=?",[id])?;}
    tx.commit()?;
    Ok(Value::Array(list))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn rejects_ambiguous_or_malformed_votes(){
        for txt in ["0,1","1+,1?","2?,2-","1++","-1","1,3","1,1","1,","1:","1 or 2","","> 1","1\t2"] {
            assert!(parse_choices(txt,2,true).is_none());
        }
        assert_eq!(parse_choices(" 2\r\n\r\n--\nsig",2,false),Some(Vote::Full(vec![1])));
        assert_eq!(parse_choices("2, 1",2,true),Some(Vote::Full(vec![1,0])));
        assert_eq!(parse_choices("2, 1",2,false),None);
        assert_eq!(parse_choices("0",2,false),None);
        assert_eq!(parse_choices("1?",2,false),None);
        assert_eq!(parse_choices("1+,2?,3-",3,true),Some(Vote::Slots{changes:vec![(0,0),(1,1),(2,2)]}));
        assert_eq!(parse_choices("0",2,true),Some(Vote::Slots{changes:vec![(0,2),(1,2)]}));
    }
    #[test]
    fn poll_groups_match_preview_and_never_repeat_ballots()->Result<()> {
        let tmp=tempfile::tempdir()?;
        let store=Store::open(tmp.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(email,enabled) VALUES('me@example.test',1)",[])?;
        for (name,members) in [("A",["one@example.test","two@example.test"]),
                               ("B",["two@example.test","three@example.test"])]{
            crate::productivity::save_list(&db,&json!({"name":name,"members":members}))?;
        }
        let lists=crate::productivity::lists(&db)?;
        let mut a=json!({"account":1,"question":"Termin?","options":["A","B"],
            "to":"\"Team, One\" <ONE@example.test>, extra@example.test","lists":lists,
            "token":Uuid::new_v4().to_string(),"confirmed":true});
        let (spec,batch)=make_poll(&db,&a)?;
        assert_eq!(spec["ballots"].as_array().unwrap().len(),4);
        assert_eq!(spec["ballots"][0]["address"],"one@example.test");
        assert_eq!(batch["letters"].as_array().unwrap().len(),4);
        assert!(spec.get("lists").is_none());
        a["to"]=json!("");
        assert_eq!(poll_addresses(&db,&a)?.len(),3);
        for bad in [Value::Null,json!([lists[0],lists[0]]),json!([{"id":999999}]),
                    json!([{"id":lists[0]["id"],"name":lists[0]["name"],"members":["one@example.test"]}])] {
            let mut invalid=a.clone();
            invalid["lists"]=bad;
            assert!(make_poll(&db,&invalid).is_err());
        }
        crate::productivity::save_list(&db,&json!({"id":lists[0]["id"],"name":"A","members":["else@example.test"]}))?;
        assert!(make_poll(&db,&a).is_err());
        Ok(())
    }
    #[test]
    fn polls_private_validated_atomic_and_local()->Result<()>{
        let tmp=tempfile::tempdir()?;
        let store=Store::open(tmp.path())?;
        let mut db=store.db()?;
        db.execute("INSERT INTO accounts(email,enabled) VALUES('me+poll@example.test',1)",[])?;
        let c=AtomicBool::new(false);
        let mut a=json!({"token":Uuid::new_v4().to_string(),"account":1,"question":"Zeit?","options":["A <img>","B"],"to":"a@example.test, b@example.test"});
        assert!(run(&store,&mut db,"mailPollCreate",&a,&c,&|_|{}).is_err());
        a["confirmed"]=json!(true);
        let mut dup=a.clone();
        dup["options"]=json!(["A","a"]);
        assert!(run(&store,&mut db,"mailPollCreate",&dup,&c,&|_|{}).is_err());
        dup["options"]=json!(["A","B"]);
        dup["to"]=json!("a@example.test, a@example.test");
        assert!(run(&store,&mut db,"mailPollCreate",&dup,&c,&|_|{}).is_err());
        assert_eq!(run(&store,&mut db,"mailPollCreate",&a,&c,&|_|{})?["count"],2);
        assert!(run(&store,&mut db,"mailPollCreate",&a,&c,&|_|{}).is_err());
        let letters=store::rows(&db,"SELECT recipient,subject,body_html,body_text FROM messages m JOIN scheduled_mail q ON q.message_id=m.id ORDER BY m.id",[])?;
        assert_eq!(letters.len(),2);
        assert_ne!(letters[0]["subject"],letters[1]["subject"]);
        assert!(!s(&letters[0],"body_html").contains("b@example.test"));
        assert!(!s(&letters[0],"body_html").contains("<img>"));
        assert!(s(&letters[0],"body_html").contains("mailto:"));
        assert!(s(&letters[0],"body_text").contains("1. A <img>"));
        let url=s(&letters[0],"body_html").split("href=\"").nth(1).unwrap().split('"').next().unwrap().replace("&amp;","&");
        let mid:i64=db.query_row("SELECT min(message_id) FROM scheduled_mail",[],|r|r.get(0))?;
        let draft=crate::protection::link(&db,&json!({"id":mid,"url":url,"once":true}),false)?;
        assert_eq!(draft["compose"]["to"],"me+poll@example.test");
        assert_eq!(draft["compose"]["text"],"1");
        assert!(s(&letters[0],"subject").starts_with(s(&draft["compose"],"subject")));
        let inbox=store::folder(&db,Some(1),"INBOX","inbox",None)?;
        let subject=s(&letters[0],"subject");
        for (mid,who,vote,automatic) in [("one","a","1",false),("two","b","2",false),("three","a","2",true),("four","a","1,2",false)]{
            let raw=format!("From: {who}@example.test\r\nTo: me+poll@example.test\r\nSubject: Re: {subject}\r\nMessage-ID: <{mid}@example.test>\r\nAuto-Submitted: {}\r\n\r\n{vote}\r\n",if automatic{"auto-replied"}else{"no"});
            let m=crate::mime::store_raw(&store,&db,raw.as_bytes(),inbox,Some(1),None,Some(mid))?;
            crate::mime::cache_complete_header(&db,m,raw.as_bytes())?;
        }
        let count=run(&store,&mut db,"mailPollList",&json!({}),&c,&|_|{})?;
        assert_eq!(count[0]["answered"],1);
        assert_eq!(count[0]["options"][0]["people"],json!(["a@example.test"]));
        assert!(count[0]["ballots"].is_null());
        Ok(())
    }
}
