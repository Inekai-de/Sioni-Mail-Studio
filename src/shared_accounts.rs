//! Microsoft delegated IMAP. Authenticate with the principal's OAuth grant
//! and explicitly address the shared mailbox in XOAUTH2. Nothing is copied
//! into the child's secret store. A successful IMAP login conveys no send rights.
use crate::{
    network, oauth, protocol_switch,
    store::{self, n, on, s, Store},
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::sync::atomic::AtomicBool;

const INVALID: &str = "Bitte ein aktives Microsoft-365-Hauptkonto mit IMAP und Browseranmeldung auswählen.";
const DIFFERENT: &str = "Bitte eine andere, noch nicht eingerichtete Postfachadresse angeben.";
const DENIED: &str = "Zugriff auf das Gemeinschaftspostfach abgelehnt. Bitte die Berechtigung und die Anmeldung des Hauptkontos prüfen.";
const DETACH: &str = "Bitte zuerst die verknüpften Gemeinschaftspostfächer entfernen.";
const EDIT: &str = "Dieses Postfach wird über das verknüpfte Hauptkonto verwaltet.";
const CHANGED: &str = "Die Verknüpfung hat sich geändert. Bitte die Einstellungen erneut öffnen.";

// Use a typed marker rather than matching error text or caching server responses.
// A network timeout, TLS failure or temporarily unavailable account never
// clears settings. A rejected IMAP login or mailbox permission does pause access.
#[derive(Debug)]
pub(crate) struct Denied;
impl std::fmt::Display for Denied{
    fn fmt(&self,f:&mut std::fmt::Formatter<'_>)->std::fmt::Result{
        f.write_str("IMAP-Browseranmeldung wurde abgelehnt.")
    }
}
impl std::error::Error for Denied {}

pub(crate) fn linked(db:&Connection,key:i64)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM shared_accounts WHERE account=?)",[key],|r|r.get(0))?)
}
pub(crate) fn check_detach(db:&Connection,key:i64)->Result<()> {
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM shared_accounts WHERE parent=?)",[key],|r|r.get::<_,bool>(0))?,DETACH);
    Ok(())
}
pub(crate) fn check_switch(db:&Connection,key:i64)->Result<()>{
    ensure!(!linked(db,key)?,EDIT);
    check_detach(db,key)
}
pub(crate) fn check_edit(db:&Connection,key:i64,candidate:&Value)->Result<()>{
    if key<=0 {return Ok(())}
    ensure!(!linked(db,key)?,EDIT);
    if db.query_row("SELECT EXISTS(SELECT 1 FROM shared_accounts WHERE parent=?)",[key],|r|r.get::<_,bool>(0))? {
        let saved=store::account(db,key)?;
        ensure!(["imap_host","smtp_host","email","auth_type","username","imap_security"].iter()
            .all(|k|s(&saved,k).eq_ignore_ascii_case(s(candidate,k)))
            && n(&saved,"imap_port")==n(candidate,"imap_port"),DETACH);
    }
    Ok(())
}
fn principal(db:&Connection,key:i64,actor:&str)->Result<Value>{
    let owner=store::account(db,key)?;
    ensure!(key>0 && on(&owner["enabled"]) && s(&owner,"protocol")=="imap"
        && s(&owner,"auth_type")=="oauth2" && s(&owner,"imap_secret_key").is_empty()
        && s(&owner,"imap_host").eq_ignore_ascii_case("outlook.office365.com")
        && s(&owner,"imap_security")=="ssl" && n(&owner,"imap_port")==993
        && oauth::provider(&owner)==Some("Microsoft")
        && s(&owner,"email").eq_ignore_ascii_case(actor) && store::valid_email(actor)
        && !linked(db,key)?,INVALID);
    let restored=store::setting(db,"last_restore",Value::Null)?;
    ensure!(!restored["pending_accounts"].as_array().into_iter().flatten().any(|a|
        n(a,"id")==key&&s(a,"email").eq_ignore_ascii_case(actor)),INVALID);
    Ok(owner)
}
fn relation(db:&Connection,key:i64)->Result<Value>{
    store::one(db,"SELECT * FROM shared_accounts WHERE account=?",[key]).context(CHANGED)
}
fn address(email:&str)->bool{
    store::valid_email(email) && !email.chars().any(|c|c.is_control()||c.is_whitespace())
}
fn check_target(v:&Value,email:&str)->Result<()>{
    ensure!(address(email)&&s(v,"email").eq_ignore_ascii_case(email)
        && s(v,"protocol")=="imap" && s(v,"auth_type")=="oauth2"
        && s(v,"imap_host")=="outlook.office365.com" && n(v,"imap_port")==993
        && s(v,"imap_security")=="ssl" && s(v,"imap_secret_key").is_empty()
        && s(v,"smtp_host")=="smtp.office365.com" && n(v,"smtp_port")==587
        && s(v,"smtp_security")=="starttls",CHANGED);
    Ok(())
}
pub(crate) fn parent(db:&Connection,a:&Value)->Result<Option<Value>>{
    let key=n(a,"id");
    if key<=0 || !linked(db,key)? {return Ok(None)}
    let row=relation(db,key)?;
    let parent=n(&row,"parent");
    let actor=s(&row,"actor");
    let target=s(&row,"target");
    ensure!(!on(&row["revoked"]) && !actor.eq_ignore_ascii_case(target) && on(&a["enabled"]),DENIED);
    check_target(a,target)?;
    let child=store::account(db,key)?;
    check_target(&child,target)?;
    ensure!(on(&child["enabled"]),DENIED);
    Ok(Some(principal(db,parent,actor)?))
}
fn pause(db:&Connection,key:i64)->Result<()>{
    let tx=db.unchecked_transaction()?;
    if tx.execute("UPDATE shared_accounts SET revoked=1,send_mode='none',revision=revision+1 WHERE account=? AND revoked=0",[key])?>0{
        tx.execute("UPDATE accounts SET enabled=0 WHERE id=?",[key])?;
        tx.execute("DELETE FROM settings WHERE key='default_sender' AND value=?",[key.to_string()])?;
    }
    tx.commit()?;
    Ok(())
}
fn checked<T>(db:&Connection,key:i64,outcome:Result<T>)->Result<T>{
    match outcome {
        Err(err) if err.is::<Denied>()=>{
            if key>0{pause(db,key)?;}
            bail!(DENIED)
        }
        other=>other
    }
}
fn check_inbox<T:std::io::Read+std::io::Write>(mut session:imap::Session<T>)->Result<imap::Session<T>>{
    match session.examine("INBOX"){
        Ok(_)=>Ok(session),
        Err(imap::error::Error::No(_))=>Err(Denied.into()),
        Err(err)=>Err(err.into())
    }
}
pub(crate) fn connect(store:&Store,db:&Connection,child:&Value,owner:&Value)->Result<network::MailSession>{
    crate::inbox_focus::require_online(db)?;
    ensure!(!store.access.status().locked && !on(&store::setting(db,"demo_mode",json!(false))?),INVALID);
    let token=zeroize::Zeroizing::new(oauth::access(store,owner)?);
    let result=network::connect(child,&token).and_then(check_inbox);
    let session=checked(db,n(child,"id"),result)?;
    ensure!(!store.access.status().locked,"Die App ist gesperrt.");
    if n(child,"id")>0 {ensure!(parent(db,child)?.as_ref()==Some(owner),CHANGED);}
    Ok(session)
}

