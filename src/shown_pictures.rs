//! Pass already checked reader images to a new window without another request.
//! No URLs, tickets or image data from this cache are written to the profile.
use crate::{
    images,
    store::{n, on, s, Store},
};
use anyhow::{anyhow, Result};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use uuid::Uuid;

const TTL: Duration = Duration::from_secs(15 * 60);
const MAX_ENTRIES: usize = 4;
// Legacy in-memory replies have no application size quota. Production reads from disk.
const MAX_BYTES: usize = usize::MAX;

#[derive(PartialEq, Eq)]
struct Key {
    ticket: Uuid,
    epoch: u64,
    id: i64,
    account: Option<i64>,
    path: String,
}

fn key(store: &Store, db: &Connection, a: &Value) -> Result<Option<Key>> {
    let access = store.access.status();
    let id = n(a, "id");
    let Ok(ticket) = Uuid::parse_str(s(a, "pictureTicket")) else {
        return Ok(None);
    };
    if ticket.is_nil() || access.locked || id <= 0 {
        return Ok(None);
    }
    Ok(db
        .prepare_cached(
            "SELECT m.account_id,m.raw_path FROM messages m JOIN folders f ON m.folder_id=f.id
         WHERE m.id=? AND m.body_state='full' AND m.raw_path<>'' AND f.trash_root IS NULL
           AND f.kind NOT IN ('trash','junk')",
        )?
        .query_row([id], |r| {
            Ok(Key {
                ticket,
                epoch: access.epoch,
                id,
                account: r.get(0)?,
                path: r.get(1)?,
            })
        })
        .optional()?)
}

struct Entry {
    key: Key,
    created: Instant,
    once: bool,
    bytes: usize,
    pictures: Value,
}

#[derive(Default)]
pub(crate) struct Cache(VecDeque<Entry>, Vec<DiskEntry>);
struct DiskEntry { key: Key, once: bool, touched: Instant, files: std::collections::HashMap<String,images::Downloaded> }

impl Cache {
    fn prune(&mut self, epoch: u64, now: Instant) {
        self.1.retain(|e| e.key.epoch == epoch && now.duration_since(e.touched) < TTL);
        self.0
            .retain(|e| e.key.epoch == epoch && now.duration_since(e.created) < TTL);
    }

    fn put(&mut self, key: Key, once: bool, pictures: &Value, limit: usize) {
        let created = Instant::now();
        self.prune(key.epoch, created);
        self.0.retain(|e| e.key.ticket != key.ticket);
        let Some(map) = pictures.as_object().filter(|v| !v.is_empty()) else {
            return;
        };
        let bytes = map
            .iter()
            .map(|(url, data)| url.len() + data.as_str().map_or(0, str::len))
            .sum::<usize>();
        if bytes > limit {
            return;
        }
        self.admit(
            Entry {
                key,
                created,
                once,
                bytes,
                pictures: pictures.clone(),
            },
            limit,
        );
    }

    fn admit(&mut self, entry: Entry, limit: usize) {
        let mut total = entry.bytes + self.0.iter().map(|e| e.bytes).sum::<usize>();
        while self.0.len() >= MAX_ENTRIES || total > limit {
            let Some(old) = self.0.pop_front() else {
                return;
            };
            total -= old.bytes;
        }
        self.0.push_back(entry);
    }

    fn add_batch(&mut self, key: Key, once: bool, reply: &Value, limit: usize) {
        self.prune(key.epoch, Instant::now());
        let Some(batch) = reply["pictures"].as_object().filter(|v| !v.is_empty()) else {
            return; // A failed retry must not erase already displayed images.
        };
        let Some(index) = self.0.iter().position(|e| e.key.ticket == key.ticket) else {
            self.put(key, once, &reply["pictures"], limit);
            return;
        };
        let previous = &self.0[index];
        if previous.key != key || previous.once != once {
            return; // Never transfer permission or image bytes between grants.
        }
        let mut bytes = previous.bytes;
        for (url, data) in batch {
            if let Some(old) = previous.pictures.get(url) {
                bytes -= url.len() + old.as_str().map_or(0, str::len);
            }
            bytes += url.len() + data.as_str().map_or(0, str::len);
        }
        if bytes > limit {
            return;
        }
        // Move the existing map and retain its original expiry time. Only copy
        // newly delivered images, never the failures or earlier batches.
        let mut entry = self.0.remove(index).unwrap();
        entry.bytes = bytes;
        for (url, data) in batch {
            entry.pictures[url] = data.clone();
        }
        self.admit(entry, limit);
    }
}

