//! Local archive collections. Protection belongs to the folder ID, not to the
//! spelling of its name. DB triggers also cover non-UI writes such as filing
//! rules, cleanup and repeated imports. Read markers, personal annotations,
//! local search indexes and the security scanner remain usable.
use crate::store::{n,s};
use anyhow::{ensure,Context,Result};
use rusqlite::{Connection,OptionalExtension,TransactionBehavior};
use serde_json::{json,Value};

const LOCKED: &str = "Dieses Archiv ist schreibgeschützt. Öffne die Ordneraktionen des Archivs, um den Schutz aufzuheben.";

pub fn schema(db:&Connection) -> Result<()> {
    db.execute_batch("
    CREATE TABLE IF NOT EXISTS archive_roots126(
       folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
       locked INTEGER NOT NULL DEFAULT 0 CHECK(locked IN (0,1)),
       imported INTEGER NOT NULL DEFAULT 1 CHECK(imported IN (0,1))
    );
    CREATE INDEX IF NOT EXISTS locked_archives126 ON archive_roots126(locked) WHERE locked=1;
    CREATE VIEW IF NOT EXISTS locked_archive_roots126 AS
        SELECT f.id,f.name FROM archive_roots126 a JOIN folders f ON a.folder=f.id
        WHERE a.locked=1 AND f.account_id IS NULL;
    CREATE VIEW IF NOT EXISTS protected_archive_folders126 AS
        SELECT c.id,r.id AS root FROM folders c JOIN locked_archive_roots126 r
        ON c.id=r.id OR instr(c.name,r.name||'/')=1 WHERE c.account_id IS NULL;
    CREATE VIEW IF NOT EXISTS searchable_archives126 AS
        SELECT c.id FROM folders r JOIN folders c ON c.account_id IS r.account_id AND
          (c.id=r.id OR instr(c.name,r.name||coalesce(nullif(r.delimiter,''),'/'))=1
           OR (r.remote_name IS NOT NULL AND r.remote_name<>'' AND
             instr(c.remote_name,r.remote_name||coalesce(nullif(r.delimiter,''),'/'))=1))
        WHERE r.kind='archive' OR r.imported_role='archive' OR r.id IN (SELECT folder FROM archive_roots126);
    ")?;
    // A previous profile has no explicit root marker. Recognize local archive
    // trees using the import provenance retained by the existing importers.
    if db.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('archive_roots126_migrated','true')",[])?==1 {
        db.execute_batch("INSERT OR IGNORE INTO archive_roots126(folder)
            SELECT root.id FROM folders root WHERE root.account_id IS NULL AND root.kind='custom'
              AND root.trash_root IS NULL AND instr(root.name,'/')=0 AND root.name IN
              (SELECT substr(c.name,1,instr(c.name||'/','/')-1) FROM folders c
               WHERE c.account_id IS NULL AND c.kind='custom' AND c.trash_root IS NULL AND
                (c.imported_role IS NOT NULL OR c.imported_inbox=1 OR EXISTS(
                  SELECT 1 FROM messages m WHERE m.folder_id=c.id AND
                    (m.source_key GLOB 'archive:*' OR m.source_key GLOB 'import:*'))));")?;
    }
    let old_mail="EXISTS(SELECT 1 FROM protected_archive_folders126 WHERE id=OLD.folder_id)";
    let new_mail="EXISTS(SELECT 1 FROM protected_archive_folders126 WHERE id=NEW.folder_id)";
    let old_folder="EXISTS(SELECT 1 FROM protected_archive_folders126 WHERE id=OLD.id)";
    let new_folder="NEW.account_id IS NULL AND EXISTS(SELECT 1 FROM locked_archive_roots126 WHERE NEW.name=name OR instr(NEW.name,name||'/')=1)";
    let old_file="EXISTS(SELECT 1 FROM messages m JOIN protected_archive_folders126 p ON p.id=m.folder_id WHERE m.id=OLD.message_id)";
    let new_file="EXISTS(SELECT 1 FROM messages m JOIN protected_archive_folders126 p ON p.id=m.folder_id WHERE m.id=NEW.message_id)";
    // If Windows quarantines the content-addressed file, all copies must stop
    // serving it. Only the removal of cached content by switch_file::block
    // may pass. The original, folder identity and user fields remain protected.
    let quarantine="NEW.body_state='blocked' AND NEW.raw_path='' AND NEW.body_html='' AND NEW.preview='' AND NEW.body_text=''
         AND (OLD.body_state='headers' OR EXISTS(SELECT 1 FROM blocked_mail_files WHERE digest=substr(OLD.raw_path,5,64)))";
    let quarantined_file="EXISTS(SELECT 1 FROM messages src JOIN blocked_mail_files b ON b.digest=substr(src.raw_path,5,64)
                                  WHERE src.id=OLD.message_id)";
    for (name,event,condition) in [
        ("insert_mail","INSERT ON messages",new_mail),
        ("delete_mail","DELETE ON messages",old_mail),
        ("edit_mail","UPDATE OF id,account_id,folder_id,message_id,subject,sender,sender_name,recipient,cc,bcc,date,source_key,size,protected_parts ON messages",
            &*format!("{old_mail} OR {new_mail}")),
        ("edit_content","UPDATE OF body_text,body_html,preview,raw_path ON messages",
            &*format!("({old_mail} OR {new_mail}) AND NOT ({quarantine})")),
        ("create_folder","INSERT ON folders",new_folder),
        ("delete_folder","DELETE ON folders",old_folder),
        ("edit_folder","UPDATE OF id,account_id,name,remote_name,kind,trash_root,imported_role,imported_inbox ON folders",
            &*format!("{old_folder} OR ({new_folder})")),
        ("create_file","INSERT ON attachments",new_file),
        ("remove_file","DELETE ON attachments",&*format!("{old_file} AND NOT {quarantined_file}")),
        ("edit_file","UPDATE OF id,message_id,filename,content_type,size,path,content_id ON attachments",
            &*format!("{old_file} OR {new_file}")),
    ] {
        db.execute_batch(&format!("CREATE TRIGGER IF NOT EXISTS archive126_{name} BEFORE {event}
            WHEN EXISTS(SELECT 1 FROM archive_roots126 WHERE locked=1) AND ({condition})
            BEGIN SELECT RAISE(ABORT,'{LOCKED}'); END;"))?;
    }
    Ok(())
}

pub fn ensure_writable(db:&Connection,id:i64)->Result<()> {
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM protected_archive_folders126 WHERE id=?)",[id],|r|r.get::<_,bool>(0))?,LOCKED);
    Ok(())
}
pub fn imported(db:&Connection,id:i64)->Result<()> {
    ensure_writable(db,id)?;
    db.execute("INSERT OR IGNORE INTO archive_roots126(folder)
       SELECT id FROM folders WHERE id=? AND account_id IS NULL AND kind='custom' AND trash_root IS NULL AND instr(name,'/')=0",[id])?;
    Ok(())
}

pub fn command(db:&mut Connection,a:&Value)->Result<Value>{
    let id=n(a,"id");
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let (name,locked):(String,Option<bool>)=tx.query_row("SELECT f.name,a.locked FROM folders f LEFT JOIN archive_roots126 a ON a.folder=f.id
        WHERE f.id=? AND f.account_id IS NULL AND f.kind='custom' AND f.trash_root IS NULL",
        [id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.context("Das lokale Archiv ist nicht mehr verfügbar.")?;
    ensure!(name==s(a,"name") && a["confirmed"]==true,"Bitte das Archiv erneut prüfen.");
    match s(a,"op") {
        "lock" => {
            ensure!(locked!=Some(true) && !name.contains('/'),"Bitte den obersten Archivordner auswählen.");
            tx.execute("INSERT INTO archive_roots126(folder,locked,imported) VALUES(?,1,0)
                ON CONFLICT(folder) DO UPDATE SET locked=1",[id])?;
        }
        "unlock" => {
            ensure!(locked==Some(true),"Bitte das Archiv erneut prüfen.");
            tx.execute("DELETE FROM archive_roots126 WHERE folder=? AND imported=0",[id])?;
            tx.execute("UPDATE archive_roots126 SET locked=0 WHERE folder=?",[id])?;
        }
        _=>anyhow::bail!("Unbekannte Archivaktion."),
    }
    tx.commit()?;
    Ok(json!({"locked":s(a,"op")=="lock"}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{folder, list, selection_ids, Store};
    use rusqlite::params;
    #[test]
    fn protected_local_import_survives_restart_and_rejects_cross_folder_edits()->Result<()> {
        let home=tempfile::tempdir()?;
        let mut db=Store::open(home.path())?.db()?;
        let root=folder(&db,None,"Archive 2025","custom",None)?;
        let sub=folder(&db,None,"Archive 2025/Nested","custom",None)?;
        let other=folder(&db,None,"Archive 2025 bonus","custom",None)?;
        for (f,key) in [(sub,"archive:old:example"),(other,"unrelated")] {
            db.execute("INSERT INTO messages(folder_id,source_key,subject) VALUES(?,?,'Receipt')",params![f,key])?;
        }
        let id:i64=db.query_row("SELECT id FROM messages WHERE folder_id=?",[sub],|r|r.get(0))?;
        db.execute("INSERT INTO attachments(message_id,filename,content_type,size,path) VALUES(?,'a.txt','text/plain',1,'attachments/a.txt')",[id])?;
        let original=format!("raw/{}.eml","b".repeat(64));
        db.execute("UPDATE messages SET raw_path=?,body_state='full',body_text='Original' WHERE id=?",params![original,id])?;
        db.execute("DELETE FROM settings WHERE key='archive_roots126_migrated'",[])?;
        schema(&db)?;
        let query=json!({"search_active":true,"archive_scope":"only","kind":"all"});
        assert_eq!(selection_ids(&db,&query)?,[id]);
        let mut options=json!({"id":root,"op":"lock","name":"Archive 2025","confirmed":true});
        command(&mut db,&options)?;
        drop(db);
        let mut db=Store::open(home.path())?.db()?;
        assert!(db.execute("UPDATE folders SET name='New root' WHERE id=?",[root]).is_err());
        assert!(db.execute("UPDATE messages SET subject='New subject' WHERE subject='Receipt'",[]).is_err());
        assert!(db.execute("DELETE FROM attachments WHERE message_id=?",[id]).is_err());
        assert!(db.execute("UPDATE attachments SET path='different' WHERE message_id=?",[id]).is_err());
        assert!(db.execute("UPDATE folders SET name='Archive 2025/In' WHERE id=?",[other]).is_err());
        assert!(db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![other,id]).is_err());
        assert!(db.execute("DELETE FROM folders WHERE id=?",[sub]).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM messages WHERE subject='Receipt'",[],|r|r.get::<_,i64>(0))?,2);
        assert_eq!(db.execute("UPDATE messages SET unread=0 WHERE id=?",[id])?,1);
        assert_eq!(db.execute("UPDATE messages SET subject='Separate' WHERE folder_id=?",[other])?,1);
        assert!(db.execute("UPDATE messages SET body_text='Changed' WHERE id=?",[id]).is_err());
        crate::switch_file::block(&db,id,&original,"Kein Dateizugriff")?;
        assert_eq!(db.query_row("SELECT body_state FROM messages WHERE id=?",[id],|r|r.get::<_,String>(0))?,"blocked");
        options["op"]="unlock".into();
        options["confirmed"]=false.into();
        assert!(command(&mut db,&options).is_err());
        options["confirmed"]=true.into();
        command(&mut db,&options)?;
        assert_eq!(db.execute("UPDATE messages SET subject='Unlocked' WHERE id=?",[id])?,1);
        assert_eq!(selection_ids(&db,&query)?,[id]);
        Ok(())
    }

    #[test]
    fn archive_grouping_filters_first_and_keeps_stable_pages_for_all_scopes()->Result<()> {
        let home=tempfile::tempdir()?;
        let db=Store::open(home.path())?.db()?;
        db.execute("INSERT INTO accounts(id,email) VALUES(11,'one@example.test'),(12,'two@example.test')",[])?;
        let inbox=folder(&db,Some(11),"Inbox","inbox",None)?;
        let archive=folder(&db,Some(11),"Archiv","archive",Some("Archive"))?;
        db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[archive])?;
        let child=folder(&db,Some(11),"Einkauf","custom",Some("Archive.Einkauf"))?;
        let separate=folder(&db,Some(12),"Einkauf","custom",Some("Archive.Einkauf"))?;
        let raw=format!("raw/{}.eml","f".repeat(64));
        for (i,(owner,f,file,state)) in [(11,inbox,raw.as_str(),"full"),(11,child,&raw,"full"),
            (12,separate,&raw,"full"),(11,inbox,"","headers"),(11,inbox,"","headers"),(11,archive,"","full")].iter().enumerate(){
            db.execute("INSERT INTO messages(id,account_id,folder_id,subject,message_id,raw_path,body_state,source_key)
               VALUES(?,?,?,'Duplicate','<same@example.test>',?,?,?)",params![i as i64+1,owner,f,file,state,i.to_string()])?;
        }
        let mut q=json!({"kind":"all","query":"Duplicate","archive_group":true,"search_active":true,"threads":true});
        let all=list(&db,&q)?;
        assert_eq!(all.len(),4);
        assert_eq!(all.iter().filter(|v|v["archive_copies"]==3).count(),1);
        let mut pages=Vec::new();
        for offset in 0..4 {
            q["limit"]=1.into();
            q["offset"]=offset.into();
            pages.extend(list(&db,&q)?);
        }
        assert_eq!(pages,all);
        q["limit"]=100.into();
        q["offset"]=0.into();
        q["archive_scope"]="only".into();
        let mut ids=selection_ids(&db,&q)?;
        ids.sort();
        assert_eq!(ids,[2,6]);
        q["archive_scope"]="exclude".into();
        assert_eq!(list(&db,&q)?.len(),3);
        q["account"]=12.into();
        assert_eq!(selection_ids(&db,&q)?,[3]);
        assert_eq!(db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,6);
        Ok(())
    }
}
