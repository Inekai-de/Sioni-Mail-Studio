//! Prepare a batch locally. Only the final transaction can make any letter
//! visible to the outbox worker. This command never contacts an SMTP server.
use crate::{
    compose, mime,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use uuid::Uuid;

fn check(store: &Store, cancel: &AtomicBool) -> Result<()> {
    ensure!(!store.access.status().locked, "Die App ist gesperrt.");
    ensure!(!cancel.load(Ordering::Relaxed), "Serienmail abgebrochen.");
    Ok(())
}

pub(crate) fn run(
    store: &Store, cmd: &str, a: &Value, c: &AtomicBool, progress: &dyn Fn(Value),
) -> Result<Value> {
    run_batch(store,cmd,a,c,progress,None)
}

pub(crate) fn run_batch(
    store: &Store, cmd: &str, a: &Value, c: &AtomicBool, progress: &dyn Fn(Value), poll: Option<&Value>,
) -> Result<Value> {
    check(store, c)?;
    if cmd == "mailMergeRecipients" {
        return Ok(Value::Array(compose::recipients(s(a,"to"))
            .context("Bitte prüfe die Adressen im Feld „An“.")?
            .into_iter().map(|m|json!({"email":m.email.to_string(),"name":m.name})).collect()));
    }
    if s(a,"action")=="preview25"{
        let folder=std::path::Path::new(s(a,"directory24")).canonicalize()?;
        ensure!(folder.is_dir(),"Ordner prüfen.");
        let letters=a["letters"].as_array().filter(|v|!v.is_empty()&&v.len()<=10000).context("Auswahl prüfen")?;
        let mut counts=std::collections::HashMap::new();
        for row in letters{*counts.entry(s(row,"file24").to_lowercase()).or_insert(0usize)+=1;}
        let mut result=vec![];
        for row in letters{
            check(store,c)?;
            let name=s(row,"file24");
            let info=(||->Result<u64>{
                ensure!(!name.is_empty() && name==mime::clean_name(name) && !name.contains(['/',':',char::from(92)]),"Ungültiger Dateiname");
                ensure!(counts[&name.to_lowercase()]==1,"Doppelte Zuordnung");
                let path=folder.join(name);
                let meta=path.symlink_metadata().context("Datei fehlt")?;
                ensure!(meta.is_file() && path.canonicalize()?.parent()==Some(&folder),"Keine reguläre Datei im Ordner");
                Ok(meta.len())
            })();
            result.push(match info{Ok(bytes)=>json!({"bytes":bytes}),Err(e)=>json!({"error":e.to_string()})});
        }
        return Ok(result.into())
    }
    let queue = match s(a,"action") {
        "draft" => false,
        "queue" if a["confirmed"] == true => true,
        _ => anyhow::bail!("Bitte den Einzelversand bestätigen."),
    };
    let mut form = a["template"].clone();
    ensure!(form.is_object() && form["calendar"].is_null() &&
        !crate::reply_contacts::is_reply(&form) && s(&form,"in_reply_to").is_empty() &&
        s(&form,"references").is_empty() && s(&form,"cc").is_empty() && s(&form,"bcc").is_empty(),
        "Für Serienmails bitte eine neue Nachricht ohne Cc und Bcc verwenden.");
    let db = store.db()?;
    let account = n(&form,"account_id");
    let sender = store::account(&db, account)?;
    let delegation=crate::shared_send::route(&db,&sender,&form,!queue)?;
    ensure!(store::on(&sender["enabled"]), "Dieses Absenderkonto ist deaktiviert.");
    form["draft_id"] = json!(0);
    let letters = a["letters"].as_array().filter(|v|!v.is_empty())
        .context("Bitte einen Empfänger angeben.")?;
    let mut individual=Vec::new();
    if let Some(root)=a.get("directory24").and_then(Value::as_str).filter(|v|!v.is_empty()){
        ensure!(!queue,"Individuelle Anlagen zuerst als Entwürfe speichern.");
        let folder=std::path::Path::new(root).canonicalize()?;
        ensure!(folder.is_dir(),"Ordner prüfen.");
        let mut names=HashSet::new();
        for letter in letters{
            let name=s(letter,"file24");
            ensure!(!name.is_empty() && name==mime::clean_name(name) && !name.contains(['/',':',char::from(92)]) && names.insert(name.to_lowercase()),"Dateiname fehlt, ist doppelt oder unzulässig.");
            let raw=folder.join(name);
            ensure!(raw.symlink_metadata()?.file_type().is_file(),"Bitte eine reguläre Datei wählen.");
            let path=raw.canonicalize()?;
            ensure!(path.parent()==Some(&folder) && path.file_name()==Some(std::ffi::OsStr::new(name)),"Dateizuordnung prüfen.");
            individual.push(json!({"path":path,"filename":name}));
        }
    }
    let base=form["files"].as_array().cloned().unwrap_or_default();
    let mut seen = HashSet::new();
    for letter in letters {
        let address = s(letter,"to");
        ensure!(store::valid_email(address) && seen.insert(address.to_lowercase()),
            "Die Empfängerliste enthält ungültige oder doppelte Adressen.");
    }
    let drafts = store::folder(&db,Some(account),"Entwürfe","drafts",None)?;
    let token = Uuid::parse_str(s(a,"token"))?;
    // One idempotency key per confirmation, including after an outbox item
    // has already been sent, moved or deleted. Never store addresses in it.
    let key = format!("mail_merge_{token}");
    ensure!(db.execute("INSERT OR IGNORE INTO settings(key,value) VALUES(?, 'true')",[&key])? == 1,
        "Diese Serie wurde bereits verarbeitet.");
    let mut staged = Vec::new();
    let mut release=Vec::new();
    let result = (|| -> Result<Value> {
        for (i,letter) in letters.iter().enumerate() {
            check(store,c)?;
            let address = s(letter,"to");
            for k in ["to","subject","text","html"] {form[k] = letter[k].clone();}
            if let Some(file)=individual.get(i){
                let mut files=base.clone();files.push(file.clone());form["files"]=Value::Array(files);
            }
            let (mail,_) = compose::build(store,&db,&form,&sender,!queue)?;
            let dest = mail.envelope().to();
            if queue {
                // A batch must never bypass a warning requiring a personal review.
                release.push(crate::mail_policy::validate(&db,&sender,&form,mail.envelope())?);
            }
            ensure!(dest.len()==1 && dest[0].to_string()==address, "Ungültige Empfängerliste.");
            let raw = crate::smime::outgoing(store,&db,&mail,&form,&sender,!queue)?;
            drop(mail);
            let source = format!("series:{token}:{i}");
            let id = mime::store_raw(store,&db,&raw,drafts,Some(account),None,Some(&source))?;
            staged.push((id,source));
            progress(json!({"done":i+1,"total":letters.len()}));
        }
        check(store,c)?;
        let tx = db.unchecked_transaction()?;
        let now=chrono::Utc::now().timestamp();
        let due = now + n(a,"delay").clamp(10,3600);
        if queue { crate::conversations::validate_send_watch(s(&form,"reply_due"),due)?; }
        let mut extra = json!({"shared_send":delegation,"shared_confirmed":queue&&delegation.is_object(),"classification":form["classification"],"policy_lists":form["policy_lists"],"reply_due":s(&form,"reply_due"),"is_reply":false,"bcc":"",
            "importance":s(&form,"importance"),"request_receipt":form["request_receipt"],
            "pgp":form["pgp"],"smime":form["smime"],"mail_format":form["mail_format"]});
        for (i,((id,source),letter)) in staged.iter().zip(letters).enumerate() {
            let address=s(letter,"to");
            ensure!(tx.execute("UPDATE messages SET recipient=?1,cc='',bcc='',unread=0,
                read_origin=?2, read_origin_at=unixepoch() WHERE id=?3 AND source_key=?4
                AND folder_id=?5 AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?3)",
                params![address,if queue {"queued"} else {"draft"},id,source,drafts])?==1,
                "Der Entwurf wurde bereits verändert.");
            if queue{extra["policy"]=release[i].clone();}
            store::set(&tx,&format!("draft_extra_{id}"),&extra)?;
            if queue {
                let due=crate::dispatch_rules::due(&tx,letter,now,due)?;
                crate::conversations::validate_send_watch(s(&form,"reply_due"),due)?;
                tx.execute("INSERT INTO scheduled_mail(message_id,token,due,envelope) VALUES(?,?,?,?)",
                    params![id,Uuid::new_v4().to_string(),due,json!([address]).to_string()])?;
            }
        }
        check(store,c)?;
        if let Some(spec) = poll {crate::mail_polls::record(&tx,spec)?;}
        tx.commit()?;
        Ok(json!({"count":staged.len(),"queued":queue}))
    })();
    if result.is_err() { rollback(store,&db,&staged,drafts,&key)?; }
    result
}

