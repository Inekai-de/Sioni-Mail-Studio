//! Participant-only updates use separate SMTP envelopes for REQUEST and CANCEL.
//! Each batch becomes visible in tracking only after its own SMTP acceptance.
use super::{details, participants, Participants};
use crate::{compose, dispatch_rules, language::Language, mime, smime, store::{self,n,on,s,Store}};
use anyhow::{ensure,Context,Result};
use rusqlite::{params,Connection,OptionalExtension,TransactionBehavior};
use serde_json::{json,Value};
use sha2::{Digest,Sha256};

const STALE:&str="Die Besprechung hat sich geändert. Bitte neu öffnen.";
const EMPTY:&str="Keine Änderungen an Termin oder Teilnehmern.";
const ADDRESS:&str="Bitte jede Teilnehmeradresse genau einmal eintragen.";

fn hash(value:&Value)->String {format!("{:x}",Sha256::digest(value.to_string().as_bytes()))}
pub(super) fn fingerprint(db:&Connection,event:i64)->Result<String> {
    // Appearance, reminders and local calendar selection are not invitation
    // contents. Timezones, recurrence exceptions and online links are.
    let mut stamp=store::one(db,"SELECT uid,title,start,end,all_day,location,description,
        priority,recurrence,ical_raw,metadata,show_as,in_person,calendar_private,meeting_type FROM events WHERE id=?",[event])?;
    // Preserve 1.2.4 fingerprints for unchanged invitations.
    if let Some(fields)=stamp.as_object_mut() {
        fields.retain(|name,value| match name.as_str(){
            "calendar_private"=>!value.is_null(), "meeting_type"=>value.as_str()!=Some(""), _=>true
        });
    }
    Ok(hash(&stamp))
}

fn requested(args:&Value)->Result<Participants> {
    let list=participants(args).context(ADDRESS)?;
    ensure!(!list.is_empty(),"Bitte mindestens eine Person beibehalten oder die Besprechung absagen.");
    Ok(list)
}

pub fn preview(db:&Connection,args:&Value)->Result<Value> {
    let id=n(args,"id");
    let info=details(db,id)?;
    let host=&info["host"];
    ensure!(host.is_object() && !on(&host["cancelled"]) && !on(&info["pending"])
        && args["sequence"]==host["sequence"] && args["stamp"]==info["stamp"],STALE);
    let account=store::account(db,n(host,"account"))?;
    ensure!(on(&account["enabled"]) && s(&account,"email").eq_ignore_ascii_case(s(host,"organizer")),
        "Dieses Konto organisiert die Besprechung nicht.");
    let before:Participants=info["members"].as_array().unwrap().iter().map(|p|
        (s(p,"address").to_owned(),on(&p["optional"]))).collect();
    let after=requested(args)?;
    ensure!(!after.contains_key(&s(host,"organizer").to_lowercase()),"Die eigene Adresse ist bereits Organisator.");
    let saved:Option<String>=db.query_row("SELECT fingerprint FROM meeting_content WHERE event=?",
        [id],|r|r.get(0)).optional()?;
    let unknown=saved.as_deref().is_none_or(str::is_empty);
    let full=saved.as_deref()!=Some(s(&info,"stamp"));
    let mut updates=Participants::new();
    let mut removed=Participants::new();
    for (mail,role) in &after {
        if full || before.get(mail)!=Some(role) { updates.insert(mail.clone(),*role); }
    }
    for (mail,role) in &before {
        if !after.contains_key(mail) { removed.insert(mail.clone(),*role); }
    }
    ensure!(!updates.is_empty() || !removed.is_empty(),EMPTY);
    let mut plan=json!({"id":id,"account":n(host,"account"),"sequence":n(host,"sequence")+1,
        "stamp":info["stamp"],"updates":updates,"removed":removed,"full":full,"unknown":unknown,
        "unchanged":after.len()-updates.len()});
    plan["confirmation"]=json!(hash(&plan));
    Ok(plan)
}

struct Staged {
    token:String,
    method:&'static str,
    recipients:Participants,
    due:i64,
    raw:Vec<u8>,
    id:i64,
}

fn prepare(store:&Store,db:&Connection,plan:&Value)->Result<Vec<Staged>> {
    let account=store::account(db,n(plan,"account"))?;
    let event=store::one(db,"SELECT * FROM events WHERE id=?",[n(plan,"id")])?;
    let language=Language::saved(db)?;
    let mut result=Vec::new();
    let now=chrono::Utc::now().timestamp();
    let undo=store::setting(db,"undo_seconds",json!(10))?.as_i64().unwrap_or(10).clamp(0,30);
    for (method,key) in [("REQUEST","updates"),("CANCEL","removed")] {
        let recipients:Participants=serde_json::from_value(plan[key].clone())?;
        if recipients.is_empty() {continue;}
        let group=|optional|recipients.iter().filter(|(_,r)|**r==optional)
            .map(|(mail,_)|mail.as_str()).collect::<Vec<_>>().join(", ");
        let cancel=method=="CANCEL";
        let title=if cancel {language.label("Teilnahme abgesagt")} else {s(&event,"title")};
        let body=if cancel {title.to_owned()} else {
            [title,s(&event,"start"),s(&event,"location"),s(&event,"description"),
                language.label(crate::organizer::meeting_label(&event))]
                .into_iter().filter(|x|!x.is_empty()).collect::<Vec<_>>().join("\n")
        };
        let form=json!({"to":group(false),"cc":group(true),"account_id":account["id"],
            "subject":title,"text":body,"mail_format":"plain",
            "calendar":{"event":plan["id"],"method":method,"removed":cancel}});
        let (mail,_)=compose::build(store,db,&form,&account,false)?;
        let raw=smime::outgoing(store,db,&mail,&form,&account,false)?;
        let due=dispatch_rules::due(db,&form,now,now+undo)?;
        result.push(Staged{token:uuid::Uuid::new_v4().to_string(),method,recipients,due,raw,id:0});
    }
    Ok(result)
}

pub fn queue(store:&Store,db:&mut Connection,args:&Value)->Result<Value> {
    let plan=preview(db,args)?;
    ensure!(plan["confirmation"]==args["confirmation"],STALE);
    let owner=n(&plan,"account");
    let drafts=store::folder(db,Some(owner),"Entwürfe","drafts",None)?;
    let mut messages=prepare(store,db,&plan)?;
    let result=(||->Result<Value>{
        for item in &mut messages {
            let identity=format!("audience:{}",item.token);
            item.id=mime::store_raw(store,db,&item.raw,drafts,Some(owner),None,Some(&identity))?;
        }
        // MIME staging owns its own transactions. Publish neither envelope
        // until all have been written and the organizer state is locked.
        let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(preview(&tx,args)?==plan,STALE);
        let mut ids=Vec::new();
        for item in &messages {
            let id=item.id;
            let envelope:Vec<_>=item.recipients.keys().cloned().collect();
            ensure!(tx.execute("UPDATE messages SET unread=0 WHERE id=? AND folder_id=? AND account_id=?",
                params![id,drafts,owner])?==1,STALE);
            tx.execute("INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,?,?)",
                params![id,item.token,item.due,json!(envelope).to_string()])?;
            tx.execute("INSERT INTO meeting_deliveries(message,event,method,sequence,recipients,fingerprint,reset_replies)
                VALUES(?,?,?,?,?,?,?)",params![id,n(&plan,"id"),item.method,n(&plan,"sequence"),
                    json!(item.recipients).to_string(),s(&plan,"stamp"),on(&plan["full"])])?;
            ids.push(id);
        }
        tx.commit()?;
        Ok(json!({"ids":ids}))
    })();
    if result.is_err() {
        for item in messages.iter().filter(|m|m.id>0) {
            let paths=mime::file_references(db,item.id).unwrap_or_default();
            if db.execute("DELETE FROM messages WHERE id=?1 AND folder_id=?2 AND source_key=?3
                AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?1)",
                params![item.id,drafts,format!("audience:{}",item.token)]).ok()==Some(1) {
                let _=mime::remove_unreferenced(store,db,&paths);
            }
        }
    }
    result
}