fn cache(store: &Store) -> Result<std::sync::MutexGuard<'_, Cache>> {
    store
        .shown_pictures
        .lock()
        .map_err(|_| anyhow!("Bildspeicher ist nicht verfügbar."))
}

pub(crate) fn load(store: &Store, db: &Connection, a: &Value) -> Result<Value> {
    // Bind before the network call. Replacement or deletion during download
    // must not associate old bytes with a different message.
    let before = key(store, db, a)?;
    if a["stream"] == true {
        let Some(original) = before else { return Ok(Value::Null); };
        let (files,failures) = images::load_files(db,a)?;
        if key(store,db,a)?.as_ref() != Some(&original) { return Ok(Value::Null); }
        let mut cache = cache(store)?;
        cache.prune(original.epoch,Instant::now());
        let once = on(&a["once"]);
        let index = if let Some(i) = cache.1.iter().position(|e| e.key.ticket == original.ticket) {
            if cache.1[i].key != original || cache.1[i].once != once { return Ok(Value::Null); }
            i
        } else {
            cache.1.push(DiskEntry {key:original,once,touched:Instant::now(),files:Default::default()});
            cache.1.len()-1
        };
        let entry = &mut cache.1[index];
        entry.touched = Instant::now();
        let mut pictures = serde_json::Map::new();
        let mut bytes = 0u64;
        for (url,file) in files {
            bytes += file.len;
            pictures.insert(url.clone(),json!({"mime":file.mime,"len":file.len}));
            entry.files.insert(url,file);
        }
        return Ok(json!({"pictures":pictures,"failures":failures,"bytes":bytes}));
    }
    let reply = images::load(db, a)?;
    if let Some(original) = before {
        if key(store, db, a)?.as_ref() != Some(&original) {
            return Ok(Value::Null);
        }
        let once = on(&a["once"]);
        if a["detailed"] == true {
            cache(store)?.add_batch(original, once, &reply, MAX_BYTES);
        } else {
            cache(store)?.put(original, once, &reply, MAX_BYTES);
        }
    }
    Ok(reply)
}

pub(crate) fn get(store: &Store, db: &Connection, a: &Value) -> Result<Value> {
    let Some(key) = key(store, db, a)? else {
        return Ok(json!({}));
    };
    // Never accept a permission override in the receiving window's request.
    let policy = images::content_policy(db, key.id)?;
    let mut cache = cache(store)?;
    let access = store.access.status();
    cache.prune(access.epoch, Instant::now());
    if access.locked || access.epoch != key.epoch {
        return Ok(json!({}));
    }
    cache.0.retain(|e| {
        e.key != key
            || (policy["links_blocked"] == false
                && !matches!(s(&policy, "folder_kind"), "junk" | "trash")
                && (e.once || policy["auto_images"] == true))
    });
    cache.1.retain(|e| e.key != key || (policy["links_blocked"] == false
        && !matches!(s(&policy,"folder_kind"),"junk"|"trash")
        && (e.once || policy["auto_images"] == true)));
    if let Some(e) = cache.1.iter_mut().find(|e| e.key == key) {
        e.touched = Instant::now();
        return Ok(Value::Object(e.files.iter().map(|(url,f)| (url.clone(),json!({"mime":f.mime,"len":f.len}))).collect()));
    }
    Ok(cache
        .0
        .iter()
        .find(|e| e.key == key)
        .map_or_else(|| json!({}), |e| e.pictures.clone()))
}