fn create(target:&str)->Value{
    json!({"email":target,"name":target,"username":target,"enabled":1,"protocol":"imap",
        "imap_host":"outlook.office365.com","imap_port":993,"imap_security":"ssl",
        "smtp_host":"smtp.office365.com","smtp_port":587,"smtp_security":"starttls","auth_type":"oauth2"})
}
fn unique(db:&Connection,target:&str)->Result<()>{
    ensure!(!db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE email=? COLLATE NOCASE)",[target],|r|r.get::<_,bool>(0))?,DIFFERENT);
    Ok(())
}
fn save(db:&Connection,a:&Value,verify:impl FnOnce(&Value,&Value)->Result<()>,check:impl Fn()->Result<()>)->Result<Value>{
    let key=n(a,"id");
    let op=s(a,"op");
    let fresh=op=="link";
    ensure!(a["confirmed"]==true && ((fresh&&key==0)||(!fresh&&key>0&&matches!(op,"update"|"recheck"))),CHANGED);
    let target=s(a,"target").trim().to_lowercase();
    let actor=s(a,"actor").trim();
    let source=n(a,"parent");
    ensure!(address(&target) && !target.eq_ignore_ascii_case(actor),DIFFERENT);
    let auto=a["auto_sync"].as_bool().context(CHANGED)?;
    let notify=a["notify"].as_bool().context(CHANGED)?;
    let mode=s(a,"send_mode");
    ensure!(matches!(mode,"none"|"as"|"behalf"),CHANGED);
    let owner=principal(db,source,actor)?;
    let old=if fresh{
        unique(db,&target)?;
        Value::Null
    }else{
        let r=relation(db,key)?;
        ensure!(n(&r,"parent")==source && s(&r,"actor").eq_ignore_ascii_case(actor)
            && s(&r,"target")==target && n(a,"revision")==n(&r,"revision"),CHANGED);
        let current=store::account(db,key)?;
        check_target(&current,&target)?;
        ensure!(op=="recheck" || (!on(&r["revoked"]) && on(&current["enabled"])),DENIED);
        r
    };
    let child=create(&target);
    // Only the two switches and disabling sending can be edited without
    // contacting Microsoft. Reconnect and delegation changes are explicit.
    if fresh || op=="recheck" || (mode!="none" && s(&old,"send_mode")!=mode){
        check()?;
        checked(db,key,verify(&owner,&child))?;
    }
    check()?;
    let tx=db.unchecked_transaction()?;
    ensure!(principal(&tx,source,actor)?==owner,CHANGED);
    let account=if fresh{
        unique(&tx,&target)?;
        let key=store::save_account(&tx,&child)?;
        tx.execute("INSERT INTO shared_accounts(account,parent,actor,target,send_mode,auto_sync,notify) VALUES(?,?,?,?,?,?,?)",
            params![key,source,actor,target,mode,auto,notify])?;
        key
    }else{
        ensure!(relation(&tx,key)?==old,CHANGED);
        check_target(&store::account(&tx,key)?,&target)?;
        tx.execute("UPDATE shared_accounts SET send_mode=?,auto_sync=?,notify=?,revoked=0,revision=revision+1 WHERE account=?",
            params![mode,auto,notify,key])?;
        tx.execute("UPDATE accounts SET enabled=1 WHERE id=?",[key])?;
        if mode=="none" {tx.execute("DELETE FROM settings WHERE key='default_sender' AND value=?",[key.to_string()])?;}
        if op=="recheck"{
            let mut last=store::setting(&tx,"last_restore",Value::Null)?;
            if let Some(arr)=last["pending_accounts"].as_array_mut(){
                arr.retain(|entry|n(entry,"id")!=key);
                store::set(&tx,"last_restore",&last)?;
            }
        }
        key
    };
    check()?;
    tx.commit()?;
    Ok(json!({"id":account,"email":target,"verified":fresh || op=="recheck"}))
}
pub fn command(store:&Store,db:&Connection,a:&Value,c:&AtomicBool)->Result<Value>{
    let key=n(a,"id");
    let _guard=if key>0{Some(protocol_switch::exclusive(store,key,c)?)}else{None};
    let _owner=protocol_switch::using(store,n(a,"parent"))?;
    let check=||{
        protocol_switch::check_stop(c)?;
        ensure!(!store.access.status().locked,"Die App ist gesperrt.");
        ensure!(!on(&store::setting(db,"demo_mode",json!(false))?),"Demoprofil ist offline.");
        Ok(())
    };
    check()?;
    save(db,a,|owner,child|{
        crate::inbox_focus::require_online(db)?;
        let token=zeroize::Zeroizing::new(oauth::access(store,owner)?);
        protocol_switch::check_stop(c)?;
        let mut session=check_inbox(network::connect(child,&token)?)?;
        let _=session.logout();
        Ok(())
    },check)
}

