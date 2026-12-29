use crate::store::{s,n,rows,one,setting};
use anyhow::{Result,ensure,bail};
use rusqlite::{Connection,params};
use serde_json::{Value,json};
use base64::{Engine,engine::general_purpose::STANDARD};

pub fn run(db:&mut Connection,a:&Value)->Result<Value>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS notes15(id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL DEFAULT '', book TEXT DEFAULT '', tags TEXT DEFAULT '', body TEXT DEFAULT '', plain TEXT DEFAULT '', hue INTEGER DEFAULT 0,pin INTEGER DEFAULT 0,star INTEGER DEFAULT 0,trash INTEGER DEFAULT 0, changed INTEGER DEFAULT(unixepoch()), rev INTEGER DEFAULT 0);
    CREATE TABLE IF NOT EXISTS note_files15(id INTEGER PRIMARY KEY,note INTEGER REFERENCES notes15(id) ON DELETE CASCADE,name TEXT,bytes BLOB);
    CREATE INDEX IF NOT EXISTS note_files15_owner ON note_files15(note);
    CREATE TABLE IF NOT EXISTS file_stars15(id INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE);")?;
    let id=n(a,"id");
    match s(a,"op"){
        "phone"=>{
            let phone=s(a,"number");
            ensure!((3..=32).contains(&phone.len()) && phone.trim_start_matches('+').bytes().all(|c|c.is_ascii_digit()) && phone.matches('+').count()<=1,"Ungültige Telefonnummer.");
            #[cfg(windows)] {
                use windows_sys::Win32::UI::Shell::ShellExecuteW;
                let wide=format!("tel:{phone}").encode_utf16().chain([0]).collect::<Vec<_>>();
                let p=std::ptr::null();
                ensure!((unsafe{ShellExecuteW(std::ptr::null_mut(),p,wide.as_ptr(),p,p,1)} as isize)>32,"Keine Telefonanwendung eingerichtet.");
            }
            Ok(Value::Null)
        }
        "list"=>{
            let old=setting(db,"notes",json!(""))?;
            if let Some(text)=old.as_str().filter(|v|!v.is_empty()){
                db.execute("INSERT OR IGNORE INTO notes15(id,title,plain) VALUES(-1,'Bisherige Notizen',?)",[text])?;
            }
            Ok(rows(db,"SELECT id,title,book,tags,hue,pin,star,trash,changed,substr(plain,1,125) AS sample FROM notes15 WHERE ?1='' OR instr(sioni_search_fold(title||' '||book||' '||tags||' '||plain),sioni_search_fold(?1))>0 ORDER BY pin DESC,changed DESC,id DESC",[s(a,"query")])?.into())
        }
        "create"=>{db.execute("INSERT INTO notes15(title,book,tags,hue) VALUES('Neue Notiz',?,?,?)",params![s(a,"book"),s(a,"tags"),n(a,"hue")])?;Ok(db.last_insert_rowid().into())}
        "read"=>{
            let mut item=one(db,"SELECT * FROM notes15 WHERE id=?",[id])?;
            item["files"]=rows(db,"SELECT id,name,length(bytes) AS size FROM note_files15 WHERE note=? ORDER BY id",[id])?.into();
            Ok(item)
        }
        "write"=>{
            ensure!(s(a,"body").len()<=8_388_608 && s(a,"title").len()<=1024,"Notiz zu groß. Bitte kürzen.");
            let rev=n(a,"rev");
            ensure!(db.execute("UPDATE notes15 SET title=?,book=?,tags=?,body=?,plain=?,hue=?,pin=?,star=?,trash=?,changed=unixepoch(),rev=rev+1 WHERE id=? AND rev=?",
                params![s(a,"title"),s(a,"book"),s(a,"tags"),s(a,"body"),s(a,"plain"),n(a,"hue"),n(a,"pin"),n(a,"star"),n(a,"trash"),id,rev])?==1,"Notiz wurde zwischenzeitlich geändert. Bitte Inhalt sichern und erneut öffnen.");
            Ok((rev+1).into())
        }
        "file"=>{
            let name=s(a,"name");
            ensure!(!name.is_empty()&&!name.contains(['/', '\\', '\0']) && s(a,"data").len()<=14_000_000,"Ungültige Datei oder größer als 10 MB.");
            let bytes=STANDARD.decode(s(a,"data"))?;
            ensure!(bytes.len()<=10*1024*1024,"Datei zu groß.");
            db.execute("INSERT INTO note_files15(note,name,bytes) VALUES(?,?,?)",params![id,name,bytes])?;
            Ok(db.last_insert_rowid().into())
        }
        "detach"=>{db.execute("DELETE FROM note_files15 WHERE note=? AND id=?",params![id,n(a,"file")])?;Ok(Value::Null)}
        "export"=>{
            let (name,b):(String,Vec<u8>)=db.query_row("SELECT name,bytes FROM note_files15 WHERE note=? AND id=?",params![id,n(a,"file")],|r|Ok((r.get(0)?,r.get(1)?)))?;
            crate::security_providers::save_attachment(std::path::Path::new(s(a,"path")),&name,b.as_slice())?;
            Ok(Value::Null)
        }
        "starFile"=>{
            db.execute(if a["on"]==true {"INSERT OR IGNORE INTO file_stars15 VALUES(?)"}else{"DELETE FROM file_stars15 WHERE id=?"},[id])?;
            Ok(Value::Null)
        }
        "stats"=>crate::pdf_search::stats15(db),
        _=>bail!("Unbekannte Aktion")
    }
}
