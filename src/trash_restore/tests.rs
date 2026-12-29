use super::*;
use crate::{deletion, store::Store};
use rusqlite::params;

fn folder(db: &Connection, owner: Option<i64>, name: &str, kind: &str) -> Result<i64> {
    store::folder(db,owner,name,kind,None)
}
fn mail(db: &Connection, owner: Option<i64>, at: i64, unread: bool) -> Result<i64> {
    Ok(db.query_row("INSERT INTO messages(account_id,folder_id,source_key,unread)
        VALUES(?,?,?,?) RETURNING id",params![owner,at,uuid::Uuid::new_v4().to_string(),unread],|r|r.get(0))?)
}
fn location(db: &Connection,id: i64) -> Result<i64> {
    Ok(db.query_row("SELECT folder_id FROM messages WHERE id=?",[id],|r|r.get(0))?)
}
fn remove(store: &Store, db: &mut Connection, ids: &[i64]) -> Result<Value> {
    deletion::apply(store,db,&json!({"source":"selected","owner":-1,"folder":0,"op":"trash","ids":ids}))
}
fn move_to(db: &mut Connection, id: i64, target: i64) -> Result<Value> {
    move_rules::file(db,&json!({"ids":[id],"folder":target}))
}
fn undo(db: &mut Connection, receipt: &Value) -> Result<Value> {
    move_rules::undo(db,&json!({"token":receipt["token"]}))
}

#[test]
fn mixed_mailboxes_restore_each_original_and_keep_read_flags_and_remote_move() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'a@example.test'),(2,'b@example.test')",[])?;
    let a=folder(&db,Some(1),"Schule","custom")?;
    let b=folder(&db,Some(2),"Privat","custom")?;
    let local=folder(&db,None,"Belege","custom")?;
    let ids=[mail(&db,Some(1),a,true)?,mail(&db,Some(2),b,false)?,mail(&db,None,local,false)?];
    db.execute("UPDATE messages SET uid='42',uidvalidity='1' WHERE id=?",[ids[0]])?;
    let deleted=remove(&store,&mut db,&ids)?;
    assert_eq!(deleted["count"],3);
    assert_eq!(deleted["queued"],true);
    db.execute("UPDATE folders SET name='Schulpost' WHERE id=?",[a])?;
    drop(db);
    let mut db=Store::open(dir.path())?.db()?;
    let result=restore(&mut db,&json!({"ids":[ids[2],ids[0],ids[1],ids[0]]}))?;
    assert_eq!(result["ids"],json!(ids));
    assert_eq!(result["fallback"],0);
    assert_eq!(location(&db,ids[0])?,a);
    assert_eq!(location(&db,ids[1])?,b);
    assert_eq!(location(&db,ids[2])?,local);
    let states:Vec<i64>=db.prepare("SELECT unread FROM messages ORDER BY id")?.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
    assert_eq!(states,[1,0,0]);
    let target:i64=db.query_row("SELECT json_extract(payload,'$.folder_id') FROM remote_operations
        WHERE message_id=? AND operation='move'",[ids[0]],|r|r.get(0))?;
    assert_eq!(target,a);
    assert_eq!(db.query_row("SELECT count(*) FROM mail_trash_origins",[],|r|r.get::<_,i64>(0))?,0);
    Ok(())
}

#[test]
fn fallback_is_explicit_per_mailbox_and_revalidates_changed_folders_and_selection() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'family@example.test')",[])?;
    let bin=folder(&db,None,"Papierkorb","trash")?;
    let account_bin=folder(&db,Some(1),"Papierkorb","trash")?;
    let local_inbox=folder(&db,None,"Posteingang","inbox")?;
    let account_inbox=folder(&db,Some(1),"Posteingang","inbox")?;
    let original=folder(&db,None,"Temporär","custom")?;
    let known=mail(&db,None,original,false)?;
    let old=mail(&db,Some(1),account_bin,true)?;
    let changed=mail(&db,None,bin,true)?;
    remove(&store,&mut db,&[known])?;
    let ids=[known,old,changed];
    let first=restore(&mut db,&json!({"ids":ids}))?;
    assert_eq!(first["fallback"],2);
    assert_eq!(location(&db,known)?,bin);
    db.execute("DELETE FROM folders WHERE id=?",[original])?;
    store::action(&db,changed,"move",&json!(local_inbox))?;
    store::action(&db,changed,"trash",&Value::Null)?;
    let second=restore(&mut db,&json!({"ids":ids,"reviewed":first["reviewed"]}))?;
    assert_eq!(second["needsConfirmation"],true);
    assert_eq!(second["fallback"],2);
    assert_eq!(second["reviewed"].as_array().unwrap().len(),2);
    assert_eq!(location(&db,old)?,account_bin);
    let result=restore(&mut db,&json!({"ids":ids,"reviewed":second["reviewed"]}))?;
    assert_eq!(result["ids"],json!([known,old]));
    assert_eq!(result["skipped"],1);
    assert_eq!(location(&db,known)?,local_inbox);
    assert_eq!(location(&db,old)?,account_inbox);
    assert_eq!(location(&db,changed)?,bin);
    let purged=deletion::apply(&store,&mut db,&json!({"op":"purge","source":"selected","owner":-1,"folder":0,"ids":[changed]}))?;
    assert_eq!(purged["count"],1);
    assert_eq!(restore(&mut db,&json!({"ids":[changed]}))?["ids"],json!([]));
    Ok(())
}

