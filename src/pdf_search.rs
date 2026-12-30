use crate::store::{n, rows, s, Store};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::{json, Value};

pub(crate) const VISIBLE: &str = "m.body_state='full' AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')
    AND NOT EXISTS(SELECT 1 FROM scheduled_mail sm WHERE sm.message_id=m.id)
    AND NOT EXISTS(SELECT 1 FROM mail_file_notices w WHERE w.message=m.id AND w.reason='Vom Virenschutz gesperrt'
      AND w.filename IN ('',a.filename))";

pub fn initialize(db: &Connection) -> Result<()> {
    db.execute_batch(include_str!("pdf_search.sql"))?;
    if db.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('pdf_search_initialized','true')", [])? == 1 {
        db.execute("INSERT OR IGNORE INTO pdf_search_queue(attachment) SELECT id FROM attachments
            WHERE is_attachment=1 AND size BETWEEN 1 AND 33554432 AND
            (lower(filename) GLOB '*.pdf' OR lower(content_type) LIKE 'application/pdf%')", [])?;
    }
    Ok(())
}

// Match exact folder IDs, including archive children with the same leaf
// names in different mailboxes. A stale selection must never broaden a query.
pub(crate) const ARCHIVE_FOLDERS:&str="f.id IN (SELECT id FROM searchable_archives126)
    AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')
    AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)";