pub(crate) fn chunk(store: &Store, db: &Connection, a: &Value) -> Result<Value> {
    let Some(key) = key(store,db,a)? else {return Ok(Value::Null);};
    let policy = images::content_policy(db,key.id)?;
    let mut cache = cache(store)?;
    let access = store.access.status();
    cache.prune(access.epoch,Instant::now());
    if access.locked || access.epoch != key.epoch { return Ok(Value::Null); }
    let Some(entry) = cache.1.iter_mut().find(|e| e.key == key) else {return Ok(Value::Null);};
    if policy["links_blocked"] != false || matches!(s(&policy,"folder_kind"),"junk"|"trash")
        || (!entry.once && policy["auto_images"] != true) { return Ok(Value::Null); }
    let Some(file) = entry.files.get_mut(s(a,"url")) else {return Ok(Value::Null);};
    let Some(offset) = a["offset"].as_u64().filter(|n| *n < file.len) else {return Ok(Value::Null);};
    entry.touched = Instant::now();
    Ok(Value::String(file.chunk(offset)?))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{safe_senders, service, store};
    use std::sync::atomic::AtomicBool;

    fn request(id: i64) -> Value {
        json!({"id":id, "pictureTicket":Uuid::new_v4().to_string()})
    }

    fn session(db: &Connection) -> Result<Value> {
        db.execute(
            "INSERT INTO accounts(id,email) VALUES(1,'mail@example.test')",
            [],
        )?;
        let folder = store::folder(db, Some(1), "Posteingang", "inbox", None)?;
        for source in ["letter", "copy"] {
            db.execute(
                "INSERT INTO messages(account_id,folder_id,sender,source_key,body_state,raw_path)
                        VALUES(1,?,'post@example.test',?,'full','raw/example.eml')",
                rusqlite::params![folder, source],
            )?;
        }
        let id = db.last_insert_rowid();
        store::set(db, "mail_image_mode", &json!("never"))?;
        Ok(request(id))
    }

    fn remember(store: &Store, db: &Connection, a: &Value, once: bool) -> Result<Value> {
        let data = images::data_image(include_bytes!("../assets/logo.png")).unwrap();
        let pictures = json!({"https://example.test/ticket.png": data});
        cache(store)?.put(key(store, db, a)?.unwrap(), once, &pictures, MAX_BYTES);
        Ok(pictures)
    }

    #[test]
    fn offline_bytes_are_scoped_and_follow_permissions() -> Result<()> {
        use std::io::Write;
        let root=tempfile::tempdir()?;
        let store=Store::open(root.path())?;
        let mut db=store.db()?;
        let mut a=session(&db)?;
        let id=n(&a,"id");
        safe_senders::change(&mut db,&json!({"id":id,"kind":"domain","enabled":true}))?;
        crate::store::set(&db,"offline_bodies",&json!(true))?;
        let original=key(&store,&db,&a)?.unwrap();
        let data=include_bytes!("../assets/logo.png");
        let mut file=tempfile::tempfile()?;
        file.write_all(data)?;
        let mut picture=images::Downloaded{file,mime:"png",len:data.len() as u64};
        let url="https://invalid.invalid/never-request.png";
        images::offline::persist(&db,id,&original.path,url,&mut picture)?;
        assert!(images::offline::restore(&db,id,"other",url)?.is_none());
        assert!(images::offline::restore(&db,id+1,&original.path,url)?.is_none());
        a["urls"]=json!([url]);a["stream"]=true.into();
        let msg=load(&store,&db,&a)?;
        assert_eq!(msg["bytes"],data.len());
        safe_senders::change(&mut db,&json!({"id":id,"kind":"domain","enabled":false}))?;
        assert!(load(&store,&db,&a).is_err());
        db.execute("DELETE FROM messages WHERE id=?",[id])?;
        assert!(images::offline::restore(&db,id,&original.path,url)?.is_none());
        Ok(())
    }

    #[test]
    fn disk_chunks_are_ticket_bound_and_revocation_stops_reading() -> Result<()> {
        use std::io::Write;
        use base64::Engine;
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut db = store.db()?;
        let a = session(&db)?;
        let id = n(&a,"id");
        let grant = |enabled| json!({"id":id,"kind":"domain","enabled":enabled});
        safe_senders::change(&mut db,&grant(true))?;
        let bytes = vec![42u8; 256*1024+17];
        let mut file = tempfile::tempfile()?;
        file.write_all(&bytes)?;
        let url = "https://cdn.example.test/tile.gif";
        let original = key(&store,&db,&a)?.unwrap();
        cache(&store)?.1.push(DiskEntry {key:original,once:false,touched:Instant::now(),
            files:std::collections::HashMap::from([(url.into(),images::Downloaded {file,mime:"gif",len:bytes.len() as u64})])});
        assert_eq!(get(&store,&db,&a)?[url]["len"],bytes.len());
        let mut req = a.clone();
        req["url"]=url.into();
        req["offset"]=0.into();
        let data = chunk(&store,&db,&req)?;
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(data.as_str().unwrap())?,bytes[..256*1024]);
        req["offset"]=(256*1024).into();
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(chunk(&store,&db,&req)?.as_str().unwrap())?,bytes[256*1024..]);
        let mut other=req.clone();other["pictureTicket"]=Uuid::new_v4().to_string().into();
        assert!(chunk(&store,&db,&other)?.is_null());
        safe_senders::change(&mut db,&grant(false))?;
        assert!(chunk(&store,&db,&req)?.is_null());
        Ok(())
    }

    #[test]
    fn one_time_reader_permission_is_bound_to_profile_mail_ticket_and_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let db = store.db()?;
        let a = session(&db)?;
        let id = n(&a, "id");
        let pictures = remember(&store, &db, &a, true)?;
        let saved = service::run(
            &store.clone(),
            "shownPictures",
            &a,
            &AtomicBool::new(false),
            &|_| {},
        )?;
        assert_eq!(saved, pictures);
        assert_eq!(get(&store, &db, &request(id))?, json!({}));
        assert_eq!(
            get(&store, &db, &json!({"id":id,"pictureTicket":"bad"}))?,
            json!({})
        );
        assert_eq!(
            get(
                &store,
                &db,
                &json!({"id":id-1,"pictureTicket":a["pictureTicket"]})
            )?,
            json!({})
        );
        let reopened = Store::open(dir.path())?;
        assert_eq!(get(&reopened, &reopened.db()?, &a)?, json!({}));
        db.execute(
            "UPDATE messages SET raw_path='raw/replacement.eml' WHERE id=?",
            [id],
        )?;
        assert_eq!(get(&store, &db, &a)?, json!({}));
        db.execute("DELETE FROM messages WHERE id=?", [id])?;
        assert_eq!(get(&store, &db, &a)?, json!({}));
        Ok(())
    }

    #[test]
    fn revocation_and_spam_overrule_cached_pictures() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut db = store.db()?;
        let mut a = session(&db)?;
        let id = n(&a, "id");
        let mut grant = json!({"id":id, "kind":"domain", "enabled":true});
        safe_senders::change(&mut db, &grant)?;
        let pictures = remember(&store, &db, &a, false)?;
        assert_eq!(get(&store, &db, &a)?, pictures);
        grant["enabled"] = false.into();
        safe_senders::change(&mut db, &grant)?;
        a["once"] = true.into();
        assert_eq!(get(&store, &db, &a)?, json!({}));
        remember(&store, &db, &a, true)?;
        assert_eq!(get(&store, &db, &a)?, pictures);
        let inbox = store::folder(&db, Some(1), "Posteingang", "inbox", None)?;
        for (name, kind) in [("Spam", "junk"), ("Papierkorb", "trash")] {
            let folder = store::folder(&db, Some(1), name, kind, None)?;
            db.execute("UPDATE messages SET folder_id=? WHERE id=?", [folder, id])?;
            assert_eq!(get(&store, &db, &a)?, json!({}));
            db.execute("UPDATE messages SET folder_id=? WHERE id=?", [inbox, id])?;
        }
        crate::rules::sender_rule(&db, 1, "post@example.test", Some(true))?;
        assert_eq!(get(&store, &db, &a)?, json!({}));
        Ok(())
    }

    #[test]
    fn batches_preserve_successes_and_cannot_turn_an_automatic_grant_into_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let mut db = store.db()?;
        let a = session(&db)?;
        let id = n(&a, "id");
        let grant = |enabled| json!({"id":id, "kind":"domain", "enabled":enabled});
        safe_senders::change(&mut db, &grant(true))?;
        let first = json!({"pictures":{"a":"123"},"failures":{"b":"timeout"}});
        let next = json!({"pictures":{"b":"45"},"failures":{}});
        let failed = json!({"pictures":{},"failures":{"c":"format"}});
        let add = |once, reply: &Value| -> Result<()> {
            cache(&store)?.add_batch(key(&store, &db, &a)?.unwrap(), once, reply, MAX_BYTES);
            Ok(())
        };
        add(false, &first)?;
        add(false, &failed)?;
        assert_eq!(get(&store, &db, &a)?, first["pictures"]);
        add(true, &next)?;
        assert_eq!(get(&store, &db, &a)?, first["pictures"]);
        add(false, &next)?;
        assert_eq!(get(&store, &db, &a)?, json!({"a":"123","b":"45"}));
        safe_senders::change(&mut db, &grant(false))?;
        assert_eq!(get(&store, &db, &a)?, json!({}));
        Ok(())
    }

    #[test]
    fn batch_updates_respect_identity_original_expiry_and_byte_budget() {
        let ticket = Uuid::new_v4();
        let key = |id| Key {
            ticket,
            id,
            epoch: 1,
            account: Some(1),
            path: "raw/example.eml".into(),
        };
        let mut cache = Cache::default();
        cache.add_batch(key(1), true, &json!({"pictures":{"a":"123"}}), 6);
        let created = cache.0[0].created;
        cache.add_batch(key(2), true, &json!({"pictures":{"b":"2"}}), 6);
        cache.add_batch(key(1), true, &json!({"pictures":{"c":"45"}}), 6);
        assert_eq!(cache.0[0].pictures, json!({"a":"123"}));
        cache.add_batch(key(1), true, &json!({"pictures":{"a":"1","c":"45"}}), 6);
        assert_eq!(cache.0.len(), 1);
        assert_eq!(cache.0[0].bytes, 5);
        assert_eq!(cache.0[0].pictures, json!({"a":"1","c":"45"}));
        cache.prune(1, created + TTL);
        assert!(cache.0.is_empty());
    }

    #[test]
    fn evict_by_count_age_epoch_and_encoded_size() {
        let key = |id| Key {
            ticket: Uuid::new_v4(),
            id,
            epoch: 1,
            account: None,
            path: "raw/example.eml".into(),
        };
        let mut cache = Cache::default();
        for id in 1..=5 {
            cache.put(key(id), false, &json!({"abc":"123"}), MAX_BYTES);
        }
        assert_eq!(cache.0.len(), 4);
        assert_eq!(cache.0.front().unwrap().key.id, 2);
        cache.put(key(6), false, &json!({}), MAX_BYTES);
        assert_eq!(cache.0.len(), 4);
        cache.put(key(7), false, &json!({"abc":"123"}), 12);
        assert_eq!(cache.0.len(), 2);
        cache.put(key(8), false, &json!({"abc":"123"}), 5);
        assert_eq!(cache.0.len(), 2);
        let now = cache.0.back().unwrap().created;
        cache.prune(1, now + TTL);
        assert!(cache.0.is_empty());
        cache.put(key(9), false, &json!({"abc":"123"}), MAX_BYTES);
        cache.prune(2, Instant::now());
        assert!(cache.0.is_empty());
    }
}
