//! Local preparation material for an appointment, on demand only. Nothing here
//! goes into an invitation, a calendar share, or the event's iCalendar data.
use crate::store::{self, n, s};
use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub fn related(db:&Connection,id:i64)->Result<Value>{
    let event=store::rows(db,"SELECT e.title,d.source_message,
        coalesce(src.account_id,h.account,i.account) AS account,
        src.id IS NOT NULL OR h.account IS NOT NULL OR i.account IS NOT NULL AS scoped
        FROM events e LEFT JOIN event_details d ON d.event=e.id
        LEFT JOIN messages src ON src.id=d.source_message
        LEFT JOIN meeting_hosts h ON h.event=e.id LEFT JOIN meeting_inbox i ON i.event=e.id
        WHERE e.id=?",[id])?.pop().context("Der Termin ist nicht mehr vorhanden.")?;
    let title=s(&event,"title").trim();
    let source=n(&event,"source_message");
    let terms=title.split(|c:char|!c.is_alphanumeric()).filter(|w|w.chars().count()>=3)
        .filter(|w|!["re","fwd","wg","aw","termin","meeting","besprechung"].contains(&w.to_lowercase().as_str()))
        .take(6).map(|w|format!("\"{w}\"")).collect::<Vec<_>>();
    // Fetch the explicit original even with a non-descriptive appointment title.
    let mut ids=vec![];
    if source>0 {ids.push(source);}
    if !terms.is_empty(){
        let found=store::rows(db,"SELECT m.id FROM messages_fts
            JOIN messages m ON m.id=messages_fts.rowid JOIN folders f ON m.folder_id=f.id
            WHERE messages_fts MATCH ?1 AND m.id<>?2 AND f.trash_root IS NULL
              AND f.kind NOT IN ('trash','junk','outbox','drafts')
              AND (?3=0 OR m.account_id IS ?4)
            ORDER BY bm25(messages_fts,8.0,1.0,1.0,1.0,0.5),m.date DESC LIMIT 8",
            params![terms.join(" AND "),source,n(&event,"scoped"),event["account"].as_i64()])?;
        ids.extend(found.iter().map(|m|n(m,"id")));
    }
    let mut items=Vec::new();
    for mid in ids {
        let Some(mut item)=store::rows(db,"SELECT m.id,m.subject,m.sender,m.date,substr(coalesce(p.body,''),1,450) AS note
            FROM messages m JOIN folders f ON m.folder_id=f.id LEFT JOIN message_notes p ON p.message=m.id
            WHERE m.id=? AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash','outbox','drafts')",[mid])?.pop() else {continue};
        item["original"]=(mid==source).into();
        item["files"]=store::rows(db,"SELECT id,message_id,filename,content_type,size
             FROM attachments WHERE message_id=? AND coalesce(content_id,'')='' ORDER BY id",[mid])?.into();
        items.push(item);
    }
    Ok(json!({"items":items}))
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn material_is_local_and_never_opens_or_marks_a_message()->Result<()>{
        let dir=tempfile::tempdir()?;
        let store=store::Store::open(dir.path())?;
        let db=store.db()?;
        let event=crate::organizer::save(&db,"events",&json!({"title":"Projekt Similaun 2027","start":"2027-05-04T10:00","end":"2027-05-04T11:00"}))?;
        let mut ids=vec![];
        for (i,(kind,subject)) in [("inbox","Bestätigung"),("inbox","Projekt 2027 / Similaun"),("junk","Projekt Similaun 2027"),("trash","Projekt Similaun 2027"),("inbox","Similaun privat")].iter().enumerate(){
            db.execute("INSERT INTO folders(name,kind) VALUES(?,?)",params![format!("context{i}"),kind])?;
            db.execute("INSERT INTO messages(folder_id,subject,source_key) VALUES(?,?,?)",
                params![db.last_insert_rowid(),subject,format!("materials{i}")])?;
            ids.push(db.last_insert_rowid());
        }
        db.execute("INSERT INTO event_details(event,source_message) VALUES(?,?)",params![event,ids[0]])?;
        db.execute("INSERT INTO message_notes(message,body,updated) VALUES(?,'Rückruf',0)",[ids[1]])?;
        db.execute("INSERT INTO attachments(message_id,filename,content_type,size,path) VALUES(?,'Mappe.pdf','application/pdf',123,'private')",[ids[1]])?;
        let rows=related(&db,event)?;
        let items=rows["items"].as_array().unwrap();
        assert_eq!(items.len(),2);
        assert_eq!(items[0]["original"],true);
        assert_eq!(items[1]["note"],"Rückruf");
        assert_eq!(items[1]["files"][0]["filename"],"Mappe.pdf");
        assert!(items[1]["files"][0].get("path").is_none());
        assert_eq!(db.query_row("SELECT sum(unread) FROM messages WHERE source_key LIKE 'materials%'",[],|r|r.get::<_,i64>(0))?,5);
        assert!(related(&db,-1).is_err());
        Ok(())
    }
}
