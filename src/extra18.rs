use super::*;
pub(super) fn run(db: &mut Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    match s(a,"op"){
 "preview19"=>Ok(crate::desktop_settings::allows19(&a["data"],s(a,"email"),n(a,"folder"),n(a,"day"),n(a,"minute")).into()),
 "prefs19"=>Ok(rows(db,"SELECT owner,data FROM prefs19",[])?.into()),
 "save19"=>{ensure!(a["data"].is_object()&&a["data"].to_string().len()<64000,"Ungültige Einstellungen");db.execute("INSERT OR REPLACE INTO prefs19 VALUES(?,?)",params![id,a["data"].to_string()])?;Ok(true.into())}
 "aside19"=>{if id>0 {db.execute(if a["remove"]==true{"DELETE FROM aside19 WHERE mid=?"}else{"INSERT OR IGNORE INTO aside19 VALUES(?)"},[id])?;}Ok(rows(db,"SELECT m.id,m.subject,m.sender FROM aside19 t JOIN messages m ON m.id=t.mid JOIN folders f ON m.folder_id=f.id WHERE f.trash_root IS NULL AND f.kind NOT IN ('trash','junk') ORDER BY m.id DESC",[])?.into())}
 "forget19"=>{db.execute("DELETE FROM known18 WHERE owner=? AND email=?",params![id,s(a,"email")])?;Ok(true.into())}
 "knownList19"=>Ok(rows(db,"SELECT owner,email FROM known18 WHERE owner=? ORDER BY email LIMIT 100 OFFSET ?",params![id,n(a,"offset")])?.into()),
 "from19"=>Ok(rows(db,"SELECT m.id,subject FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id WHERE m.account_id=? AND m.sender_key=? AND f.kind='inbox' ORDER BY date DESC,id DESC LIMIT 50",params![id,s(a,"email")])?.into()),
 "textStats19"=>{let days=n(a,"days");ensure!(id>0&&(0..=36500).contains(&days),"Ordner und Alter prüfen");
 let sql=" FROM travel_text18 t JOIN messages m ON m.id=t.mid WHERE m.folder_id=?1 AND (?2=0 OR julianday(m.date)<julianday('now')-?2)";
 let tx=db.transaction()?;
 let info=one(&tx,&format!("SELECT count(*) amount,coalesce(sum(length(cast(content AS blob))),0) bytes,coalesce(max(mid),0) last{sql}"),params![id,days])?;
 if a["remove"]==true{ensure!(a["before"]==info,"Auswahl geändert");tx.execute(&format!("DELETE FROM travel_text18 WHERE mid IN (SELECT mid{sql})"),params![id,days])?;}tx.commit()?;Ok(info)}
 "textFolders19"=>Ok(rows(db,"SELECT DISTINCT f.id,f.name,f.account_id FROM travel_text18 t JOIN messages m ON m.id=t.mid JOIN folders f ON f.id=m.folder_id",[])?.into()),
 "drafts19"=>Ok(rows(db,"SELECT m.id,m.subject,m.account_id,t.sender,t.body FROM prepared19 t JOIN messages m ON m.id=t.mid JOIN folders f ON m.folder_id=f.id WHERE f.kind='inbox' AND f.trash_root IS NULL ORDER BY m.id DESC LIMIT 100",[])?.into()),
 "done19"=>{db.execute("DELETE FROM prepared19 WHERE mid=?",[id])?;Ok(true.into())}
 "first18"=>Ok(rows(db,"SELECT m.account_id,m.sender_key,m.sender,count(*) amount FROM mail_sender_keys m JOIN folders f ON m.folder_id=f.id WHERE f.kind='inbox' AND f.trash_root IS NULL AND m.account_id IS NOT NULL AND m.sender_key LIKE '%@%' AND NOT EXISTS(SELECT 1 FROM known18 k WHERE k.owner=m.account_id AND k.email=m.sender_key) AND (?1=0 OR m.account_id=?1) AND m.sender_key NOT IN (SELECT lower(trim(email)) FROM contacts WHERE email IS NOT NULL UNION SELECT lower(trim(j.value)) FROM contacts c,json_tree(CASE WHEN json_valid(c.contact_details) THEN c.contact_details ELSE '{}' END) j WHERE j.type='text' AND (j.key IN ('home_email','work_email') OR instr(j.path,'other_emails')>0)) GROUP BY m.account_id,m.sender_key ORDER BY max(m.date) DESC,m.account_id,m.sender_key LIMIT 100 OFFSET ?2",params![id,n(a,"offset")])?.into()),
 "known18"=>{db.execute("INSERT OR IGNORE INTO known18 SELECT DISTINCT account_id,sender_key FROM mail_sender_keys WHERE account_id=? AND sender_key=?",params![id,s(a,"email")])?;Ok(true.into())}
 "branches18"=>Ok(rows(db,"SELECT b.*,m.subject FROM branches18 b LEFT JOIN messages m ON m.account_id=b.owner AND m.message_id=b.token GROUP BY b.owner,b.token",[])?.into()),
 "branch18"=>{
 if a["remove"]==true {db.execute("DELETE FROM branches18 WHERE owner=? AND token=?",params![id,s(a,"token")])?;}
 else{ensure!(db.execute("INSERT OR IGNORE INTO branches18 SELECT account_id,trim(message_id) FROM messages WHERE id=? AND account_id>0 AND trim(message_id) LIKE '<%@%>'", [id])?==1,"Keine eindeutige Nachrichtenkennung oder bereits ausgeblendet.")} Ok(true.into())}
 "texts18"=>Ok(rows(db,"SELECT m.id,m.subject,m.sender FROM travel_text18 t JOIN messages m ON m.id=t.mid JOIN folders f ON m.folder_id=f.id WHERE m.id>? AND m.protected_parts=0 AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk') ORDER BY m.id LIMIT 50",[id])?.into()),
 "cached19"=>Ok(rows(db,"SELECT t.content FROM travel_text18 t JOIN messages m ON m.id=t.mid JOIN folders f ON m.folder_id=f.id WHERE m.id=? AND m.protected_parts=0 AND m.body_state='headers' AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')",[id])?.pop().unwrap_or(Value::Null)),
 "text18"=>one(db,"SELECT t.content FROM travel_text18 t JOIN messages m ON m.id=t.mid WHERE m.id=? AND m.protected_parts=0",[id]),
 "clearText18"=>{db.execute("DELETE FROM travel_text18",[])?;Ok(true.into())}
 "travel18"=>Ok(rows(db,"SELECT f.id,f.name,f.account_id,count(*) FILTER(WHERE m.body_state='headers') pending,coalesce(sum(m.size) FILTER(WHERE m.body_state='headers'),0) bytes FROM folders f JOIN messages m ON f.id=m.folder_id WHERE f.trash_root IS NULL AND f.kind IN ('inbox','custom','sent','archive') AND f.account_id>0 GROUP BY f.id ORDER BY f.account_id,f.name",[])?.into()),
 _=>bail!("Unbekannte Aktion")
 }
}