#[test]
fn undo_follows_the_actual_predecessor_and_skips_independent_moves() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let a=folder(&db,None,"A","custom")?;
    let b=folder(&db,None,"B","custom")?;
    let c=folder(&db,None,"C","custom")?;
    let id=mail(&db,None,a,false)?;
    let first=move_to(&mut db,id,b)?;
    db.execute("UPDATE filing_entries SET prior_revision=NULL WHERE token=?",[first["token"].as_str().unwrap()])?;
    let second=move_to(&mut db,id,c)?;
    let third=remove(&store,&mut db,&[id])?;
    for (receipt,target) in [(&third,c),(&second,b),(&first,a)]{
        assert_eq!(undo(&mut db,receipt)?["ids"],json!([id]));
        assert_eq!(location(&db,id)?,target);
    }
    let stale=move_to(&mut db,id,b)?;
    store::action(&db,id,"move",&json!(c))?;
    store::action(&db,id,"move",&json!(b))?;
    let latest=remove(&store,&mut db,&[id])?;
    assert_eq!(undo(&mut db,&latest)?["ids"],json!([id]));
    let ignored=undo(&mut db,&stale)?;
    assert_eq!(ignored["skipped"],1);
    assert_eq!(location(&db,id)?,b);
    Ok(())
}

#[test]
fn origin_survives_history_limit_and_legacy_receipts_are_used_only_when_current() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let a=folder(&db,None,"Familie","custom")?;
    let b=folder(&db,None,"Schule","custom")?;
    let bin=folder(&db,None,"Papierkorb","trash")?;
    let held=mail(&db,None,a,true)?;
    let moving=mail(&db,None,a,true)?;
    remove(&store,&mut db,&[held])?;
    for index in 0..24{move_to(&mut db,moving,if index%2==0 {b} else {a})?;}
    assert_eq!(db.query_row("SELECT count(*) FROM filing_entries WHERE message=?",[held],|r|r.get::<_,i64>(0))?,0);
    assert_eq!(restore(&mut db,&json!({"ids":[held]}))?["fallback"],0);
    assert_eq!(location(&db,held)?,a);
    let legacy=move_to(&mut db,moving,bin)?;
    db.execute("DELETE FROM mail_trash_origins WHERE message=?",[moving])?;
    db.execute("UPDATE filing_entries SET prior_revision=NULL WHERE token=?",[legacy["token"].as_str().unwrap()])?;
    let result=restore(&mut db,&json!({"ids":[moving]}))?;
    assert_eq!(result["fallback"],0);
    for _ in 0..26{assert!(move_to(&mut db,moving,a)?["token"].is_null());}
    assert_eq!(undo(&mut db,&result)?["ids"],json!([moving]));
    assert_eq!(location(&db,moving)?,bin);
    Ok(())
}

#[test]
fn a_mail_in_a_trashed_subfolder_can_be_restored_and_undone() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let mut db=store.db()?;
    let sub=folder(&db,None,"Papierkorb/Alt","custom")?;
    let root=folder(&db,None,"Papierkorb","trash")?;
    db.execute("UPDATE folders SET trash_root=? WHERE id=?",params![root,sub])?;
    let id=mail(&db,None,sub,false)?;
    let before=restore(&mut db,&json!({"ids":[id]}))?;
    let restored=restore(&mut db,&json!({"ids":[id],"reviewed":before["reviewed"]}))?;
    assert_eq!(undo(&mut db,&restored)?["ids"],json!([id]));
    assert_eq!(location(&db,id)?,sub);
    Ok(())
}
