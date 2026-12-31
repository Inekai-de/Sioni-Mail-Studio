use crate::{
    mailboxes,
    store::{self, n, one, rows, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read};

#[path="extra18.rs"] mod extra18;
#[path="archive17.rs"] mod archive17;
fn quota(raw: &[u8]) -> Result<Value> {
    for line in std::str::from_utf8(raw)?.lines() {
        if !line.to_ascii_uppercase().starts_with("* QUOTA ") {
            continue;
        }
        let fields = line
            .rsplit_once('(')
            .context("QUOTA")?
            .1
            .trim_end_matches(')')
            .split_whitespace()
            .collect::<Vec<_>>();
        for chunk in fields.chunks_exact(3) {
            if chunk[0].eq_ignore_ascii_case("storage") {
                let bytes = |x: &str| -> Result<u64> {
                    x.parse::<u64>()?.checked_mul(1024).context("QUOTA")
                };
                return Ok(json!({"used":bytes(chunk[1])?,"limit":bytes(chunk[2])?}));
            }
        }
    }
    bail!("Der Server liefert keine Speichergrenze.")
}
fn summary(db: &Connection) -> Result<Value> {
    // The first visit populates the cache. Only changed folders are counted again.
    let tx = db.unchecked_transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS totals16(folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,bytes INTEGER,total INTEGER);
 CREATE TRIGGER IF NOT EXISTS t16_add AFTER INSERT ON messages BEGIN DELETE FROM totals16 WHERE folder=new.folder_id; END;
 CREATE TRIGGER IF NOT EXISTS t16_remove AFTER DELETE ON messages BEGIN DELETE FROM totals16 WHERE folder=old.folder_id; END;
 CREATE TRIGGER IF NOT EXISTS t16_update AFTER UPDATE OF folder_id,size ON messages WHEN old.folder_id!=new.folder_id OR old.size!=new.size BEGIN DELETE FROM totals16 WHERE folder IN (old.folder_id,new.folder_id); END;
 INSERT INTO totals16 SELECT f.id,(SELECT coalesce(sum(size),0) FROM messages WHERE folder_id=f.id),(SELECT count(*) FROM messages WHERE folder_id=f.id) FROM folders f WHERE NOT EXISTS(SELECT 1 FROM totals16 t WHERE t.folder=f.id);
 INSERT OR REPLACE INTO history16 SELECT date('now','localtime'),coalesce(account_id,0),sum(t.bytes) FROM folders f JOIN totals16 t ON t.folder=f.id WHERE f.trash_root IS NULL GROUP BY f.account_id;")?;
    let mut list=rows(&tx,"SELECT f.id,f.name,f.remote_name,f.delimiter,f.account_id,f.kind,coalesce(a.email,'Lokal') email,coalesce(a.protocol,'') protocol,t.bytes,t.total FROM folders f LEFT JOIN accounts a ON f.account_id=a.id JOIN totals16 t ON t.folder=f.id WHERE f.trash_root IS NULL ORDER BY f.account_id,f.name",[])?;
    for f in &mut list {
        f["path"] = mailboxes::path(f).into();
        f["sep"] = mailboxes::separator(&tx, f)?.into()
    }
    tx.commit()?;
    Ok(
        json!({"folders":list,"history":rows(db,"SELECT * FROM history16 WHERE day>=date('now','-365 days') ORDER BY day",[])?,"rules":rows(db,"SELECT p.*,c.allowed cats FROM policies16 p LEFT JOIN cats17 c USING(folder)",[])?,"log":rows(db,"SELECT l.*,b.batch,m.subject FROM ledger16 l LEFT JOIN batches17 b ON b.entry=l.id JOIN messages m ON m.id=l.mid ORDER BY l.id DESC LIMIT 200",[])?}),
    )
}
fn candidates(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    let days = n(a, "days");
    ensure!((1..=36500).contains(&days), "Alter ungültig");
    rows(db,&format!("SELECT m.id,m.folder_id,m.subject,m.sender,m.date,m.size,m.filing_revision FROM messages m JOIN folders f ON m.folder_id=f.id
 WHERE f.id=? AND f.kind IN ('custom','inbox','sent') AND f.trash_root IS NULL AND f.account_id IS m.account_id
 AND unixepoch(m.date)<unixepoch('now')-86400*? AND m.size>=? AND m.starred=0 AND m.unread=0 AND (m.category='' OR m.category IN (SELECT value FROM json_each(?4))) AND NOT EXISTS(SELECT 1 FROM labels14 WHERE mid=m.id AND label NOT IN (SELECT value FROM json_each(?4))) AND (?5=0 OR (m.body_state='full' AND m.raw_path<>'' AND NOT EXISTS(SELECT 1 FROM vault17 v WHERE v.mid=m.id AND v.folder=m.folder_id AND v.rev=m.filing_revision))) AND m.body_state!='blocked'
 AND NOT EXISTS(SELECT 1 FROM mail_attention WHERE message_id=m.id AND (pinned=1 OR wake>unixepoch()))
 AND NOT EXISTS(SELECT 1 FROM mail_followups WHERE message_id=m.id AND done=0)
 AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM ledger16 WHERE mid=m.id AND (restored=1 OR target=f.id))
 AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=m.id)
 AND NOT EXISTS(SELECT 1 FROM offline_pins132 p WHERE p.id=m.id)
 ORDER BY m.date,m.id LIMIT {}",if s(a,"op")=="compare26"{-1}else{50}),params![n(a,"folder"),days,n(a,"min"),a["allowed"].as_array().cloned().unwrap_or_default().into_iter().filter(Value::is_string).collect::<Value>().to_string(),(a["local"]==true) as i32])
}
fn label(m: &Value, mode: &str) -> String {
    let sender = s(m, "sender");
    let v = match mode {
        "month" => return format!("Archiv/{}/{}",s(m,"date").get(..4).unwrap_or(""),s(m,"date").get(5..7).unwrap_or("")),
        "year" => s(m, "date").get(..4).unwrap_or(""),
        "domain" => sender.rsplit('@').next().unwrap_or(""),
        "sender" => sender,
        _ => return "Archiv".into(),
    };
    format!(
        "Archiv - {}",
        v.chars()
            .take(80)
            .map(|c| if c.is_alphanumeric() || "-_@".contains(c) {
                c
            } else {
                '_'
            })
            .collect::<String>()
    )
}
fn archive(db: &mut Connection, a: &Value) -> Result<Value> {
    let plan = candidates(db, a)?;
    ensure!(
        !plan.is_empty() && json!(plan) == a["plan"],
        "Vorschau veraltet. Bitte erneut prüfen."
    );
    let source = n(a, "folder");
    let owner: Option<i64> =
        db.query_row("SELECT account_id FROM folders WHERE id=?", [source], |r| {
            r.get(0)
        })?;
    let _lease=if a["scheduled"]==true{Some(archive17::lease(db,source,None)?)}else{None};
    let batch=uuid::Uuid::new_v4().to_string();
    let mut map = std::collections::HashMap::new();
    for m in &plan {
        let name = label(m, s(a, "mode"));
        if map.contains_key(&name) {
            continue;
        }
        let target = if s(a,"mode")=="month" {
            let parts:Vec<_>=name.split('/').collect();
            ensure!(parts.len()==3 && parts[1].len()==4 && parts[1].parse::<u16>().is_ok() && (1..=12).contains(&parts[2].parse::<u8>().unwrap_or_default()),"Ungültiges Archivdatum.");
            let mut parent=store::folder(db,owner,"Archiv","archive",None)?;
            for part in &parts[1..]{
                let p=one(db,"SELECT * FROM folders WHERE id=?",[parent])?;
                let sep=mailboxes::separator(db,&p)?;
                ensure!(!sep.is_empty(),"Unterordner nicht möglich.");
                let path=format!("{}{}{}",mailboxes::path(&p),sep,part);
                let found=rows(db,"SELECT id FROM folders WHERE account_id IS ? AND name=? AND kind='custom' AND trash_root IS NULL",params![owner,path])?;
                parent=if let Some(row)=found.first(){n(row,"id")}else{
                    mailboxes::create(db,&json!({"account_id":owner,"parent_id":parent,"name":part}))?
                };
                ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM folder_jobs WHERE folder_id=?)",[parent],|r|r.get::<_,bool>(0))?,"Ordner noch nicht vom Server bestätigt. Nach dem Abgleich erneut versuchen.");
            }
            parent
        }else if name == "Archiv" {
            store::folder(db, owner, &name, "archive", None)?
        } else {
            let found=rows(db,"SELECT id FROM folders WHERE account_id IS ? AND name=? AND kind='custom' AND trash_root IS NULL",params![owner,name])?;
            if let Some(t) = found.first() {
                n(t, "id")
            } else {
                mailboxes::create(db, &json!({"account_id":owner,"name":name}))?
            }
        };
        ensure!(target != source, "Quelle und Ziel sind gleich.");
        map.insert(name, target);
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(plan == candidates(&tx, a)?, "Vorschau veraltet.");
    if a["scheduled"] == true {
        ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM policies16 p JOIN cats17 c USING(folder) WHERE folder=? AND days=? AND min=? AND mode=? AND c.allowed=?)",params![source,n(a,"days"),n(a,"min"),s(a,"mode"),a["allowed"].to_string()],|r|r.get::<_,bool>(0))?,"Regel geändert.");
    }
    for m in &plan {
        let id = n(m, "id");
        let dest = map[&label(m, s(a, "mode"))];
        ensure!(tx.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND account_id IS ? AND kind IN ('archive','custom') AND trash_root IS NULL)",params![dest,owner],|r|r.get::<_,bool>(0))?,"Zielordner geändert.");
        store::action_with_read_origin(&tx, id, "move", &json!(dest), "rule")?;
        ensure!(tx.execute("INSERT INTO ledger16(mid,source,target,revision) SELECT id,?,folder_id,filing_revision FROM messages WHERE id=? AND folder_id=?",params![source,id,dest])?==1,"Verschieben fehlgeschlagen.");
        tx.execute("INSERT INTO batches17 VALUES(last_insert_rowid(),?)",[&batch])?;
    }
    tx.commit()?;
    Ok(plan.len().into())
}
pub fn run(store: &Store, db: &mut Connection, a: &Value) -> Result<Value> {
    archive17::init(db)?;
    let id = n(a, "id");
    db.execute_batch("CREATE TABLE IF NOT EXISTS history16(day TEXT,owner INTEGER,bytes INTEGER,PRIMARY KEY(day,owner));
 CREATE TABLE IF NOT EXISTS policies16(folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE, days INTEGER,min INTEGER, mode TEXT);
 CREATE TABLE IF NOT EXISTS ledger16(id INTEGER PRIMARY KEY,mid INTEGER REFERENCES messages(id) ON DELETE CASCADE,source INTEGER,target INTEGER,revision INTEGER,stamp TEXT DEFAULT CURRENT_TIMESTAMP,restored INTEGER DEFAULT 0);
 CREATE INDEX IF NOT EXISTS l16 ON ledger16(mid);")?;
    match s(a,"op"){
 "protection20"=>crate::vault20::command(store,a),
 "recent27"=>Ok(rows(db,"SELECT f.id,(SELECT date FROM messages m WHERE m.folder_id=f.id ORDER BY date DESC,id DESC LIMIT 1) AS latest FROM folders f WHERE f.trash_root IS NULL AND f.kind NOT IN ('trash','junk','outbox','drafts','sent') ORDER BY latest DESC,f.id",[])?.into()),
 "summary"=>summary(db),
 "quota"=>{let acc=store::account(db,id)?;ensure!(n(&acc,"enabled")==1 && s(&acc,"protocol")!="pop3","Kein aktives IMAP-Konto.");
 let mut c=crate::network::connect_saved(store,&acc)?;
 ensure!(c.capabilities()?.has_str("QUOTA"),"QUOTA nicht verfügbar.");
 let r=c.run_command_and_read_response("GETQUOTAROOT INBOX")?;let _=c.logout();quota(&r)}
 "top"=>{
    let cursor=&a["cursor29"];
    let next=if n(cursor,"id")>0 {if a["old"]==true {" AND (m.date,m.id)>(?8,?9)"}else{" AND m.size<=?8 AND (m.size<?8 OR m.id>?9)"}}else{" AND ?9=0 AND ?8 IS NULL"};
    let boundary=if n(cursor,"id")==0 {Value::Null}else if a["old"]==true {cursor["date"].clone()}else{cursor["size"].clone()};
    let mut list=rows(db,&format!("SELECT m.id,m.date,m.size,m.subject,m.sender,f.name FROM messages m JOIN folders f ON f.id=m.folder_id
        WHERE f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders) AND (?1<0 OR coalesce(m.account_id,0)=?1) AND m.size>=?2 AND (?3='' OR date(m.date,'localtime')>=?3) AND (?4='' OR date(m.date,'localtime')<=?4)
        AND (?5=0 OR f.id=?5 OR (?6 AND EXISTS(SELECT 1 FROM folders root WHERE root.id=?5 AND root.account_id IS f.account_id AND
        CASE WHEN coalesce(root.remote_name,'')<>'' THEN instr(f.remote_name,root.remote_name||coalesce(nullif(root.delimiter,''),'/'))=1 ELSE instr(f.name,root.name||'/')=1 END)))
        {next} ORDER BY {},m.id LIMIT 101 OFFSET ?7",if a["old"]==true{"m.date"}else{"m.size DESC"}),
        params![id,n(a,"min"),s(a,"from"),s(a,"to"),n(a,"folder"),a["children"]==true,n(a,"offset").max(0),crate::store::sql(&boundary),n(cursor,"id")])?;
    let more=list.len()>100;
    list.truncate(100);
    if a["page27"]==true {Ok(json!({"items":list,"more":more}))}else{Ok(list.into())}
 },
 "compare26"=>{
    let tx=db.unchecked_transaction()?;
    let mut result=vec![];
    let values=a.get("days27").cloned().unwrap_or(json!([90,180,365]));
    let days_list=values.as_array().context("Drei Fristen wählen.")?;
    ensure!(days_list.len()==3,"Drei Fristen wählen.");
    for value in days_list{
        let days=value.as_i64().context("Ungültige Frist")?;
        let mut v=a.clone();v["days"]=days.into();
        let ids=candidates(&tx,&v)?.iter().map(|m|n(m,"id")).collect::<Vec<_>>();
        let mut row=one(&tx,"WITH eligible AS MATERIALIZED(SELECT m.* FROM messages m JOIN json_each(?) j ON j.value=m.id),
        files AS (SELECT raw_path,max(size) bytes FROM eligible WHERE raw_path<>'' AND body_state='full' GROUP BY raw_path)
        SELECT (SELECT count(*) FROM eligible) AS total,
        (SELECT coalesce(sum(e.size),0) FROM eligible e JOIN accounts a ON e.account_id=a.id WHERE a.protocol!='pop3' AND e.uid IS NOT NULL) AS server,
        coalesce(sum(bytes),0) AS local FROM files f WHERE NOT EXISTS(SELECT 1 FROM messages other WHERE other.raw_path=f.raw_path AND other.id NOT IN (SELECT id FROM eligible))",[json!(ids).to_string()])?;
        row["days"]=days.into();result.push(row);
    }
    Ok(result.into())
 },
 "plan"=>Ok(candidates(db,a)?.into()),
 "apply"=>archive(db,a),
 "policy"=>{
 let folder=n(a,"folder");
 if a["auto"]==true{
 let _lock=archive17::lease(db,folder,None)?;
 candidates(db,a)?;
 let tx=db.transaction()?;
 tx.execute("INSERT OR REPLACE INTO cats17 VALUES(?,?)",params![folder,a["allowed"].to_string()])?;
 tx.execute("INSERT OR REPLACE INTO policies16 VALUES(?,?,?,?)",params![folder,n(a,"days"),n(a,"min"),s(a,"mode")])?;
 tx.commit()?;
 }else{db.execute("DELETE FROM policies16 WHERE folder=?",[folder])?;} Ok(Value::Null)}
 "rules"=>Ok(rows(db,"SELECT p.*,c.allowed cats FROM policies16 p LEFT JOIN cats17 c USING(folder)",[])?.into()),
 "undo"=>{let tx=db.transaction()?;let item=one(&tx,"SELECT l.* FROM ledger16 l JOIN messages m ON l.mid=m.id JOIN folders f ON f.id=l.source AND f.account_id IS m.account_id WHERE l.id=? AND restored=0 AND m.folder_id=target AND m.filing_revision=revision AND f.trash_root IS NULL",[id])?;
 store::action(&tx,n(&item,"mid"),"move",&item["source"])?;tx.execute("UPDATE ledger16 SET restored=1 WHERE id=?",[id])?;tx.commit()?;Ok(true.into())}
 "estimate22"=>crate::backup::estimate22(store,db),
 "scan25"=>{
    let tx=db.transaction()?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS scan25(mid INTEGER PRIMARY KEY)")?;
    if a["reset"]==true{tx.execute("DELETE FROM scan25",[])?;}
    if let Some(ids)=a["ids"].as_array(){
        ensure!(ids.len()<=100000 && ids.iter().all(|i|i.as_i64().is_some_and(|n|n>0)),"Prüfstand ungültig");
        tx.execute("INSERT OR IGNORE INTO scan25 SELECT value FROM json_each(?)",[a["ids"].to_string()])?;
    }
    if a.get("data").is_some(){
        let data=a["data"].to_string();ensure!(data.len()<256000,"Zu viele Einträge");
        tx.execute("INSERT OR REPLACE INTO settings(key,value) VALUES('work21_scan24_0',?)",[data])?;
    }
    let result=if a["load"]==true{rows(&tx,"SELECT mid id FROM scan25 JOIN messages m ON m.id=mid ORDER BY mid",[])?}else{vec![]};
    tx.commit()?;Ok(result.into())
 }
 "versions25"=>Ok(rows(db,"SELECT a.id,a.message_id,a.filename,a.size,m.date,m.sender,m.subject FROM attachments a JOIN messages m ON m.id=a.message_id WHERE a.is_attachment=1 AND a.filename=(SELECT filename FROM attachments WHERE id=?) COLLATE NOCASE ORDER BY m.date DESC,a.id DESC LIMIT 101 OFFSET ?",params![n(a,"id"),n(a,"offset").max(0)])?.into()),
 "newsSafe25"=>Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM messages m JOIN mail_screening s ON s.message=m.id JOIN folders f ON m.folder_id=f.id WHERE m.id=? AND f.kind='inbox' AND f.trash_root IS NULL AND s.complete=1 AND s.flags=0 AND s.server_mark=0 AND s.filed='' AND s.reviewed<=0)",[id],|r|r.get::<_,bool>(0))?.into()),
 "news25"=>Ok(rows(db,"SELECT coalesce(m.account_id,0) owner,m.sender_key sender,count(*) amount,max(m.date) last,m.id id FROM mail_sender_keys m JOIN folders f ON m.folder_id=f.id WHERE f.kind='inbox' AND m.sender_key<>'' AND (m.sender_key GLOB 'news*@*' OR m.sender_key GLOB 'marketing@*' OR m.sender_key GLOB 'angebote@*' OR lower(m.subject) LIKE '%newsletter%' OR lower(m.subject) LIKE '%unsubscribe%') GROUP BY m.account_id,m.sender_key ORDER BY amount DESC,m.sender_key,m.account_id LIMIT 51 OFFSET ?",[n(a,"offset").max(0)])?.into()),
 "gaps24"=>Ok(rows(db,"SELECT m.id,m.account_id,m.subject,m.body_state,coalesce(a.protocol,'local') protocol FROM messages m LEFT JOIN accounts a ON m.account_id=a.id WHERE m.id IN (SELECT value FROM json_each(?)) ORDER BY m.id",[a["ids"].to_string()])?.into()),
 "count22"|"read22"=>offline22(store,db,a),
 op if op.ends_with("21")=>next21::run(db,a),
 op if op.ends_with("18")||op.ends_with("19")=>extra18::run(db,a),
 op if op.ends_with("17")=>archive17::run(store,db,a),
 _=>documents(store,db,a)
 }
}
pub fn xml(data: &[u8]) -> Result<Value> {
    ensure!(
        data.len() <= 16 * 1024 * 1024,
        "Office-Datei größer als 16 MiB."
    );
    let mut z = zip::ZipArchive::new(Cursor::new(data))?;
    ensure!(z.len() < 5000, "Zu viele Einträge.");
    let mut out = json!({});
    let mut left = 12 * 1024 * 1024u64;
    for i in 0..z.len() {
        let f = z.by_index(i)?;
        let name = f.name().to_owned();
        if !matches!(
            name.as_str(),
            "word/document.xml"
                | "xl/workbook.xml" | "xl/styles.xml" | "ppt/presentation.xml" | "ppt/_rels/presentation.xml.rels"
                | "xl/sharedStrings.xml"
                | "xl/_rels/workbook.xml.rels"
        ) && !(name.ends_with(".xml")
            && (name.starts_with("ppt/slides/slide") || name.starts_with("xl/worksheets/sheet")))
        {
            continue;
        }
        ensure!(f.size() <= left, "Dokumentinhalt größer als 12 MiB.");
        let mut v = String::new();
        f.take(left + 1).read_to_string(&mut v)?;
        ensure!(
            v.len() as u64 <= left && !v.contains("<!DOCTYPE") && !v.contains("<!ENTITY"),
            "Ungültige Office-Datei."
        );
        left -= v.len() as u64;
        out[name] = v.into();
    }
    ensure!(
        !out.as_object().unwrap().is_empty(),
        "Keine unterstützten Office-Inhalte."
    );
    Ok(out)
}
fn documents(store: &Store, db: &Connection, a: &Value) -> Result<Value> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let id = n(a, "id");
    match s(a,"op"){
 "sheet"=>{
 ensure!(s(a,"data").len()<12_000_000,"Datei zu groß.");
 let data=STANDARD.decode(s(a,"data"))?;
 if a["csv"]==true{
 let mut r=csv::ReaderBuilder::new().delimiter(if a["semicolon"]==true{b';'}else{b','}).has_headers(false).from_reader(&data[..]);
 let lines=r.records().take(5002).map(|row|Ok(row?.iter().map(str::to_owned).collect::<Vec<_>>())).collect::<Result<Vec<_>>>()?;
 ensure!(lines.len()<=5001,"Maximal 5000 Adressen.");Ok(json!(lines))
 }else{xml(&data)}
 }
 "files"=>Ok(rows(db,&format!("SELECT a.id,a.message_id,a.filename,a.size,m.sender,m.subject,m.date,m.account_id FROM attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id WHERE a.id>? AND {} AND a.is_attachment=1 AND a.size>=? AND (?3<0 OR coalesce(m.account_id,0)=?3) AND instr(lower(m.sender),lower(?4)) AND (?5='' OR substr(m.date,1,10)>=?5) AND (?6='' OR substr(m.date,1,10)<=?6) AND lower(a.filename) LIKE '%'||lower(?7) ORDER BY a.id LIMIT 200",crate::pdf_search::VISIBLE),params![id,n(a,"min"),n(a,"account"),s(a,"sender"),s(a,"from"),s(a,"to"),s(a,"ext")])?.into()),
 "sizes24"=>{
    let paths=a["paths"].as_array().context("Dateien fehlen")?;
    ensure!(paths.len()<=256,"Zu viele Dateien.");
    Ok(paths.iter().map(|p|std::fs::metadata(p.as_str().unwrap_or("")).map(|m|m.len()).unwrap_or_default()).collect::<Vec<_>>().into())
 }
 "template24"|"copies24"|"replace25"=>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS template_copies24(id TEXT PRIMARY KEY,template INTEGER NOT NULL REFERENCES message_templates(id) ON DELETE CASCADE,name TEXT NOT NULL,bytes BLOB NOT NULL)")?;
    if s(a,"op")=="copies24"{
      return Ok(rows(db,"SELECT id AS copy24,name AS filename,length(bytes) AS size FROM template_copies24 WHERE template=? ORDER BY rowid",[id])?.into())
    }
    let mut copies=Vec::new();let mut total=0;
    for file in a["files"].as_array().filter(|v|!v.is_empty()&&v.len()<=32).context("Bitte 1 bis 32 Anlagen auswählen.")?{
      let (name,path)=if n(file,"id")>0{crate::mime::attach_path(store,db,n(file,"id"))?}else{
        let path=std::path::PathBuf::from(s(file,"path"));
        (crate::mime::clean_name(path.file_name().and_then(|v|v.to_str()).context("Dateiname fehlt")?),path)
      };
      let bytes=crate::attachment_guard::read_file(&path)?;
      total+=bytes.len();ensure!(total<=32*1024*1024,"Vorlagen dürfen bis zu 32 MiB enthalten.");
      ensure!(crate::attachment_guard::inspect(&name,&bytes)!=crate::attachment_guard::Verdict::Blocked,"Anlage gesperrt.");
      copies.push((name,bytes));
    }
    if s(a,"op")=="replace25"{
        ensure!(copies.len()==1 && a["confirmed"]==true,"Änderung bestätigen.");
        let tx=db.unchecked_transaction()?;
        let old=s(a,"old");
        let sum:i64=tx.query_row("SELECT coalesce(sum(length(bytes)),0) FROM template_copies24 WHERE template=? AND id<>?",params![id,old],|r|r.get(0))?;
        ensure!(sum+total as i64<=32*1024*1024,"Vorlagen dürfen bis zu 32 MiB enthalten.");
        let target=if !s(a,"backup").trim().is_empty(){
            let mut item=one(&tx,"SELECT name,subject,body FROM message_templates WHERE id=?",[id])?;
            item["name"]=a["backup"].clone();
            let backup=crate::organizer::save(&tx,"message_templates",&item)?;
            ensure!(backup!=id,"Neuen Namen wählen.");
            tx.execute("INSERT INTO template_copies24 SELECT lower(hex(randomblob(16))),?,name,bytes FROM template_copies24 WHERE template=?",params![backup,id])?;
            id
        }else{id};
        let (name,bytes)=copies.remove(0);
        ensure!(tx.execute("UPDATE template_copies24 SET id=?,name=?,bytes=? WHERE template=? AND id=?",params![uuid::Uuid::new_v4().to_string(),name,bytes,target,old])?==1,"Anlage wurde inzwischen geändert.");
        tx.commit()?;return Ok(true.into())
    }
    ensure!(n(&a["data"],"id")==0,"Nur neue Vorlagen.");
    let tx=db.unchecked_transaction()?;
    let template=crate::organizer::save(&tx,"message_templates",&a["data"])?;
    for (name,data) in copies{
      tx.execute("INSERT INTO template_copies24 VALUES(?,?,?,?)",params![uuid::Uuid::new_v4().to_string(),template,name,data])?;
    }
    tx.commit()?;Ok(template.into())
 }
 "hash"=>{let (_,path)=crate::mime::attach_path(store,db,id)?;
 let mut file=std::fs::File::open(path)?;let mut digest=Sha256::new();
 std::io::copy(&mut file,&mut digest)?;Ok(format!("{:x}",digest.finalize()).into())}
 _=>bail!("Unbekannte Aktion")
 }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn usage() -> Result<()> {
        assert_eq!(
            quota(b"* QUOTAROOT INBOX x\r\n* QUOTA x (MESSAGE 5 7 STORAGE 32 100)\r\n")?["used"],
            32768
        );
        assert!(quota(b"* QUOTA x (MESSAGE 5 7)").is_err());
        assert!(xml(b"bad").is_err());
        Ok(())
    }
    #[test]
    fn lifecycle() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let st = Store::open(dir.path())?;
        let mut db = st.db()?;
        let f = store::folder(&db, None, "Posteingang", "inbox", None)?;
        db.execute("INSERT INTO messages(folder_id,source_key,date,size,unread) VALUES(?,'a','2018-02-01',500,0)",[f])?;
        run(&st, &mut db, &json!({"op":"summary"}))?;
        assert_eq!(
            db.query_row("SELECT bytes FROM totals16 WHERE folder=?", [f], |r| r
                .get::<_, i64>(0))?,
            500
        );
        db.execute("UPDATE messages SET size=123 WHERE source_key='a'", [])?;
        summary(&db)?;
        assert_eq!(
            db.query_row("SELECT bytes FROM totals16 WHERE folder=?", [f], |r| r
                .get::<_, i64>(0))?,
            123
        );
        let mut a = json!({"op":"plan","folder":f,"days":90,"mode":"year"});
        let plan = run(&st, &mut db, &a)?;
        assert_eq!(plan.as_array().unwrap().len(), 1);
        a["plan"] = plan;
        a["op"] = "apply".into();
        for guard in ["starred=1", "unread=1", "category='X'"] {
            db.execute(&format!("UPDATE messages SET {guard}"), [])?;
            assert!(run(&st, &mut db, &a).is_err());
            db.execute("UPDATE messages SET starred=0,unread=0,category=''", [])?;
        }
        assert_eq!(run(&st, &mut db, &a)?, 1);
        assert!(run(&st, &mut db, &a).is_err());
        let log = summary(&db)?;
        assert_eq!(log["log"][0]["source"], f);
        a = json!({"op":"undo","id":log["log"][0]["id"]});
        run(&st, &mut db, &a)?;
        assert!(run(&st, &mut db, &a).is_err());
        assert_eq!(
            db.query_row(
                "SELECT folder_id FROM messages WHERE source_key='a'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            f
        );
        Ok(())
    }
}
#[test]
fn delivery16_smtp() {
    use lettre::{address::Envelope, SmtpTransport, Transport};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    for (advertised, asked) in [(true, true), (false, true), (true, false)] {
        let Ok(listener) = TcpListener::bind("127.0.0.1:0") else {
            panic!("loopback blocked")
        };
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut client, _) = listener.accept().unwrap();
            client
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(client.try_clone().unwrap());
            client.write_all(b"220 test\r\n").unwrap();
            let mut data = false;
            let mut result = String::new();
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap() == 0 {
                    break;
                }
                let answer = if data {
                    if line != ".\r\n" {
                        continue;
                    }
                    data = false;
                    "250 done"
                } else if line.starts_with("EHLO") && advertised {
                    "250-test\r\n250 DSN"
                } else if line.starts_with("RCPT") {
                    result = line;
                    "250 OK"
                } else if line.starts_with("DATA") {
                    data = true;
                    "354 go"
                } else if line.starts_with("QUIT") {
                    "221 bye"
                } else {
                    "250 OK"
                };
                write!(client, "{}\r\n", answer).unwrap();
                if answer.starts_with("221") {
                    break;
                }
            }
            result
        });
        let envelope = Envelope::new(
            Some("a@example.org".parse().unwrap()),
            vec!["b@example.org".parse().unwrap()],
        )
        .unwrap();
        let smtp = SmtpTransport::builder_dangerous("127.0.0.1")
            .port(port)
            .timeout(Some(Duration::from_secs(4)))
            .build();
        smtp.send_raw(
            &envelope,
            if asked {
                b"X-Sioni-Delivery: yes\r\n\r\nhello"
            } else {
                b"Subject: hello\r\n\r\nX-Sioni-Delivery: yes"
            },
        )
        .unwrap();
        drop(smtp);
        assert_eq!(
            server.join().unwrap().contains("NOTIFY=SUCCESS,FAILURE"),
            advertised && asked
        );
    }
}
#[test]
fn headers16() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let st = Store::open(dir.path())?;
    let db = st.db()?;
    let sender = json!({"name":"A","email":"a@example.org"});
    let form = json!({"to":"b@example.org","subject":"Test","text":"Hello","delivery16":true,"expires16":"2025-01-02T03:04:00.000Z"});
    let raw = crate::compose::build(&st, &db, &form, &sender, false)?
        .0
        .formatted();
    let mail = mailparse::parse_mail(&raw)?;
    use mailparse::MailHeaderMap;
    assert_eq!(
        mail.headers.get_first_value("X-Sioni-Delivery").as_deref(),
        Some("yes")
    );
    assert!(mail
        .headers
        .get_first_value("Disposition-Notification-To")
        .is_none());
    let f = store::folder(&db, None, "Test", "custom", None)?;
    db.execute(
        "INSERT INTO messages(folder_id,source_key) VALUES(?,'test')",
        [f],
    )?;
    let mid = db.last_insert_rowid();
    crate::mail_receipts::index(&db, mid, &mail, "a@example.org")?;
    assert_eq!(
        db.query_row("SELECT expires FROM expiration16 WHERE mid=?", [mid], |r| r
            .get::<_, i64>(0))?,
        chrono::DateTime::parse_from_rfc3339("2025-01-02T03:04:00Z")?.timestamp()
    );
    Ok(())
}

