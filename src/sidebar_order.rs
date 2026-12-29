use crate::store;
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::collections::HashSet;

pub const KEY: &str = "sidebar_order";

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Folders,
    Labels,
    Mailboxes,
}

impl Group {
    fn name(self) -> &'static str {
        match self {
            Self::Folders => "folders",
            Self::Labels => "labels",
            Self::Mailboxes => "mailboxes",
        }
    }

    fn items(self, db: &Connection, saved: &Value) -> Result<Vec<i64>> {
        let sql = match self {
            Self::Folders => "SELECT v.folder_id FROM folder_favorites v JOIN folders f ON f.id=v.folder_id WHERE f.trash_root IS NULL ORDER BY v.position,v.folder_id",
            Self::Labels => "SELECT id FROM favorite_labels ORDER BY name COLLATE SIONI_NAME,id",
            Self::Mailboxes => "SELECT id FROM accounts ORDER BY id",
        };
        let mut query = db.prepare_cached(sql)?;
        let mut initial = query.query_map([], |row| row.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
        // Zero denotes the aggregate favorite, or the local mailbox in the account list.
        if self == Self::Mailboxes { initial.push(0); } else { initial.insert(0, 0); }
        let mut remaining: HashSet<i64> = initial.iter().copied().collect();
        let mut result = Vec::with_capacity(initial.len());
        if let Some(previous) = saved[self.name()].as_array() {
            for id in previous.iter().filter_map(Value::as_i64) {
                if remaining.remove(&id) { result.push(id); }
            }
        }
        result.extend(initial.into_iter().filter(|id| remaining.contains(id)));
        Ok(result)
    }
}

fn read(db: &Connection) -> Result<Value> {
    let saved = store::setting(db, KEY, json!({}))?;
    ensure!(saved.is_object(), "Die gespeicherte Reihenfolge ist ungültig.");
    Ok(saved)
}

fn write(db: &Connection, saved: &mut Value) -> Result<()> {
    let revision = saved["revision"].as_u64().unwrap_or(0);
    saved["revision"] = revision.checked_add(1).context("Die Reihenfolge konnte nicht gespeichert werden.")?.into();
    store::set(db, KEY, saved)
}

fn save_group(db: &Connection, group: Group, saved: &mut Value, ids: &[i64]) -> Result<()> {
    if group == Group::Folders {
        let mut update = db.prepare_cached("UPDATE folder_favorites SET position=? WHERE folder_id=?")?;
        for (position, &id) in ids.iter().enumerate() {
            if id != 0 { update.execute(params![position as i64, id])?; }
        }
    }
    saved[group.name()] = json!(ids);
    write(db, saved)
}

pub(crate) fn label_order(db: &Connection) -> Result<Vec<i64>> {
    Group::Labels.items(db, &read(db)?)
}

pub(crate) fn restore_labels(db: &Connection, imported: &[i64]) -> Result<()> {
    let mut saved = read(db)?;
    let mut order: Vec<i64> = saved["labels"].as_array().into_iter().flatten().filter_map(Value::as_i64).collect();
    let mut seen: HashSet<i64> = order.iter().copied().collect();
    order.extend(imported.iter().copied().filter(|id| seen.insert(*id)));
    if saved["labels"] != json!(order) {
        save_group(db, Group::Labels, &mut saved, &order)?;
    }
    Ok(())
}

pub fn move_item(db: &mut Connection, args: &Value) -> Result<Value> {
    if let Some(key) = args["group"].as_str().filter(|v|v.starts_with("siblings/")) {
        return reorder_siblings(db, args, key);
    }
    let group = match args["group"].as_str() {
        Some("folders") => Group::Folders,
        Some("labels") => Group::Labels,
        Some("mailboxes") => Group::Mailboxes,
        _ => bail!("Unbekannter Bereich der Seitenleiste."),
    };
    let source = args["id"].as_i64().context("Eintrag fehlt.")?;
    let target = args["target"].as_i64().context("Zieleintrag fehlt.")?;
    let after = match args["side"].as_str() {
        Some("before") => false,
        Some("after") => true,
        _ => bail!("Ungültige Einfügeposition."),
    };
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut saved = read(&tx)?;
    let mut ids = group.items(&tx, &saved)?;
    let find = |id| ids.iter().position(|&entry| entry == id).context("Der Eintrag ist inzwischen aus diesem Bereich entfernt worden.");
    let from = find(source)?;
    let to = find(target)?;
    if from != to {
        let insertion = to + usize::from(after) - usize::from(from < to);
        if from != insertion {
            ids.remove(from);
            ids.insert(insertion, source);
            save_group(&tx, group, &mut saved, &ids)?;
        }
    }
    tx.commit()?;
    Ok(saved)
}