fn paths(rows:&mut [Value]){
    for r in rows{
        if let Some(wire)=r.as_object_mut().and_then(|o|o.remove("remote_name")){
            if let Some(remote)=wire.as_str().filter(|v|!v.is_empty()){
                r["folder_path"]=crate::network::decode_folder(remote).into();
            }
        }
    }
}
pub fn archive_folders(db:&Connection)->Result<Value>{
    let mut options=rows(db,&format!("SELECT f.id,f.name AS folder_path,f.remote_name,ac.email AS account
        FROM folders f LEFT JOIN accounts ac ON ac.id=f.account_id WHERE {ARCHIVE_FOLDERS}
        ORDER BY ac.email COLLATE NOCASE,f.name COLLATE NOCASE,f.id"),[])?;
    paths(&mut options);
    Ok(options.into())
}
pub(crate) fn archive_clause(db:&Connection,a:&Value)->Result<String>{
    if let Some(profile)=a.get("search_profile"){
        ensure!(a.get("archive_folders").is_none() && s(a,"archive_scope").is_empty(),"Ungültige Suche.");
        return Ok(format!(" AND ({})",crate::store::search_profiles::clause(profile)));
    }
    if let Some(selection)=a.get("archive_folders"){
        let ids=selection.as_array().context("Ungültiger Ordner.")?;
        ensure!(!ids.is_empty() && ids.iter().all(|v|v.as_i64().is_some_and(|id|id>0)),"Ungültiger Ordner.");
        let count:i64=db.query_row(&format!("SELECT count(*) FROM folders f WHERE {ARCHIVE_FOLDERS}
            AND f.id IN (SELECT value FROM json_each(?1))"),[selection.to_string()],|r|r.get(0))?;
        ensure!(count as usize==ids.len(),"Dieser Ordner ist nicht mehr verfügbar.");
        // Render only parsed positive integers here. Named and positional
        // parameters in the PDF UNION retain their original ordering.
        let keys=ids.iter().map(|id|id.as_i64().unwrap().to_string()).collect::<Vec<_>>().join(",");
        return Ok(format!(" AND {ARCHIVE_FOLDERS} AND f.id IN ({keys})"))
    }
    Ok(match s(a,"archive_scope"){
        "only"=>format!(" AND {ARCHIVE_FOLDERS}"),
        "exclude"=>" AND f.id NOT IN (SELECT id FROM searchable_archives126)".into(),
        _=>String::new()
    })
}
pub fn incomplete(db:&Connection,a:&Value)->Result<i64>{
    Ok(db.query_row(&format!("SELECT count(*) FROM messages m JOIN folders f ON m.folder_id=f.id
        WHERE m.body_state='headers' AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')
        AND (?1=0 OR m.account_id=?1) {}",archive_clause(db,a)?),[n(a,"account")],|r|r.get(0))?)
}
pub fn pending(db:&Connection,a:&Value)->Result<bool> {
    let sql=format!("SELECT EXISTS(SELECT 1 FROM pdf_search_queue q JOIN attachments a ON a.id=q.attachment
        JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id
        WHERE q.available<=unixepoch()+180 AND {VISIBLE} AND (?1=0 OR m.account_id=?1) {})",archive_clause(db,a)?);
    Ok(db.query_row(&sql,[n(a,"account")],|r|r.get(0))?)
}

pub fn progress26(db:&mut Connection,a:&Value)->Result<Value>{
    let id=n(a,"retry26");
    if id>0{
        let tx=db.transaction()?;
        ensure!(tx.execute("DELETE FROM pdf_problem26 WHERE attachment=?",[id])?==1,"Datei bereits geprüft.");
        tx.execute("DELETE FROM pdf_search_pages WHERE attachment=?",[id])?;
        tx.execute("INSERT OR REPLACE INTO pdf_search_queue(attachment) VALUES(?)",[id])?;
        tx.commit()?;
    }
    let join=format!(" JOIN attachments a ON a.id=q.attachment JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id WHERE {VISIBLE}");
    let count:i64=db.query_row(&format!("SELECT count(*) FROM pdf_search_queue q {join}"),[],|r|r.get(0))?;
    let issues=rows(db,&format!("SELECT a.id,a.filename,q.reason FROM pdf_problem26 q {join} ORDER BY a.id DESC"),[])?;
    Ok(json!({"count":count,"issues":issues}))
}
pub fn next(store: &Store, db: &mut Connection) -> Result<Value> {
    // Check for work before reserving a write lock on an idle profile.
    let sql=format!("SELECT q.attachment,q.next_page FROM pdf_search_queue q
        JOIN attachments a ON a.id=q.attachment JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id
        WHERE q.available<=unixepoch() AND {VISIBLE} ORDER BY q.available,q.attachment DESC LIMIT 1");
    let Some((id,page)) = db.query_row(&sql,[],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?))).optional()? else {return Ok(Value::Null)};
    let token=uuid::Uuid::new_v4().to_string();
    if db.execute("UPDATE pdf_search_queue SET token=?,available=unixepoch()+180 WHERE attachment=? AND available<=unixepoch()",params![token,id])?!=1 {
        return Ok(json!({"again":true}));
    }
    let data=crate::attachment_preview::open(store,db,&json!({"id":id}));
    match data {
        Ok(mut item) if item["kind"]=="pdf" => Ok(json!({"id":id,"page":page,"token":token,"data":item["data"].take()})),
        // Files held for review or temporarily offline can become available later.
        Ok(item) if item["kind"]!="review" => {db.execute("DELETE FROM pdf_search_queue WHERE attachment=? AND token=?",params![id,token])?;Ok(json!({"again":true}))},
        _ => {commit(db,&json!({"id":id,"page":page,"token":token,"done":true,"pages":[],"reason26":"Lesefehler"}))?;Ok(json!({"again":true}))},
    }
}

pub fn commit(db: &mut Connection, a: &Value) -> Result<Value> {
    let (id,token,start)=(n(a,"id"),s(a,"token"),n(a,"page"));
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current:Option<i64>=tx.query_row("SELECT next_page FROM pdf_search_queue WHERE attachment=? AND token=? AND token<>''",
        params![id,token],|r|r.get(0)).optional()?;
    if current!=Some(start) {return Ok(false.into())}
    let pages=a["pages"].as_array().context("Ungültige PDF-Seiten.")?;
    ensure!(pages.len()<=8 && (!pages.is_empty() || a["done"]==true),"Ungültige PDF-Seiten.");
    for (i,entry) in pages.iter().enumerate() {
        let body=entry.as_str().filter(|s|s.len()<=1024*1024).context("Ungültige PDF-Seiten.")?;
        if !body.trim().is_empty(){
            tx.execute("INSERT INTO pdf_search_pages(attachment,page,body) VALUES(?,?,?)",params![id,start+i as i64,body])?;
        }
    }
    if a["done"]==true {
        let reason=s(a,"reason26");
        if !reason.is_empty() || !tx.query_row("SELECT EXISTS(SELECT 1 FROM pdf_search_pages WHERE attachment=?)",[id],|r|r.get::<_,bool>(0))?{
           tx.execute("INSERT OR REPLACE INTO pdf_problem26 VALUES(?,?)",params![id,if reason.is_empty(){"Keine Textebene"}else{reason}])?;
        }
        tx.execute("DELETE FROM pdf_search_queue WHERE attachment=?",[id])?;
    } else {
        tx.execute("UPDATE pdf_search_queue SET next_page=?,available=unixepoch()+180 WHERE attachment=?",params![start+pages.len() as i64,id])?;
    }
    tx.commit()?;Ok(true.into())
}

const SHEET15:&str="(lower(a.filename) GLOB '*.xls' OR lower(a.filename) GLOB '*.xlsx' OR lower(a.filename) GLOB '*.xlsm' OR lower(a.filename) GLOB '*.csv' OR lower(a.filename) GLOB '*.tsv' OR lower(a.filename) GLOB '*.ods')";
pub fn stats15(db:&Connection)->Result<Value>{
    let data=rows(db,&format!("SELECT m.account_id AS owner,CASE WHEN {SHEET15} THEN 'sheet' ELSE sioni_attachment_type(a.filename,a.content_type) END AS kind,count(*) AS total,count(st.id) AS stars FROM attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id LEFT JOIN file_stars15 st ON st.id=a.id WHERE {VISIBLE} AND a.is_attachment=1 GROUP BY 1,2"),[])?;
    Ok(data.into())
}

fn single22(kind:&str,desk:bool)->String{
    match kind {
        "word" => " AND (lower(rtrim(a.filename)) GLOB '*.doc' OR lower(rtrim(a.filename)) GLOB '*.docx' OR lower(rtrim(a.filename)) GLOB '*.docm' OR lower(rtrim(a.filename)) GLOB '*.dot' OR lower(rtrim(a.filename)) GLOB '*.dotx' OR lower(rtrim(a.filename)) GLOB '*.dotm')".into(),
        "zip" => " AND (lower(rtrim(a.filename)) GLOB '*.zip')".into(),
        "excel" => " AND (lower(rtrim(a.filename)) GLOB '*.xls' OR lower(rtrim(a.filename)) GLOB '*.xlsx' OR lower(rtrim(a.filename)) GLOB '*.xlsm' OR lower(rtrim(a.filename)) GLOB '*.xlsb')".into(),
        "power" => " AND (lower(rtrim(a.filename)) GLOB '*.ppt' OR lower(rtrim(a.filename)) GLOB '*.pptx' OR lower(rtrim(a.filename)) GLOB '*.pptm' OR lower(rtrim(a.filename)) GLOB '*.pps' OR lower(rtrim(a.filename)) GLOB '*.ppsx')".into(),
        "jpg" => " AND (lower(rtrim(a.filename)) GLOB '*.jpg' OR lower(rtrim(a.filename)) GLOB '*.jpeg')".into(),
        "png" => " AND (lower(rtrim(a.filename)) GLOB '*.png')".into(),
        "webp" => " AND (lower(rtrim(a.filename)) GLOB '*.webp')".into(),
        "gif" => " AND (lower(rtrim(a.filename)) GLOB '*.gif')".into(),
        "heic" => " AND (lower(rtrim(a.filename)) GLOB '*.heic' OR lower(rtrim(a.filename)) GLOB '*.heif')".into(),
        "7z" => " AND (lower(rtrim(a.filename)) GLOB '*.7z')".into(),
        "rar" => " AND (lower(rtrim(a.filename)) GLOB '*.rar')".into(),
        "csv" => " AND (lower(rtrim(a.filename)) GLOB '*.csv')".into(),
        "txt" => " AND (lower(rtrim(a.filename)) GLOB '*.txt')".into(),
        "rtf" => " AND (lower(rtrim(a.filename)) GLOB '*.rtf')".into(),
        "odt" => " AND (lower(rtrim(a.filename)) GLOB '*.odt' OR lower(rtrim(a.filename)) GLOB '*.ods' OR lower(rtrim(a.filename)) GLOB '*.odp')".into(),
        "mail" => " AND (lower(rtrim(a.filename)) GLOB '*.eml' OR lower(rtrim(a.filename)) GLOB '*.msg')".into(),
        "audio" => " AND (lower(rtrim(a.filename)) GLOB '*.mp3' OR lower(rtrim(a.filename)) GLOB '*.flac' OR lower(rtrim(a.filename)) GLOB '*.wav' OR lower(rtrim(a.filename)) GLOB '*.m4a' OR lower(rtrim(a.filename)) GLOB '*.ogg' OR lower(rtrim(a.filename)) GLOB '*.opus')".into(),
        "video" => " AND (lower(rtrim(a.filename)) GLOB '*.mp4' OR lower(rtrim(a.filename)) GLOB '*.mkv' OR lower(rtrim(a.filename)) GLOB '*.mov' OR lower(rtrim(a.filename)) GLOB '*.avi' OR lower(rtrim(a.filename)) GLOB '*.webm')".into(),
        group if group.starts_with("ext:") => {
            let extensions:Vec<_>=group[4..].split('+').collect();
            if extensions.len()>16 || extensions.iter().any(|e|e.is_empty() || e.len()>12 || !e.bytes().all(|b|b.is_ascii_alphanumeric())) {return " AND 0".into()}
            format!(" AND ({})",extensions.iter().map(|e|format!("lower(rtrim(a.filename)) GLOB '*.{}'",e.to_ascii_lowercase())).collect::<Vec<_>>().join(" OR "))
        }
        "ics" => " AND (lower(rtrim(a.filename)) GLOB '*.ics')".into(),
        "sheet" =>format!(" AND {SHEET15}"),
        "document" if desk=>format!(" AND sioni_attachment_type(a.filename,a.content_type)='document' AND NOT {SHEET15}"),
        kind @ ("pdf" | "image" | "document" | "archive" | "other") =>
            format!(" AND sioni_attachment_type(a.filename,a.content_type)='{kind}'"),
        "" => String::new(),
        _ => " AND 0".into(),
    }
}
pub(crate) fn type_filter22(types:&str,desk:bool)->String{
    if types.len()>4096{return " AND 0".into()}
    if !types.contains(','){return single22(types,desk)}
    let parts:Vec<_>=types.split(',').filter(|v|!v.is_empty()).take(38).map(|k|single22(k,desk).trim_start_matches(" AND ").to_owned()).collect();
    if parts.is_empty() || parts.len()>37 {return " AND 0".into()}
    format!(" AND ({})",parts.join(" OR "))
}

pub fn find(db: &Connection, a: &Value, metadata: bool, limit:i64) -> Result<Vec<Value>> {
    let query=s(a,"query").trim();
    ensure!(query.chars().count()<=256,"Bitte einen kürzeren Suchbegriff eingeben.");
    let words:Vec<_>=query.split(|c:char|!c.is_alphanumeric()).filter(|v|!v.is_empty()).take(32)
        .map(|v|format!("\"{v}\"*")).collect();
    let cols="a.id AS id,a.filename AS filename,a.content_type,a.size AS size,m.id AS message_id,m.subject,m.sender AS sender,m.date AS date,ac.email AS account,f.id AS folder_id,f.name AS folder_path,f.remote_name";
    let join="attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts ac ON ac.id=m.account_id";
    let exclude=n(a,"excludedMessage");
    let desk=a["desk15"]==true && metadata;
    let mut filter=type_filter22(s(a,"fileType"),desk);
    if desk {
        for (key,col,op) in [("min22","a.size",">="),("max22","a.size","<="),("from22","julianday(m.date)",">="),("to22","julianday(m.date)","<")] {
            if let Some(value)=a[key].as_i64(){
                if col=="a.size"{ensure!(value>=0,"Größe prüfen");filter.push_str(&format!(" AND {col}{op}{value}"))}
                else {filter.push_str(&format!(" AND {col}{op}julianday({value},'unixepoch')"))}
            }
        }
    }
    let mut order="date DESC,id DESC";
    let mut flat="m.date DESC,a.id DESC";
    let mut cols=cols.to_owned();
    if desk {
        db.execute_batch("CREATE TABLE IF NOT EXISTS file_stars15(id INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE)")?;
        cols.push_str(",EXISTS(SELECT 1 FROM file_stars15 WHERE id=a.id) AS star15");
        if a["stars"]==true {filter.push_str(" AND a.id IN (SELECT id FROM file_stars15)");}
        if let days @ (1|7|30|90|365)=n(a,"days"){filter.push_str(&format!(" AND julianday(m.date)>=julianday('now','-{days} days')"));}
        filter.push_str(match s(a,"size15"){"big"=>" AND a.size>=5242880","small"=>" AND a.size<1048576","medium"=>" AND a.size BETWEEN 1048576 AND 5242879",_=>""});
        let sender=s(a,"sender15").trim();
        if !sender.is_empty(){
            ensure!(sender.len()<=1024,"Absender zu lang");
            let hex=sender.as_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>();
            filter.push_str(&format!(" AND instr(sioni_search_fold(m.sender),sioni_search_fold(CAST(X'{hex}' AS TEXT)))>0"));
        }
        (flat,order)=match s(a,"sort15"){
            "size"=>("a.size DESC,a.id DESC","size DESC,id DESC"),
            "name"=>("a.filename COLLATE NOCASE,a.id","filename COLLATE NOCASE,id"),
            "from"=>("m.sender COLLATE NOCASE,a.id","sender COLLATE NOCASE,id"),
            "old"=>("m.date,a.id","date,id"),
            _=>(flat,order)
        };
    }
    let archive=archive_clause(db,a)?;
    let scope=format!("{VISIBLE}{filter}{archive} AND m.id<>{exclude} AND a.is_attachment=1 AND (?1=0 OR m.account_id=?1)");
    let offset=n(a,"offset").max(0);
    if words.is_empty() {
        if !metadata {return Ok(vec![]);}
        // Resolve the common first page from the newest local messages. A sparse
        // mailbox falls through to the attachment-driven query. Include ties at
        // the cut-off so the existing secondary sort on attachment id is exact.
        if desk && query.is_empty() && filter.is_empty() && archive.is_empty() && offset==0 && n(a,"account")==0 && flat=="m.date DESC,a.id DESC" {
            let recent="messages m INDEXED BY recent_files16 CROSS JOIN attachments a INDEXED BY message_attachment_lookup ON a.message_id=m.id JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts ac ON ac.id=m.account_id";
            let mut first=rows(db,&format!("SELECT {cols} FROM {recent} WHERE {scope} AND m.date >= (SELECT date FROM messages INDEXED BY recent_files16 WHERE body_state='full' ORDER BY date DESC LIMIT 1 OFFSET 1499) ORDER BY {flat} LIMIT ?2"),params![0,limit])?;
            if first.len() as i64==limit {paths(&mut first);return Ok(first);}
        }
        let mut batch=rows(db,&format!("SELECT {cols} FROM {join} WHERE {scope} AND (?2='' OR instr(sioni_search_fold(a.filename||' '||m.subject||' '||m.sender),sioni_search_fold(?2))>0)
            ORDER BY {flat} LIMIT ?3 OFFSET ?4"),params![n(a,"account"),query,limit,offset])?;
        paths(&mut batch);
        return Ok(batch);
    }
    let mut sql=format!("WITH hits AS MATERIALIZED (SELECT p.id AS hit_id,p.attachment,p.page
        FROM pdf_text_fts JOIN pdf_search_pages p ON p.id=pdf_text_fts.rowid WHERE pdf_text_fts MATCH ?2)
        SELECT {cols},h.page AS page,h.hit_id FROM {join} JOIN hits h ON h.attachment=a.id WHERE {scope}");
    if metadata {
        sql.push_str(&format!(" UNION ALL SELECT {cols},NULL AS page,NULL AS hit_id FROM {join} WHERE {scope}
            AND instr(sioni_search_fold(a.filename||' '||m.subject||' '||m.sender),sioni_search_fold(?5))>0
            AND NOT EXISTS(SELECT 1 FROM hits h WHERE h.attachment=a.id)"));
    }
    if desk {sql=format!("SELECT * FROM ({sql}) AS results15");}
    sql.push_str(&format!(" ORDER BY {order},page LIMIT ?3 OFFSET ?4"));
    let pattern=words.join(" AND ");
    let mut batch=if metadata {rows(db,&sql,params![n(a,"account"),pattern,limit,offset,query])?}
        else {rows(db,&sql,params![n(a,"account"),pattern,limit,offset])?};
    // Build excerpts for this page of results only, even for a very common term.
    let mut excerpt=db.prepare_cached("SELECT snippet(pdf_text_fts,0,char(1),char(2),' … ',18)
        FROM pdf_text_fts WHERE rowid=? AND pdf_text_fts MATCH ?")?;
    for row in &mut batch {
        if let Some(hit)=row.as_object_mut().and_then(|o|o.remove("hit_id")).and_then(|v|v.as_i64()) {
            row["excerpt"]=excerpt.query_row(params![hit,pattern],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default().into();
        }
    }
    paths(&mut batch);
    Ok(batch)
}

pub fn reuse(store:&Store,db:&Connection,args:&Value) -> Result<Value> {
    let id=n(args,"id");
    let mut file=crate::store::one(db,&format!("SELECT a.id,a.filename,a.size,a.message_id FROM attachments a
        JOIN messages m ON m.id=a.message_id JOIN folders f ON f.id=m.folder_id WHERE a.id=? AND a.is_attachment=1 AND {VISIBLE}"),[id])
        .context("Dieser Anhang ist nicht mehr verfügbar.")?;
    let (name,path)=crate::mime::attach_path(store,db,id)?;
    let data=crate::attachment_guard::read_file(&path)?;
    let verdict=crate::attachment_guard::for_action(db,n(&file,"message_id"),&name,&data)?;
    file["size"] = data.len().into();
    if verdict!=crate::attachment_guard::Verdict::Clear && args["reviewed"]!=true {
        file["review"]=verdict.label().into();
    }
    Ok(file)
}

#[cfg(test)]
mod folder_tests {
    use super::*;
    #[test]
    fn archive_selection_limits_hits_queue_and_location()->Result<()>{
        let dir=tempfile::tempdir()?;
        let db=Store::open(dir.path())?.db()?;
        db.execute_batch("INSERT INTO folders(id,name,kind) VALUES
            (101,'Archive','archive'),(102,'Archive/Work','custom'),(103,'Inbox','inbox');
            INSERT INTO messages(id,folder_id,subject,source_key,body_state) VALUES
            (1,101,'root','a','full'),(2,102,'sub','b','full'),(3,103,'inbox','c','full'),
            (4,102,'incomplete','d','headers');
            INSERT INTO attachments(id,message_id,filename,content_type,size,path,is_attachment)
            SELECT id,id,'Report.pdf','application/pdf',11,'attachments/'||id,1 FROM messages WHERE id<4;
            INSERT INTO pdf_search_pages(attachment,page,body) VALUES(1,1,'Sommer'),(2,3,'Sommer'),(3,1,'Sommer');
            DELETE FROM pdf_search_queue WHERE attachment<>1;")?;
        let mut filter=json!({"query":"Sommer","archive_folders":[102]});
        let options=archive_folders(&db)?;
        let ids=options.as_array().unwrap().iter().map(|r|n(r,"id")).collect::<Vec<_>>();
        assert!(ids.contains(&101) && ids.contains(&102) && !ids.contains(&103));
        let hits=find(&db,&filter,false,10)?;
        assert_eq!(hits.len(),1);
        assert_eq!(hits[0]["folder_path"],"Archive/Work");
        assert_eq!(hits[0]["page"],3);
        assert!(!pending(&db,&filter)?);
        assert_eq!(incomplete(&db,&filter)?,1);
        filter["archive_folders"]=json!([101,102]);
        assert!(pending(&db,&filter)?);
        assert_eq!(find(&db,&filter,false,10)?.len(),2);
        for bad in [json!([]),json!([103]),json!([101,999]),json!(["101"])]{
            filter["archive_folders"]=bad;
            assert!(find(&db,&filter,false,10).is_err());
        }
        Ok(())
    }
}