pub(super) fn sent(db:&Connection,message:i64)->Result<bool> {
    let Some(row)=store::rows(db,"SELECT * FROM meeting_deliveries WHERE message=?",[message])?.pop()
        else {return Ok(false)};
    let event=n(&row,"event");
    let seq=n(&row,"sequence");
    let list:Participants=serde_json::from_str(s(&row,"recipients"))?;
    // Pre-upgrade participants may only have the organizer's shared version.
    db.execute("INSERT OR IGNORE INTO meeting_versions(event,address,sequence)
        SELECT m.event,m.address,h.sequence FROM meeting_members m JOIN meeting_hosts h ON m.event=h.event WHERE m.event=?",[event])?;
    for (mail,optional) in list {
        if s(&row,"method")=="CANCEL" {
            db.execute("DELETE FROM meeting_members WHERE event=? AND address=?",params![event,mail])?;
            continue;
        }
        db.execute("INSERT OR IGNORE INTO meeting_members(event,address) VALUES(?,?)",params![event,mail])?;
        if on(&row["reset_replies"]) {
            db.execute("UPDATE meeting_members SET status='NEEDS-ACTION',stamp='' WHERE event=? AND address=?",params![event,mail])?;
        }
        if optional {
            db.execute("INSERT OR IGNORE INTO meeting_optional(event,address) VALUES(?,?)",params![event,mail])?;
        } else {
            db.execute("DELETE FROM meeting_optional WHERE event=? AND address=?",params![event,mail])?;
        }
        db.execute("INSERT OR REPLACE INTO meeting_versions(event,address,sequence) VALUES(?,?,?)",
            params![event,mail,seq])?;
    }
    if s(&row,"method")=="REQUEST" {
        db.execute("INSERT OR REPLACE INTO meeting_content(event,fingerprint) VALUES(?,?)",params![event,s(&row,"fingerprint")])?;
    }
    db.execute("UPDATE meeting_hosts SET sequence=max(sequence,?) WHERE event=?",params![seq,event])?;
    db.execute("UPDATE calendar_revision SET version=version+1 WHERE id=1",[])?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{invitations,meetings::apply,outbox,organizer};

    fn send(db:&Connection,id:i64)->Result<()> {
        assert_eq!(outbox::claim(db,chrono::Utc::now().timestamp()+300)?,Some(id));
        outbox::accepted(db,id,1)
    }
    fn form(db:&Connection,event:i64,to:&str,cc:&str)->Result<Value> {
        let d=details(db,event)?;
        Ok(json!({"id":event,"to":to,"cc":cc,"sequence":d["host"]["sequence"],"stamp":d["stamp"]}))
    }
    fn deliver_reply(store:&Store,db:&Connection,event:i64,person:&str,seq:i64)->Result<usize>{
        let uid:String=db.query_row("SELECT uid FROM events WHERE id=?",[event],|r|r.get(0))?;
        let source=store::folder(db,Some(1),"Posteingang","inbox",None)?;
        let text=format!("From: {person}\r\nTo: host@example.test\r\nMessage-ID: <{}@test>\r\nSubject: Antwort\r\nContent-Type: text/calendar; charset=utf-8\r\n\r\nBEGIN:VCALENDAR\r\nVERSION:2.0\r\nMETHOD:REPLY\r\nBEGIN:VEVENT\r\nUID:{uid}\r\nDTSTAMP:20301001T100000Z\r\nSEQUENCE:{seq}\r\nORGANIZER:mailto:host@example.test\r\nATTENDEE;PARTSTAT=ACCEPTED:mailto:{person}\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n",uuid::Uuid::new_v4());
        let mid=mime::store_raw(store,db,text.as_bytes(),source,Some(1),None,None)?;
        apply(store,db,n(&store::message(db,mid)?["attachments"][0],"id"),"reply")
    }
    fn calendar(store:&Store,db:&Connection,id:i64)->Result<String>{
        let msg=store::message(db,id)?;
        invitations::attachment(store,db,n(&msg["attachments"][0],"id"))
    }
    #[test]
    fn targeted_delivery_preserves_unaffected_attendance_and_tracks_each_version()->Result<()> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let mut db=store.db()?;
        db.execute("INSERT INTO accounts(id,email,name) VALUES(1,'host@example.test','Host')",[])?;
        let event=organizer::save(&db,"events",&json!({"title":"Standort","start":"2030-10-10T10:00","end":"2030-10-10T11:00","description":"Intern"}))?;
        let now=chrono::Utc::now().timestamp();
        let initial=json!({"token":uuid::Uuid::new_v4().to_string(),"account_id":1,"due":now,
            "to":"ana@example.test, bob@example.test, carl@example.test","cc":"dan@example.test",
            "subject":"Standort","text":"Einladung","calendar":{"method":"REQUEST","event":event}});
        let id=n(&outbox::enqueue(&store,&initial)?,"id");
        send(&db,id)?;
        assert_eq!(deliver_reply(&store,&db,event,"ana@example.test",0)?,1);
        let same=form(&db,event,s(&initial,"to"),s(&initial,"cc"))?;
        assert!(preview(&db,&same).is_err());
        let mut data=form(&db,event,"ana@example.test, bob@example.test, dan@example.test","eva@example.test")?;
        let plan=preview(&db,&data)?;
        assert_eq!(plan["full"],false);
        assert_eq!(plan["updates"],json!({"dan@example.test":false,"eva@example.test":true}));
        assert_eq!(plan["removed"],json!({"carl@example.test":false}));
        data["confirmation"]=plan["confirmation"].clone();
        let ids=queue(&store,&mut db,&data)?["ids"].clone();
        assert_eq!(ids.as_array().unwrap().len(),2);
        assert!(queue(&store,&mut db,&data).is_err());
        let request=ids[0].as_i64().unwrap();
        let cancel=ids[1].as_i64().unwrap();
        let ics=calendar(&store,&db,request)?;
        assert!(ics.contains("SEQUENCE:1") && ics.contains("METHOD:REQUEST"));
        assert!(!ics.contains("ana@example.test") && !ics.contains("carl@example.test"));
        assert!(ics.contains("dan@example.test") && ics.contains("eva@example.test"));
        let revoked=calendar(&store,&db,cancel)?;
        assert!(revoked.contains("METHOD:CANCEL") && revoked.contains("carl@example.test"));
        assert!(!revoked.contains("Intern") && !revoked.contains("eva@example.test"));
        send(&db,request)?;
        assert_eq!(details(&db,event)?["pending"],true);
        assert_eq!(details(&db,event)?["members"].as_array().unwrap().len(),5);
        assert_eq!(deliver_reply(&store,&db,event,"bob@example.test",0)?,1);
        assert!(deliver_reply(&store,&db,event,"dan@example.test",0).is_err());
        send(&db,cancel)?;
        let d=details(&db,event)?;
        assert_eq!(d["host"]["cancelled"],0);
        assert_eq!(d["members"].as_array().unwrap().len(),4);
        for who in ["ana@example.test","bob@example.test"] {
            assert!(d["members"].as_array().unwrap().iter().any(|m|m["address"]==who && m["status"]=="ACCEPTED"));
        }
        assert!(queue(&store,&mut db,&data).is_err());
        assert!(deliver_reply(&store,&db,event,"carl@example.test",1).is_err());
        let pending=form(&db,event,s(&data,"to"),s(&data,"cc"))?;
        assert!(preview(&db,&pending).is_err());
        db.execute("UPDATE events SET description='Neue Konferenz' WHERE id=?",[event])?;
        assert!(preview(&db,&pending).is_err());
        let mut all=form(&db,event,s(&data,"to"),s(&data,"cc"))?;
        let changed=preview(&db,&all)?;
        assert_eq!(changed["full"],true);
        assert_eq!(changed["updates"].as_object().unwrap().len(),4);
        all["confirmation"]=changed["confirmation"].clone();
        let id=queue(&store,&mut db,&all)?["ids"][0].as_i64().unwrap();
        outbox::change(&db,id,"cancel",0)?;
        assert_eq!(details(&db,event)?["host"]["sequence"],1);
        assert!(preview(&db,&all).is_ok());
        Ok(())
    }
}
