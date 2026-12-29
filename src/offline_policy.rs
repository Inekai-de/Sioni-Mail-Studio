//! Download scopes share the regular fetcher. A connection-local target table
//! freezes the exact message and remote identities before the first wire read.
use super::*;
use anyhow::Context;
use rusqlite::{params_from_iter, OptionalExtension};
use sha2::{Digest,Sha256};

pub fn configured(db:&Connection,owner:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM offline_policies WHERE account=?)",[owner],|r|r.get(0))?)
}

fn active(db:&Connection,owner:i64,folder:i64)->Result<()> {
    enabled(db,owner)?;
    verify(db,owner,folder)
}

pub fn save_policy(db:&Connection,a:&Value)->Result<Value>{
    let owner=n(a,"id");
    ensure!(a.get("folder").is_some(),"Ungültiger Ordner.");
    let folder=selection(a)?;
    let tx=db.unchecked_transaction()?;
    active(&tx,owner,folder)?;
    tx.execute("DELETE FROM offline_policies WHERE account=? AND coalesce(folder,0)=?",params![owner,folder])?;
    if a.get("days")!=Some(&Value::Null){
        let days=a["days"].as_i64().filter(|v|matches!(*v,-1|0|30|90|365)).context("Ungültiger Zeitraum.")?;
        let children=a["children"].as_bool().context("Ungültiger Ordner.")?;
        tx.execute("INSERT INTO offline_policies(account,folder,days,children) VALUES(?,nullif(?,0),?,?)",
            params![owner,folder,days,folder!=0 && children])?;
    }
    tx.commit()?;
    inspect(db,a)
}

// Remote folders use the server's own separator. Local path segments are
// separated by '/'. Neither wildcards nor matching names in another mailbox
// can extend an offline selection.
const EFFECTIVE:&str="WITH applicable AS (
    SELECT f.id AS folder,p.days,p.folder AS origin,
        row_number() OVER (PARTITION BY f.id ORDER BY p.folder=f.id DESC,
            length(coalesce(nullif(parent.remote_name,''),parent.name)) DESC) AS priority
    FROM folders f LEFT JOIN (
        offline_policies p LEFT JOIN folders parent ON parent.id=p.folder AND parent.account_id=p.account
    ) ON p.account=f.account_id AND (p.folder IS NULL OR parent.id=f.id OR
      (p.children=1 AND parent.trash_root IS NULL AND parent.kind NOT IN ('trash','junk') AND
        ((coalesce(parent.remote_name,'')<>'' AND
           instr(f.remote_name,parent.remote_name||coalesce(nullif(parent.delimiter,''),'/'))=1)
        OR (coalesce(parent.remote_name,'')='' AND coalesce(f.remote_name,'')='' AND parent.name<>''
           AND instr(f.name,parent.name||'/')=1))))
    WHERE f.account_id=?1 AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')
    AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
    AND NOT EXISTS(SELECT 1 FROM folder_jobs j WHERE j.folder_id=f.id)
), effective AS MATERIALIZED (
    SELECT folder,coalesce(days,?2) AS days,coalesce(origin,0) AS origin FROM applicable WHERE priority=1
) ";
fn fallback(db:&Connection)->Result<i64>{
    Ok(if on(&store::setting(db,"offline_bodies",json!(false))?){0}else{-1})
}

pub fn inspect(db:&Connection,a:&Value)->Result<Value>{
    if a.get("search").is_some() {return search_targets(db,&a["search"]);}
    let owner=n(a,"id");
    let folder=selection(a)?;
    let mut status=status_for(db,owner,folder)?;
    let explicit=db.query_row("SELECT days,children FROM offline_policies WHERE account=? AND coalesce(folder,0)=?",
        params![owner,folder],|r|Ok((r.get::<_,i64>(0)?,r.get::<_,bool>(1)?))).optional()?;
    let default=fallback(db)?;
    let effective=if folder==0 {explicit.map_or(default,|x|x.0)} else {
        db.query_row(&format!("{EFFECTIVE} SELECT days FROM effective WHERE folder=?3"),params![owner,default,folder],
            |r|r.get::<_,i64>(0))?
    };
    status["policy"]=json!({"days":explicit.map(|r|r.0),"children":explicit.is_some_and(|r|r.1),"effective":effective});
    Ok(status)
}

