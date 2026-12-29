// Per-recipient tokens never leave the poll in an export or a frontend snapshot.
// A reminder reuses the original voting link, so repeated replies remain one vote.
use super::*;

pub(super) fn deadline(a:&Value)->Result<i64>{
    if a["deadline"].is_null() {return Ok(0);}
    let end=a["deadline"].as_i64().context("Ungültige Frist.")?;
    ensure!(end>Utc::now().timestamp()+n(a,"delay").clamp(10,3600) && Local.timestamp_opt(end,0).single().is_some(),"Die Frist muss nach dem Versand liegen.");
    Ok(end)
}
pub(super) fn stamp(end:i64)->String{
    if end==0 {return String::new();}
    Local.timestamp_opt(end,0).single().map(|t|t.format("%d.%m.%Y %H:%M %:z").to_string()).unwrap_or_default()
}
pub(super) fn queued(db:&Connection,spec:&Value)->Result<std::collections::HashMap<String,(i64,i64,i64)>>{
    // One outbox pass per poll, not one full mailbox scan per person.
    let mut result=std::collections::HashMap::new();
    for row in store::rows(db,"SELECT m.subject,q.due,q.message_id FROM scheduled_mail q JOIN messages m ON m.id=q.message_id
        WHERE m.account_id=? AND instr(m.subject,'[SioniPoll ')>0",[n(spec,"owner")])?{
        if let Some((token,_))=s(&row,"subject").split_once("[SioniPoll ").and_then(|(_,part)|part.split_once(']')){
            let entry=result.entry(token.to_owned()).or_insert((0i64,0i64,0i64));
            entry.0+=1;
            entry.1=entry.1.max(n(&row,"due"));entry.2=n(&row,"message_id");
        }
    }
    Ok(result)
}
const CHANGED:&str="Die Umfrage hat sich geändert. Bitte aktualisieren und die Empfänger prüfen.";
pub(super) fn validate_batch(db:&Connection,spec:&Value)->Result<bool>{
    let end=n(spec,"deadline");
    let reminder=spec["reminder"]==true;
    if end>0 || reminder {
        let pending=queued(db,spec)?;
        for ballot in spec["ballots"].as_array().context(CHANGED)? {
            let (count,due,message)=*pending.get(s(ballot,"token")).context(CHANGED)?;
            ensure!(count==1,CHANGED);
            ensure!(end==0 || end>due.max(Utc::now().timestamp()),"Die Frist muss nach dem Versand liegen.");
            db.execute("INSERT INTO poll_queue_check(message,poll,reminder,deadline) VALUES(?,?,?,?)",params![message,s(spec,"id"),reminder,end])?;
        }
    }
    if reminder {
        let row=store::one(db,"SELECT spec,since FROM mail_polls WHERE id=? AND closed=0",[s(spec,"id")])?;
        let mut current:Value=serde_json::from_str(s(&row,"spec"))?;
        db.execute("UPDATE mail_polls SET spec=json_set(spec,'$.remindAt',0) WHERE id=?",[s(spec,"id")])?;
        let ballots=current["ballots"].clone();
        tally(db,&mut current,n(&row,"since"),false)?;
        ensure!(current["closed"]==false && current["owner"]==spec["owner"],CHANGED);
        for b in spec["ballots"].as_array().context(CHANGED)? {
            ensure!(ballots.as_array().is_some_and(|v|v.contains(b)) &&
                current["waiting"].as_array().is_some_and(|v|v.contains(&b["address"])),CHANGED);
        }
    }
    Ok(reminder)
}
pub(super) fn remind(store:&Store,db:&Connection,p:&Value,original:&Value,a:&Value,c:&AtomicBool,progress:&dyn Fn(Value))->Result<Value>{
    ensure!(a["confirmed"]==true && p["closed"]==false && a["recipients"]==p["available"],CHANGED);
    let list=p["available"].as_array().filter(|v|!v.is_empty()).context(CHANGED)?;
    let owner=n(p,"owner");
    let sender=store::account(db,owner)?;
    let lang=Language::saved(db)?;
    let mut recipients=vec![];
    let mut letters=vec![];
    for b in original["ballots"].as_array().context(CHANGED)? {
        if list.contains(&b["address"]) {
            recipients.push(b.clone());
            letters.push(letter(lang,s(&sender,"email"),original,b,true)?);
        }
    }
    ensure!(letters.len()==list.len(),CHANGED);
    let batch=json!({"template":{"account_id":owner,"mail_format":"html"},"token":a["request"],"action":"queue","confirmed":true,"delay":a["delay"],"letters":letters});
    let marker=json!({"id":p["id"],"owner":owner,"deadline":p["deadline"],"reminder":true,"ballots":recipients});
    crate::mail_merge::run_batch(store,"mailMerge",&batch,c,progress,Some(&marker))
}
fn safe_cell(text:&str)->String{
    let first=text.trim_start_matches(|c:char|c.is_control()||c.is_whitespace()||c=='\u{feff}').chars().next();
    if matches!(first,Some('='|'+'|'-'|'@'|'＝'|'＋'|'－'|'＠')) {format!("'{text}")} else {text.to_owned()}
}
pub(super) fn export(db:&Connection,p:&Value,a:&Value)->Result<Value>{
    let path=std::path::Path::new(s(a,"path"));
    ensure!(path.extension().is_some_and(|e|e.eq_ignore_ascii_case("csv")),"Bitte eine CSV-Datei wählen.");
    let lang=Language::saved(db)?;
    let mut data=Vec::from([0xef,0xbb,0xbf]);
    {
        let mut w=csv::WriterBuilder::new().delimiter(b';').terminator(csv::Terminator::CRLF).quote_style(csv::QuoteStyle::Always).from_writer(&mut data);
        let dates=p["dates"]==true;
        if dates {
            w.write_record(["Frage","Abstimmungsfrist","Option","Zusagen","Vielleicht","Absagen","Ohne Antwort","Zugesagt","Unter Vorbehalt","Abgesagt","Antwort ausstehend"].map(|v|lang.label(v)))?;
        } else {
            w.write_record(["Frage","Abstimmungsfrist","Option","Stimmen","Teilnehmer","Antwort ausstehend"].map(|v|lang.label(v)))?;
        }
        let stamp=stamp(n(p,"deadline"));
        for option in p["options"].as_array().context(CHANGED)? {
            let addresses=|key:&str|option[key].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>();
            let yes=addresses("people");
            let maybe=addresses("maybe");
            let no=addresses("declined");
            let missing=addresses("missing");
            let row=[s(p,"question").to_owned(),stamp.clone(),s(option,"label").to_owned(),
                yes.len().to_string(),maybe.len().to_string(),no.len().to_string(),missing.len().to_string(),
                yes.join(", "),maybe.join(", "),no.join(", "),missing.join(", ")];
            if dates { w.write_record(row.iter().map(|name|safe_cell(name)))?; }
            else {
                let pending=p["waiting"].as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
                w.write_record([&row[0],&row[1],&row[2],&row[3],&row[7],&pending].map(|name|safe_cell(name)))?;
            }
        }
        w.flush()?;
    }
    crate::openpgp::write_file(path,&data)?;
    Ok(Value::Null)
}