pub(crate) fn sync_accounts(db:&Connection,key:i64,automatic:bool)->Result<Vec<Value>>{
    store::rows(db,"SELECT a.* FROM accounts a WHERE a.enabled=1 AND (?1=0 OR a.id=?1)
        AND NOT EXISTS(SELECT 1 FROM shared_accounts sa WHERE sa.account=a.id AND
         (sa.revoked<>0 OR (?2 AND sa.auto_sync=0) OR NOT EXISTS(
           SELECT 1 FROM accounts own WHERE own.id=sa.parent AND own.email=sa.actor COLLATE NOCASE AND own.enabled=1)))
        ORDER BY a.id",params![key,automatic])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_settings::Arrival;
    use base64::{engine::general_purpose::STANDARD,Engine};
    use std::{io::{Read,Write,Cursor},rc::Rc,cell::RefCell};

    fn setup()->Result<(tempfile::TempDir,Store,Connection,Value)>{
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        let key=store::save_account(&db,&create("owner@example.test"))?;
        let link=json!({"op":"link","confirmed":true,"actor":"owner@example.test","parent":key,
            "target":"team@example.test","send_mode":"none","auto_sync":false,"notify":false});
        Ok((dir,store,db,link))
    }
    fn link(db:&Connection,a:&mut Value)->Result<i64>{
        let id=n(&save(db,a,|owner,child|{
            assert_eq!(owner["email"],a["actor"]);
            assert_eq!(child["email"],a["target"]);
            assert!(child.get("id").is_none());
            Ok(())
        },||Ok(()))?,"id");
        a["id"]=id.into();
        a["op"]="update".into();
        a["revision"]=1.into();
        Ok(id)
    }

    #[test]
    fn delegated_identity_and_read_access_over_xoauth2()->Result<()>{
        struct Wire(Cursor<Vec<u8>>,Rc<RefCell<Vec<u8>>>);
        impl Read for Wire{
            fn read(&mut self,buf:&mut[u8])->std::io::Result<usize>{self.0.read(buf)}
        }
        impl Write for Wire{
            fn write(&mut self,buf:&[u8])->std::io::Result<usize>{self.1.borrow_mut().write(buf)}
            fn flush(&mut self)->std::io::Result<()>{Ok(())}
        }
        let requests=Rc::new(RefCell::new(Vec::new()));
        let mailbox=create("team@example.test");
        let probe=|response:&str|->Result<()>{
            let wire=Wire(Cursor::new(response.as_bytes().to_vec()),requests.clone());
            let session=network::authenticate_imap(imap::Client::new(wire),&mailbox,"test-grant")?;
            check_inbox(session)?;
            Ok(())
        };
        probe("+\r\na1 OK accepted\r\n* 2 EXISTS\r\na2 OK [READ-ONLY] complete\r\n")?;
        let recorded=String::from_utf8(requests.borrow().clone())?;
        let lines=recorded.lines().collect::<Vec<_>>();
        assert_eq!(lines[0],"a1 AUTHENTICATE XOAUTH2");
        assert_eq!(STANDARD.decode(lines[1])?,b"user=team@example.test\x01auth=Bearer test-grant\x01\x01");
        assert!(lines[2].contains("EXAMINE")&&lines[2].contains("INBOX"));
        assert!(probe("+\r\na1 NO rejected\r\n").unwrap_err().is::<Denied>());
        assert!(probe("+\r\na1 OK accepted\r\na2 NO forbidden\r\n").unwrap_err().is::<Denied>());
        assert!(!probe("").unwrap_err().is::<Denied>());
        Ok(())
    }

    #[test]
    fn separate_cache_sync_and_notifications()->Result<()>{
        let (_dir,profile,db,mut a)=setup()?;
        let owner=n(&a,"parent");
        let id=link(&db,&mut a)?;
        assert_ne!(id,owner);
        let child=store::account(&db,id)?;
        assert_eq!(parent(&db,&child)?.unwrap()["id"],owner);
        assert!(network::credential(&profile,&child).is_err());
        assert_eq!(sync_accounts(&db,0,true)?.len(),1);
        assert_eq!(sync_accounts(&db,id,false)?.len(),1);
        assert!(sync_accounts(&db,id,true)?.is_empty());
        let sync=|key|->Result<Value>{
            let (wire,_)=crate::tests::session(1);
            let stop=AtomicBool::new(false);
            let result=network::sync_session(&profile,&store::account(&db,key)?,wire,&stop,&|_|{})?;
            assert_eq!(result["issues"],json!([]));
            store::one(&db,"SELECT id,folder_id FROM messages WHERE account_id=? AND uid='1'",[key])
        };
        let principal=sync(owner)?;
        let shared=sync(id)?;
        assert_ne!(principal["id"],shared["id"]);
        assert_ne!(principal["folder_id"],shared["folder_id"]);
        let ids=[n(&principal,"id"),n(&shared,"id")];
        assert_eq!(Arrival::from_messages(&db,&ids)?.ids,vec![ids[0]]);
        a["notify"]=true.into();
        a["auto_sync"]=true.into();
        save(&db,&a,|_,_|panic!("settings should be local"),||Ok(()))?;
        assert_eq!(Arrival::from_messages(&db,&ids)?.count,2);
        assert_eq!(sync_accounts(&db,0,true)?.len(),2);
        assert!(save(&db,&a,|_,_|Ok(()),||Ok(())).is_err());
        let state=store::summary(&db)?;
        let row=state["accounts"].as_array().unwrap().iter().find(|r|n(r,"id")==id).unwrap();
        assert_eq!(row["shared_parent"],owner);
        assert_eq!(row["shared_revision"],2);
        assert_eq!(row["shared_notify"],1);
        assert_eq!(row["shared_auto_sync"],1);
        Ok(())
    }

    #[test]
    fn parent_change_revocation_and_explicit_recovery()->Result<()>{
        let (_dir,_profile,db,mut a)=setup()?;
        let owner=n(&a,"parent");
        a["send_mode"]="as".into();
        let id=link(&db,&mut a)?;
        let child=store::account(&db,id)?;
        assert!(check_switch(&db,id).is_err()&&check_switch(&db,owner).is_err());
        assert!(check_edit(&db,id,&child).is_err());
        assert!(check_edit(&db,owner,&create("changed@example.test")).is_err());
        db.execute("UPDATE accounts SET enabled=0 WHERE id=?",[owner])?;
        assert!(parent(&db,&child).is_err());
        assert!(sync_accounts(&db,id,false)?.is_empty());
        db.execute("UPDATE accounts SET enabled=1 WHERE id=?",[owner])?;
        assert!(checked::<()>(&db,id,Err(anyhow::anyhow!("timeout"))).is_err());
        assert!(parent(&db,&child)?.is_some());
        store::set(&db,"default_sender",&json!(id))?;
        assert!(checked::<()>(&db,id,Err(Denied.into())).is_err());
        assert!(parent(&db,&child).is_err());
        assert!(sync_accounts(&db,id,false)?.is_empty());
        assert_eq!(relation(&db,id)?["send_mode"],"none");
        assert_eq!(store::setting(&db,"default_sender",json!(0))?,0);
        a["revision"]=2.into();
        a["send_mode"]="none".into();
        assert!(save(&db,&a,|_,_|Ok(()),||Ok(())).is_err());
        a["op"]="recheck".into();
        assert!(save(&db,&a,|_,_|Err(Denied.into()),||Ok(())).is_err());
        assert_eq!(save(&db,&a,|_,_|Ok(()),||Ok(()))?["id"],id);
        assert!(parent(&db,&child)?.is_some());
        db.execute("DELETE FROM accounts WHERE id=?",[id])?;
        check_detach(&db,owner)?;
        assert!(store::account(&db,owner).is_ok());
        Ok(())
    }

    #[test]
    fn refuse_impersonation_wrong_principal_duplicate_or_unverified_link()->Result<()>{
        let (_dir,_profile,db,mut a)=setup()?;
        for (field,val) in [("actor","another@example.test"),("target","OWNER@EXAMPLE.TEST"),
            ("target","team@example.test\r\nX: test"),("send_mode","admin")]{
            let mut bad=a.clone();
            bad[field]=val.into();
            assert!(save(&db,&bad,|_,_|panic!("invalid request"),||Ok(())).is_err());
        }
        db.execute("UPDATE accounts SET auth_type='password'",[])?;
        assert!(save(&db,&a,|_,_|panic!("wrong credential"),||Ok(())).is_err());
        db.execute("UPDATE accounts SET auth_type='oauth2'",[])?;
        assert!(save(&db,&a,|_,_|Err(Denied.into()),||Ok(())).is_err());
        let step=std::cell::Cell::new(0);
        assert!(save(&db,&a,|_,_|Ok(()),||{
            step.set(step.get()+1);
            ensure!(step.get()<3,"cancelled");
            Ok(())
        }).is_err());
        assert_eq!(sync_accounts(&db,0,false)?.len(),1);
        let mut dup=a.clone();
        let child=link(&db,&mut a)?;
        dup["target"]="TEAM@example.test".into();
        assert!(save(&db,&dup,|_,_|panic!("duplicate"),||Ok(())).is_err());
        dup["target"]="other@example.test".into();
        dup["actor"]="team@example.test".into();
        dup["parent"]=child.into();
        assert!(save(&db,&dup,|_,_|panic!("delegation chain"),||Ok(())).is_err());
        Ok(())
    }
}