fn rollback(store:&Store,db:&Connection,staged:&[(i64,String)],folder:i64,key:&str)->Result<()> {
    let tx=db.unchecked_transaction()?;
    let mut files=vec![];
    for (id,source) in staged {
        files.extend(mime::file_references(&tx,*id)?);
        tx.execute("DELETE FROM messages WHERE id=?1 AND source_key=?2 AND folder_id=?3
          AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?1)",params![id,source,folder])?;
    }
    tx.execute("DELETE FROM settings WHERE key=?",[key])?;
    tx.commit()?;
    mime::remove_unreferenced(store,db,&files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn batch() -> Value {
        json!({"template":{"account_id":1,"mail_format":"html","importance":"high"},
            "token":Uuid::new_v4().to_string(),"action":"draft",
            "letters":[{"to":"anna@example.test","subject":"Für Anna","text":"Hallo Anna","html":"<b>Hallo Anna</b>"},
                       {"to":"tom@example.test","subject":"Für Tom","text":"Hallo Tom","html":"<b>Hallo Tom</b>"}]})
    }

    #[test]
    fn personal24()->Result<()> {
        let home=tempfile::tempdir()?;
        let store=Store::open(home.path())?;
        let mut db=store.db()?;
        db.execute("INSERT INTO accounts(email,enabled) VALUES('me@example.test',1)",[])?;
        let cancel=AtomicBool::new(false);
        let invoke=|data:&Value|run(&store,"mailMerge",data,&cancel,&|_|{});
        let mut a=batch();
        a["directory24"]=json!(home.path());
        for (i,k) in ["anna.txt","tom.txt"].iter().enumerate(){
            std::fs::write(home.path().join(k),k.as_bytes())?;
            a["letters"][i]["file24"]=json!(k);
        }
        let mut bad=a.clone();
        bad["action"]=json!("queue");bad["confirmed"]=json!(true);assert!(invoke(&bad).is_err());
        for file in ["anna.txt","../outside.txt","does-not-exist","a:foo",""]{
            bad=a.clone();bad["letters"][1]["file24"]=json!(file);
            assert!(invoke(&bad).is_err())
        }
        assert_eq!(invoke(&a)?["count"],2);
        for (who,file) in [("anna@example.test","anna.txt"),("tom@example.test","tom.txt")]{
            assert_eq!(db.query_row("SELECT filename FROM attachments a JOIN messages m ON m.id=a.message_id WHERE m.recipient LIKE '%'||?||'%'",[who],|r|r.get::<_,String>(0))?,file);
        }
        let tid=crate::studio16::run(&store,&mut db,&json!({"op":"template24","data":{"name":"Brief","subject":"X","body":"Y"},"files":[{"path":home.path().join("anna.txt")}]}))?;
        std::fs::remove_file(home.path().join("anna.txt"))?;
        let copies=crate::studio16::run(&store,&mut db,&json!({"op":"copies24","id":tid}))?;
        assert_eq!(copies[0]["filename"],"anna.txt");
        let mut c=batch();c["template"]["files"]=copies;assert_eq!(invoke(&c)?["count"],2);
        assert_eq!(db.query_row("SELECT count(*) FROM attachments WHERE filename='anna.txt'",[],|r|r.get::<_,i64>(0))?,3);
        Ok(())
    }
    #[test]
    fn individual_drafts_and_outbox_preserve_content_and_protect_addresses() -> Result<()> {
        let home = tempfile::tempdir()?;
        let store = Store::open(home.path())?;
        let db = store.db()?;
        db.execute("INSERT INTO accounts(email,enabled) VALUES('me@example.test',1)",[])?;
        let cancel = AtomicBool::new(false);
        let invoke = |data:&Value|run(&store,"mailMerge",data,&cancel,&|_|{});
        let mut a=batch();
        let file = home.path().join("info.txt");
        std::fs::write(&file,b"Info")?;
        a["template"]["files"]=json!([{"path":file}]);
        a["template"]["inline_images"]=json!([{"cid":"logo","name":"logo.gif",
          "data":"R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="}]);
        for letter in a["letters"].as_array_mut().unwrap() {
            letter["html"]=json!(format!("{}<img src=\"cid:logo\">",s(letter,"html")));
        }
        assert_eq!(invoke(&a)?["count"],2);
        assert!(invoke(&a).is_err());
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
        a["action"]=json!("queue");
        a["token"]=json!(Uuid::new_v4().to_string());
        assert!(invoke(&a).is_err());
        a["confirmed"]=json!(true);
        assert_eq!(invoke(&a)?["queued"],true);
        assert!(invoke(&a).is_err());
        let letters=store::rows(&db,"SELECT recipient,cc,bcc,subject,raw_path,body_text,body_html,
            envelope FROM messages m JOIN scheduled_mail q ON q.message_id=m.id ORDER BY m.id",[])?;
        assert_eq!(letters.len(),2);
        for (i,row) in letters.iter().enumerate() {
            let mine=&a["letters"][i];
            assert_eq!(row["subject"],mine["subject"]);
            assert_eq!(row["recipient"],mine["to"]);
            assert_eq!(row["cc"],"");
            assert_eq!(row["bcc"],"");
            assert!(s(row,"body_text").contains(s(mine,"text")));
            assert!(s(row,"body_html").contains(s(mine,"text")));
            assert_eq!(serde_json::from_str::<Value>(s(row,"envelope"))?,json!([mine["to"]]));
            let raw=std::fs::read_to_string(store.root.join(s(row,"raw_path")))?;
            assert!(!raw.contains(s(&a["letters"][1-i],"to")));
            assert!(raw.contains("info.txt") && raw.contains("logo.gif"));
        }
        Ok(())
    }

    #[test]
    fn invalid_or_cancelled_batch_never_reaches_outbox() -> Result<()> {
        let home = tempfile::tempdir()?;
        let store = Store::open(home.path())?;
        let db = store.db()?;
        db.execute("INSERT INTO accounts(email,enabled) VALUES('me@example.test',1)",[])?;
        let cancel = AtomicBool::new(false);
        let mut a=batch();
        a["action"]=json!("queue");
        a["confirmed"]=json!(true);
        for illegal in ["ANNA@example.test","a@example.test,b@example.test","tom@example.test\nCc: b@example.test"] {
            a["letters"][1]["to"]=json!(illegal);
            assert!(run(&store,"mailMerge",&a,&cancel,&|_|{}).is_err());
        }
        a["letters"][1]["to"]=json!("tom@example.test");
        a["template"]["bcc"]=json!("hidden@example.test");
        assert!(run(&store,"mailMerge",&a,&cancel,&|_|{}).is_err());
        a["template"]["bcc"]=json!("");
        assert!(run(&store,"mailMerge",&a,&cancel,&|_|cancel.store(true,Ordering::Relaxed)).is_err());
        assert!(cancel.load(Ordering::Relaxed));
        assert_eq!(db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,0);
        assert_eq!(db.query_row("SELECT count(*) FROM scheduled_mail",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }
}