// Undo delays and a disconnected account can defer delivery. Recheck a
// reminder against any answers that arrived after the confirmation dialog.
pub(crate) fn before_send(db:&Connection,id:i64)->Result<()> {
    let Some(m)=store::rows(db,"SELECT c.poll,c.reminder,c.deadline,m.recipient,m.account_id FROM poll_queue_check c JOIN messages m ON m.id=c.message WHERE c.message=?",[id])?.pop() else{return Ok(());};
    let lang=Language::saved(db)?;
    let end=n(&m,"deadline");
    ensure!(end==0 || Utc::now().timestamp()<end,"{}",lang.label("Frist abgelaufen"));
    if !store::on(&m["reminder"]) {return Ok(());}
    let tx=db.unchecked_transaction()?;
    let stopped=lang.label("Erinnerung angehalten. Antwort, Löschung oder Ende der Umfrage prüfen.");
    let row=store::rows(&tx,"SELECT spec,since FROM mail_polls WHERE id=? AND closed=0 AND owner=?",params![s(&m,"poll"),n(&m,"account_id")])?.pop().with_context(||stopped.to_owned())?;
    let mut poll:Value=serde_json::from_str(s(&row,"spec"))?;
    tally(&tx,&mut poll,n(&row,"since"),false)?;
    tx.commit()?;
    ensure!(poll["closed"]==false && poll["waiting"].as_array().is_some_and(|v|v.iter().any(|a|a.as_str().is_some_and(|e|e.eq_ignore_ascii_case(s(&m,"recipient"))))),"{}",stopped);
    Ok(())
}

#[test]
fn reminder_rechecks_expiry_close_and_last_second_vote_before_smtp()->Result<()>{
    let temp=tempfile::tempdir()?;
    let store=Store::open(temp.path())?;
    let mut db=store.db()?;
    db.execute("INSERT INTO accounts(email,enabled) VALUES('me@example.test',1)",[])?;
    let c=AtomicBool::new(false);
    let id=Uuid::new_v4().to_string();
    let mut a=json!({"token":id,"account":1,"question":"Dinner?","options":["A","B"],"to":"a@example.test","confirmed":true,"deadline":Utc::now().timestamp()-1});
    let run=|db:&mut Connection,cmd:&str,args:&Value|super::run(&store,db,cmd,args,&c,&|_|{});
    assert!(run(&mut db,"mailPollCreate",&a).is_err());
    a["deadline"]=json!(Utc::now().timestamp()+3600);
    run(&mut db,"mailPollCreate",&a)?;
    let queued=|db:&Connection|db.query_row("SELECT message_id FROM scheduled_mail",[],|r|r.get::<_,i64>(0));
    let original=queued(&db)?;
    before_send(&db,original)?;
    db.execute("UPDATE poll_queue_check SET deadline=unixepoch()-1",[])?;
    assert!(before_send(&db,original).is_err());
    db.execute("DELETE FROM scheduled_mail",[])?;
    assert_eq!(db.query_row("SELECT count(*) FROM poll_queue_check",[],|r|r.get::<_,i64>(0))?,0);
    let reminder=json!({"token":id,"confirmed":true,"request":Uuid::new_v4().to_string(),"recipients":["a@example.test"]});
    run(&mut db,"mailPollRemind",&reminder)?;
    let mid=queued(&db)?;
    before_send(&db,mid)?;
    assert!(run(&mut db,"mailPollRemind",&reminder).is_err());
    let inbox=store::folder(&db,Some(1),"INBOX","inbox",None)?;
    db.execute("INSERT INTO messages(account_id,folder_id,sender,message_id,source_key,subject,body_text,created)
        SELECT 1,?,'a@example.test','mid','local-reply',subject,'1',datetime('now') FROM messages WHERE id=?",params![inbox,mid])?;
    assert!(before_send(&db,mid).is_err());
    run(&mut db,"mailPollClose",&json!({"token":id}))?;
    assert!(before_send(&db,mid).is_err());
    run(&mut db,"mailPollDelete",&json!({"token":id}))?;
    assert!(before_send(&db,mid).is_err());
    Ok(())
}
