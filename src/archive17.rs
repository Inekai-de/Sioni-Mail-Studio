use super::*;
use std::{fs, io::Write, path::PathBuf};
pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch("CREATE TABLE IF NOT EXISTS batches17(entry INTEGER PRIMARY KEY REFERENCES ledger16(id) ON DELETE CASCADE,batch TEXT);
 CREATE INDEX IF NOT EXISTS b17 ON batches17(batch);
 CREATE TABLE IF NOT EXISTS vault17(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,folder INTEGER,rev INTEGER,digest TEXT,yr INTEGER,parts INTEGER,restored INTEGER);
 CREATE TABLE IF NOT EXISTS guard17(owner INTEGER PRIMARY KEY,dir TEXT);
 CREATE TABLE IF NOT EXISTS cats17(folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,allowed TEXT);
 CREATE TABLE IF NOT EXISTS index17(digest TEXT PRIMARY KEY,content TEXT NOT NULL);
 CREATE TABLE IF NOT EXISTS refs17(id INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE,digest TEXT,stamp TEXT);
 CREATE INDEX IF NOT EXISTS refs17hash ON refs17(digest);")?;
    Ok(())
}
fn owner(db: &Connection, f: i64) -> Result<(i64, String)> {
    Ok(db.query_row("SELECT COALESCE(f.account_id,0),lower(coalesce(a.email,'local')) FROM folders f LEFT JOIN accounts a ON a.id=f.account_id WHERE f.id=?",[f],|r|Ok((r.get(0)?,r.get(1)?)))?)
}
fn device() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| {
            fs::read_to_string("/proc/sys/kernel/hostname")
                .unwrap_or_default()
                .trim()
                .to_owned()
        })
}
pub(super) fn lease(db: &Connection, folder: i64, register: Option<&str>) -> Result<fs::File> {
    let (id, addr) = owner(db, folder)?;
    let dir = if let Some(d) = register {
        d.to_owned()
    } else {
        db.query_row("SELECT dir FROM guard17 WHERE owner=?", [id], |r| {
            r.get::<_, String>(0)
        })
        .context("Nur Vorschau. Gemeinsame Sperre fehlt.")?
    };
    let path = PathBuf::from(&dir);
    #[cfg(windows)]
    if id != 0 {
        use std::path::{Component, Prefix};
        ensure!(
            matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::UNC(_,_)|Prefix::VerbatimUNC(_,_))),
            "Für Postfächer muss der gemeinsame Ordner eine UNC-Freigabe sein."
        );
    }
    ensure!(
        path.is_absolute()
            && path.is_dir()
            && (!cfg!(windows) || id == 0 || dir.starts_with(r"\\")),
        "Gemeinsamen Netzwerkordner (UNC) wählen."
    );
    let file = path.join(format!("Sioni-{:x}.lock", Sha256::digest(addr.as_bytes())));
    let who = device();
    ensure!(!who.is_empty(), "Gerätename fehlt.");
    let mut fp = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(register.is_some())
        .open(file)?;
    fp.try_lock()
        .map_err(|_| anyhow::anyhow!("Nur Vorschau. Andere Archivierung läuft."))?;
    let mut prior = String::new();
    (&mut fp).take(512).read_to_string(&mut prior)?;
    ensure!(
        prior.eq_ignore_ascii_case(&who) || (prior.is_empty() && register.is_some()),
        "Nur Vorschau. Zuständig ist {prior}."
    );
    if prior.is_empty() {
        fp.write_all(who.as_bytes())?;
        fp.sync_all()?
    }
    if register.is_some() {
        db.execute(
            "INSERT OR REPLACE INTO guard17 VALUES(?,?)",
            params![id, dir],
        )?;
    }
    Ok(fp)
}
fn path(st: &Store, yr: i64, key: &str) -> Result<PathBuf> {
    ensure!(
        (1000..=9999).contains(&yr)
            && key.len() == 64
            && key.bytes().all(|x| x.is_ascii_hexdigit()),
        "Archivkennung ungültig"
    );
    let d = st.root.join("Jahresarchiv").join(yr.to_string());
    fs::create_dir_all(&d)?;
    ensure!(
        d.canonicalize()?.starts_with(st.root.canonicalize()?),
        "Archivordner ungültig"
    );
    Ok(d.join(format!("{key}.eml")))
}
fn checked(st: &Store, v: &Value) -> Result<Vec<u8>> {
    let key = s(v, "digest");
    let data = fs::read(path(st, n(v, "yr"), key)?)?;
    ensure!(
        crate::mime::digest(&data) == key,
        "Archiv beschädigt. Quelle bleibt erhalten."
    );
    mailparse::parse_mail(&data)?;
    Ok(data)
}
fn copy(st: &Store, db: &Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    let m=one(db,"SELECT id,folder_id,filing_revision,raw_path,CAST(substr(date,1,4) AS INTEGER) yr,(SELECT COUNT(*) FROM attachments WHERE message_id=m.id) parts FROM messages m WHERE id=? AND body_state='full'",[id])?;
    ensure!(
        n(&m, "folder_id") == n(a, "folder") && n(&m, "filing_revision") == n(a, "rev"),
        "Quelle geändert."
    );
    let raw = st.local_file(s(&m, "raw_path"), "raw")?;
    let data = fs::read(raw)?;
    let key = crate::mime::digest(&data);
    ensure!(
        s(&m, "raw_path") == format!("raw/{key}.eml"),
        "Original unvollständig."
    );
    let yr = n(&m, "yr");
    let dest = path(st, yr, &key)?;
    if !dest.exists() {
        let temp = dest.with_extension(uuid::Uuid::new_v4().to_string());
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .open(&temp)?;
        let result = (|| -> Result<()> {
            f.write_all(&data)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temp, &dest)?;
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result?;
    }
    ensure!(
        checked(st, &json!({"yr":yr,"digest":key}))? == data,
        "Prüfung fehlgeschlagen."
    );
    db.execute(
        "INSERT OR REPLACE INTO vault17 VALUES(?,?,?,?,?,?,NULL)",
        params![id, n(a, "folder"), n(a, "rev"), key, yr, n(&m, "parts")],
    )?;
    Ok(json!(data.len()))
}
pub(super) fn run(st: &Store, db: &mut Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    let f = n(a, "folder");
    match s(a,"op"){
 "manifest17"=>{
 let year=n(a,"year");let dir=path(st,year,&"0".repeat(64))?.parent().context("Archiv fehlt")?.to_owned();
 let entries=rows(db,"SELECT mid,digest FROM vault17 WHERE yr=? ORDER BY mid",[year])?;
 ensure!(!entries.is_empty(),"Keine registrierten Kopien.");
 let dest=dir.join("Sioni-Archiv.json");let tmp=dir.join(format!("{}.tmp",uuid::Uuid::new_v4()));
 {let mut fp=fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
 serde_json::to_writer(&mut fp,&json!({"year":year,"entries":entries}))?;fp.sync_all()?;}
 fs::rename(tmp,&dest)?;Ok(dest.to_string_lossy().to_string().into())
 }
 "migrate17"=>{
 let year=n(a,"year");let dir=path(st,year,&"0".repeat(64))?.parent().context("Archiv fehlt")?.to_owned();
 let file=dir.join("Sioni-Archiv.json");
 ensure!(file.symlink_metadata()?.is_file()&&file.metadata()?.len()<32000000,"Ungültiges Manifest.");
 let doc:Value=serde_json::from_slice(&fs::read(file)?)?;
 ensure!(n(&doc,"year")==year,"Anderes Archivjahr.");
 let items=doc["entries"].as_array().context("Manifest prüfen")?;
 let mut missing=0;let mut bad=0;let mut mismatch=0;let mut accepted=vec![];
 let tx=db.transaction()?;
 for v in items{
 let key=s(v,"digest");let file=path(st,year,key)?;
 if !file.exists(){missing+=1;continue}
 if !file.symlink_metadata()?.is_file()||checked(st,&json!({"yr":year,"digest":key})).is_err(){bad+=1;continue}
 let mid=n(v,"mid");
 let ok=tx.query_row("SELECT EXISTS(SELECT 1 FROM messages m WHERE m.id=?1 AND (m.raw_path=?2 OR EXISTS(SELECT 1 FROM vault17 v WHERE v.mid=m.id AND v.digest=?3 AND v.yr=?4)))",params![mid,format!("raw/{key}.eml"),key,year],|r|r.get::<_,bool>(0))?;
 if !ok{mismatch+=1;continue}
 accepted.push(mid);
 if a["confirmed"]==true{
 tx.execute("INSERT OR IGNORE INTO vault17 SELECT id,folder_id,filing_revision,?1,?2,(SELECT count(*) FROM attachments WHERE message_id=m.id),NULL FROM messages m WHERE m.id=?3",params![key,year,mid])?;
 }
 }
 let result=json!({"ok":accepted.len(),"missing":missing,"bad":bad,"mismatch":mismatch,"stamp":crate::mime::digest(&serde_json::to_vec(&doc)?)});
 if a["confirmed"]==true{ensure!(result==a["before"]&&missing+bad+mismatch==0&&!accepted.is_empty(),"Archiv erneut prüfen.");tx.commit()?}
 Ok(result)
 }
 "report17"=>{
 let year=n(a,"year");let dir=path(st,year,&"0".repeat(64))?.parent().context("Archiv fehlt")?.to_owned();
 let dest=dir.join(format!("Pruefung-{}.json",uuid::Uuid::new_v4()));
 let mut fp=fs::OpenOptions::new().create_new(true).write(true).open(&dest)?;
 serde_json::to_writer_pretty(&mut fp,&json!({"Jahr":year,"Prüfung":chrono::Local::now().to_rfc3339(),"Ergebnisse":a["items"]}))?;fp.sync_all()?;Ok(dest.to_string_lossy().to_string().into())}
 "probe17"=>{
 let (oid,addr)=owner(db,f)?;
 let dir=s(a,"dir");
 ensure!(cfg!(windows)&&dir.starts_with(r"\\")&&!dir.starts_with(r"\\?")&&!dir.starts_with(r"\\.")&&std::path::Path::new(dir).is_absolute(),"UNC-Freigabe wählen");
 let base=PathBuf::from(dir);
 let mut lock=fs::OpenOptions::new().read(true).write(true).open(base.join(format!("Sioni-{:x}.lock",Sha256::digest(addr.as_bytes()))))?;
 lock.try_lock()?;let mut current=String::new();(&mut lock).take(512).read_to_string(&mut current)?;
 let me=device();ensure!(!me.is_empty()&&!current.is_empty()&&!current.eq_ignore_ascii_case(&me),"Auf Zielgerät ausführen.");
 let dest=base.join(format!("Sioni-{:x}-{}.probe",Sha256::digest(addr.as_bytes()),uuid::Uuid::new_v4()));
 let code=dest.file_stem().unwrap().to_string_lossy().split('-').skip(2).collect::<Vec<_>>().join("-");
 let mut fp=fs::OpenOptions::new().create_new(true).write(true).open(&dest)?;
 write!(fp,"{}|{}",current,me)?;fp.sync_all()?;let _=oid;Ok(code.into())}
 "transfer17"=>{
 use std::io::{Seek,SeekFrom};
 let mut file=lease(db,f,None)?;
 let name=s(a,"name");
 ensure!(a["confirmed"]==true && !name.is_empty() && name.len()<=63 && name.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'),"Rechnername ungültig");
 if cfg!(windows){
 let (oid,addr)=owner(db,f)?;let dir:String=db.query_row("SELECT dir FROM guard17 WHERE owner=?",[oid],|r|r.get(0))?;
 let token=uuid::Uuid::parse_str(s(a,"code")).context("Prüfcode vom Zielgerät erforderlich.")?;
 let probe=PathBuf::from(dir).join(format!("Sioni-{:x}-{token}.probe",Sha256::digest(addr.as_bytes())));
 ensure!(probe.metadata()?.len()<512&&probe.metadata()?.modified()?.elapsed()?.as_secs()<900&&fs::read_to_string(&probe)?.eq_ignore_ascii_case(&format!("{}|{}",device(),name)),"Gerät oder Freigabe stimmt nicht überein oder Prüfung abgelaufen.");fs::remove_file(probe)?;
 }
 file.seek(SeekFrom::Start(0))?;file.write_all(name.as_bytes())?;file.set_len(name.len() as u64)?;file.sync_all()?;
 Ok(name.into())}
 "audit17"=>{
 let mut result=vec![];
 for v in rows(db,"SELECT * FROM vault17 WHERE mid>? AND yr=? ORDER BY mid LIMIT 8",params![id,n(a,"year")])?{
 let valid=checked(st,&v).and_then(|bytes|{mailparse::parse_mail(&bytes)?;Ok(())}).is_ok();
 let file=path(st,n(&v,"yr"),s(&v,"digest"))?;
 result.push(json!({"path":file.to_string_lossy(),"status":if valid{"OK"}else if file.exists(){"beschädigt oder unlesbar"}else{"fehlt"},"mid":v["mid"],"ok":valid,"folder":v["folder"],"rev":v["rev"]}));
 } Ok(result.into())}
 "repair17"=>{
 let v=one(db,"SELECT * FROM vault17 WHERE mid=?",[id])?;
 ensure!(a["confirmed"]==true && checked(st,&v).is_err(),"Keine Reparatur erforderlich");
 let dest=path(st,n(&v,"yr"),s(&v,"digest"))?;
 if dest.exists(){fs::rename(&dest,dest.with_extension(format!("{}.defekt",uuid::Uuid::new_v4())))?;}
 copy(st,db,&json!({"id":id,"folder":v["folder"],"rev":v["rev"]}))}
 "guard17"=>{let _f=lease(db,f,Some(s(a,"dir")))?;Ok(device().into())}
 "undo17"=>{
 let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
 let v=rows(&tx,"SELECT l.*,m.folder_id,m.filing_revision,f.id valid FROM batches17 b JOIN ledger16 l ON b.entry=l.id JOIN messages m ON m.id=l.mid LEFT JOIN folders f ON f.id=l.source AND f.account_id IS m.account_id AND f.trash_root IS NULL WHERE b.batch=? AND l.restored=0",[s(a,"batch")])?;
 ensure!(!v.is_empty()&&v.len()==n(a,"count") as usize&&v.iter().all(|x|x["folder_id"]==x["target"]&&x["filing_revision"]==x["revision"]&&!x["valid"].is_null()),"Konflikt. Lauf nicht zurückgenommen.");
 for x in &v{store::action(&tx,n(x,"mid"),"move",&x["source"])?;tx.execute("UPDATE ledger16 SET restored=1 WHERE id=?",[n(x,"id")])?;}
 tx.commit()?;Ok(json!(v.len()))}
 "copy17"=>copy(st,db,a),
 "vault17"=>Ok(rows(db,"SELECT v.*,m.subject FROM vault17 v JOIN messages m ON m.id=v.mid WHERE v.folder=? AND m.folder_id=v.folder AND m.filing_revision=v.rev AND mid>? ORDER BY mid LIMIT 50",params![f,id])?.into()),
 "restore17"|"clean17"=>{
 let v=one(db,"SELECT v.* FROM vault17 v JOIN messages m ON m.id=v.mid WHERE mid=? AND m.folder_id=v.folder AND m.filing_revision=v.rev AND m.raw_path='raw/'||v.digest||'.eml'",[id])?;
 let data=checked(st,&v)?;
 let restored=if s(a,"op")=="restore17"{
 let name=format!("Archivprüfung {}",n(&v,"yr"));
 let target=store::folder(db,None,&name,"custom",None)?;
 crate::mime::store_raw(st,db,&data,target,None,None,Some(&format!("restore17:{target}:{}",s(&v,"digest"))))?
 }else{n(&v,"restored")};
 let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
 let m=one(&tx,"SELECT m.raw_path,(SELECT count(*) FROM attachments WHERE message_id=m.id) parts FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND m.account_id IS NULL AND f.kind='custom' AND f.trash_root IS NULL",[restored])?;
 ensure!(m["parts"]==v["parts"]&&fs::read(st.local_file(s(&m,"raw_path"),"raw")?)?==data,"Rücksicherung nicht vollständig.");
 if s(a,"op")=="clean17"{
 ensure!(a["confirmed"]==true&&s(a,"digest")==s(&v,"digest")&&tx.query_row("SELECT EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id WHERE m.id=? AND m.folder_id=? AND m.filing_revision=? AND m.raw_path=? AND m.account_id IS NOT NULL AND m.starred=0 AND m.unread=0 AND m.category='' AND f.kind IN ('custom','inbox','sent') AND f.trash_root IS NULL AND NOT EXISTS(SELECT 1 FROM labels14 WHERE mid=m.id) AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=m.id) AND NOT EXISTS(SELECT 1 FROM mail_attention WHERE message_id=m.id AND (pinned=1 OR wake>unixepoch())) AND NOT EXISTS(SELECT 1 FROM mail_followups WHERE message_id=m.id AND done=0) AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id))",params![id,n(&v,"folder"),n(&v,"rev"),s(&m,"raw_path")],|r|r.get::<_,bool>(0))?,"Quelle geändert oder geschützt.");
 store::action(&tx,id,"trash",&Value::Null)?;
 }else{tx.execute("UPDATE vault17 SET restored=? WHERE mid=?",params![restored,id])?;}
 tx.commit()?;Ok(json!(restored))}
 _=>index(st,db,a)
 }
}
fn index(st: &Store, db: &mut Connection, a: &Value) -> Result<Value> {
    let id = n(a, "id");
    match s(a, "op") {
        "batch17" => {
            let ids = a["ids"].as_array().context("Auswahl fehlt")?;
            ensure!(ids.len() <= 200, "Maximal 200 Dateien");
            let mut out = json!({});
            let enabled = crate::attachment_guard::enabled(db)?;
            for v in rows(db,&format!("SELECT a.id,r.stamp,instr(i.content,?)>0 hit FROM attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON m.folder_id=f.id JOIN refs17 r ON r.id=a.id JOIN index17 i ON i.digest=r.digest WHERE a.id IN (SELECT value FROM json_each(?)) AND a.is_attachment=1 AND m.protected_parts=0 AND {}",crate::pdf_search::VISIBLE),params![s(a,"query"),a["ids"].to_string()])?{
              let id=n(&v,"id");
              if let Ok((_,path))=crate::mime::attach_path(st,db,id){
                if let Ok(md)=fs::metadata(&path){
                  if let Ok(t)=md.modified(){
                    if s(&v,"stamp")==format!("{}:{}:{:?}:{}",path.display(),md.len(),t,enabled){out[id.to_string()]=v["hit"].clone();}
                  }
                }
              }
            }
            Ok(out)
        }
        "clear17" => {
            db.execute_batch("DELETE FROM refs17; DELETE FROM index17;")?;
            Ok(true.into())
        }
        "stats17" => {
            db.execute("DELETE FROM index17 WHERE NOT EXISTS(SELECT 1 FROM refs17 WHERE refs17.digest=index17.digest)",[])?;
            one(db,"SELECT count(*) files,coalesce(sum(length(cast(content AS blob))),0) bytes,(SELECT count(*) FROM refs17) refs FROM index17",[])
        }
        "index17" | "put17" => {
            let (name, path) = crate::mime::attach_path(st, db, id)?;
            let m=one(db,&format!("SELECT m.id FROM attachments a JOIN messages m ON m.id=a.message_id JOIN folders f ON m.folder_id=f.id WHERE a.id=? AND a.is_attachment=1 AND m.protected_parts=0 AND {}",crate::pdf_search::VISIBLE),[id])?;
            ensure!(
                matches!(
                    name.rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .as_str(),
                    "docx" | "pptx" | "xlsx"
                ),
                "Nur Office-Dateien."
            );
            let md = fs::metadata(&path)?;
            ensure!(md.len() <= 16 * 1024 * 1024, "Zu groß");
            let stamp = format!(
                "{}:{}:{:?}:{}",
                path.display(),
                md.len(),
                md.modified()?,
                crate::attachment_guard::enabled(db)?
            );
            let q = s(a, "query");
            if s(a, "op") == "index17" {
                let cached=rows(db,"SELECT instr(content,?)>0 hit FROM index17 JOIN refs17 USING(digest) WHERE id=? AND stamp=?",params![q,id,stamp])?;
                if let Some(hit) = cached.first() {
                    return Ok(hit.clone());
                }
            }
            let data = crate::attachment_guard::read_file(&path)?;
            ensure!(
                crate::attachment_guard::for_action(db, n(&m, "id"), &name, &data)?
                    == crate::attachment_guard::Verdict::Clear,
                "Datei nicht freigegeben."
            );
            let digest = crate::mime::digest(&data);
            if s(a, "op") == "put17" {
                ensure!(
                    s(a, "digest") == digest && s(a, "content").len() <= 16 * 1024 * 1024,
                    "Geänderte oder zu große Datei."
                );
                db.execute(
                    "INSERT OR IGNORE INTO index17 VALUES(?,?)",
                    params![digest, s(a, "content")],
                )?;
            }
            if let Some(hit) = rows(
                db,
                "SELECT instr(content,?)>0 hit FROM index17 WHERE digest=?",
                params![q, digest],
            )?
            .first()
            {
                db.execute(
                    "INSERT OR REPLACE INTO refs17 VALUES(?,?,?)",
                    params![id, digest, stamp],
                )?;
                return Ok(hit.clone());
            }
            Ok(json!({"xml":xml(&data)?,"digest":digest}))
        }
        _ => bail!("Unbekannte Aktion"),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_lifecycle17() -> Result<()> {
        let d = tempfile::tempdir()?;
        let st = Store::open(d.path())?;
        let mut db = st.db()?;
        db.execute(
            "INSERT INTO accounts(id,email,name) VALUES(1,'user@example.test','Test')",
            [],
        )?;
        let f = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
        let raw=b"From: sender@example.test\r\nTo: user@example.test\r\nSubject: Archive test\r\nDate: Tue, 2 Jan 2018 12:00:00 +0000\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=z\r\n\r\n--z\r\nContent-Type: text/plain\r\n\r\nText\r\n--z\r\nContent-Type: text/plain\r\nContent-Disposition: attachment; filename=test.txt\r\n\r\n1234567\r\n--z--\r\n";
        let id = crate::mime::store_raw(&st, &db, raw, f, Some(1), None, None)?;
        db.execute(
            "UPDATE messages SET unread=0,date='2018-01-02',category='Rechnung' WHERE id=?",
            [id],
        )?;
        let mut a = json!({"folder":f,"days":30,"op":"plan","local":true,"id":id});
        assert_eq!(super::super::run(&st, &mut db, &a)?, json!([]));
        a["allowed"] = json!(["Rechnung"]);
        let list = super::super::run(&st, &mut db, &a)?;
        assert_eq!(list[0]["id"], id);
        a["rev"] = list[0]["filing_revision"].clone();
        copy(&st, &db, &a)?;
        assert_eq!(super::super::run(&st, &mut db, &a)?, json!([]));
        let key = crate::mime::digest(raw);
        let dest = path(&st, 2018, &key)?;
        run(&st,&mut db,&json!({"op":"manifest17","year":2018}))?;
        let mut transfer=json!({"op":"migrate17","year":2018});
        let before=run(&st,&mut db,&transfer)?;
        assert_eq!(before["ok"],1);
        db.execute("DELETE FROM vault17",[])?;
        transfer["before"]=before;transfer["confirmed"]=json!(true);
        run(&st,&mut db,&transfer)?;
        assert_eq!(db.query_row("SELECT count(*) FROM vault17",[],|r|r.get::<_,i64>(0))?,1);
        fs::write(&dest, b"corrupt")?;
        assert!(run(&st,&mut db,&transfer).is_err());
        a["op"] = "restore17".into();
        assert!(run(&st, &mut db, &a).is_err());
        let audit=json!({"op":"audit17","year":2018});
        assert_eq!(run(&st,&mut db,&audit)?[0]["ok"],false);
        run(&st,&mut db,&json!({"op":"repair17","id":id,"confirmed":true}))?;
        assert_eq!(run(&st,&mut db,&audit)?[0]["ok"],true);
        assert_eq!(fs::read(&dest)?,raw);
        let first = run(&st, &mut db, &a)?;
        assert_eq!(first, run(&st, &mut db, &a)?);
        a["op"] = "clean17".into();
        a["digest"] = key.into();
        a["confirmed"] = true.into();
        assert!(run(&st, &mut db, &a).is_err());
        db.execute("UPDATE messages SET category='' WHERE id=?", [id])?;
        a["confirmed"] = false.into();
        assert!(run(&st, &mut db, &a).is_err());
        a["confirmed"] = true.into();
        run(&st, &mut db, &a)?;
        assert!(run(&st, &mut db, &a).is_err());
        assert_eq!(fs::read(dest)?, raw);
        Ok(())
    }
    #[test]
    fn guard_and_undo17() -> Result<()> {
        let d = tempfile::tempdir()?;
        let st = Store::open(d.path())?;
        let mut db = st.db()?;
        let f = store::folder(&db, None, "Eingang", "inbox", None)?;
        let mut a = json!({"folder":f,"days":30,"op":"plan","mode":"year"});
        for i in 1..=4 {
            db.execute("INSERT INTO messages(folder_id,source_key,date,size,unread) VALUES(?,?,'2018-01-02',500,0)",params![f,i])?;
        }
        let plan = super::super::run(&st, &mut db, &a)?;
        assert_eq!(plan.as_array().unwrap().len(), 4);
        assert!(lease(&db, f, None).is_err());
        let fp = lease(&db, f, d.path().to_str())?;
        assert!(lease(&db, f, None).is_err());
        drop(fp);
        let second = lease(&db, f, None)?;
        drop(second);
        let lock = fs::read_dir(d.path())?
            .filter_map(Result::ok)
            .map(|x| x.path())
            .find(|x| x.extension().is_some_and(|v| v == "lock"))
            .unwrap();
        run(&st,&mut db,&json!({"op":"transfer17","folder":f,"name":"second-computer","confirmed":true}))?;
        assert_eq!(fs::read(&lock)?,b"second-computer");
        assert!(lease(&db, f, None).is_err());
        assert!(lease(&db, f, d.path().to_str()).is_err());
        a["plan"] = plan;
        a["op"] = "apply".into();
        super::super::run(&st, &mut db, &a)?;
        let b = one(&db, "SELECT batch FROM batches17 LIMIT 1", [])?;
        let mut undo = json!({"op":"undo17","batch":b["batch"],"count":3});
        assert!(run(&st, &mut db, &undo).is_err());
        undo["count"] = 4.into();
        assert_eq!(run(&st, &mut db, &undo)?, 4);
        assert!(run(&st, &mut db, &undo).is_err());
        Ok(())
    }
}