#[test]
fn monthly19() {
    let valid =
        |slot| crate::meetings::slot18("20260131T080000", "FREQ=MONTHLY;COUNT=3", slot).is_ok();
    assert!(valid("20260331T080000") && valid("20260531T080000"));
    assert!(!valid("20260228T080000") && !valid("20260731T080000") && !valid("20260331T090000"));
}
#[test]
fn schedule19() {
    let data = json!({"schedule":true,"days":[4],"start":1320,"end":120,"only":true,"senders":["a@example.org"],"folders":[15]});
    let test = |d, t, s, f| crate::desktop_settings::allows19(&data, s, f, d, t);
    assert!(test(4, 1320, "a@example.org", 12) && test(5, 119, "b", 15));
    assert!(!test(5, 120, "b", 15) && !test(4, 100, "b", 15) && !test(4, 1350, "b", 12));
}
#[test]
fn workflow19() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let st = Store::open(dir.path())?;
    let mut db = st.db()?;
    db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'me@example.org');
        INSERT INTO folders(id,account_id,name,kind) VALUES(801,1,'in','inbox');
        INSERT INTO messages(id,account_id,folder_id,sender,subject,recipient,body_state,date,source_key) VALUES(501,1,801,'hello@example.org','Hello','me@example.org','headers','2021-01-01','test19');
        INSERT INTO travel_text18 VALUES(501,'hello');
        INSERT INTO contacts(name,email,contact_details) VALUES('Test','alt@example.org','{\"other_emails\":[\"hello@example.org\"]}');")?;
    assert_eq!(run(&mut db, &json!({"op":"first18","id":1}))?, json!([]));
    let before = run(&mut db, &json!({"op":"textStats19","id":801,"days":30}))?;
    assert_eq!(before["bytes"], 5);
    assert!(run(
        &mut db,
        &json!({"op":"textStats19","id":801,"days":30,"before":{},"remove":true})
    )
    .is_err());
    run(
        &mut db,
        &json!({"op":"textStats19","id":801,"days":30,"before":before,"remove":true}),
    )?;
    assert!(run(&mut db, &json!({"op":"cached19","id":501}))?.is_null());
    run(
        &mut db,
        &json!({"op":"save19","id":1,"data":{"only":true,"reply":true,"sender":"other@example.org","body":"Other","extraReplies":[{"sender":"hello@example.org","body":"Thank you"}]}}),
    )?;
    assert_eq!(
        crate::desktop_settings::Arrival::from_messages(&db, &[501])?.count,
        0
    );
    db.execute("UPDATE contacts SET email='hello@example.org'", [])?;
    crate::rules::incoming_batch(&db, &[501], false, &[501])?;
    crate::rules::incoming_batch(&db, &[501], false, &[501])?;
    assert_eq!(run(&mut db, &json!({"op":"drafts19"}))?[0]["body"],"Thank you");
    assert_eq!(
        run(&mut db, &json!({"op":"drafts19"}))?
            .as_array()
            .unwrap()
            .len(),
        1
    );
    db.execute("DELETE FROM prepared19",[])?;
    run(&mut db,&json!({"op":"save19","id":1,"data":{"reply":true,"sender":"hello@example.org","body":"Primary"}}))?;
    crate::rules::incoming_batch(&db, &[501], false, &[501])?;
    assert_eq!(run(&mut db,&json!({"op":"drafts19"}))?[0]["body"],"Primary");
    Ok(())
}
