//! Resumable downloads for one-time, persistent and search-based selections.
//! The durable checkpoint is the normal MIME commit, never a separate offset.
use crate::{
    mime, network, pop3, rules,
    store::{self, n, on, s, Store},
};
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};

#[path="text18.rs"] mod text18;
#[path="offline_policy.rs"]
mod policy;
pub use policy::{inspect,request,save_policy,configured,automatic};

// A folder selection is an exact (account, folder) pair. In particular a missing,
// stale or foreign selection must never turn a download into a mailbox-wide job.
const SCOPE: &str = "FROM messages m JOIN folders f ON m.folder_id=f.id
    LEFT JOIN pop_downloads p ON p.account=m.account_id AND p.message_id=m.id
    WHERE m.account_id=?1 AND f.account_id=?1 AND f.trash_root IS NULL
      AND f.kind NOT IN ('trash','junk')";
const ELIGIBLE:&str = "m.body_state='headers' AND CASE WHEN ?2 THEN coalesce(p.uidl,'')<>''
        ELSE coalesce(m.uid,'')<>'' AND coalesce(m.uidvalidity,'')<>'' END";

pub fn selection(args:&Value)->Result<i64>{
    let Some(raw)=args.get("folder") else{return Ok(0)};
    raw.as_i64().filter(|v|*v>=0).ok_or_else(||anyhow::anyhow!("Ungültiger Ordner."))
}
fn verify(db:&Connection,owner:i64,folder:i64)->Result<()> {
    ensure!(folder==0 || db.query_row("SELECT EXISTS(SELECT 1 FROM folders f WHERE f.id=?1
        AND f.account_id=?2 AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')
        AND NOT EXISTS(SELECT 1 FROM folder_jobs j WHERE j.folder_id=f.id)
        AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders))",
        params![folder,owner],|r|r.get::<_,bool>(0))?,"Dieser Ordner ist nicht mehr verfügbar.");
    Ok(())
}
pub fn status_for(db:&Connection,owner:i64,folder:i64)->Result<Value>{
    let a=store::account(db,owner)?;
    verify(db,owner,folder)?;
    let query=format!("SELECT f.id AS folder,count(*) FILTER(WHERE m.body_state='full') AS loaded,
        count(*) FILTER(WHERE m.body_state='headers') AS incomplete,
        count(*) FILTER(WHERE {ELIGIBLE}) AS pending,
        coalesce(sum(CASE WHEN {ELIGIBLE} THEN max(m.size,0) ELSE 0 END),0) AS bytes,
        max(m.id) AS last {SCOPE} GROUP BY f.id");
    let rows=store::rows(db,&query,params![owner,s(&a,"protocol")=="pop3"])?;
    let mut stats=json!({"folder":folder,"loaded":0,"incomplete":0,"pending":0,"bytes":0,"last":0});
    for row in &rows {
        if folder!=0 && n(row,"folder")!=folder {continue;}
        for k in ["loaded","incomplete","pending","bytes"]{
            stats[k]=n(&stats,k).saturating_add(n(row,k)).into();
        }
        stats["last"]=n(&stats,"last").max(n(row,"last")).into();
    }
    stats["folders"]=rows.into();
    Ok(stats)
}

#[cfg(test)]
fn status(db:&Connection,owner:i64)->Result<Value>{status_for(db,owner,0)}

fn enabled(db: &Connection, owner: i64) -> Result<()> {
    ensure!(db.query_row("SELECT enabled FROM accounts WHERE id=?", [owner], |r|r.get::<_,bool>(0))?
        && !on(&store::setting(db,"demo_mode",json!(false))?), "Das Postfach ist offline.");
    Ok(())
}

pub fn fetch(store:&Store, owner:i64, folder:i64, stop:&AtomicBool, progress:&dyn Fn(Value)) -> Result<Value> {
    let _guard = crate::protocol_switch::using(store,owner)?;
    let db = store.db()?;
    enabled(&db,owner)?;
    let initial=status_for(&db,owner,folder)?;
    fetch_initial(store,&db,owner,initial,stop,progress)
}

fn fetch_initial(store:&Store,db:&Connection,owner:i64,initial:Value,stop:&AtomicBool,progress:&dyn Fn(Value))->Result<Value>{
    enabled(db,owner)?;
    let a=store::account(db,owner)?;
    if n(&initial,"pending")==0 || stop.load(Ordering::Relaxed) {
        return Ok(json!({"count":0,"issues":[],"cancelled":stop.load(Ordering::Relaxed)}));
    }
    let job = Download { store, db, owner, initial, stop, progress };
    if s(&a,"protocol")=="pop3" {
        ensure!(job.initial["text18"]!=true,"POP3 benötigt vollständige Nachrichten.");
        let password=zeroize::Zeroizing::new(pop3::credential(store,&a)?);
        let mut client=pop3::connect(&a,&password)?;
        let positions:std::collections::HashMap<_,_> = client.listing("UIDL",stop)?
            .into_iter().map(|(index,uidl)|(uidl,index)).collect();
        let report=job.run(true, |m| {
            let Some(pos)=positions.get(s(m,"uidl")) else {return Ok(None);};
            if !client.command(&format!("RETR {pos}"))? {return Ok(None);}
            Ok(Some(client.multiline(mime::MAX_MAIL,stop)?))
        })?;
        if !stop.load(Ordering::Relaxed) { let _=client.command("QUIT"); }
        Ok(report)
    } else {
        let mut client=network::connect_saved(store,&a)?;
        let report=job.imap(&mut client)?;
        if !stop.load(Ordering::Relaxed) { let _=client.logout(); }
        Ok(report)
    }
}

pub(crate) struct Download<'a> {
    store:&'a Store,
    db:&'a Connection,
    owner:i64,
    initial:Value,
    stop:&'a AtomicBool,
    progress:&'a dyn Fn(Value),
}