fn reset(db:&Connection)->Result<()>{
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS offline_targets(
       message INTEGER PRIMARY KEY,account INTEGER,folder INTEGER,source INTEGER,
       uid TEXT,validity TEXT,uidl TEXT,size INTEGER);
       DELETE FROM temp.offline_targets;")?;
    Ok(())
}
const INSERT:&str="INSERT INTO temp.offline_targets
    SELECT m.id,m.account_id,m.folder_id,coalesce(m.remote_folder_id,m.folder_id),m.uid,m.uidvalidity,p.uidl,m.size
    FROM messages m JOIN folders f ON m.folder_id=f.id AND f.account_id=m.account_id
    JOIN accounts a ON a.id=m.account_id AND a.enabled=1
    LEFT JOIN pop_downloads p ON p.account=m.account_id AND p.message_id=m.id ";
const VALID:&str=" WHERE m.body_state='headers' AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')
    AND NOT EXISTS(SELECT 1 FROM folder_jobs j WHERE j.folder_id=f.id)
    AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
    AND CASE WHEN a.protocol='pop3' THEN coalesce(p.uidl,'')<>''
        ELSE coalesce(m.uid,'')<>'' AND coalesce(m.uidvalidity,'')<>''
          AND EXISTS(SELECT 1 FROM folders src WHERE src.id=coalesce(m.remote_folder_id,m.folder_id)
                     AND src.account_id=m.account_id) END";
pub(super) const TARGETS:&str=" AND EXISTS(SELECT 1 FROM temp.offline_targets t WHERE t.message=m.id
    AND t.account=m.account_id AND t.folder=m.folder_id AND t.source=coalesce(m.remote_folder_id,m.folder_id)
    AND t.uid IS m.uid AND t.validity IS m.uidvalidity AND t.uidl IS p.uidl AND t.size=m.size)";

