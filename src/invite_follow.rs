// Following is deliberately separate from a participation decision. No
// METHOD:REPLY, PARTSTAT or transmission is created by these operations.
use super::*;
const INVALID:&str="Diese Einladung kann nicht verfolgt werden. Prüfe Postfach, Absender und aktuellen Terminstand.";
const ANSWER:&str="Für diese Einladung gibt es bereits eine Teilnahmeantwort.";
const OLDER:&str="Diese Einladung lag schon vor der Aktivierung vor.";
const QUEUED:&str="Automatische Absage wegen eines belegten Termins im Postausgang.";
const SENT:&str="Automatische Absage wegen eines belegten Termins versendet.";
const STOPPED:&str="Automatische Absage gestoppt. Bitte entscheide selbst.";

fn direct(db:&Connection,m:&Value,lines:&[String])->Result<bool>{
    let owner=n(m,"account_id");
    if owner==0{return Ok(false);}
    let account=store::account(db,owner)?;
    let own=s(&account,"email");
    let sender=s(m,"sender");
    Ok(!sender.eq_ignore_ascii_case(own)
        && address(value(lines,"ORGANIZER")).is_some_and(|e|e.eq_ignore_ascii_case(sender))
        && lines.iter().filter(|l|meetings::attendee(l).is_some_and(|(e,_)|e.eq_ignore_ascii_case(own))).count()==1
        && !value(lines,"UID").is_empty()
        && ["UID","ORGANIZER"].iter().all(|key|lines.iter().filter(|l|
            l.split([';',':']).next().is_some_and(|k|k.eq_ignore_ascii_case(key))).count()==1))
}