// The older context menu and drag-and-drop write the same order in the caller's transaction.
pub fn step_folder(db: &Connection, id: i64, up: bool) -> Result<()> {
    let mut saved = read(db)?;
    let mut ids = Group::Folders.items(db, &saved)?;
    if let Some(at) = ids.iter().position(|&entry| entry == id) {
        let next = if up { at.saturating_sub(1) } else { (at + 1).min(ids.len() - 1) };
        if at != next {
            ids.swap(at, next);
            save_group(db, Group::Folders, &mut saved, &ids)?;
        }
    }
    Ok(())
}

pub fn forget_folder(db: &Connection, id: i64) -> Result<()> {
    let mut saved = read(db)?;
    if let Some(folders) = saved["folders"].as_array_mut() {
        let old_len = folders.len();
        folders.retain(|item| item.as_i64() != Some(id));
        if folders.len() != old_len { write(db, &mut saved)?; }
    }
    Ok(())
}


// Contact-list IDs can be reused after deletion. A foreign key keeps a new
// list from accidentally inheriting a pin or appearing in an old shortcut.
pub(crate) fn favorite_lists(db:&Connection) -> Result<Vec<Value>> {
    let present:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='favorite_contact_lists')",
        [],|r|r.get(0))?;
    if !present {return Ok(Vec::new());}
    let mut favorites = store::rows(db,"SELECT l.id,l.name FROM favorite_contact_lists f
        JOIN contact_lists l ON l.id=f.list_id ORDER BY l.name COLLATE SIONI_NAME,l.id",[])?;
    if !favorites.is_empty() {
        let counts = crate::productivity::lists(db)?.into_iter().map(|list|
            (store::n(&list,"id"), list["members"].as_array().map_or(0,Vec::len))
        ).collect::<std::collections::HashMap<_,_>>();
        for row in &mut favorites {
            row["members"] = json!(counts.get(&store::n(row,"id")).copied().unwrap_or(0));
        }
    }
    Ok(favorites)
}

pub(crate) fn favorite_list(db:&Connection, id:i64, favorite:bool) -> Result<()> {
    ensure!(db.query_row("SELECT EXISTS(SELECT 1 FROM contact_lists WHERE id=?)",[id],|r|r.get::<_,bool>(0))?,
        "Kontaktliste fehlt.");
    db.execute_batch("CREATE TABLE IF NOT EXISTS favorite_contact_lists(
        list_id INTEGER PRIMARY KEY REFERENCES contact_lists(id) ON DELETE CASCADE)")?;
    if favorite {
        db.execute("INSERT OR IGNORE INTO favorite_contact_lists(list_id) VALUES(?)",[id])?;
    } else {
        db.execute("DELETE FROM favorite_contact_lists WHERE list_id=?",[id])?;
    }
    Ok(())
}

pub fn options(db:&mut Connection, args:&Value) -> Result<Value> {
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut saved=read(&tx)?;
    let flag=|| args["value"].as_bool().context("Ungültige Auswahl.");
    match store::s(args,"op") {
        "hidePane" => saved["hidePane"]=flag()?.into(),
        "hideFavorites" => saved["hideFavorites"]=flag()?.into(),
        "contactList" => favorite_list(&tx,store::n(args,"id"),flag()?)?,
        "resetOrder" => {
            let owner=args["account"].as_u64().context("Postfach fehlt.")?;
            let prefix=format!("siblings/{owner}/");
            if let Some(map)=saved["branches"].as_object_mut() {
                map.retain(|key,_|!key.starts_with(&prefix));
            }
        }
        _=>bail!("Unbekannter Bereich der Seitenleiste."),
    }
    write(&tx,&mut saved)?;
    tx.commit()?;
    Ok(saved)
}