fn initial(db:&Connection,owner:i64)->Result<Value>{
    Ok(db.query_row("SELECT count(*),coalesce(max(message),0) FROM temp.offline_targets WHERE account=?",[owner],
        |r| Ok(json!({"restricted":true,"folder":0,"pending":r.get::<_,i64>(0)?,"last":r.get::<_,i64>(1)?})))?)
}
fn policy_state(db:&Connection,owner:i64)->Result<Value>{
    Ok(json!([fallback(db)?,store::rows(db,"SELECT coalesce(folder,0) AS folder,days,children FROM offline_policies WHERE account=? ORDER BY folder",[owner])?]))
}
fn policy_targets(db:&Connection,owner:i64,origin:Option<i64>)->Result<Value>{
    reset(db)?;
    let state=policy_state(db,owner)?;
    db.execute(&format!("{EFFECTIVE} {INSERT} JOIN effective e ON e.folder=m.folder_id {VALID}
       AND (?3 IS NULL OR e.origin=?3) AND (e.days=0 OR (e.days>0 AND unixepoch(m.date)>=unixepoch()-86400*e.days))"),
       params![owner,fallback(db)?,origin])?;
    let mut info=initial(db,owner)?;
    info["policy"]=state;
    Ok(info)
}

pub(super) fn still_selected(job:&Download<'_>,m:&Value)->Result<bool>{
    if job.initial.get("policy").is_some() && policy_state(job.db,job.owner)?!=job.initial["policy"] {
        return Ok(false);
    }
    let sql=format!("SELECT EXISTS(SELECT 1 FROM messages m JOIN folders f ON f.id=m.folder_id
        JOIN accounts a ON a.id=m.account_id LEFT JOIN pop_downloads p ON p.account=m.account_id AND p.message_id=m.id
        {VALID} AND m.id=? AND f.account_id=m.account_id AND a.enabled=1 {TARGETS})");
    Ok(job.db.prepare_cached(&sql)?.query_row([n(m,"id")],|r|r.get(0))?)
}

// Count the very same scope used for the search warning, without matching
// unknown bodies or assuming that a missing body will contain the term.
fn search_targets(db:&Connection,scope:&Value)->Result<Value>{
    ensure!(scope.is_object() && scope["search_active"]==true,"Ungültige Auswahl.");
    reset(db)?;
    if let Some(ids)=scope.get("repair24"){
        ensure!(ids.as_array().is_some_and(|v|!v.is_empty() && v.len()<=100000 && v.iter().all(|i|i.as_i64().is_some_and(|n|n>0))),"Auswahl prüfen.");
        db.execute(&format!("{INSERT} {VALID} AND a.protocol='imap' AND m.id IN (SELECT value FROM json_each(?))"),[ids.to_string()])?;
    }else if scope["pdf"]==true {
        let clause=crate::pdf_search::archive_clause(db,scope)?;
        db.execute(&format!("{INSERT} {VALID} AND (?1=0 OR m.account_id=?1) {clause}"),[n(scope,"account")])?;
    } else {
        let (filtered,args)=store::search_tools::gaps(scope);
        db.execute(&format!("{INSERT} {VALID} AND m.id IN (SELECT id FROM ({filtered}) WHERE body_state='headers')"),
            params_from_iter(args))?;
    }
    if scope["text18"]==true{db.execute("DELETE FROM temp.offline_targets WHERE message IN (SELECT mid FROM travel_text18) OR message IN (SELECT id FROM messages WHERE protected_parts<>0)",[])?;}
    let mut digest=Sha256::new();
    digest.update(scope.to_string().as_bytes());
    let mut stmt=db.prepare("SELECT json_array(message,account,folder,source,uid,validity,uidl,size) FROM temp.offline_targets ORDER BY message")?;
    let mut rows=stmt.query([])?;
    while let Some(row)=rows.next()? {digest.update(row.get::<_,String>(0)?.as_bytes());}
    let ticket=format!("{:x}",digest.finalize());
    Ok(db.query_row("SELECT count(*),coalesce(sum(max(size,0)),0),count(DISTINCT account) FROM temp.offline_targets",[],
        |r| Ok(json!({"ticket":ticket,"pending":r.get::<_,i64>(0)?,"bytes":r.get::<_,i64>(1)?,"accounts":r.get::<_,i64>(2)?})))?)
}

// During a sync, reuse the authenticated IMAP/POP session after processing
// new headers. If the connection breaks, MIME commits are the checkpoint.
pub fn automatic(store:&Store,db:&Connection,owner:i64,stop:&AtomicBool,progress:&dyn Fn(Value),
    run:impl FnOnce(&Download<'_>)->Result<Value>)->Result<Vec<String>>{
    if stop.load(Ordering::Relaxed) || !configured(db,owner)? {return Ok(vec![]);}
    let initial=policy_targets(db,owner,None)?;
    if n(&initial,"pending")==0 {return Ok(vec![]);}
    let report=run(&Download{store,db,owner,initial,stop,progress})?;
    Ok(report["issues"].as_array().into_iter().flatten().filter_map(|v|v.as_str().map(String::from)).collect())
}

pub fn request(store:&Store,a:&Value,stop:&AtomicBool,progress:&dyn Fn(Value))->Result<Value>{
    let owner=n(a,"id");
    if a.get("search").is_none() && a.get("automatic").is_none(){
        return fetch(store,owner,selection(a)?,stop,progress);
    }
    let db=store.db()?;
    crate::inbox_focus::require_online(&db)?;
    ensure!(!on(&store::setting(&db,"demo_mode",json!(false))?),"Das Postfach ist offline.");
    let search=a.get("search").is_some();
    let owners=if search {
        ensure!(a["confirmed"]==true && a.get("automatic").is_none(),"Ungültige Auswahl.");
        let stats=search_targets(&db,&a["search"])?;
        ensure!(stats["ticket"]==a["ticket"],"Der Suchbereich hat sich geändert. Bitte erneut prüfen.");
        store::rows(&db,"SELECT DISTINCT account AS id FROM temp.offline_targets ORDER BY account",[])?
    } else {
        ensure!(a["automatic"]==true && a["id"].as_i64().is_some_and(|v|v>=0),"Ungültige Auswahl.");
        if owner>0 {active(&db,owner,selection(a)?)?;}
        store::rows(&db,"SELECT a.id FROM accounts a WHERE a.enabled=1 AND (?1=0 OR a.id=?1)
           AND EXISTS(SELECT 1 FROM offline_policies p WHERE p.account=a.id)
           AND NOT EXISTS(SELECT 1 FROM shared_accounts sa WHERE sa.account=a.id AND
             (sa.revoked<>0 OR sa.auto_sync=0 OR NOT EXISTS(SELECT 1 FROM accounts own
                WHERE own.id=sa.parent AND own.email=sa.actor COLLATE NOCASE AND own.enabled=1))) ORDER BY a.id",[owner])?
    };
    let mut count=0i64;
    let mut issues=vec![];
    for account in owners {
        if stop.load(Ordering::Relaxed) {break;}
        let id=n(&account,"id");
        let _guard=crate::protocol_switch::using(store,id)?;
        let initial=if search {let mut v=initial(&db,id)?;v["text18"]=a["search"]["text18"].clone();v["small21"]=a["search"]["small21"].clone();v} else {
            policy_targets(&db,id,if owner>0 {Some(selection(a)?)} else {None})?
        };
        if n(&initial,"pending")==0 {continue;}
        match fetch_initial(store,&db,id,initial,stop,progress){
            Ok(r)=>{count+=n(&r,"count");issues.extend(r["issues"].as_array().into_iter().flatten().cloned());}
            Err(e)=>issues.push(json!(e.to_string()))
        }
    }
    Ok(json!({"count":count,"issues":issues,"cancelled":stop.load(Ordering::Relaxed)}))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn seed(db:&Connection)->Result<()> {
        db.execute_batch("INSERT INTO accounts(id,email,protocol) VALUES (1,'one@example.test','imap'),(2,'two@example.test','imap');
          INSERT INTO folders(id,account_id,name,kind) VALUES (101,1,'News','custom'),(102,1,'News/Alt','custom'),
           (103,1,'Newsletter','custom'),(104,1,'Spam','junk'),(105,2,'News','custom'),(106,1,'Archiv','archive');
          INSERT INTO messages(id,account_id,folder_id,uid,uidvalidity,subject,source_key,size,body_state,date) VALUES
           (1,1,101,'1','11','Winter','h1',10,'headers',datetime('now','-12 days')),
           (2,1,102,'2','11','Winter','h2',20,'headers',datetime('now','-45 days')),
           (3,1,103,'3','11','Sommer','h3',30,'headers',datetime('now','-180 days')),
           (4,1,104,'4','11','Winter','h4',40,'headers',datetime('now')),
           (5,2,105,'5','11','Winter','h5',50,'headers',datetime('now')),
           (6,1,106,'6','11','Winter','h6',60,'headers',datetime('now','-420 days')),
           (7,1,101,NULL,NULL,'Winter','h7',70,'headers',datetime('now'));")?;
        Ok(())
    }
    fn ids(db:&Connection)->Result<Vec<i64>>{
        let mut stmt=db.prepare("SELECT message FROM temp.offline_targets ORDER BY message")?;
        let ids=stmt.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        Ok(ids)
    }
    #[test]
    fn new_headers_automatically_download_on_imap_and_pop_without_flag_changes()->Result<()>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,protocol) VALUES (1,'one@example.test','imap'),(2,'two@example.test','pop3');")?;
        for owner in [1,2]{
            save_policy(&db,&json!({"id":owner,"folder":0,"days":0,"children":false}))?;
        }
        let stop=AtomicBool::new(false);
        for fresh in [true,false]{
            let (wire,commands)=crate::tests::session(2);
            let report=network::sync_session(&store,&store::account(&db,1)?,wire,&stop,&|_|{})?;
            assert_eq!(report["issues"],json!([]));
            assert_eq!(commands.borrow().iter().any(|c|c.contains("BODY.PEEK[]")),fresh);
            assert!(!commands.borrow().iter().any(|c|c.contains("STORE")));
            let pop=crate::pop_import_tests::receive_full(&store,2,"known-uid",fresh)?;
            assert_eq!(pop.contains("RETR 1"),fresh);
            assert!(!pop.contains("DELE"));
            assert_eq!(status_for(&db,1,0)?["loaded"],2);
            assert_eq!(status_for(&db,2,0)?["loaded"],1);
        }
        Ok(())
    }
    #[test]
    fn periods_inheritance_delimiters_and_persistence()->Result<()> {
        let dir=tempfile::tempdir()?;
        let db=Store::open(dir.path())?.db()?;
        seed(&db)?;
        for (days,expected) in [(30,vec![1]),(90,vec![1,2]),(365,vec![1,2,3]),(0,vec![1,2,3,6]),(-1,vec![])]{
            save_policy(&db,&json!({"id":1,"folder":0,"days":days,"children":false}))?;
            policy_targets(&db,1,None)?;
            assert_eq!(ids(&db)?,expected);
        }
        let mut rule=json!({"id":1,"folder":101,"days":365,"children":false});
        save_policy(&db,&rule)?;
        policy_targets(&db,1,None)?;
        assert_eq!(ids(&db)?,vec![1]);
        rule["children"]=true.into();
        save_policy(&db,&rule)?;
        drop(db);
        let db=Store::open(dir.path())?.db()?;
        assert_eq!(inspect(&db,&json!({"id":1,"folder":102}))?["policy"]["effective"],365);
        db.execute_batch("UPDATE folders SET remote_name='A%',delimiter='.' WHERE id=101;
           UPDATE folders SET remote_name='A%.B',delimiter='.' WHERE id=102;
           UPDATE folders SET remote_name='AA.C',delimiter='.' WHERE id=103;")?;
        policy_targets(&db,1,None)?;
        assert_eq!(ids(&db)?,vec![1,2]);
        save_policy(&db,&json!({"id":1,"folder":102,"days":-1,"children":false}))?;
        policy_targets(&db,1,None)?;
        assert_eq!(ids(&db)?,vec![1]);
        for invalid in [json!({"id":1,"folder":105,"days":0,"children":false}),
            json!({"id":1,"folder":104,"days":0,"children":false}),json!({"id":1,"days":0,"children":false}),
            json!({"id":1,"folder":101,"days":13,"children":false})]{
            assert!(save_policy(&db,&invalid).is_err());
        }
        assert_eq!(inspect(&db,&rule)?["policy"]["days"],365);
        save_policy(&db,&json!({"id":1,"folder":102,"days":null}))?;
        policy_targets(&db,1,None)?;
        assert_eq!(ids(&db)?,vec![1,2]);
        Ok(())
    }
    #[test]
    fn offline_rule_resumes_and_never_removes_stored_bodies()->Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        seed(&db)?;
        let rule=json!({"id":1,"folder":101,"days":90,"children":true});
        save_policy(&db,&rule)?;
        let stop=AtomicBool::new(false);
        automatic(&store,&db,1,&stop,&|_|{},|job|job.run(false,|m|{
            if n(m,"id")==2 {stop.store(true,Ordering::Relaxed);}
            Ok(Some(crate::tests::raw(n(m,"id") as u32)))
        }))?;
        assert_eq!(status_for(&db,1,101)?["loaded"],1);
        assert_eq!(status_for(&db,1,102)?["loaded"],0);
        stop.store(false,Ordering::Relaxed);
        automatic(&store,&db,1,&stop,&|_|{},|job|job.run(false,|m|{
            assert_eq!(n(m,"id"),2);
            Ok(Some(crate::tests::raw(2)))
        }))?;
        save_policy(&db,&json!({"id":1,"folder":101,"days":null}))?;
        assert!(!configured(&db,1)?);
        assert_eq!(status_for(&db,1,0)?["loaded"],2);
        Ok(())
    }
    #[test]
    fn search_scopes_require_confirmation_and_stable_candidates()->Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        seed(&db)?;
        let scope=json!({"kind":"all","account":1,"subject":"Winter","full_only":true,"body":"unbekannt","search_active":true,"archive_scope":"exclude"});
        let preview=search_targets(&db,&scope)?;
        assert_eq!(preview["bytes"],30);
        assert_eq!(ids(&db)?,vec![1,2]);
        let stop=AtomicBool::new(false);
        let mut args=json!({"search":scope,"ticket":preview["ticket"]});
        assert!(request(&store,&args,&stop,&|_|{}).is_err());
        args["confirmed"]=true.into();
        db.execute("UPDATE messages SET uid='changed' WHERE id=2",[])?;
        assert!(request(&store,&args,&stop,&|_|{}).is_err());
        search_targets(&db,&json!({"search_active":true,"pdf":true,"archive_folders":[106]}))?;
        assert_eq!(ids(&db)?,vec![6]);
        let job=Download{store:&store,db:&db,owner:1,initial:initial(&db,1)?,stop:&stop,progress:&|_|{}};
        let result=job.run(false,|m|{assert_eq!(n(m,"id"),6);Ok(Some(crate::tests::raw(6)))})?;
        assert_eq!(result["count"],1);
        assert_eq!(status_for(&db,1,0)?["loaded"],1);
        Ok(())
    }
}
