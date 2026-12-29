use crate::{contact_details,store::{self,n,on,rows,s}};
use anyhow::{ensure,Result};
use rusqlite::{params,Connection};
use serde_json::{json,Value};
use std::collections::HashSet;

pub fn color(db:&Connection,args:&Value)->Result<Value>{
    let color=args["color"].as_str().ok_or_else(||anyhow::anyhow!("Postfachfarbe fehlt."))?;
    ensure!(color.is_empty() || color.len()==7 && color.starts_with('#') &&
        color[1..].bytes().all(|c|c.is_ascii_hexdigit()),"Bitte eine gültige Postfachfarbe auswählen.");
    let color=color.to_ascii_lowercase();
    ensure!(db.execute("UPDATE accounts SET mail_color=? WHERE id=?",params![color,n(args,"id")])?==1,
        "Dieses Postfach ist nicht mehr vorhanden.");
    Ok(json!(color))
}

pub fn activities(db:&Connection)->Result<Value>{
    let items=rows(db,"SELECT a.id,a.email,a.protocol,a.enabled,s.received,s.detail,s.finished,s.started,s.cancelled,s.upload_detail,
        (SELECT last_action FROM import_upload_control c WHERE c.account=a.id) last_upload_action,
        EXISTS(SELECT 1 FROM paused_import_accounts p WHERE p.account=a.id) paused
        FROM accounts a LEFT JOIN mail_activity s ON s.account=a.id ORDER BY a.email COLLATE NOCASE",[])?;
    Ok(json!({"accounts":items,"uploads":crate::import_sync::status(db)?}))
}

fn matches_address(list:&str,addresses:&HashSet<String>)->bool{
    if addresses.contains(&list.trim().to_lowercase()){return true;}
    let matches=|mail:&mailparse::MailAddr|match mail{
        mailparse::MailAddr::Single(m)=>addresses.contains(&m.addr.trim().to_lowercase()),
        mailparse::MailAddr::Group(g)=>g.addrs.iter().any(|m|addresses.contains(&m.addr.trim().to_lowercase()))
    };
    if let Ok(parsed)=mailparse::addrparse(list){return parsed.iter().any(matches);}
    // Outlook can export an unquoted semicolon between individual mailboxes.
    list.split(';').any(|part|mailparse::addrparse(part.trim()).is_ok_and(|p|p.iter().any(matches)))
}

pub fn history(db:&Connection,args:&Value)->Result<Value>{
    let mut contact=store::one(db,"SELECT id,email,phone,birthday,contact_details,CASE WHEN contact_details IS NULL OR contact_details='' THEN raw_vcard ELSE '' END raw_vcard FROM contacts WHERE id=?",[n(args,"id")])?;
    contact_details::expand(&mut contact);
    let addresses:HashSet<_>=contact_details::addresses(&contact).into_iter()
        .chain(std::iter::once(s(&contact,"email").to_owned())).map(|v|v.trim().to_lowercase())
        .filter(|v|store::valid_email(v)).collect();
    if addresses.is_empty(){return Ok(json!({"items":[],"more":false}));}
    let own=rows(db,"SELECT email FROM accounts",[])?.iter().map(|a|s(a,"email").trim().to_lowercase()).collect::<HashSet<_>>();
    let limit=args["limit"].as_i64().unwrap_or(25).clamp(1,50) as usize;
    let before=n(&args["before"],"id");
    let stamp=n(&args["before"],"stamp");
    let mut statement=db.prepare("SELECT m.id,m.subject,m.sender,m.recipient,m.cc,m.bcc,m.date,m.has_attachments,
        f.kind,a.email,CASE WHEN substr(m.date,1,1) BETWEEN '0' AND '9' THEN coalesce(unixepoch(m.date),0) ELSE 0 END stamp,m.unread
        FROM messages m JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts a ON a.id=m.account_id
        WHERE f.kind NOT IN ('drafts','outbox') AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
        AND (?1=0 OR m.has_attachments<>0) AND (?2=0 OR (stamp,m.id)<(?3,?2))
        AND EXISTS(SELECT 1 FROM json_each(?4) addr WHERE instr(lower(m.sender),addr.value)>0
            OR instr(lower(m.recipient),addr.value)>0 OR instr(lower(m.cc),addr.value)>0 OR instr(lower(m.bcc),addr.value)>0
            OR length(addr.value)<>length(cast(addr.value AS BLOB)))
        ORDER BY stamp DESC,m.id DESC")?;
    let mut cursor=statement.query(params![on(&args["attachments"]),before,stamp,json!(addresses).to_string()])?;
    let mut items=Vec::new();
    while let Some(row)=cursor.next()?{
        let get=|i:usize| -> rusqlite::Result<&str> {Ok(row.get_ref(i)?.as_str()?)};
        let sender=get(2)?;
        let from_contact=matches_address(sender,&addresses);
        let outbound=get(8)?=="sent" || matches_address(sender,&own);
        let to_contact=outbound && [get(3)?,get(4)?,get(5)?].iter().any(|v|matches_address(v,&addresses));
        if !from_contact && !to_contact {continue;}
        if items.len()==limit{return Ok(json!({"items":items,"more":true}));}
        items.push(json!({"id":row.get::<_,i64>(0)?,"subject":get(1)?,"date":get(6)?,"attachment":row.get::<_,bool>(7)?,
            "outgoing":to_contact,"mailbox":row.get::<_,Option<String>>(9)?,"stamp":row.get::<_,i64>(10)?,"unread":row.get::<_,bool>(11)?}));
    }
    Ok(json!({"items":items,"more":false}))
}

pub fn restore_stored_bcc(db:&Connection)->Result<()>{
    use mailparse::MailHeaderMap;
    // Older local sent copies may still have their original Bcc header or stored send envelope.
    db.execute("UPDATE messages SET bcc=coalesce((SELECT json_extract(value,'$.bcc') FROM settings
        WHERE key='draft_extra_'||messages.id AND json_valid(value)), '') WHERE EXISTS(SELECT 1 FROM settings
        WHERE key='draft_extra_'||messages.id)",[])?;
    let mut headers=db.prepare("SELECT message_id,content FROM original_message_headers WHERE instr(lower(cast(content AS TEXT)),'bcc:')>0")?;
    let mut cursor=headers.query([])?;
    while let Some(row)=cursor.next()?{
        if let Ok((headers,_))=mailparse::parse_headers(row.get_ref(1)?.as_blob()?){
            let bcc=headers.get_all_values("Bcc").join(", ");
            if !bcc.is_empty(){db.execute("UPDATE messages SET bcc=? WHERE id=? AND bcc=''",params![bcc,row.get::<_,i64>(0)?])?;}
        }
    }
    Ok(())
}