impl Download<'_> {
    pub(crate) fn imap<S:std::io::Read+std::io::Write>(&self,client:&mut imap::Session<S>)->Result<Value>{
        let mut selected=None;
        self.run(false, |m| {
            let source=(n(m,"source"),s(m,"uidvalidity").to_owned());
            if selected.as_ref()!=Some(&source) {
                selected=None;
                network::select_source(self.db,client,source.0,&source.1,false)?;
                selected=Some(source);
            }
            if self.initial["text18"]==true{return text18::fetch(client,m)}
            network::fetch_body(client,s(m,"uid").parse()?,n(m,"size").max(0) as usize,self.stop).map(Some)
        })
    }

    pub(crate) fn run(&self,pop:bool,mut load:impl FnMut(&Value)->Result<Option<Vec<u8>>>) -> Result<Value> {
        let total=n(&self.initial,"pending");
        let budget=self.db.query_row("SELECT coalesce((SELECT cast(json_extract(data,'$.budget') AS INTEGER) FROM prefs19 WHERE owner=?),0)",[self.owner],|r|r.get::<_,i64>(0))?.clamp(0,10000000)*1048576;
        let mut used=if budget>0{self.db.query_row("SELECT coalesce(sum(CASE WHEN m.body_state='full' THEN max(0,m.size) ELSE length(cast(t.content AS blob)) END),0) FROM messages m LEFT JOIN travel_text18 t ON t.mid=m.id WHERE m.account_id=?",[self.owner],|r|r.get::<_,i64>(0))?}else{0};
        let mut issues=Vec::new();
        let (mut cursor,mut done,mut count,mut missing)=(0i64,0i64,0i64,0i64);
        let restricted=on(&self.initial["restricted"]);
        let targets=if restricted {policy::TARGETS}else{""};
        let small=restricted && self.initial["small21"]==true;
        let mut rank=0i64;
        if small{
            self.db.execute_batch("DROP TABLE IF EXISTS temp.ranked21; CREATE TEMP TABLE ranked21(rank INTEGER PRIMARY KEY,mid INTEGER UNIQUE);")?;
            self.db.execute("INSERT INTO temp.ranked21(mid) SELECT message FROM temp.offline_targets WHERE account=? ORDER BY size IS NULL OR size<=0,size,message",[self.owner])?;
        }
        let query=format!("SELECT m.id,m.folder_id,m.rule_queue,m.message_id,m.uid,m.uidvalidity,
            m.size,coalesce(m.remote_folder_id,m.folder_id) AS source,p.uidl,f.kind {SCOPE}
            AND {ELIGIBLE} {targets} AND m.id>?3 AND m.id<=?4 AND (?5=0 OR m.folder_id=?5) ORDER BY m.id LIMIT 24");
        let query=if small{query.replace("FROM messages m JOIN folders","FROM ranked21 z CROSS JOIN messages m JOIN folders").replace("m.id>?3","m.id=z.mid AND z.rank>?3").replace("ORDER BY m.id","ORDER BY z.rank")}else{query};
        let folder=n(&self.initial,"folder");
        'pages: while !self.stop.load(Ordering::Relaxed) {
            let page=store::rows(self.db,&query,params![self.owner,pop,if small{rank}else{cursor},n(&self.initial,"last"),folder])?;
            if page.is_empty(){break;}
            for m in page {
                cursor=n(&m,"id");if small{rank=self.db.query_row("SELECT rank FROM ranked21 WHERE mid=?",[cursor],|r|r.get(0))?;}
                (self.progress)(json!({"label":"Offlineabruf","current":done,"total":total}));
                if self.stop.load(Ordering::Relaxed){break 'pages;}
                enabled(self.db,self.owner)?;
                crate::inbox_focus::require_online(self.db)?;
                if restricted && !policy::still_selected(self,&m)? {continue;}
                verify(self.db,self.owner,folder)?;
                if budget>0 && (used>=budget || (self.initial["text18"]!=true && n(&m,"size")>budget-used)){issues.push(format!("Speicherbudget erreicht. Noch {} offen.",total-count));break 'pages;}
                let response=load(&m);
                if self.stop.load(Ordering::Relaxed){break 'pages;}
                done+=1;
                // A failed wire read can leave a POP stream between lines. Discard that
                // session and retry the outstanding headers on the next explicit run.
                let Some(raw)=response? else {missing+=1;continue;};
                if raw.is_empty() || (!s(&m,"message_id").is_empty()
                    && s(&mime::headers(&raw)?,"message_id").trim()!=s(&m,"message_id").trim()) {
                    missing+=1;continue;
                }
                // The user can move a message or another window can open it during RETR.
                if !self.db.query_row("SELECT EXISTS(SELECT 1 FROM messages
                    WHERE id=? AND account_id=? AND folder_id=? AND body_state='headers'
                    AND uid IS ? AND uidvalidity IS ? AND coalesce(remote_folder_id,folder_id)=?)",
                    params![cursor,self.owner,n(&m,"folder_id"),m["uid"].as_str(),m["uidvalidity"].as_str(),n(&m,"source")],
                    |r|r.get::<_,bool>(0))? {continue;}
                verify(self.db,self.owner,folder)?;
                if restricted && !policy::still_selected(self,&m)? {continue;}
                if self.initial["text18"]==true{
                    let text=mailparse::parse_mail(&raw)?.get_body()?;
                    if text.contains("-----BEGIN PGP"){missing+=1;continue}
                    used+=text.len() as i64;if budget>0 && used>budget{issues.push(format!("Speicherbudget erreicht. Noch {} offen.",total-count));break 'pages;}
                    self.db.execute("INSERT OR REPLACE INTO travel_text18 SELECT id,? FROM messages WHERE id=? AND body_state='headers' AND protected_parts=0",params![text,cursor]).map(|v|count+=v as i64)?;
                    continue;
                }
                used+=raw.len() as i64;if budget>0 && used>budget{issues.push(format!("Speicherbudget erreicht. Noch {} offen.",total-count));break 'pages;}
                mime::store_raw(self.store,self.db,&raw,n(&m,"folder_id"),Some(self.owner),Some(cursor),None)?;
                if s(&m,"kind")=="inbox" || rules::pending(&m) {
                    rules::incoming(self.db,&[cursor],true)?;
                }
                if self.db.query_row("SELECT EXISTS(SELECT 1 FROM messages WHERE id=? AND body_state='full')",
                    [cursor],|r|r.get::<_,bool>(0))? {count+=1;}
            }
        }
        if missing>0 {issues.push(format!("Nicht mehr eindeutig vom Server abrufbar: {missing}"));}
        (self.progress)(json!({"label":"Offlineabruf","current":done,"total":total}));
        Ok(json!({"count":count,"issues":issues,"cancelled":self.stop.load(Ordering::Relaxed)}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::raw;

    #[test]
    fn offline_mail_cancel_then_resume_without_duplicates_or_flag_changes() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let store=Store::open(temp.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,protocol) VALUES
            (1,'one@example.test','imap'),(2,'two@example.test','pop3');
            INSERT INTO folders(id,account_id,name,kind) VALUES
            (101,1,'News','custom'),(102,1,'Trash','trash'),(103,1,'Spam','junk'),(104,2,'Archive','custom');")?;
        for id in 1..=30 {
            let folder=if id<=27 {1} else {id-26};
            db.execute("INSERT INTO messages(id,account_id,folder_id,uid,uidvalidity,message_id,source_key,size,body_state)
                VALUES(?1,?2,?3,?1,'73',?4,?5,?6,'headers')",
                params![id,if folder==4 {2} else {1},100+folder,format!("<{id}@example.test>"),format!("k{id}"),
                    if id==2 {0} else {9_000_000}])?;
        }
        db.execute("INSERT INTO pop_downloads VALUES(2,'abc',30)",[])?;
        assert_eq!(status(&db,2)?["pending"],1);
        assert_eq!(status(&db,1)?["bytes"],26*9_000_000);
        let stop=AtomicBool::new(false);
        let first = Download {store:&store,db:&db,owner:1,initial:status(&db,1)?,stop:&stop,progress:&|_|{}};
        let result=first.run(false,|m|{
            if n(m,"id")==2 {stop.store(true,Ordering::Relaxed);}
            Ok(Some(raw(n(m,"id") as u32)))
        })?;
        assert_eq!(result["cancelled"],true);
        assert_eq!(result["count"],1);
        assert_eq!(status(&db,1)?["pending"],26);
        stop.store(false,Ordering::Relaxed);
        db.execute_batch("CREATE TEMP TABLE offline_targets AS SELECT id message,account_id account,folder_id folder,folder_id source,uid,uidvalidity validity,NULL uidl,size FROM messages WHERE folder_id=101 AND body_state='headers';")?;
        let mut initial=status(&db,1)?;initial["restricted"]=json!(true);initial["small21"]=json!(true);
        let mut order=vec![];
        let second=Download{initial,..first};
        let result=second.run(false,|m|{
            let id=n(m,"id");
            assert!((2..=27).contains(&id));order.push(id);
            Ok(Some(raw(id as u32)))
        })?;
        assert_eq!(result["count"],26);assert_eq!(order.last(),Some(&2));
        assert_eq!(status(&db,1)?["pending"],0);
        assert_eq!(status(&db,1)?["loaded"],27);
        assert_eq!(db.query_row("SELECT sum(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,30);
        assert_eq!(db.query_row("SELECT count(*) FROM remote_operations",[],|r|r.get::<_,i64>(0))?,0);
        let pop=Download{owner:2,initial:status(&db,2)?,..second};
        let result=pop.run(true,|_|Ok(Some(raw(99))))?;
        assert_eq!(result["count"],0);
        assert_eq!(status(&db,2)?["pending"],1);
        assert_eq!(pop.run(true,|_|Ok(Some(raw(30))))?["count"],1);
        assert_eq!(status(&db,2)?["loaded"],1);
        Ok(())
    }

    #[test]
    fn offline_mail_refuses_disabled_account_and_demo_profile() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(id,email,enabled) VALUES(1,'off@example.test',0)",[])?;
        let stop=AtomicBool::new(false);
        assert!(fetch(&store,1,0,&stop,&|_|{}).is_err());
        db.execute("UPDATE accounts SET enabled=1",[])?;
        assert_eq!(fetch(&store,1,0,&stop,&|_|{})?["count"],0);
        store::set(&db,"demo_mode",&json!(true))?;
        assert!(fetch(&store,1,0,&stop,&|_|{}).is_err());
        Ok(())
    }

    #[test]
    fn offline_mail_auto_pop_skips_stale_uidls_and_loads_large_body_only_when_enabled() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'pop@example.test','pop3')",[])?;
        let (_,commands)=crate::pop_import_tests::sync(&store,1,"same-uid",&crate::tests::header(1))?;
        assert!(!commands.contains("RETR"));
        let inbox:i64=db.query_row("SELECT id FROM folders WHERE kind='inbox' AND account_id=1",[],|r|r.get(0))?;
        for index in 1..=7 {
            let key=format!("stale-{index}");
            db.execute("INSERT INTO messages(account_id,folder_id,source_key,date,size,body_state) VALUES(1,?,?,'2099',9,'headers')",params![inbox,key])?;
            db.execute("INSERT INTO pop_downloads VALUES(1,?,?)",params![key,db.last_insert_rowid()])?;
        }
        store::set(&db,"offline_bodies",&json!(true))?;
        // Simulate the second sync with an already-known UID and >4 MiB LIST size.
        assert_eq!(status(&db,1)?["pending"],8);
        struct Wire(std::io::Cursor<Vec<u8>>);
        impl std::io::Read for Wire {
            fn read(&mut self,buf:&mut[u8])->std::io::Result<usize>{std::io::Read::read(&mut self.0,buf)}
        }
        impl std::io::Write for Wire {
            fn write(&mut self,buf:&[u8])->std::io::Result<usize>{Ok(buf.len())}
            fn flush(&mut self)->std::io::Result<()>{Ok(())}
        }
        let bytes=format!("{}{}",crate::tests::header(1),("abcdefghij".repeat(90)+"\r\n").repeat(4700));
        let reply=format!("+OK\r\n1 same-uid\r\n.\r\n+OK\r\n1 {}\r\n.\r\n+OK\r\n{bytes}.\r\n+OK\r\n",bytes.len());
        let client=pop3::Session(std::io::BufReader::new(Wire(std::io::Cursor::new(reply.into_bytes()))));
        pop3::sync_session(&store,&store::account(&db,1)?,client,&AtomicBool::new(false),&|_|{})?;
        assert_eq!(status(&db,1)?["loaded"],1);
        assert_eq!(db.query_row("SELECT size FROM messages WHERE body_state='full'",[],|r|r.get::<_,usize>(0))?,bytes.len());
        Ok(())
    }
}

#[cfg(test)]
mod folder_tests{
    use super::*;
    #[test]
    fn exact_folder_resumes_skips_moved_headers_and_rejects_stale_scopes()->Result<()>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,protocol) VALUES (1,'one@example.test','imap'),(2,'two@example.test','imap');
            INSERT INTO folders(id,account_id,name,kind) VALUES
            (101,1,'News','custom'),(102,1,'News/Archive','custom'),(103,1,'Spam','junk'),(104,2,'News','custom');
            INSERT INTO messages(id,account_id,folder_id,uid,uidvalidity,source_key,size,body_state) VALUES
            (1,1,101,'1','11','a',5,'headers'),(2,1,102,'2','11','b',99,'headers'),
            (3,1,101,'3','11','c',6,'headers'),(4,1,101,NULL,NULL,'d',9,'headers'),
            (5,1,101,'5','11','e',7,'headers');")?;
        for invalid in [103,104,999,-1] {assert!(status_for(&db,1,invalid).is_err());}
        assert!(selection(&json!({"folder":"101"})).is_err());
        let initial=status_for(&db,1,101)?;
        assert_eq!(initial["incomplete"],4);
        assert_eq!(initial["pending"],3);
        assert_eq!(initial["bytes"],18);
        let stop=AtomicBool::new(false);
        let job=Download{store:&store,db:&db,owner:1,initial,stop:&stop,progress:&|_|{}};
        let result=job.run(false,|m|{
            assert_eq!(n(m,"folder_id"),101);
            let id=n(m,"id");
            if id==3 {db.execute("UPDATE messages SET folder_id=102 WHERE id=3",[])?;}
            if id==5 {stop.store(true,Ordering::Relaxed);}
            Ok(Some(crate::tests::raw(id as u32)))
        })?;
        assert_eq!(result["count"],1);
        assert_eq!(result["cancelled"],true);
        stop.store(false,Ordering::Relaxed);
        let job=Download{initial:status_for(&db,1,101)?,..job};
        let result=job.run(false,|m|{assert_eq!(n(m,"id"),5);Ok(Some(crate::tests::raw(5)))})?;
        assert_eq!(result["count"],1);
        assert_eq!(status_for(&db,1,101)?["pending"],0);
        assert_eq!(status_for(&db,1,101)?["incomplete"],1);
        assert_eq!(status_for(&db,1,102)?["pending"],2);
        // No connection is opened for an empty selection even with other folders pending.
        assert_eq!(fetch(&store,1,101,&stop,&|_|{})?["count"],0);
        Ok(())
    }
    #[test]
    fn full_only_and_coverage_share_the_mail_filters()->Result<()>{
        let dir=tempfile::tempdir()?;
        let db=Store::open(dir.path())?.db()?;
        db.execute_batch("INSERT INTO folders(id,name,kind) VALUES (101,'Inbox','inbox'),(102,'Archive','archive'),(103,'Trash','trash');
            INSERT INTO messages(id,folder_id,subject,source_key,body_state) VALUES
              (1,101,'Sommer','a','headers'),(2,101,'Sommer','b','full'),
              (3,102,'Sommer','c','headers'),(4,103,'Sommer','d','headers');")?;
        let mut scope=json!({"kind":"all","subject":"Sommer","full_only":true,"search_active":true});
        assert_eq!(store::selection_ids(&db,&scope)?,vec![2]);
        scope["body"]="unknown".into();
        let coverage=|s:&Value|store::workspace_search(&db,&json!({"group":"coverage","scope":s}));
        assert_eq!(coverage(&scope)?["incomplete"],2);
        scope["archive_scope"]="only".into();
        assert_eq!(coverage(&scope)?["incomplete"],1);
        scope["folder"]=101.into();
        assert_eq!(coverage(&scope)?["incomplete"],0);
        Ok(())
    }
}