#[path="next21.rs"] mod next21;

fn offline22(st:&Store,db:&Connection,a:&Value)->Result<Value>{
    let ids=a["folders"].as_array().context("Ordner fehlen")?;
    ensure!(!ids.is_empty()&&ids.len()<=10000&&ids.iter().all(|v|v.as_i64().is_some_and(|x|x>0)),"Ordner prüfen");
    let days=n(a,"days");ensure!((0..=36500).contains(&days),"Zeitraum prüfen");
    let scope="m.folder_id IN (SELECT value FROM json_each(?1)) AND (?2=0 OR date(m.date,'localtime') BETWEEN date('now','localtime','-'||(?2-1)||' days') AND date('now','localtime'))";
    let folders=a["folders"].to_string();
    if s(a,"op")=="count22"{
        return Ok(db.query_row(&format!("SELECT coalesce(sum(1+(SELECT count(*) FROM attachments WHERE message_id=m.id AND is_attachment=1)),0) FROM messages m WHERE {scope}"),params![folders,days],|r|r.get::<_,i64>(0))?.into())
    }
    let mut after=n(a,"after");
    let items=rows(db,&format!("SELECT m.id,m.raw_path FROM messages m WHERE m.id>?3 AND {scope} ORDER BY m.id LIMIT 24"),params![folders,days,after])?;
    let(mut ok,mut bad,mut missing)=(0,0,0);
    let mut gaps=Vec::new();
    for m in &items{
        after=n(m,"id");
        let mut files=vec![(s(m,"raw_path").to_owned(),"raw")];
        for v in rows(db,"SELECT path FROM attachments WHERE message_id=? AND is_attachment=1",[after])?{files.push((s(&v,"path").to_owned(),"attachments"))}
        let before=bad+missing;
        for (name,group) in files{
            if name.is_empty(){missing+=1;continue}
            let result=(||->Result<()>{
                let path=st.local_file(&name,group)?;
                let mut file=std::fs::File::open(&path)?;
                let mut h=Sha256::new();std::io::copy(&mut file,&mut h)?;
                if let Some(key)=path.file_stem().and_then(|v|v.to_str()).filter(|v|v.len()==64&&v.bytes().all(|x|x.is_ascii_hexdigit())){
                    ensure!(format!("{:x}",h.finalize())==key,"Datei verändert")
                }
                Ok(())
            })();
            match result{Ok(())=>ok+=1,Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(|x|x.kind()==std::io::ErrorKind::NotFound)=>missing+=1,Err(_)=>bad+=1}
        }
        if bad+missing>before {gaps.push(after)}
    }
    Ok(json!({"ids24":gaps,"ok":ok,"bad":bad,"missing":missing,"after":after,"done":items.len()<24}))
}

#[test]
fn month26_shared_files_and_protected_messages() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let st=Store::open(dir.path())?;
    let mut db=st.db()?;
    let f=store::folder(&db,None,"Posteingang","inbox",None)?;
    for i in 1..=4 {
        db.execute("INSERT INTO messages(folder_id,source_key,date,size,unread,body_state,raw_path) VALUES(?,?,'2019-02-01',500,?,'full',?)",params![f,i.to_string(),i==4,if i<=2{"shared"}else{"protected"}])?;
    }
    let mut a=json!({"op":"compare26","folder":f,"mode":"month","days":90});
    let data=run(&st,&mut db,&a)?;
    assert_eq!(data[0]["total"],3);assert_eq!(data[0]["local"],500);
    a["op"]="plan".into();a["plan"]=run(&st,&mut db,&a)?;
    a["op"]="apply".into();run(&st,&mut db,&a)?;
    assert_eq!(db.query_row("SELECT count(*) FROM messages m JOIN folders f ON f.id=m.folder_id WHERE f.name='Archiv/2019/02'",[],|r|r.get::<_,i64>(0))?,3);
    Ok(())
}