fn answered(db:&Connection,owner:i64,org:&str,uid:&str,slot:&str,seq:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM invite_pending WHERE account=?1 AND organizer=?2 AND uid=?3
          AND (?4='' OR slot=?4 OR slot='')) OR EXISTS(SELECT 1 FROM invite_answers WHERE account=?1
          AND organizer=?2 AND uid=?3 AND (?4='' OR slot=?4 OR slot='') AND sequence>=?5)",
        params![owner,org,uid,slot,seq],|r|r.get(0))?)
}
pub fn preview(db:&Connection,m:&Value,lines:&[String],method:&str)->Result<Value>{
    if !matches!(method,"REQUEST"|"CANCEL"){return Ok(json!({}));}
    let id=n(m,"id");
    let (owner,org,uid,slot)=(n(m,"account_id"),s(m,"sender").to_lowercase(),value(lines,"UID"),value(lines,"RECURRENCE-ID"));
    let followed:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_inbox i JOIN followed_invites f ON i.event=f.event
        WHERE i.account=? AND i.organizer=? AND i.uid=? AND i.slot=? AND i.cancelled=0)",params![owner,org,uid,slot],|r|r.get(0))?;
    let can=method=="REQUEST" && direct(db,m,lines).unwrap_or(false)
        && !answered(db,owner,&org,uid,slot,meetings::sequence(lines).unwrap_or(0))?;
    let mut reason=db.query_row("SELECT reason FROM invite_policy_log WHERE source=?",[id],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default();
    if reason==QUEUED && !db.query_row("SELECT EXISTS(SELECT 1 FROM invite_pending WHERE source=? AND automatic=1)",[id],|r|r.get::<_,bool>(0))?{
        reason=STOPPED.to_string();
    }
    if method=="REQUEST" && !followed && reason.is_empty() && enabled(db,AUTO)? {
        if store::setting(db,FLOOR,Value::Null)?.as_i64().is_some_and(|high|id<=high) {reason=OLDER.to_owned();}
        else if enabled(db,"work_offline")?{reason="Offline. Keine automatische Absage.".into();}
    }
    Ok(json!({"following":followed,"canFollow":can,"reason":reason}))
}
fn mark(db:&Connection,event:i64,after:i64)->Result<()> {
    db.execute("INSERT OR IGNORE INTO followed_invites(event,previous_show,after_id)
        SELECT id,show_as,? FROM events WHERE id=?",params![after,event])?;
    db.execute("UPDATE events SET show_as='free' WHERE id=? AND show_as<>'free'",[event])?;
    Ok(())
}
pub(super) fn clear(db:&Connection,event:i64)->Result<()> {
    db.execute("UPDATE events SET show_as=(SELECT previous_show FROM followed_invites WHERE event=?1)
        WHERE id=?1 AND show_as='free' AND EXISTS(SELECT 1 FROM followed_invites WHERE event=?1)",[event])?;
    db.execute("DELETE FROM followed_invites WHERE event=?",[event])?;
    Ok(())
}
pub fn sync_follow(db:&Connection,owner:i64,org:&str,uid:&str,slot:&str,event:i64,cancel:bool)->Result<()>{
    if cancel {
        let peers=store::rows(db,"SELECT i.event FROM meeting_inbox i JOIN followed_invites f ON f.event=i.event
            WHERE i.account=? AND i.organizer=? AND i.uid=? AND (?='' OR i.slot=?)
            AND i.sequence<=(SELECT sequence FROM meeting_inbox WHERE event=?)",params![owner,org,uid,slot,slot,event])?;
        for entry in peers{clear(db,n(&entry,"event"))?;}
    } else {
        let parent=db.query_row("SELECT f.after_id FROM meeting_inbox i JOIN followed_invites f ON f.event=i.event
            WHERE i.account=? AND i.organizer=? AND i.uid=? AND i.slot IN ('',?) AND i.cancelled=0
            ORDER BY (i.slot='') LIMIT 1",params![owner,org,uid,slot],|r|r.get::<_,i64>(0)).optional()?;
        if let Some(after)=parent { mark(db,event,after)?; }
    }
    Ok(())
}
pub fn follow(store:&Store,db:&Connection,a:&Value)->Result<Value>{
    let file=CalendarFile::from_args(a,"id");
    let m=source(db,file)?;
    let data=invitations::attachment(store,db,file)?;
    let (lines,method)=primary(&data)?;
    let (owner,org,uid,slot)=(n(&m,"account_id"),s(&m,"sender").to_lowercase(),value(&lines,"UID"),value(&lines,"RECURRENCE-ID"));
    let seq=meetings::sequence(&lines)?;
    let stamp=meetings::timestamp(&lines);
    let enable=a["enabled"].as_bool().context(INVALID)?;
    ensure!(method=="REQUEST" && direct(db,&m,&lines)?,INVALID);
    if enable{
        ensure!(!answered(db,owner,&org,uid,slot,seq)?,ANSWER);
        meetings::apply(store,db,file,"request")?;
    }
    let tx=db.unchecked_transaction()?;
    let current=meetings::binding(&tx,owner,&org,uid,slot)?.context(INVALID)?;
    ensure!(n(&current,"event")>0 && !on(&current["cancelled"]),INVALID);
    if enable {
        ensure!(n(&current,"sequence")==seq && s(&current,"stamp")==stamp,INVALID);
        ensure!(!answered(&tx,owner,&org,uid,slot,seq)?,ANSWER);
    }
    let high=tx.query_row("SELECT COALESCE(MAX(id),0) FROM messages",[],|r|r.get(0))?;
    let peers=store::rows(&tx,"SELECT event FROM meeting_inbox WHERE account=?1 AND organizer=?2 AND uid=?3
        AND (?4='' OR slot=?4) AND cancelled=0 AND event IS NOT NULL",params![owner,&org,uid,slot])?;
    for row in peers{
        let event=n(&row,"event");
        if enable {restore_availability(&tx,event)?;mark(&tx,event,high)?;}
        else {clear(&tx,event)?;}
    }
    tx.execute("UPDATE calendar_revision SET version=version+1 WHERE id=1",[])?;
    tx.commit()?;
    Ok(json!({"following":enable,"event":current["event"],"organizer":org,"account":owner}))
}

pub(super) fn log(db:&Connection,source:i64,reason:&str)->Result<()>{
    db.execute("INSERT OR REPLACE INTO invite_policy_log(source,reason) SELECT id,? FROM messages WHERE id=?",params![reason,source])?;
    Ok(())
}
pub(super) fn queued(db:&Connection,id:i64)->Result<()>{log(db,id,QUEUED)}
pub(super) fn sent(db:&Connection,id:i64)->Result<()>{log(db,id,SENT)}
pub(super) fn stopped(db:&Connection,id:i64)->Result<()>{log(db,id,STOPPED)}

// Only later mail from the exact followed organizer, authenticated by the
// receiving provider and presenting one unambiguous update. No outgoing mail.
fn refresh_one(store:&Store,db:&Connection,m:&Value)->Result<bool>{
    let id=n(m,"id");
    if crate::sender_identity::provider_outcome(db,id)?!="pass"{return Ok(false);}
    let owner=n(m,"account_id");
    let org=s(m,"sender").to_lowercase();
    let files=store::rows(db,"SELECT id FROM attachments WHERE message_id=?
        AND (content_type='text/calendar' OR lower(filename) LIKE '%.ics')",[id])?;
    let [file]=files.as_slice() else{return Ok(false)};
    let aid=n(file,"id");
    let data=invitations::attachment(store,db,aid)?;
    let (lines,method)=primary(&data)?;
    let all=transfer::unfolded(&data);
    if all.iter().filter(|l|l.eq_ignore_ascii_case("BEGIN:VEVENT")).count()!=1
        || all.iter().filter(|l|l.to_ascii_uppercase().starts_with("METHOD:")).count()!=1
        || !matches!(method.as_str(),"REQUEST"|"CANCEL")
        || meetings::timestamp(&lines).is_empty()
        || !direct(db,m,&lines)? { return Ok(false); }
    let uid=value(&lines,"UID");
    let slot=value(&lines,"RECURRENCE-ID");
    let ok:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM meeting_inbox i JOIN followed_invites f ON i.event=f.event
        WHERE i.account=? AND i.organizer=? AND i.uid=? AND i.slot IN ('',?) AND i.cancelled=0 AND f.after_id<?)",
        params![owner,org,uid,slot,id],|r|r.get(0))?;
    if !ok{return Ok(false);}
    Ok(meetings::apply(store,db,aid,if method=="CANCEL"{"cancel"}else{"request"})?>0)
}
pub(super) fn refresh(store:&Store,db:&Connection)->Result<usize>{
    let Some(low)=db.query_row("SELECT min(after_id) FROM followed_invites",[],|r|r.get::<_,Option<i64>>(0))? else{return Ok(0)};
    let rows=store::rows(db,"SELECT m.id,m.account_id,m.sender FROM messages m
        JOIN folders f ON m.folder_id=f.id JOIN mail_screening g ON g.message=m.id
        WHERE m.id>? AND m.body_state='full' AND m.protected_parts=0 AND f.account_id=m.account_id
        AND f.kind='inbox' AND f.trash_root IS NULL AND g.inbound=1 AND g.complete IN(2,-2)
        AND g.server_mark<=0 AND g.reviewed<=0 AND g.flags=0 AND g.filed='' AND g.engine NOT IN('spam','pending')
        AND NOT EXISTS(SELECT 1 FROM mail_file_notices f WHERE f.message=m.id)
        AND NOT EXISTS(SELECT 1 FROM follow_checked c WHERE c.source=m.id)
        AND EXISTS(SELECT 1 FROM meeting_inbox i JOIN followed_invites x ON i.event=x.event
          WHERE i.organizer=m.sender COLLATE NOCASE AND i.account=m.account_id AND x.after_id<m.id)
        AND EXISTS(SELECT 1 FROM attachments a WHERE a.message_id=m.id AND (a.content_type='text/calendar' OR lower(a.filename) LIKE '%.ics'))
        ORDER BY m.id LIMIT 20",[low])?;
    let mut count=0;
    for m in rows{
        if db.execute("INSERT OR IGNORE INTO follow_checked(source) SELECT id FROM messages WHERE id=?",[n(&m,"id")])?==1
            && refresh_one(store,db,&m).unwrap_or(false){count+=1;}
    }
    Ok(count)
}