const STALE:&str="Die Ordnerliste hat sich geändert. Bitte erneut sortieren.";

// Mirror the folder pane's nearest visible ancestor calculation. Comparing all
// siblings rejects stale lists and moves across accounts, parents or the trash.
// No folder rows, paths or server jobs are changed by an ordering operation.
fn siblings(db:&Connection, owner:i64, parent:i64) -> Result<HashSet<i64>> {
    use crate::store::{s,n};
    let mut folders=store::rows(db,"SELECT id,name,remote_name,kind,coalesce(delimiter,'/') AS sep
        FROM folders WHERE coalesce(account_id,0)=? AND trash_root IS NULL
        AND id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
        ORDER BY id",[owner])?;
    for f in &mut folders {
        if let Some(wire)=f["remote_name"].as_str() {f["name"]=crate::network::decode_folder(wire).into();}
    }
    let paths:std::collections::HashMap<&str,i64>=folders.iter().map(|f|(s(f,"name"),n(f,"id"))).collect();
    let mut ids=HashSet::new();
    for f in &folders {
        let path=s(f,"name");
        let sep=s(f,"sep");
        let mut ancestor=0;
        if s(f,"kind")=="custom" && !sep.is_empty() {
            for (at,_) in path.rmatch_indices(sep) {
                if at>0 {
                    if let Some(&id)=paths.get(&path[..at]) {ancestor=id;break;}
                }
            }
        }
        if ancestor==parent {ids.insert(n(f,"id"));}
    }
    // Before the first queued mail, the outbox may still be a virtual row.
    if parent==0 && owner>0 && !folders.iter().any(|f|s(f,"kind")=="outbox") {ids.insert(0);}
    Ok(ids)
}

fn reorder_siblings(db:&mut Connection,args:&Value,key:&str) -> Result<Value> {
    let (a,b)=key.strip_prefix("siblings/").and_then(|v|v.split_once('/')).context(STALE)?;
    let (owner,parent)=(a.parse::<i64>()?,b.parse::<i64>()?);
    ensure!(owner>=0 && parent>=0 && key==format!("siblings/{owner}/{parent}"),STALE);
    let source=args["id"].as_i64().context(STALE)?;
    let target=args["target"].as_i64().context(STALE)?;
    let after=match store::s(args,"side") {"before"=>false,"after"=>true,_=>bail!(STALE)};
    let tx=db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut saved=read(&tx)?;
    let mut actual=siblings(&tx,owner,parent)?;
    let initial=args["order"].as_array().context(STALE)?;
    ensure!(actual.len()==initial.len() && initial.iter().all(|v|v.as_i64().is_some_and(|id|actual.remove(&id))),STALE);
    // Keep an intervening move from another window. Only new siblings inherit
    // the UI's default ordering (localized name sort plus standard folders).
    let mut ids=Vec::with_capacity(initial.len());
    let mut remaining:HashSet<i64>=initial.iter().filter_map(Value::as_i64).collect();
    if let Some(prior)=saved["branches"][key].as_array() {
        ids.extend(prior.iter().filter_map(Value::as_i64).filter(|id|remaining.remove(id)));
    }
    ids.extend(initial.iter().filter_map(Value::as_i64).filter(|id|remaining.remove(id)));
    ensure!(source!=target && ids.contains(&source),STALE);
    ids.retain(|id|*id!=source);
    let destination=ids.iter().position(|id|*id==target).context(STALE)?;
    ids.insert(destination+usize::from(after),source);
    if !saved["branches"].is_object(){saved["branches"]=json!({});}
    saved["branches"][key]=json!(ids);
    write(&tx,&mut saved)?;
    tx.commit()?;
    Ok(saved)
}

#[cfg(test)]
mod folder_pane_tests {
    use super::*;
    #[test]
    fn sibling_order_is_local_scoped_and_persistent() -> Result<()> {
        let tmp=tempfile::tempdir()?;
        let store=store::Store::open(tmp.path())?;
        let mut db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(3,'a@example.test'),(4,'b@example.test');
            INSERT INTO folders(id,account_id,name,remote_name,delimiter) VALUES
            (701,3,'A','A','.'),(702,3,'B','B','.'),(703,3,'A.C','A.C','.'),
            (704,3,'A.D','A.D','.'),(705,4,'E','E','.');")?;
        let mut args=json!({"group":"siblings/3/701","id":704,"target":703,"side":"before","order":[703,704]});
        assert_eq!(move_item(&mut db,&args)?["branches"]["siblings/3/701"],json!([704,703]));
        for (target,order) in [(701,vec![701,704]), (705,vec![704,705]),(703,vec![703,703])] {
            args["target"]=target.into();args["order"]=json!(order);
            assert!(move_item(&mut db,&args).is_err());
        }
        let root=json!({"group":"siblings/3/0","id":702,"target":701,"side":"before","order":[0,701,702]});
        assert_eq!(move_item(&mut db,&root)?["branches"]["siblings/3/0"],json!([0,702,701]));
        options(&mut db,&json!({"op":"hidePane","value":true}))?;
        options(&mut db,&json!({"op":"hideFavorites","value":true}))?;
        drop(db);
        let mut db=store.db()?;
        let saved=read(&db)?;
        assert_eq!(saved["hidePane"],true);
        assert_eq!(saved["hideFavorites"],true);
        assert_eq!(saved["branches"]["siblings/3/701"],json!([704,703]));
        let snapshot=options(&mut db,&json!({"op":"resetOrder","account":3}))?;
        assert_eq!(snapshot["branches"],json!({}));
        assert_eq!(db.query_row("SELECT remote_name FROM folders WHERE id=704",[],|r|r.get::<_,String>(0))?,"A.D");
        assert_eq!(db.query_row("SELECT count(*) FROM folder_jobs",[],|r|r.get::<_,i64>(0))?,0);
        Ok(())
    }
    #[test]
    fn pinned_lists_follow_renames_and_never_rebind_to_reused_ids() -> Result<()> {
        let tmp=tempfile::tempdir()?;
        let store=store::Store::open(tmp.path())?;
        let db=store.db()?;
        let list=json!({"name":"Familie","members":["a@test.example","b@test.example"],"favorite":true});
        let id=crate::productivity::save_list(&db,&list)?;
        assert_eq!(favorite_lists(&db)?[0]["members"],2);
        crate::productivity::save_list(&db,&json!({"id":id,"name":"Team","members":["c@test.example"]}))?;
        assert_eq!(favorite_lists(&db)?,vec![json!({"id":id,"name":"Team","members":1})]);
        db.execute("DELETE FROM contact_lists WHERE id=?",[id])?;
        db.execute("INSERT INTO contact_lists(id,name) VALUES(?,'Schule')",[id])?;
        assert!(favorite_lists(&db)?.is_empty());
        Ok(())
    }
    #[test]
    fn shared_favorites_bind_to_wire_and_account() -> Result<()> {
        let tmp=tempfile::tempdir()?;
        let store=store::Store::open(tmp.path())?;
        let db=store.db()?;
        db.execute_batch("INSERT INTO accounts(id,email,enabled,protocol) VALUES(3,'a@example.test',1,'imap');
            INSERT INTO folders(id,account_id,name,remote_name) VALUES(701,3,'Team','Shared/Team');")?;
        let mut args=json!({"id":701,"sharedWire":"Shared/Team","account":4,"op":"add"});
        assert!(crate::folder_navigation::favorite(&db,&args).is_err());
        args["account"]=3.into();args["sharedWire"]="Shared/Old".into();
        assert!(crate::folder_navigation::favorite(&db,&args).is_err());
        args["sharedWire"]="Shared/Team".into();
        crate::folder_navigation::favorite(&db,&args)?;
        assert_eq!(db.query_row("SELECT count(*) FROM folder_favorites WHERE folder_id=701",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }
}
