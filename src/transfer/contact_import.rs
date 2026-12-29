use super::{check, csv_contacts, decode, import_cards, Progress};
use crate::store::Store;
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs, io::{BufRead, BufReader}, path::{Path, PathBuf}, sync::atomic::AtomicBool};

fn read_file(db:&Connection,path:&Path)->Result<usize> {
    ensure!(path.is_file() && path.metadata()?.len()<=100*1024*1024,"Die Kontaktdatei fehlt oder ist größer als 100 MiB.");
    match path.extension().and_then(|e|e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "csv"=>csv_contacts(db,path),
        "vcf"|"vcard"=>{
            let body=decode(&fs::read(path)?);
            ensure!(body.lines().any(|l|l.trim_end()=="BEGIN:VCARD") && !body.lines().any(|l|matches!(l.trim_end(),"BEGIN:VEVENT"|"BEGIN:VTODO")),"Diese Datei enthält kein reines vCard-Adressbuch.");
            import_cards(db,&body)
        }
        _=>anyhow::bail!("Bitte eine vCard- oder CSV-Datei wählen.")
    }
}
pub fn import(store:&Store,args:&Value,c:&AtomicBool,show:Progress)->Result<Value>{
    let temp=tempfile::tempdir()?;
    let mut issues=Vec::new();
    let mut issue_count=0;
    let mut paths:Vec<PathBuf>=Vec::new();
    if let Some(folders)=args.get("folders"){
        crate::outlook::extract_contacts(folders,temp.path(),c,show)?;
        for entry in fs::read_dir(temp.path())? {
            let path=entry?.path();
            if path.extension().is_some_and(|e|e=="vcf"){paths.push(path);}
        }
        let log=temp.path().join(".sioni-issues.jsonl");
        if log.exists(){
            for line in BufReader::new(fs::File::open(log)?).lines(){
                let line=line?;issue_count+=1;
                if issues.len()<25{issues.push(serde_json::from_str::<String>(&line)?);}
            }
        }
    } else {
        let files=args["paths"].as_array().context("Bitte Kontaktdateien auswählen.")?;
        ensure!(!files.is_empty(),"Bitte mindestens eine Kontaktdatei wählen.");
        for f in files {paths.push(f.as_str().context("Ungültiger Dateipfad.")?.into());}
    }
    paths.sort();paths.dedup();
    let mut db=store.db()?;
    let mut tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let count=|db:&Connection|db.query_row("SELECT COUNT(*) FROM contacts",[],|r|r.get::<_,usize>(0));
    let photos=|db:&Connection|db.query_row("SELECT COUNT(*) FROM contacts WHERE photo_key<>''",[],|r|r.get::<_,usize>(0));
    let before=count(&tx)?;let previous_photos=photos(&tx)?;
    let mut processed=0;
    for (i,path) in paths.iter().enumerate(){
        check(c)?;
        if i%20==0{show(json!({"label":"Kontakte einlesen","current":i,"total":paths.len()}));}
        let save=tx.savepoint()?;
        match read_file(&save,path) {
            Ok(n)=>{save.commit()?;processed+=n;}
            Err(e)=>{drop(save);issue_count+=1;if issues.len()<25{issues.push(format!("{} · {e}",path.file_name().unwrap_or_default().to_string_lossy()));}}
        }
    }
    check(c)?;
    let added=count(&tx)?-before;
    let added_photos=photos(&tx)?.saturating_sub(previous_photos);
    tx.commit()?;
    Ok(json!({"count":added,"photos":added_photos,"duplicates":processed.saturating_sub(added),"issueCount":issue_count,"issues":issues}))
}
