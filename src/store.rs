pub(crate) mod organization;
use anyhow::{anyhow, bail, ensure, Context, Result};
use rusqlite::{
    params, params_from_iter,
    types::{Value as Sql, ValueRef},
    Connection, OptionalExtension, Params,
};
use serde_json::{json, Map, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum UiTheme {
    Dark,
    Ultrablack,
    Amber,
    Silver,
    Stone,
    #[default]
    Graphite,
    Midnight,
    Sage,
    Emerald,
    Copper,
    Ocean,
    Arctic,
    Porcelain,
}

pub const FOLDERS: &[(&str, &str)] = &[
    ("Posteingang", "inbox"),
    ("Entwürfe", "drafts"),
    ("Gesendet", "sent"),
    ("Archiv", "archive"),
    ("Spam", "junk"),
    ("Papierkorb", "trash"),
];
pub fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}
pub fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn n(v: &Value, k: &str) -> i64 {
    v[k].as_i64()
        .or_else(|| v[k].as_str()?.parse().ok())
        .unwrap_or(0)
}
pub fn on(v: &Value) -> bool {
    v.as_bool()
        .unwrap_or_else(|| v.as_i64().is_some_and(|v| v != 0))
}
pub fn sql(v: &Value) -> Sql {
    match v {
        Value::String(s) => s.clone().into(),
        Value::Bool(b) => (*b as i64).into(),
        Value::Number(n) => Sql::Integer(n.as_i64().unwrap_or(0)),
        Value::Null => Sql::Null,
        a => a.to_string().into(),
    }
}
pub fn rows(conn: &Connection, query: &str, args: impl Params) -> Result<Vec<Value>> {
    let mut st = conn.prepare_cached(query)?;
    let cols: Vec<_> = st.column_names().iter().map(|v| v.to_string()).collect();
    let mut cursor = st.query(args)?;
    let mut result = Vec::new();
    while let Some(r) = cursor.next()? {
        let mut map = Map::new();
        for (i, name) in cols.iter().enumerate() {
            let val = match r.get_ref(i)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(x) => x.into(),
                ValueRef::Real(x) => json!(x),
                ValueRef::Text(x) => String::from_utf8_lossy(x).into_owned().into(),
                ValueRef::Blob(_) => bail!("Unerwartetes Binärfeld"),
            };
            map.insert(name.clone(), val);
        }
        result.push(Value::Object(map));
    }
    Ok(result)
}
pub fn one(db: &Connection, q: &str, a: impl Params) -> Result<Value> {
    rows(db, q, a)?
        .into_iter()
        .next()
        .ok_or_else(|| anyhow!("Eintrag nicht gefunden."))
}
pub fn setting(db: &Connection, key: &str, fallback: Value) -> Result<Value> {
    let value: Option<String> = db
        .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
            r.get(0)
        })
        .optional()?;
    Ok(match value {
        Some(v) => serde_json::from_str(&v).context("Gespeicherte Einstellung ist ungültig")?,
        None => fallback,
    })
}
pub fn ui_theme(db: &Connection) -> Result<UiTheme> {
    let raw: Option<String> = db.query_row("SELECT value FROM settings WHERE key='ui_theme'", [], |row| row.get(0)).optional()?;
    Ok(raw.and_then(|value| serde_json::from_str(&value).ok()).unwrap_or_default())
}
pub fn set(db: &Connection, key: &str, value: &Value) -> Result<()> {
    db.execute("INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",params![key,value.to_string()])?;
    Ok(())
}
#[derive(Clone)]
pub struct Store {
    pub root: PathBuf,
    pub access: std::sync::Arc<crate::app_lock::Session>,
    pub ready_restore: std::sync::Arc<std::sync::Mutex<Option<crate::backup::PreparedRestore>>>,
    pub sender_photos: std::sync::Arc<std::sync::Mutex<crate::contact_photo::SenderDirectory>>,
    pub shown_pictures: std::sync::Arc<std::sync::Mutex<crate::shown_pictures::Cache>>,
}
impl Store {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let root = root.canonicalize()?;
        for d in ["raw", "attachments"] {
            fs::create_dir_all(root.join(d))?;
        }
        crate::vault20::prepare(&root)?;
        let me = Self { root, access: Default::default(), ready_restore: Default::default(), sender_photos: Default::default(), shown_pictures: Default::default() };
        let mut db = me.db()?;
        db.pragma_update(None, "journal_mode", "WAL")?;
        let tx = db.transaction()?;
        tx.execute_batch(include_str!("schema.sql"))?;
        tx.execute_batch(crate::mail_polls::SCHEMA)?;
        crate::inbox_focus::initialize(&tx)?;
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('thread_queue_initialized','true')", [])? == 1 {
            tx.execute("INSERT OR IGNORE INTO pending_thread_index(message_id) SELECT m.id FROM messages m
                WHERE NOT EXISTS(SELECT 1 FROM thread_members t WHERE t.message_id=m.id)", [])?;
        }
        tx.execute_batch(crate::app_lock::SCHEMA)?;
        for (table, col, ty) in [
            ("quick_steps", "preset_label", "INTEGER NOT NULL DEFAULT 0"),
            ("calendar_share_cache", "extent", "TEXT"),
            ("inline_replies","options","TEXT NOT NULL DEFAULT '{}'"),
            ("inline_replies", "html", "TEXT NOT NULL DEFAULT ''"),
            ("reminder_entries", "popup_shown", "INTEGER NOT NULL DEFAULT 0"),
            ("events","series_origin","INTEGER"),
            ("events","local_calendar","INTEGER REFERENCES local_calendars(id) ON DELETE SET NULL"),
            ("accounts", "protocol", "TEXT NOT NULL DEFAULT 'imap'"),
            ("accounts", "protect_incoming", "INTEGER NOT NULL DEFAULT 1"),
            ("accounts", "local_read_status", "INTEGER NOT NULL DEFAULT 0"),
            ("accounts", "pop_username", "TEXT NOT NULL DEFAULT ''"),
            ("accounts", "pop_secret_key", "TEXT NOT NULL DEFAULT ''"),
            ("accounts", "imap_secret_key", "TEXT NOT NULL DEFAULT ''"),
            ("accounts", "imap_username", "TEXT NOT NULL DEFAULT ''"),
            ("folders", "delimiter", "TEXT"),
            ("import_upload_control", "last_action", "TEXT NOT NULL DEFAULT ''"),
            ("import_server_folders", "paused", "INTEGER NOT NULL DEFAULT 0"),
            ("folders", "trash_root", "INTEGER"),
            ("folders", "imported_inbox", "INTEGER NOT NULL DEFAULT 0"),
            ("folders", "imported_role", "TEXT"),
            ("messages", "opened_at", "INTEGER"),
            ("messages", "hold_unread", "INTEGER NOT NULL DEFAULT 0"),
            ("messages", "read_origin", "TEXT"),
            ("messages", "read_origin_at", "INTEGER"),
            ("accounts", "mail_color", "TEXT NOT NULL DEFAULT ''"),
            ("messages", "bcc", "TEXT NOT NULL DEFAULT ''"),
            ("messages", "filing_revision", "INTEGER NOT NULL DEFAULT 0"),
            ("messages", "read_revision", "INTEGER NOT NULL DEFAULT 0"),
            ("messages", "remote_folder_id", "INTEGER"),
            ("messages", "move_digest", "TEXT NOT NULL DEFAULT ''"),
            ("messages", "body_state", "TEXT NOT NULL DEFAULT 'full'"),
            ("messages", "body_note", "TEXT NOT NULL DEFAULT ''"),
            ("messages", "attachment_checked", "INTEGER NOT NULL DEFAULT 0"),
            ("messages", "protected_parts", "INTEGER"),
            ("attachments", "is_attachment", "INTEGER NOT NULL DEFAULT 1"),
            ("tasks", "source_key", "TEXT"),
            ("rules", "owner", "INTEGER NOT NULL DEFAULT -1"),
            ("rules", "exceptions", "TEXT NOT NULL DEFAULT '[]'"),
            ("messages", "rule_queue", "TEXT NOT NULL DEFAULT ''"),
            ("messages", "rule_hit", "INTEGER NOT NULL DEFAULT 0"),
            ("contacts", "raw_vcard", "TEXT NOT NULL DEFAULT ''"),
            ("contacts", "source_key", "TEXT"),
            ("contacts", "metadata", "TEXT NOT NULL DEFAULT '{}'"),
            ("events", "ical_raw", "TEXT NOT NULL DEFAULT ''"),
            ("events", "recurrence", "TEXT NOT NULL DEFAULT ''"),
            ("events", "source_key", "TEXT"),
            ("events", "metadata", "TEXT NOT NULL DEFAULT '{}'"),
            ("events", "show_as", "TEXT NOT NULL DEFAULT ''"),
            ("events", "in_person", "INTEGER"),
            ("events", "calendar_private", "INTEGER"),
            ("events", "travel_before", "INTEGER NOT NULL DEFAULT 0"),
            ("events", "followup_minutes", "INTEGER NOT NULL DEFAULT 0"),
            ("events", "privacy133", "TEXT NOT NULL DEFAULT ''"),
            ("events", "travel_after", "INTEGER NOT NULL DEFAULT 0"),
            ("events", "preparation", "INTEGER NOT NULL DEFAULT 0"),
            ("events", "meeting_type", "TEXT NOT NULL DEFAULT ''"),
            ("events", "category", "TEXT NOT NULL DEFAULT ''"),
            ("events", "priority", "INTEGER NOT NULL DEFAULT 0 CHECK(priority BETWEEN 0 AND 9)"),
        ] {
            let exists: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info(?) WHERE name=?)",
                params![table, col],
                |r| r.get(0),
            )?;
            if !exists {
                tx.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {ty}"))?;
                if table == "quick_steps" && col == "preset_label" {
                    crate::workflows::identify_original_steps(&tx)?;
                }
                if table == "calendar_share_cache" && col == "extent" {
                    tx.execute("UPDATE calendar_shares SET prepared_revision=-1 WHERE side='owner' AND phase='active'", [])?;
                }
                if table == "events" && col == "priority" {
                    crate::transfer::restore_event_priorities(&tx)?;
                }
                if col == "is_attachment" {
                    tx.execute_batch("CREATE INDEX IF NOT EXISTS message_attachment_lookup ON attachments(message_id);
                        UPDATE attachments SET is_attachment=0 WHERE content_id<>'' AND (lower(content_type) LIKE 'image/%' OR lower(content_type) IN ('text/html','text/css','text/plain'));
                        UPDATE messages SET has_attachments=EXISTS(SELECT 1 FROM attachments a WHERE a.message_id=messages.id AND a.is_attachment=1)
                            WHERE body_state='full' AND id IN (SELECT message_id FROM attachments);
                        INSERT OR IGNORE INTO pending_attachment_review(message_id)
                            SELECT DISTINCT a.message_id FROM attachments a JOIN messages m ON m.id=a.message_id
                            WHERE m.body_state='full' AND m.raw_path<>'' AND (a.content_id<>'' OR lower(a.content_type) LIKE 'image/%' OR lower(a.content_type) LIKE 'text/%');
                        UPDATE messages SET has_attachments=0 WHERE body_state='headers' AND has_attachments<>0;")?;
                }
            }
        }
        tx.execute_batch("CREATE INDEX IF NOT EXISTS events_calendar_uid ON events(local_calendar,uid);
            CREATE INDEX IF NOT EXISTS events_uid ON events(uid);
            CREATE INDEX IF NOT EXISTS events_source_key ON events(source_key)")?;
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('read_receipts_migrated','true')",[])?==1 {
            tx.execute_batch("UPDATE messages SET opened_at=read_origin_at WHERE read_origin='reader' AND read_origin_at IS NOT NULL AND opened_at IS NULL;
                        UPDATE settings SET value='\"open\"' WHERE key='read_mark_mode' AND value='\"preview\"';
                        UPDATE accounts SET protect_incoming=1 WHERE protect_incoming=0;
                        CREATE TEMP TABLE obsolete_read_jobs AS SELECT q.id,q.message_id FROM remote_operations q
                        JOIN messages m ON m.id=q.message_id JOIN folders f ON f.id=m.folder_id WHERE q.operation='flag_unread'
                        AND CASE WHEN json_valid(q.payload) THEN json_extract(q.payload,'$.value') END=0 AND m.opened_at IS NULL AND f.kind NOT IN ('sent','drafts','outbox');
                        DELETE FROM remote_operations WHERE id IN (SELECT id FROM obsolete_read_jobs);
                        UPDATE messages SET sync_state='synced' WHERE sync_state='pending' AND id IN (SELECT message_id FROM obsolete_read_jobs)
                        AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id);
                        DROP TABLE obsolete_read_jobs;")?;
        }
        tx.execute_batch("CREATE TRIGGER IF NOT EXISTS remove_account_mail_rules AFTER DELETE ON accounts BEGIN DELETE FROM rules WHERE owner=OLD.id; END;")?;
        tx.execute_batch("CREATE INDEX IF NOT EXISTS message_remote_identity ON messages(COALESCE(remote_folder_id,folder_id),uidvalidity,uid) WHERE uid IS NOT NULL;
          CREATE INDEX IF NOT EXISTS incomplete_folder_messages ON messages(folder_id,account_id) WHERE body_state='headers';
          CREATE INDEX IF NOT EXISTS message_attachment_lookup ON attachments(message_id);
          CREATE INDEX IF NOT EXISTS message_pending_lookup ON remote_operations(message_id,operation);
          CREATE INDEX IF NOT EXISTS message_folder_counts ON messages(folder_id,unread);
          CREATE INDEX IF NOT EXISTS message_raw_lookup ON messages(raw_path,folder_id);")?;
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('import_folder_roles_migrated','true')",[])?==1 {
            crate::transfer::restore_archive_inboxes(&tx)?;
        }
        tx.execute_batch("CREATE VIEW IF NOT EXISTS inbox_folders AS
            SELECT id FROM folders WHERE trash_root IS NULL AND (kind='inbox' OR (account_id IS NULL AND kind='custom' AND imported_inbox=1))
            AND id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)")?;
        tx.execute_batch("CREATE VIEW IF NOT EXISTS configured_inboxes AS
            SELECT (SELECT f.id FROM folders f JOIN inbox_folders i ON i.id=f.id
                    WHERE f.account_id=a.id AND f.kind='inbox'
                    ORDER BY coalesce(f.remote_name,'')='',f.id LIMIT 1) AS id FROM accounts a")?;
        tx.execute_batch("CREATE VIEW IF NOT EXISTS mailbox_read_folders AS
            WITH excluded AS (
                SELECT f.id,f.account_id,f.name,f.remote_name,f.delimiter FROM folders f
                WHERE f.kind IN ('junk','trash','drafts','sent','outbox') OR f.trash_root IS NOT NULL
                    OR f.id IN (SELECT folder FROM hidden_outlook_folders)
                    OR f.imported_role IN ('junk','trash','drafts','sent','outbox')
            )
            SELECT f.id FROM folders f WHERE f.id NOT IN(SELECT source FROM import_folder_merges)
              AND NOT EXISTS (SELECT 1 FROM excluded p WHERE p.account_id IS f.account_id AND
                (f.id=p.id OR (p.remote_name IS NOT NULL AND p.remote_name<>'' AND p.delimiter<>''
                 AND substr(f.remote_name,1,length(p.remote_name)+length(p.delimiter))=p.remote_name||p.delimiter)
                 OR (p.name<>'' AND substr(f.name,1,length(p.name)+1)=p.name||'/')) )")?;
        let old_fts: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='messages_fts')",
            [],
            |r| r.get(0),
        )?;
        tx.execute_batch(include_str!("search.sql"))?;
        crate::pdf_search::initialize(&tx)?;
        if !old_fts {
            tx.execute(
                "INSERT INTO messages_fts(messages_fts) VALUES('rebuild')",
                [],
            )?;
        }
        tx.execute_batch("INSERT OR IGNORE INTO folder_jobs(folder_id,op,argument,parent_id)
            SELECT f.id,'create',f.name,0 FROM folders f JOIN pending_folder_creates p ON p.folder_id=f.id WHERE f.remote_name IS NULL;
            DELETE FROM pending_folder_creates;")?;
        tx.execute("UPDATE scheduled_mail SET state='uncertain',error='Versand wurde beim letzten Beenden unterbrochen. Vor erneutem Senden im Postfach prüfen.' WHERE state='sending'",[])?;
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('split_color_stars135','true')",[])?==1 {
            tx.execute("INSERT OR IGNORE INTO legacy_color_stars135
                SELECT id FROM mail_with_favorites WHERE starred<>0 AND (favorite_sender IS NOT NULL OR favorite_id IS NOT NULL)",[])?;
        }
        crate::favorites::migrate_sender_colors(&tx)?;
        crate::workflows::seed_steps(&tx)?;
        crate::task_format::seed(&tx)?;
        for (name, kind) in FOLDERS {
            folder(&tx, None, name, kind, None)?;
        }
        tx.execute_batch(include_str!("outlook_visibility.sql"))?;
        crate::network::recognize_cached_junk(&tx)?;
        if !tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='pop_converted_mail')",[],|r| r.get::<_,bool>(0))? {
            tx.execute_batch("DROP VIEW IF EXISTS pop_import_candidates;")?;
        }
        tx.execute_batch(include_str!("pop_import.sql"))?;
        tx.execute_batch(include_str!("comfort.sql"))?;
        let has_prior_revision: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('filing_entries') WHERE name='prior_revision')",
            [], |row| row.get(0))?;
        if !has_prior_revision {
            tx.execute("ALTER TABLE filing_entries ADD COLUMN prior_revision INTEGER", [])?;
            tx.execute("ALTER TABLE filing_entries ADD COLUMN source_trash_root INTEGER", [])?;
        }
        tx.execute("UPDATE mail_activity SET cancelled=1,received=0,detail='Abruf durch Beenden der App unterbrochen',finished=started,started='' WHERE started<>''",[])?;
        crate::backup::recover_account_access(&tx,&me.root)?;
        crate::folder_navigation::initialize(&tx)?;
        crate::contact_details::migrate(&tx)?;
        crate::contact_photo::migrate(&tx)?;
        crate::safe_senders::migrate_blocks(&tx)?;
        crate::spam_similarity::migrate(&tx)?;
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('comfort_bcc_37','true')",[])?==1{crate::mail_comfort::restore_stored_bcc(&tx)?;}
        if tx.execute("INSERT OR IGNORE INTO settings(key,value) VALUES('import_upload_migration_28','true')",[])?==1{
            tx.execute("UPDATE imported_imap_mail SET publish=2 WHERE publish=1",[])?;
            tx.execute("UPDATE import_server_folders SET paused=1",[])?;
        }
        crate::archive_tools::schema(&tx)?;
        crate::report_log::schema(&tx)?;
        crate::calendar_actions::history::init(&tx)?;
        crate::delivery_tips::schema(&tx)?;
        crate::ms_calendar::meeting_schema(&tx)?;
        tx.commit()?;
        me.access.initialize(&db)?;
        Ok(me)
    }
    pub fn db(&self) -> Result<Connection> {
        let mut db = Connection::open(self.root.join("mail.sqlite3"))?;
        crate::vault20::unlock(&db,&self.root)?;db.execute_batch("PRAGMA temp_store=MEMORY;PRAGMA secure_delete=FAST;")?;
        db.create_collation("SIONI_NAME",crate::mail_sort::compare)?;
        use rusqlite::functions::FunctionFlags;
        let local=self.clone();
        db.create_scalar_function("raw_priority14",1,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DIRECTONLY,
            move |ctx|Ok(v14::local_priority(&local,ctx.get_raw(0).as_str()?)))?;
        db.create_scalar_function("header_priority139",1,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx|Ok(views139::header_priority(ctx.get_raw(0).as_bytes()?)))?;
        db.create_scalar_function("sioni_search_fold", 1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(ctx.get::<Option<String>>(0)?.map(search_fold)),
        )?;
        db.create_scalar_function("sioni_attachment_type", 2,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |ctx| Ok(crate::attachment_selection::file_type(ctx.get_raw(0).as_str()?, ctx.get_raw(1).as_str()?)),
        )?;
        db.create_scalar_function("address26",5,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx|{
            let text=|i|ctx.get::<String>(i).unwrap_or_default();
            let own=text(2);
            let aliases=serde_json::from_str::<Vec<String>>(&text(3)).unwrap_or_default();
            let mine=|v:&str|v.eq_ignore_ascii_case(&own)||aliases.iter().any(|a|v.eq_ignore_ascii_case(a.trim()));
            let parse=|v:&str|->Option<Vec<String>>{
                if v.trim().is_empty(){return Some(vec![])}
                mailparse::addrparse(v).ok()?.iter().map(|x|match x {
                    mailparse::MailAddr::Single(a) if valid_email(&a.addr)=>Some(a.addr.clone()),_=>None
                }).collect()
            };
            let (Some(to),Some(cc))=(parse(&text(0)),parse(&text(1))) else{return Ok(false)};
            let direct=to.iter().any(|v|mine(v));
            Ok(match text(4).as_str(){
                "to"=>direct,"only"=>direct&&to.len()==1&&cc.is_empty(),
                "cc"=>!direct&&cc.iter().any(|v|mine(v)),_=>false
            })
        })?;
        db.create_scalar_function("contacts26",3,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx|{
            let mut item=json!({"email":ctx.get::<String>(0)?,"contact_details":ctx.get::<String>(1).unwrap_or_default(),"raw_vcard":ctx.get::<String>(2).unwrap_or_default()});
            crate::contact_details::expand(&mut item);
            let mut emails=crate::contact_details::addresses(&item);
            emails.push(s(&item,"email").to_owned());
            Ok(json!(emails.iter().map(|v|v.trim().to_ascii_lowercase()).filter(|v|valid_email(v)).collect::<Vec<_>>()).to_string())
        })?;
        db.create_scalar_function("matches27",3,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx|{
            use mailparse::MailHeaderMap;
            let name=ctx.get::<String>(1)?;
            let wanted=ctx.get::<String>(2)?;
            let raw=ctx.get_raw(0).as_blob()?;
            if !raw.windows(name.len()).any(|x|x.eq_ignore_ascii_case(name.as_bytes())){return Ok(false)}
            let Ok((headers,_))=mailparse::parse_headers(raw) else {return Ok(false)};
            Ok(headers.get_all_values(&name).iter().any(|v|{
                let clean=v.trim().trim_matches(['<','>']);
                if name=="Message-ID"{clean==wanted}else{clean.eq_ignore_ascii_case(&wanted)}
            }))
        })?;
        db.create_scalar_function("sioni_list22",1,FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC, |ctx|{
            use mailparse::MailHeaderMap;
            let raw=ctx.get_raw(0).as_blob()?;
            if !raw.windows(8).any(|s|s.eq_ignore_ascii_case(b"list-id:")){return Ok(None)}
            Ok(mailparse::parse_headers(raw).ok().and_then(|(h,_)|h.get_first_value("List-Id")).map(|v|v.rsplit('<').next().unwrap_or("").trim_end_matches('>').trim().to_ascii_lowercase()))
        })?;
        db.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        db.busy_timeout(Duration::from_secs(8))?;
        db.pragma_update(None, "foreign_keys", "ON")?;
        Ok(db)
    }
    pub fn local_file(&self, name: &str, group: &str) -> Result<PathBuf> {
        let relative = Path::new(name);
        let mut parts = relative.components();
        ensure!(
            parts.next() == Some(std::path::Component::Normal(group.as_ref()))
                && parts.clone().count() > 0
                && parts.all(|p| matches!(p, std::path::Component::Normal(_))),
            "Ungültiger Dateiverweis."
        );
        let path = self.root.join(relative);
        #[cfg(windows)]
        let file = match path.canonicalize() {
            // Some Windows file providers cannot return the final path for a
            // long name. Follow only ordinary components below the canonical root.
            Err(error) if error.raw_os_error() == Some(234) => {
                use std::os::windows::fs::MetadataExt;
                let mut local = self.root.clone();
                for part in relative.components() {
                    let name = part.as_os_str();
                    ensure!(!name.to_string_lossy().contains(':'), "Ungültiger Dateiverweis.");
                    local.push(name);
                    ensure!(fs::symlink_metadata(&local)?.file_attributes()
                        & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT == 0,
                        "Datei liegt außerhalb des Profils.");
                }
                local
            }
            result => result?,
        };
        #[cfg(not(windows))]
        let file = path.canonicalize()?;
        ensure!(
            file.starts_with(self.root.join(group)) && file.metadata()?.is_file(),
            "Datei liegt außerhalb des Profils."
        );
        Ok(file)
    }
}
pub fn folder(
    db: &Connection,
    aid: Option<i64>,
    name: &str,
    kind: &str,
    remote: Option<&str>,
) -> Result<i64> {
    if let Some(r) = remote {
        if let Some(id)=db.query_row("SELECT id FROM folders WHERE account_id IS ? AND (remote_name=? OR (remote_name IS NULL AND name=?)) ORDER BY remote_name IS NULL LIMIT 1",params![aid,r,name],|r|r.get::<_,i64>(0)).optional()?{
        db.execute("UPDATE folders SET remote_name=?,kind=CASE WHEN kind='outbox' AND ?2='custom' THEN kind ELSE ?2 END WHERE id=?3",params![r,kind,id])?;db.execute("DELETE FROM pending_folder_creates WHERE folder_id=?",[id])?;return Ok(id);}
    }
    if kind != "custom" {
        let id:Option<i64>=db.query_row("SELECT id FROM folders WHERE account_id IS ? AND kind=? AND (? IS NULL OR remote_name IS NULL) ORDER BY remote_name IS NULL,id LIMIT 1",params![aid,kind,remote],|r|r.get(0)).optional()?;
        if let Some(id) = id {
            if let Some(r) = remote {
                db.execute(
                    "UPDATE folders SET remote_name=? WHERE id=?",
                    params![r, id],
                )?;
            }
            return Ok(id);
        }
    }
    db.execute(
        "INSERT OR IGNORE INTO folders(account_id,name,kind,remote_name) VALUES(?,?,?,?)",
        params![aid, name, kind, remote],
    )?;
    Ok(db.query_row(
        "SELECT id FROM folders WHERE account_id IS ? AND COALESCE(remote_name,name)=?",
        params![aid, remote.unwrap_or(name)],
        |r| r.get(0),
    )?)
}
pub fn account(db: &Connection, id: i64) -> Result<Value> {
    one(db, "SELECT * FROM accounts WHERE id=?", [id])
}
pub fn summary(db: &Connection) -> Result<Value> {
    window_summary(db, true)
}
// Rich signatures may contain embedded images. Routine window refreshes avoid
// reading and serializing these values. The composer loads just its account.
pub fn window_summary(db: &Connection, include_signatures:bool) -> Result<Value> {
    let mut prefs = Map::new();
    prefs.insert("has_offline_policies".into(),db.query_row("SELECT EXISTS(SELECT 1 FROM offline_policies)",[],|r|r.get::<_,bool>(0))?.into());
    prefs.insert("local_scanner_enabled".into(), crate::mail_scanner::enabled(db)?.into());
    for row in rows(db,"SELECT key,value FROM settings WHERE key IN ('daily132','options134','restore_notice','manual_backup_password_protected','calendar_mini_months','keep_declined_meetings','archive_answered_invites','auto_decline_invites','planner_tasks_visible','support_contact','swipe_actions','online_rooms','release_news_seen','week_start27','month_kw27','calendar_mini_weeks','event_view222','planner_grid','desktop_options','ui_language','views139','settings_layout','ui_theme','inline_reply','inline_reply_height','reading_pane_list_width','mail_preview_text','reading_zoom','reading_pane_enabled','read_mark_mode','favorite_subject_color','favorite_row_stripe','mail_image_mode','mail_image_senders','saved_searches','categories','sync_minutes','sync_enabled','offline_bodies','work_offline','focused_inbox','spam_enabled','guard_links','guard_sort','guard_windows','guard_attachments','notes','demo_mode','my_day','last_backup','collapsed_folders','sidebar_order','default_sender','conversation_view','mail_sort','mail_date_groups','auto_page_mail','mail_column_layout','collapsed_mail_periods','undo_seconds','auto_reply_contacts','bd_pop3_mode','spam_level','folder_colors','pinned_categories','contact_labels','row_styles','category_colors','compose_style','compose_format','mail_search','writing_assist','attachment_reminder','reminders_enabled','birthday_reminders','reminder_sound','auto_meeting_replies') OR (? AND key LIKE 'signature_%')",[include_signatures])?{
        if let Ok(value)=serde_json::from_str(s(&row,"value")){prefs.insert(s(&row,"key").into(),value);}
    }
    if prefs.get("read_mark_mode").is_some_and(|v|v != "manual" && v != "open") {
        prefs.insert("read_mark_mode".into(),json!("open"));
    }
    // Count messages using the folder/unread index. Only queued messages need a separate lookup.
    let mut folders = rows(db, "WITH counts AS (
            SELECT folder_id,count(*) AS total,sum(unread) AS unread FROM messages GROUP BY folder_id
        ), queued AS (
            SELECT m.folder_id,count(*) AS total FROM scheduled_mail q JOIN messages m ON m.id=q.message_id
            GROUP BY m.folder_id
        ), deferred AS (
            SELECT m.folder_id,sum(m.unread) AS unread FROM messages m WHERE m.id IN (
                SELECT message_id FROM scheduled_mail UNION SELECT message_id FROM mail_attention WHERE wake>unixepoch())
            GROUP BY m.folder_id
        )
        SELECT f.*,coalesce((SELECT rev FROM revisions14 WHERE folder=f.id),0) AS rev14,f.id IN (SELECT id FROM searchable_archives126) AS is_archive132,f.id IN (SELECT id FROM inbox_folders) AS is_inbox,
            (SELECT root FROM protected_archive_folders126 WHERE id=f.id LIMIT 1) AS archive_lock,
            f.id IN (SELECT folder FROM archive_roots126) AS archive_root,
            f.id IN (SELECT id FROM configured_inboxes WHERE id IS NOT NULL) AS configured_inbox,
            f.id IN (SELECT id FROM mailbox_read_folders) AS unread_scope,
            coalesce(c.unread,0)-coalesce(d.unread,0) AS available_unread,j.op AS pending_op,j.error AS folder_error,j.started AS folder_started,
            coalesce(c.total,0) AS total,coalesce(c.unread,0) AS unread,
            coalesce(c.total,0)-coalesce(q.total,0) AS visible_total
        FROM folders f LEFT JOIN folder_jobs j ON j.folder_id=f.id
        LEFT JOIN counts c ON c.folder_id=f.id LEFT JOIN queued q ON q.folder_id=f.id LEFT JOIN deferred d ON d.folder_id=f.id
        WHERE f.id NOT IN(SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)
        ORDER BY f.id", [])?;
    for f in &mut folders {
        f["path"] = f["remote_name"]
            .as_str()
            .map(crate::network::decode_folder)
            .unwrap_or_else(|| s(f, "name").into())
            .into();
    }
    Ok(
        json!({"accounts":rows(db,"SELECT a.*, link.parent AS shared_parent,link.actor AS shared_actor,
            link.send_mode AS shared_send_mode,link.revoked AS shared_revoked,link.notify AS shared_notify,
            link.auto_sync AS shared_auto_sync,link.revision AS shared_revision,
            link.account IS NOT NULL AND NOT EXISTS(SELECT 1 FROM accounts own WHERE own.id=link.parent
                AND own.enabled=1 AND own.email=link.actor COLLATE NOCASE) AS shared_paused,
            EXISTS(SELECT 1 FROM settings r, json_each(r.value,'$.pending_accounts') p WHERE r.key='last_restore' AND json_extract(p.value,'$.id')=a.id AND json_extract(p.value,'$.email')=a.email COLLATE NOCASE) AS restore_pending FROM accounts a LEFT JOIN shared_accounts link ON link.account=a.id ORDER BY a.id",[])?,
        "folders":folders,
        "last_filing":db.query_row("SELECT token FROM filing_batches b WHERE b.rule_snapshot IS NOT NULL OR EXISTS(
            SELECT 1 FROM filing_entries e JOIN messages m ON m.id=e.message JOIN folders f ON f.id=e.source
            WHERE e.token=b.token AND f.account_id IS m.account_id AND f.trash_root IS e.source_trash_root AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
            AND m.folder_id=e.target AND m.filing_revision=e.revision) ORDER BY b.rowid DESC LIMIT 1",[],|r|r.get::<_,String>(0)).optional()?,
        "held_import_uploads":db.query_row("SELECT EXISTS(SELECT 1 FROM imported_imap_mail WHERE publish=2) OR EXISTS(SELECT 1 FROM import_server_folders WHERE paused=1)",[],|r|r.get::<_,bool>(0))?,
        "sort_views":rows(db,"SELECT scope,ordering FROM mail_sort_views",[])?,
        "favorite_labels":rows(db,"SELECT id,name,color FROM favorite_labels ORDER BY name COLLATE SIONI_NAME,id",[])?,
        "favorite_contact_lists":crate::sidebar_order::favorite_lists(db)?,
          "favorite_folders":rows(db,"SELECT v.folder_id,v.position FROM folder_favorites v JOIN folders f ON f.id=v.folder_id WHERE f.trash_root IS NULL ORDER BY v.position,v.folder_id",[])?,
        "prefs":prefs, "dav_sources":crate::dav::sources(db)?, "calendar_revision":db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|r|r.get::<_,i64>(0))?,
        "dispatch":one(db,"SELECT (SELECT min(due) FROM (SELECT min(due) AS due FROM scheduled_mail WHERE state='ready' UNION ALL SELECT min(due) FROM rule_forwards WHERE due IS NOT NULL)) AS next, (SELECT message_id FROM scheduled_mail WHERE state='ready' AND due BETWEEN unixepoch() AND unixepoch()+30 ORDER BY rowid DESC LIMIT 1) AS recent, (SELECT min(wake) FROM mail_attention WHERE wake>unixepoch()) AS wake, (EXISTS(SELECT 1 FROM remote_operations) OR EXISTS(SELECT 1 FROM folder_jobs)) AS pending_changes",[])?,
        "feed_ids": rows(db,"SELECT id FROM feeds ORDER BY id",[])?,
        "special_counts":rows(db,"SELECT coalesce(m.account_id,0) AS owner,count(*) AS total,'outbox' AS kind FROM scheduled_mail q JOIN messages m ON m.id=q.message_id GROUP BY m.account_id
            UNION ALL SELECT coalesce(m.account_id,0),count(*),'snoozed' FROM mail_attention x JOIN messages m ON m.id=x.message_id JOIN folders f ON f.id=m.folder_id WHERE x.wake>unixepoch() AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash') GROUP BY m.account_id",[])?,
        "needs_attachment_review":db.query_row("SELECT EXISTS(SELECT 1 FROM pending_attachment_review)",[],|r|r.get::<_,bool>(0))?,
        "needs_index":db.query_row("SELECT EXISTS(SELECT 1 FROM pending_thread_index)",[],|r|r.get::<_,bool>(0))?,
        "tasks":rows(db,"SELECT * FROM tasks WHERE done=0 ORDER BY due='' ,due,id LIMIT 10",[])?,
        "events":rows(db,"SELECT id,title,start FROM events WHERE id NOT IN (SELECT l.item FROM offline_calendar q JOIN dav_links l ON l.object=q.object AND l.kind='events' WHERE q.op='delete') AND substr(start,1,10)>=date('now','localtime') ORDER BY start LIMIT 6",[])?}),
    )
}
const MAIL_LIST_COLUMNS: &str = "m.id,m.account_id,m.folder_id,m.subject,(SELECT title FROM titles28 WHERE mid=m.id) AS title28,m.sender,m.sender_name,(SELECT expires FROM expiration16 WHERE mid=m.id) AS expires16,(SELECT json_group_array(label) FROM labels14 WHERE mid=m.id) AS labels14,
    m.sender_key AS sender_key139,m.recipient,m.date,unixepoch(m.date) AS date_epoch,m.size,m.preview,m.unread,m.opened_at,
    (m.favorite135 OR m.marked135) AS starred,m.favorite135,m.marked135,m.category,fl.id AS favorite_label,fl.name AS favorite_name,
    fl.color AS favorite_color,coalesce(nullif(trim(m.sender_name),''),m.sender) AS display_sender,
    m.has_attachments,m.body_state,
    EXISTS(SELECT 1 FROM offline_pins132 p WHERE p.id=m.id) AS kept132,
    CASE WHEN f.kind='junk' THEN (SELECT CASE WHEN reviewed=1 THEN 'manual' WHEN filed<>'' THEN 'sioni' WHEN server_mark>0 THEN 'server' ELSE '' END FROM mail_screening WHERE message=m.id) END AS origin132,
    CASE WHEN q.message_id IS NOT NULL THEN 'outbox'
        WHEN f.trash_root IS NULL THEN f.kind ELSE 'trash' END AS folder_kind,
    (SELECT answered FROM reply_watch w WHERE w.message_id=m.id) AS watch_answered,
    u.due AS followup_due,u.done AS followup_done,coalesce(x.pinned,0) AS pinned,coalesce(x.wake,0) AS wake,
    q.due AS send_due,CASE WHEN q.message_id IS NULL AND f.kind='outbox' THEN 'imported'
        ELSE q.state END AS send_state,q.error AS send_error,coalesce(t.thread_id,-m.id) AS conversation";
const MAIL_LIST_TABLES: &str = "mail_marks135 m JOIN folders f ON f.id=m.folder_id
    LEFT JOIN mail_followups u ON u.message_id=m.id LEFT JOIN mail_attention x ON x.message_id=m.id
    LEFT JOIN scheduled_mail q ON q.message_id=m.id LEFT JOIN thread_members t ON t.message_id=m.id
    LEFT JOIN favorite_labels fl ON fl.id=m.favorite_id";

#[cfg(test)]
mod search_filters_tests;
mod search_spelling;
pub(crate) mod views139;
pub(crate) mod v14;
pub(crate) mod search_tools;
pub(crate) mod search_profiles;

// Advanced filters allow literal substrings, including partial addresses and punctuation.
fn search_fold(mut text: String) -> String {
    if text.is_ascii() {
        text.make_ascii_lowercase();
        return text;
    }
    let folded = unicase::UniCase::new(text).to_folded_case();
    icu_normalizer::ComposingNormalizerBorrowed::new_nfc().normalize(&folded).into_owned()
}

// Keep the unified spam view and the transactional correction in sync.
pub(crate) const ACTIVE_JUNK: &str = "f.trash_root IS NULL AND f.account_id IS m.account_id
    AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)";

fn list_source(a: &Value) -> (String, Vec<Sql>, &'static str, bool) {
    let mut terms = vec!["1=1".to_owned()];
    let mut args = Vec::<Sql>::new();
    let mut add = |q: &str, v: Sql| {
        terms.push(q.into());
        args.push(v);
    };
    if !on(&a["search_active"]) && matches!(s(a,"kind"),"inbox"|"account_inboxes") {add("? AND m.id NOT IN (SELECT mid FROM aside19)",1i64.into());}
    if on(&a["branches18"]) && !on(&a["search_active"]) && matches!(s(a,"kind"),"inbox"|"account_inboxes") {
         add("? AND NOT EXISTS(SELECT 1 FROM reply_links l JOIN branches18 b ON b.owner=l.owner AND b.token=l.parent WHERE l.message_id=m.id AND l.owner=m.account_id AND NOT EXISTS(SELECT 1 FROM direct21 d WHERE d.id=m.id))",1i64.into());
    }
    let folder_scope = matches!(s(a,"kind"), "account_inboxes" | "mailbox_unread" | "profile_unread") || (n(a,"folder") > 0 && (on(&a["folder_unread_report"]) || n(a,"focus_id")>0));
    if n(a, "account") > 0 {
        add(if folder_scope {"f.account_id=?"} else {"m.account_id=?"}, n(a, "account").into())
    } else if on(&a["local_only"]) {
        add(if folder_scope {"f.account_id IS ?"} else {"m.account_id IS ?"}, Sql::Null);
    }
    if n(a, "folder") > 0 {
        add("m.folder_id=?", n(a, "folder").into())
    } else if s(a, "kind") == "arrivals" {
        add(
            &format!("m.id IN (SELECT value FROM json_each(?)) AND {}", crate::desktop_settings::ARRIVAL_FOLDER),
            a["arrival_ids"].to_string().into(),
        );
    } else if s(a, "kind") == "trash" {
        add(
            "(f.kind=? OR f.trash_root IS NOT NULL)",
            "trash".to_owned().into(),
        );
    } else if !matches!(s(a, "kind"), "" | "all" | "inbox" | "followup" | "snoozed" | "outbox" | "mailbox_unread" | "profile_unread" | "account_inboxes") {
        add("f.kind=?", s(a, "kind").to_string().into())
    }
    for (k, col) in [
        ("category", "m.category"),
        ("unread", "m.unread"),
        ("starred", "m.marked135"),
        ("favorites_only", "m.favorite135"),
        ("attachments", "m.has_attachments"),
    ] {
        if !a[k].is_null() && a[k] != false && a[k] != "" {
            if k=="category" {
             add("(m.category=? OR m.id IN (SELECT mid FROM labels14 WHERE label=?))",sql(&a[k]));
             add("1=1",sql(&a[k]));
            }else{add(&format!("{col}=?"), sql(&a[k]));}
        }
    }
    let larger_than = n(a, "larger_than_bytes");
    if larger_than > 0 {
        add("m.size>?", larger_than.into());
    }
    let attachment_type = s(a, "attachment_type");
    if !attachment_type.is_empty() {
        // Header-only messages can have a paperclip and a known size, but no
        // reliable file type. Never load a message or count an inline image here.
        let modes:Vec<_>=if on(&a["all_types24"]){attachment_type.split(',').collect()}else{vec![attachment_type]};
        let modes=if modes.len()>37 || attachment_type.len()>4096 || modes.contains(&""){vec!["invalid"]}else{modes};
        for mode in modes {
        let sql=crate::pdf_search::type_filter22(mode,false).replace("a.","part.");
        add(&format!("? AND m.body_state='full' AND m.has_attachments<>0 AND EXISTS (SELECT 1 FROM attachments part WHERE part.message_id=m.id AND part.is_attachment=1{sql})"),1i64.into());
        }
    }
    if on(&a["contacts26"]){
        add("? AND m.sender_key IN (SELECT j.value FROM contacts c,json_each(contacts26(c.email,c.contact_details,c.raw_vcard)) j)",1i64.into());
    }
    if !s(a,"address26").is_empty(){
        add("EXISTS(SELECT 1 FROM accounts ac LEFT JOIN prefs19 p ON p.owner=ac.id WHERE ac.id=m.account_id AND address26(m.recipient,m.cc,ac.email,json_extract(p.data,'$.aliases'),?))",s(a,"address26").to_owned().into());
    }
    for (key,name) in [("delivery27","Delivered-To"),("msgid27","Message-ID")]{
        let term=s(a,key).trim().trim_matches(['<','>']);
        if !term.is_empty(){
            if key=="msgid27"{
                add("CASE WHEN trim(m.message_id,' <>')<>'' THEN trim(m.message_id,' <>')=? ELSE EXISTS(SELECT 1 FROM original_message_headers h WHERE h.message_id=m.id AND matches27(substr(h.content,1,65536),'Message-ID',?)) END",term.to_owned().into());
                add("1=1",term.to_owned().into());
            }else{
                add(&format!("EXISTS(SELECT 1 FROM original_message_headers h WHERE h.message_id=m.id AND matches27(substr(h.content,1,65536),'{name}',?))"),term.to_owned().into());
            }
        }
    }
    if !s(a,"list_id22").is_empty(){
        add("EXISTS(SELECT 1 FROM original_message_headers h WHERE h.message_id=m.id AND sioni_list22(substr(h.content,1,65536))=?)",s(a,"list_id22").to_ascii_lowercase().into());
    }
    for (k, col) in [
        ("from", "m.sender || ' ' || m.sender_name"),
        ("to", "m.recipient || ' ' || m.cc || ' ' || m.bcc"),
        ("subject", "m.subject"),
        ("body", "m.body_text"),
    ] {
        if !s(a, k).is_empty() {
            add(
                &format!("instr(sioni_search_fold({col}),?)>0"),
                search_fold(s(a, k).to_owned()).into(),
            )
        }
    }
    if matches!(n(a,"period_days"),7|30|90|365){
        add("date(m.date,'localtime') BETWEEN date('now','localtime',?) AND date('now','localtime')",format!("-{} days",n(a,"period_days")-1).into());
    }
    for (k, op) in [("since", ">="), ("until", "<=")] {
        if !s(a, k).is_empty() {
            add(
                &format!("date(m.date,'localtime'){op}?"),
                s(a, k).to_string().into(),
            )
        }
    }
    if n(a, "favorite_label") > 0 {
        add("m.favorite135<>0 AND m.favorite_id=?", n(a,"favorite_label").into());
    }
    let domain = s(a, "sender_domain").trim();
    if !domain.is_empty() {
        // Bind an exact domain, not a suffix or a LIKE pattern. Display names
        // and subdomains must never turn up as matches.
        add("instr(m.sender_key,'@')>1 AND substr(m.sender_key,instr(m.sender_key,'@')+1)=? COLLATE NOCASE",
            domain.to_owned().into());
    }
    let q = s(a, "query").trim();
    if !q.is_empty() {
        let fts = search_tools::fts(q);
        add(
            "(m.id IN (SELECT rowid FROM messages_fts WHERE messages_fts MATCH ?) OR m.id IN (SELECT mid FROM titles28 WHERE instr(lower(title),lower(?))>0))",
            fts.into(),
        );
        args.push(q.to_owned().into());
    }
    views139::conditions(a,&mut terms,&mut args);v14::filters(a,&mut terms,&mut args);
    if let Some(profile)=a.get("search_profile") {terms.push(search_profiles::clause(profile));}
    if on(&a["missing132"]){terms.push("m.body_state<>'full'".into());}
    if on(&a["full_only"]) {terms.push("m.body_state='full'".into());}
    if let Some(condition)=crate::inbox_focus::filter(a) {terms.push(condition);}
    match s(a,"archive_scope"){
        "only" => terms.push("m.folder_id IN (SELECT id FROM searchable_archives126)".into()),
        "exclude" => terms.push("m.folder_id NOT IN (SELECT id FROM searchable_archives126)".into()),
        _ => {}
    }
    if n(a,"archive_copy_of")>0 {
        terms.push("m.body_state='full' AND m.raw_path=(SELECT raw_path FROM messages WHERE id=? AND body_state='full' AND raw_path<>'')".into());
        args.push(n(a,"archive_copy_of").into());
    }
    let kind = s(a, "kind");
    match kind {
        "junk" if n(a,"folder")==0 => terms.push(ACTIVE_JUNK.into()),
        "account_inboxes" => terms.push("f.id IN (SELECT id FROM configured_inboxes)".into()),
        "mailbox_unread" => terms.push("m.unread=1 AND f.id IN (SELECT id FROM mailbox_read_folders)".into()),
        "profile_unread" => terms.push("m.unread=1 AND f.id NOT IN (SELECT source FROM import_folder_merges UNION ALL SELECT folder FROM hidden_outlook_folders)".into()),
        _ => {}
    }
    if kind=="inbox" && n(a,"folder")==0 {terms.push("m.folder_id IN (SELECT id FROM inbox_folders)".into());}
    // A search is a view of active mail. An explicitly opened trash folder remains searchable.
    let search = a.get("search_profile").is_some() || on(&a["search_active"]) || on(&a["full_only"]) || !s(a,"archive_scope").is_empty() || on(&a["archive_group"]) || !domain.is_empty() || !q.is_empty()
        || ["from","to","subject","body","since","until"].iter().any(|key|!s(a,key).is_empty())
        || n(a,"period_days")>0 || larger_than > 0 || !attachment_type.is_empty();
    let virtual_favorites = matches!(kind, "" | "all") && (on(&a["starred"]) || on(&a["favorites_only"]) || n(a,"favorite_label")>0);
    if n(a,"folder")==0 && kind!="trash" && (search || virtual_favorites) && !(search && (on(&a["volume27"]) || match a["search_profile"]["trash"].as_str(){Some("yes")=>true,Some("no")=>false,_=>on(&a["include_trash"])})) {
        terms.push("f.kind<>'trash' AND f.trash_root IS NULL".into());
        if search {
            // Imported and IMAP-created subfolders may predate the local trash_root marker.
            terms.push("f.id NOT IN (SELECT child.id FROM folders bin JOIN folders child ON child.account_id IS bin.account_id
                WHERE bin.kind='trash' AND (instr(lower(child.name),lower(bin.name)||'/')=1 OR
                (bin.remote_name IS NOT NULL AND bin.remote_name<>'' AND instr(child.remote_name,bin.remote_name||coalesce(nullif(bin.delimiter,''),'/'))=1)))".into());
        }
    }
    // Every message counted by the profile footer must be reachable, including deferred mail.
    let complete_unread = kind == "profile_unread" || (kind == "account_inboxes" && on(&a["unread"])) ||
        (n(a,"folder") > 0 && on(&a["unread"]) && on(&a["folder_unread_report"]));
    if kind == "outbox" {
        terms.push("(q.message_id IS NOT NULL OR f.kind='outbox')".into());
    } else if !complete_unread {
        terms.push("q.message_id IS NULL".into());
    }
    if kind == "snoozed" {
        terms.push(
            "x.wake>unixepoch() AND f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')".into(),
        );
    } else if !complete_unread && (matches!(kind, "inbox" | "archive" | "custom" | "mailbox_unread" | "account_inboxes") || n(a, "folder") > 0) {
        if n(a,"focus_id") > 0 && n(a,"folder") > 0 {
            terms.push("(coalesce(x.wake,0)<=unixepoch() OR m.id=?)".into());
            args.push(n(a,"focus_id").into());
        } else {
            terms.push("coalesce(x.wake,0)<=unixepoch()".into());
        }
    }
    let grouped=on(&a["archive_group"]);
    let threaded = !grouped && on(&a["threads"]) && !complete_unread && kind!="mailbox_unread"
        && !matches!(kind, "outbox" | "followup" | "snoozed" | "drafts" | "trash" | "junk" | "arrivals");
    let requested = crate::mail_sort::ordering(s(a, "sort"), threaded);
    let mut order = requested.unwrap_or("pinned DESC,date_epoch IS NULL,date_epoch DESC,id DESC");
    if kind == "snoozed" {
        order = "wake,date DESC,id DESC";
    }
    if kind == "outbox" {
        order = "send_due,id";
    }
    if s(a, "kind") == "followup" {
        terms.push("f.trash_root IS NULL AND f.kind NOT IN ('junk','trash')".into());
        let completed = s(a, "followup_view") == "done";
        terms.push("u.done=?".into());
        args.push(i64::from(completed).into());
        if s(a, "followup_view") == "due" {
            terms.push("u.due<=?".into());
            args.push(chrono::Local::now().date_naive().to_string().into());
        }
        order = if completed {
            "followup_due DESC,date DESC,id DESC"
        } else {
            "followup_due,date DESC,id DESC"
        };
    }
    // The local MIME store names raw messages by full SHA-256. Never fold
    // partial, blocked or unverified mail on the strength of a Message-ID.
    // Partition the complete filtered set *before* pagination or date buckets.
    let filtered = if grouped {
        format!("SELECT * FROM (SELECT {MAIL_LIST_COLUMNS},
            count(*) OVER copies AS archive_copies,
            row_number() OVER (copies ORDER BY f.kind='archive' OR m.account_id IS NULL,
               m.id DESC) AS archive_rank
            FROM {MAIL_LIST_TABLES} WHERE {}
            WINDOW copies AS (PARTITION BY CASE
              WHEN m.body_state='full' AND length(m.raw_path)=72 AND m.raw_path GLOB 'raw/*.eml'
                 AND substr(m.raw_path,5,64) NOT GLOB '*[^0-9a-f]*' THEN m.raw_path
              ELSE m.id END)) WHERE archive_rank=1",terms.join(" AND "))
    } else {format!("SELECT {MAIL_LIST_COLUMNS} FROM {MAIL_LIST_TABLES} WHERE {}", terms.join(" AND "))};
    if on(&a["explicit_special_sort"]) {
        if let Some(value) = requested { order = value; }
    }
    (filtered, args, order, threaded)
}

fn representatives(threaded: bool, columns: &str) -> String {
    if !threaded {
        return format!("SELECT {columns} FROM filtered");
    }
    format!("SELECT * FROM (SELECT {columns},
        row_number() OVER thread_order AS row_number,
        count(*) OVER whole_thread AS thread_count,
        max(unread) OVER whole_thread AS thread_unread,
        max(has_attachments) OVER whole_thread AS thread_attachments
        FROM filtered WINDOW thread_order AS (PARTITION BY conversation ORDER BY pinned DESC,date_epoch DESC,id DESC),
        whole_thread AS (thread_order ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING)) WHERE row_number=1")
}

pub fn counter134(db:&Connection,a:&Value)->Result<i64>{
    let (filtered, args, _, _) = list_source(a);
    Ok(db.query_row(&format!("SELECT COUNT(*) FROM ({filtered})"),rusqlite::params_from_iter(args),|r|r.get(0))?)
}
pub fn selection_ids(db: &Connection, a: &Value) -> Result<Vec<i64>> {
    let (filtered, args, _, threaded) = list_source(a);
    let shown = representatives(threaded, "id,conversation,pinned,date,unread,has_attachments,folder_kind,marked135");
    let scope = if s(a,"kind") == "profile_unread" || (s(a,"kind") == "account_inboxes" && on(&a["unread"])) || (n(a,"folder")>0 && on(&a["folder_unread_report"])) { "" } else { "WHERE folder_kind<>'outbox'" };
    let criterion=match s(a,"pick26"){"read"=>"unread=0","unread"=>"unread<>0","marked"=>"marked135<>0",_=>"1"};
    let mut stmt = db.prepare(&format!("WITH filtered AS ({filtered}) SELECT id FROM (SELECT * FROM ({shown}) {scope}) WHERE {criterion}"))?;
    let ids = stmt.query_map(params_from_iter(args), |row|row.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

pub fn list(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    let (filtered, mut args, order, threaded) = list_source(a);
    let order=views139::ordering(order,a,threaded);
    let filtered=views139::narrow(filtered,a,&order);
    // Rank small keys first. Loading subjects, previews and favourite details for every
    // member of a large mailbox used to copy them all into SQLite's temporary sorter.
    let mut columns = String::from("id,pinned,date,date_epoch");
    for name in ["wake", "send_due", "followup_due", "display_sender", "subject", "size",
        "has_attachments", "starred", "favorite_name", "category"] {
        if order.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').any(|word| word == name) {
            columns.push(',');
            columns.push_str(name);
        }
    }
    let grouped=on(&a["archive_group"]);
    if grouped {columns.push_str(",archive_copies");}
    let ranked = representatives(threaded, &columns);
    let (page_stats, result_stats) = if threaded {
        (",row_number,thread_count,thread_unread,thread_attachments",
         ",page.row_number,page.thread_count,page.thread_unread,page.thread_attachments")
    } else if grouped {(",archive_copies",",page.archive_copies")} else { ("", "") };
    // Reveal a result without loading all preceding pages or changing its pin.
    // The ordering must be identical for pagination and the final rows.
    let focus = n(a,"focus_id");
    let priority = if focus > 0 && n(a,"folder") > 0 && !threaded {
        args.push(focus.into());
        "(id=?) DESC,"
    } else { "" };
    args.push(a["limit"].as_i64().unwrap_or(100).clamp(1, 502).into());
    args.push(n(a, "offset").max(0).into());
    if !priority.is_empty() { args.push(focus.into()); }
    let rank_order=if !threaded&&!grouped&&priority.is_empty()&&order.starts_with("pinned DESC,")&&!db.query_row("SELECT EXISTS(SELECT 1 FROM mail_attention WHERE pinned<>0)",[],|r|r.get::<_,bool>(0))? {order[12..].strip_prefix("date_epoch IS NULL,").filter(|x|x.starts_with("date_epoch DESC")).unwrap_or(&order[12..])}else{&order};
    let query = format!("WITH filtered AS NOT MATERIALIZED ({filtered}), page AS MATERIALIZED (
        SELECT id{page_stats} FROM ({ranked}) ORDER BY {priority}{rank_order} LIMIT ? OFFSET ?),
        displayed AS (SELECT {MAIL_LIST_COLUMNS}{result_stats} FROM page CROSS JOIN {MAIL_LIST_TABLES}
            WHERE m.id=page.id)
        SELECT * FROM displayed ORDER BY {priority}{order}");
    rows(db, &query, params_from_iter(args))
}

pub const MAIL_PERIODS: [&str; 11] = [
    "pinned",
    "future",
    "today",
    "yesterday",
    "week",
    "last_week",
    "two_weeks",
    "month",
    "last_month",
    "older",
    "undated",
];
pub const PERIOD_PAGE: i64 = 40;

pub fn workspace_search(db:&Connection,a:&Value)->Result<Value>{
    if s(a,"group")=="archiveFolders" {return crate::pdf_search::archive_folders(db);}
    if s(a,"group")=="coverage" {return Ok(json!({"incomplete":search_tools::incomplete(db,&a["scope"])?}));}
    let term=s(a,"query").trim();
    ensure!(term.chars().count()<=256 && !term.is_empty(),"Bitte einen Suchbegriff eingeben.");
    let mut results=serde_json::Map::new();
    let page=n(a,"offset").clamp(0,1_000_000);
    let group=s(a,"group");
    if group=="highlights" {return search_tools::highlights(db,term,a);}
    let mut area=json!({"kind":"all","include_trash":a["include_trash"]});
    if let Some(profile)=a.get("search_profile"){
        ensure!(matches!(group,"files"|"pdf"|"mail"), "Ungültige Suche.");
        area["search_profile"]=profile.clone();
    }
    if group.is_empty() && a["top"]==true && page==0 {
        results.insert("top".into(),search_tools::ranked(db,term,&json!({"kind":"all","include_trash":a["include_trash"]}))?.into());
    }
    if group.is_empty() || group=="mail" {
        let mut query=area.clone();
        query["query"]=term.into();
        query["limit"]=9.into();
        query["offset"]=page.into();
        let found=list(db,&query)?;
        results.insert("mail".into(),found.into_iter().map(|m|json!({"id":m["id"],"title":m["subject"],"hint":m["sender"],"folder_kind":m["folder_kind"]})).collect());
    }
    if (group.is_empty() && a["files"]!=false) || group=="files" {
        let files=if a.get("search_profile").is_some(){search_tools::files(db,term,&area,page,9)?}
            else {search_spelling::files(db,term,page)?};
        results.insert("files".into(),files.into());
    }
    if group=="spelling" || (group.is_empty() && page==0 && results["mail"].as_array().is_some_and(|r|r.is_empty())) {
        results.insert("spelling".into(),search_spelling::suggest(db,term,&a["scope"])?.into());
    }
    if group.is_empty() || group=="pdf" {results.insert("pdf".into(),crate::pdf_search::find(db,a,false,9)?.into());}
    if group.is_empty() || group=="mailnotes" {results.insert("mailnotes".into(),crate::message_notes::list(db,term,page,9)?.into());}
    if group=="pdf" && page==0 {
        results.insert("pdf_pending".into(),crate::pdf_search::pending(db,a)?.into());
        if a["coverage"]==true {results.insert("incomplete".into(),crate::pdf_search::incomplete(db,a)?.into());}
    } else if a["coverage"]==true && page==0 && matches!(group,""|"files"|"mail") {
        results.insert("incomplete".into(),search_tools::incomplete(db,&area)?.into());
    }
    for (kind,sql) in [
        ("events","SELECT id,title,start AS hint FROM events WHERE id NOT IN (SELECT l.item FROM offline_calendar q JOIN dav_links l ON l.object=q.object AND l.kind='events' WHERE q.op='delete') AND instr(sioni_search_fold(title||' '||location||' '||description),sioni_search_fold(?1))>0 ORDER BY start DESC,id DESC LIMIT 9 OFFSET ?2"),
        ("tasks","SELECT t.id,t.title,t.due AS hint FROM tasks t LEFT JOIN task_details d ON d.task=t.id WHERE instr(sioni_search_fold(t.title||' '||coalesce(d.notes,'')),sioni_search_fold(?1))>0 ORDER BY t.done,t.due,t.id LIMIT 9 OFFSET ?2"),
        ("contacts","SELECT id,name AS title,email AS hint FROM contacts WHERE instr(sioni_search_fold(name||' '||email||' '||company||' '||phone||' '||notes||' '||coalesce(contact_details,'')),sioni_search_fold(?1))>0 ORDER BY name COLLATE SIONI_NAME,id LIMIT 9 OFFSET ?2"),
    ] {
        if group.is_empty() || group==kind {results.insert(kind.into(),rows(db,sql,params![term,page])?.into());}
    }
    Ok(results.into())
}

pub fn list_periods(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    if !s(a,"group139").is_empty(){return views139::grouped(db,a)}
    let (filtered, mut args, _, threaded) = list_source(a);
    let grouped=on(&a["archive_group"]);
    let second=s(a,"second139");
    let filtered=if second.is_empty(){views139::narrow(filtered,a,"")}else{filtered};
    let original_args=args.clone();
    let mut bounds=vec![];
    let extra=if crate::mail_sort::ordering(second,threaded).is_some(){",display_sender,subject,size,has_attachments,starred,favorite_name,category"}else{""};
    let representatives=representatives(threaded,&format!("id,date,date_epoch,pinned{}{}",if grouped{",archive_copies"}else{""},extra));
    // The UI supplies local midnights as instants, including the active time zone's DST transitions.
    let mut cases = String::from("CASE WHEN pinned!=0 THEN 0 WHEN stamp IS NULL THEN 10");
    for (index, name) in [
        "tomorrow",
        "today",
        "yesterday",
        "week",
        "last_week",
        "two_weeks",
        "month",
        "last_month",
    ]
    .iter()
    .enumerate()
    {
        let stamp = a["boundaries"][name]
            .as_i64()
            .context("Kalendergrenze fehlt.")?;
        args.push(stamp.into());bounds.push(stamp);
        cases.push_str(&format!(" WHEN stamp>=? THEN {}", index + 1));
    }
    cases.push_str(" ELSE 9 END");
    let limits: Vec<_> = MAIL_PERIODS
        .iter()
        .map(|key| a["limits"][key].as_i64().unwrap_or(PERIOD_PAGE).max(0))
        .collect();
    // Incremental pages include one overlapping row to detect changes since the last read.
    let page = a.get("periodPage");
    let (bucket_filter, page_filter) = if let Some(page) = page {
        let bucket = MAIL_PERIODS.iter().position(|key| Some(*key) == page["key"].as_str())
            .context("Ungültige Datumsgruppe.")?;
        let offset = page["offset"].as_i64().filter(|n| *n > 0 && *n <= i64::MAX - PERIOD_PAGE)
            .context("Ungültige Listenposition.")?;
        args.extend([bucket as i64, offset, offset + PERIOD_PAGE].map(Sql::Integer));
        ("WHERE bucket=?", "position BETWEEN ? AND ?")
    } else {
        args.push(serde_json::to_string(&limits)?.into());
        ("", "position=1 OR position<=json_extract(?, '$[' || bucket || ']')")
    };
    if !threaded&&!grouped&&second.is_empty()&&s(a,"sort")!="oldest" && !db.query_row("SELECT EXISTS(SELECT 1 FROM mail_attention WHERE pinned<>0)",[],|r|r.get::<_,bool>(0))? {
        return v14::periods(db,&filtered,original_args,&bounds,&limits,page);
    }
    let older_first = s(a, "sort") == "oldest";
    let direction = if older_first { "ASC" } else { "DESC" };
    let within=if crate::mail_sort::ordering(second,threaded).is_some(){views139::ordering(if older_first{"date_epoch,id"}else{"date_epoch DESC,id DESC"},a,threaded)}else{format!("stamp {direction},id {direction}")};
    let sequence = if older_first {
        "CASE bucket WHEN 0 THEN -20 WHEN 10 THEN 20 ELSE -bucket END"
    } else {
        "bucket"
    };
    let thread_columns = if threaded {
        ",page.thread_count,page.thread_unread,page.thread_attachments"
    } else if grouped {
        ",page.archive_copies"
    } else {
        ""
    };
    let query = format!("WITH filtered AS NOT MATERIALIZED ({filtered}),
        dated AS (SELECT *,date_epoch AS stamp FROM ({representatives})),
        buckets AS (SELECT *,{cases} AS bucket FROM dated),
        numbered AS (SELECT *,row_number() OVER bucket_order AS position,
            count(*) OVER(bucket_order ROWS BETWEEN UNBOUNDED PRECEDING AND UNBOUNDED FOLLOWING) AS total
            FROM buckets {bucket_filter} WINDOW bucket_order AS (PARTITION BY bucket ORDER BY {within})),
        page AS MATERIALIZED (SELECT * FROM numbered
            WHERE {page_filter})
        SELECT page.bucket,page.total,page.position,{MAIL_LIST_COLUMNS}{thread_columns}
        FROM page CROSS JOIN {MAIL_LIST_TABLES} WHERE m.id=page.id ORDER BY {sequence},page.position");
    let mut groups: Vec<Value> = Vec::new();
    let mut previous = None;
    for mut row in rows(db, &query, params_from_iter(args))? {
        let bucket = n(&row, "bucket") as usize;
        if previous != Some(bucket) {
            groups.push(json!({"key":MAIL_PERIODS[bucket],"total":n(&row,"total"),"rows":[]}));
            previous = Some(bucket);
        }
        if page.is_some() || n(&row, "position") <= limits[bucket] {
            let fields = row.as_object_mut().unwrap();
            for column in ["bucket", "total", "position"] {
                fields.remove(column);
            }
            groups.last_mut().unwrap()["rows"]
                .as_array_mut()
                .unwrap()
                .push(row);
        }
    }
    Ok(groups)
}

pub fn save_period(db: &mut Connection, a: &Value) -> Result<()> {
    let scope = s(a, "scope");
    let key = s(a, "key");
    ensure!(
        !scope.is_empty() && scope.len() <= 2048 && MAIL_PERIODS.contains(&key),
        "Unbekannter Zeitraum."
    );
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut saved = setting(&tx, "collapsed_mail_periods", json!({}))?;
    let scopes = saved.as_object_mut().context("Ungültige Ordneransicht.")?;
    let closed = scopes
        .entry(scope)
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .context("Ungültiger Zeitraum.")?;
    closed.retain(|item| item.as_str() != Some(key));
    if on(&a["collapsed"]) {
        closed.push(key.into());
    }
    if closed.is_empty() {
        scopes.remove(scope);
    }
    set(&tx, "collapsed_mail_periods", &saved)?;
    tx.commit()?;
    Ok(())
}

const RECENT_SERVER_READS: &str = "FROM messages m JOIN folders f ON f.id=m.folder_id
    WHERE (?1=-1 OR coalesce(m.account_id,0)=?1) AND f.kind NOT IN ('drafts','outbox','sent')
    AND m.unread=0 AND m.opened_at IS NULL AND m.read_origin_at IS NOT NULL
    AND m.read_origin IN ('imap','preview','rule')
    AND NOT EXISTS(SELECT 1 FROM remote_operations q WHERE q.message_id=m.id AND q.operation='flag_unread')";

pub fn recent_server_reads(db: &Connection, owner: i64, options: &Value) -> Result<Vec<Value>> {
    let days = options["days"].as_i64().unwrap_or(1);
    ensure!(matches!(days,0|1|7|30), "Ungültiger Zeitraum.");
    let after = &options["after"];
    rows(db,&format!("SELECT m.id,m.read_revision,m.subject,m.sender,m.sender_name,m.date,m.read_origin_at,m.read_origin,
        (SELECT email FROM accounts WHERE id=m.account_id) AS mailbox {RECENT_SERVER_READS}
        AND (?2=0 OR m.read_origin_at>=unixepoch('now','localtime','start of day',printf('%d days',1-?2),'utc'))
        AND (?3 IS NULL OR (m.read_origin_at,m.id)<(?3,?4))
        ORDER BY m.read_origin_at DESC,m.id DESC LIMIT 101"),params![owner,days,after["at"].as_i64(),after["id"].as_i64()])
}

pub fn restore_server_reads(db: &mut Connection, owner: i64, items: &Value) -> Result<usize> {
    let selected=items.as_array().context("Bitte Nachrichten auswählen.")?;
    ensure!(!selected.is_empty(),"Bitte Nachrichten auswählen.");
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut changed=0;
    {
        let mut update=tx.prepare(&format!("UPDATE messages SET unread=1,hold_unread=1,read_revision=read_revision+1,
            read_origin='read_correction',read_origin_at=unixepoch() WHERE id=?2 AND read_revision=?3
            AND EXISTS(SELECT 1 {RECENT_SERVER_READS} AND m.id=?2)"))?;
        for row in selected {
            let revision=row["read_revision"].as_i64().context("Lesestatus der Auswahl fehlt.")?;
            changed+=update.execute(params![owner,n(row,"id"),revision])?;
        }
    }
    tx.commit()?;
    Ok(changed)
}

pub(crate) fn received_kind(kind: &str) -> bool {
    !matches!(kind, "sent" | "drafts" | "outbox")
}

// Record a confirmed display separately from the flag. A later manual "unread"
// must survive body downloads, server FLAGS and stale callbacks from another window.
pub fn record_open(db: &mut Connection, id: i64, revision: i64, view: &str) -> Result<bool> {
    if view != "reader" {return Ok(false);}
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let eligible=tx.query_row("SELECT m.unread FROM messages m JOIN folders f ON f.id=m.folder_id
        WHERE m.id=? AND m.read_revision=? AND m.body_state='full' AND f.kind NOT IN ('drafts','outbox')
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id)",
        params![id,revision],|row|row.get::<_,bool>(0)).optional()?;
    let Some(unread)=eligible else {return Ok(false)};
    let first_open=tx.execute("UPDATE messages SET opened_at=unixepoch() WHERE id=? AND opened_at IS NULL",[id])? > 0;
    let change=unread && setting(&tx,"read_mark_mode",json!("open"))? != "manual";
    if change {action_with_read_origin(&tx,id,"read",&json!(true),"reader")?;}
    tx.commit()?;
    Ok(first_open || change)
}

pub fn read_status(db: &Connection, id: i64) -> Result<Value> {
    let mut status = one(db, "SELECT m.subject,m.unread,m.opened_at,m.read_origin,m.read_origin_at,a.email AS mailbox,
        f.name,f.remote_name,f.kind,EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) AS scheduled
        FROM messages m JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts a ON a.id=m.account_id
        WHERE m.id=?", [id])?;
    let path = crate::mailboxes::path(&status);
    status["folder"] = if on(&status["scheduled"]) { "Postausgang".into() }
        else if s(&status, "kind") == "inbox" && path.eq_ignore_ascii_case("INBOX") { "Posteingang".into() }
        else { path.into() };
    status["filing_reason"]=crate::rules::filing_reason(db,id)?;
    Ok(status)
}

pub fn message(db: &Connection, id: i64) -> Result<Value> {
    let mut m=one(db,"SELECT m.*,EXISTS(SELECT 1 FROM offline_pins132 p WHERE p.id=m.id) AS kept132,fl.id AS favorite_label,fl.name AS favorite_name,fl.color AS favorite_color,CASE WHEN q.message_id IS NOT NULL THEN 'outbox' WHEN f.trash_root IS NULL THEN f.kind ELSE 'trash' END AS folder_kind,(SELECT answered FROM reply_watch w WHERE w.message_id=m.id) AS watch_answered,u.due AS followup_due,u.done AS followup_done,coalesce(x.pinned,0) AS pinned,coalesce(x.wake,0) AS wake,q.due AS send_due,CASE WHEN q.message_id IS NULL AND f.kind='outbox' THEN 'imported' ELSE q.state END AS send_state,q.error AS send_error FROM mail_marks135 m JOIN folders f ON f.id=m.folder_id LEFT JOIN mail_followups u ON u.message_id=m.id LEFT JOIN mail_attention x ON x.message_id=m.id LEFT JOIN scheduled_mail q ON q.message_id=m.id LEFT JOIN favorite_labels fl ON fl.id=m.favorite_id WHERE m.id=?",[id])?;
    m["starred"]=json!(i64::from(on(&m["favorite135"]) || on(&m["marked135"])));
    m["attachments"]=rows(db,"SELECT id,filename,content_type,content_id,size,is_attachment FROM attachments WHERE message_id=? ORDER BY id",[id])?.into();
    m["private_note"]=crate::message_notes::snippet(db,id)?.into();
    m["filing_reason"] =crate::rules::filing_reason(db,id)?;
    m["extra"] = setting(db, &format!("draft_extra_{id}"), json!({}))?;
    crate::reply_contacts::previous_source(db, &mut m)?;
    Ok(m)
}
pub fn queue(db: &Connection, m: &Value, op: &str, payload: Value) -> Result<()> {
    if m["uid"].is_null() || m["account_id"].is_null() {
        return Ok(());
    }
    let id = n(m, "id");
    let p = payload.to_string();
    if db.prepare_cached("UPDATE remote_operations SET payload=?,error='' WHERE message_id=? AND operation=?")?
        .execute(params![p, id, op])? == 0
    {
        db.prepare_cached("INSERT INTO remote_operations(account_id,message_id,source_folder_id,uid,uidvalidity,operation,payload,created) VALUES(?,?,?,?,?,?,?,?)")?.execute(params![n(m,"account_id"),id,m["remote_folder_id"].as_i64().unwrap_or(n(m,"folder_id")),s(m,"uid"),s(m,"uidvalidity"),op,p,now()])?;
    }
    db.prepare_cached("UPDATE messages SET sync_state='pending' WHERE id=?")?.execute([id])?;
    Ok(())
}
/// Both explicit read commands commit local state and the corresponding IMAP jobs together.
pub(crate) fn mark_batch_read(
    tx: &rusqlite::Transaction<'_>,
    ids: &[i64],
    origin: &'static str,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Vec<i64>> {
    use std::sync::atomic::Ordering;
    // Each batch names exact primary keys. The unread index would rescan all unread mail for each batch.
    let mut update = tx.prepare_cached(
        "UPDATE messages NOT INDEXED SET unread=0,read_revision=read_revision+1,hold_unread=0,
         read_origin=?2,read_origin_at=unixepoch()
         WHERE unread=1 AND id IN (SELECT value FROM json_each(?1)) RETURNING id"
    )?;
    let mut changed = Vec::new();
    for batch in ids.chunks(512) {
        ensure!(!stop.load(Ordering::Relaxed), "Abgebrochen.");
        let members = serde_json::to_string(batch)?;
        let remote = rows(tx,
            "SELECT m.id,m.account_id,m.folder_id,m.remote_folder_id,m.uid,m.uidvalidity
             FROM messages m NOT INDEXED JOIN accounts a ON a.id=m.account_id
             WHERE m.id IN (SELECT value FROM json_each(?)) AND m.unread=1
               AND m.uid IS NOT NULL AND a.local_read_status=0
               AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id)", [&members])?;
        for message in remote {
            queue(tx, &message, "flag_unread", json!({"value":false}))?;
        }
        for row in update.query_map(params![members,origin], |r| r.get::<_,i64>(0))? {
            changed.push(row?);
        }
    }
    ensure!(!stop.load(Ordering::Relaxed), "Abgebrochen.");
    Ok(changed)
}
pub fn action(db: &Connection, id: i64, op: &str, val: &Value) -> Result<()> {
    action_with_read_origin(db, id, op, val, "manual")
}
pub(crate) fn action_with_read_origin(db: &Connection, id: i64, op: &str, val: &Value, origin: &'static str) -> Result<()> {
    let m=one(db,"SELECT m.id,m.account_id,m.folder_id,m.uid,m.uidvalidity,m.remote_folder_id,m.unread,m.opened_at,a.local_read_status,a.protect_incoming,CASE WHEN f.trash_root IS NULL THEN f.kind ELSE 'trash' END AS kind FROM messages m JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts a ON a.id=m.account_id WHERE m.id=?",[id])?;
    let scheduled = db.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=?)",
        [id], |r| r.get::<_,bool>(0))?;
    let explicit_read = op == "read" && on(val) && matches!(origin, "selection" | "folder_action");
    ensure!(!scheduled || explicit_read, "Bitte den geplanten Versand zuerst im Postausgang zurücknehmen.");
    // A filing rule can move an incoming message before applying its remaining actions.
    // The opening requirement must therefore follow the message across folder changes.
    if op=="read" && on(val) && (origin=="rule" || (!explicit_read && on(&m["unread"]) && m["opened_at"].is_null())) {
        return Ok(());
    }
    match op {
        "snooze" | "pin" => crate::productivity::attention(db, id, op, val)?,
        "read" | "star" | "favorite" => {
            let (col, remote) = if op == "read" {
                ("unread", "flag_unread")
            } else {
                ("starred", "flag_starred")
            };
            let enabled = if op == "favorite" {
                let choice = val.as_i64().filter(|v| *v >= -1).context("Ungültige Favoritenauswahl.")?;
                crate::favorites::apply(db, id, choice)?;
                return Ok(());
            } else { on(val) };
            let restored = op=="star" && db.execute("DELETE FROM legacy_color_stars135 WHERE message_id=?",[id])?>0;
            if op!="read" {db.execute("DELETE FROM protocol_local_stars WHERE message=?",[id])?;}
            let local = if op == "read" { !enabled } else { enabled };
            let changed = if op == "read" {
                // A manual "unread" also cancels a delayed automatic read in another window.
                db.execute("UPDATE messages SET read_revision=read_revision+1, unread=?1,
                    read_origin=CASE WHEN unread<>?1 THEN ?2 ELSE read_origin END,
                    read_origin_at=CASE WHEN unread<>?1 THEN unixepoch() ELSE read_origin_at END,
                    hold_unread=CASE WHEN NOT ?1 THEN 0 WHEN ?4 THEN 1 ELSE hold_unread END
                    WHERE id=?3", params![local,origin,id,on(&m["protect_incoming"]) && !on(&m["local_read_status"]) && !m["uid"].is_null()])?;
                on(&m["unread"]) != local
            } else {
                db.execute(&format!("UPDATE messages SET {col}=? WHERE id=? AND {col}!=?"), params![local,id,local])? > 0
            };
            if (changed || restored) && op=="star" && local && setting(db,"options134",json!({}))?["flagTask"]==true {
                let added=db.execute("INSERT INTO tasks(title) SELECT coalesce(nullif(subject,''),'E-Mail') FROM messages WHERE id=?1 AND NOT EXISTS(SELECT 1 FROM task_details WHERE source_message=?1)",[id])?;
                if added>0 { db.execute("INSERT INTO task_details(task,source_message) VALUES(?,?)",params![db.last_insert_rowid(),id])?; }
            }
            if changed && !scheduled && !(op == "read" && on(&m["local_read_status"])) {
                queue(db, &m, remote, json!({"value":local}))?;
            }
        }
        "followup" => crate::workflows::followup(db, id, val)?,
        "category" => {
            db.execute("DELETE FROM labels14 WHERE mid=?",[id])?;
            db.execute(
                "UPDATE messages SET category=? WHERE id=?",
                params![val.as_str().unwrap_or(""), id],
            )?;
        }
        "move" | "archive" | "trash" | "junk" | "inbox" => {
            let aid = m["account_id"].as_i64();
            let dest = if op == "move" {
                let dest = crate::import_sync::logical_folder(db,val.as_i64().context("Zielordner fehlt")?)?;
                ensure!(
                    db.query_row(
                        "SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND account_id IS ?)",
                        params![dest, aid],
                        |r| r.get::<_, bool>(0)
                    )?,
                    "Der Zielordner gehört zu einem anderen Konto."
                );
                dest
            } else if op == "inbox" {
                crate::trash_restore::inbox(db, aid)?
            } else {
                let (name, kind) = FOLDERS.iter().find(|(_, k)| *k == op).unwrap();
                folder(db, aid, name, kind, None)?
            };
            if dest != n(&m, "folder_id") {
                db.execute("UPDATE mail_attention SET wake=0 WHERE message_id=?", [id])?;
                queue(db, &m, "move", json!({"folder_id":dest}))?;
                db.execute("UPDATE messages SET remote_folder_id=CASE WHEN uid IS NOT NULL THEN COALESCE(remote_folder_id,folder_id) ELSE remote_folder_id END,folder_id=? WHERE id=?",params![dest,id])?;
            }
        }
        "purge" => {
            ensure!(
                s(&m, "kind") == "trash",
                "Endgültiges Löschen ist nur im Papierkorb möglich."
            );
            purge_message(db, &m)?;
        }
        _ => bail!("Unbekannte Nachrichtenaktion."),
    }
    Ok(())
}
// Callers restrict the folder and exclude scheduled mail inside their write transaction.
pub(crate) fn purge_message(db: &Connection, message: &Value) -> Result<()> {
    let id = n(message, "id");
    db.execute("INSERT OR REPLACE INTO purge_identity(id,account_id,folder_id,message_id,size,raw_path,move_digest)
        SELECT id,account_id,remote_folder_id,message_id,size,raw_path,move_digest FROM messages
        WHERE id=? AND uid IS NULL AND sync_state='awaiting-uid' AND remote_folder_id IS NOT NULL AND account_id IS NOT NULL", [id])?;
    queue(db, message, "delete", json!({}))?;
    db.execute(
        "DELETE FROM remote_operations WHERE message_id=? AND operation!='delete'",
        [id],
    )?;
    db.execute("DELETE FROM messages WHERE id=?", [id])?;
    db.execute(
        "DELETE FROM settings WHERE key=?",
        [format!("draft_extra_{id}")],
    )?;
    Ok(())
}
pub fn valid_email(v: &str) -> bool {
    let Ok(parsed) = v.parse::<lettre::Address>() else {
        return false;
    };
    parsed.to_string() == v && !v.contains(['\r', '\n'])
}
pub fn save_account(db: &Connection, a: &Value) -> Result<i64> {
    let email = s(a, "email").trim();
    ensure!(
        valid_email(email),
        "Bitte eine gültige E-Mail-Adresse eingeben."
    );
    for side in ["imap", "smtp"] {
        let h = s(a, &format!("{side}_host"));
        ensure!(
            !h.is_empty()
                && h.len() < 254
                && !h.contains(|c: char| c.is_whitespace() || "/@?#".contains(c)),
            "Ungültiger Servername."
        );
        ensure!(
            (1..=65535).contains(&n(a, &format!("{side}_port"))),
            "Ungültige Portnummer."
        );
        ensure!(
            matches!(s(a, &format!("{side}_security")), "ssl" | "starttls"),
            "Bitte TLS oder STARTTLS auswählen."
        );
    }
    let id = if n(a, "id") > 0 {
        Some(n(a, "id"))
    } else {
        db.query_row(
            "SELECT id FROM accounts WHERE email=? COLLATE NOCASE",
            [email],
            |r| r.get(0),
        )
        .optional()?
    };
    // A verified edit can race a new delegated link. Check the resolved
    // account again inside the same transaction used to write its credentials.
    if let Some(key)=id {crate::shared_accounts::check_edit(db,key,a)?;}
    let existing_protocol = id
        .map(|id| {
            db.query_row("SELECT protocol FROM accounts WHERE id=?", [id], |r| {
                r.get::<_, String>(0)
            })
        })
        .transpose()?;
    let protocol = a["protocol"]
        .as_str()
        .or(existing_protocol.as_deref())
        .unwrap_or("imap");
    ensure!(
        matches!(protocol, "imap" | "pop3")
            && existing_protocol.as_ref().is_none_or(|p| p == protocol),
        "Bitte den Protokollwechsel direkt beim Postfach öffnen."
    );
    let fields = [
        "name",
        "email",
        "imap_host",
        "imap_port",
        "imap_security",
        "smtp_host",
        "smtp_port",
        "smtp_security",
        "username",
        "auth_type",
        "enabled",
    ];
    let mut vals = fields.iter().map(|k| sql(&a[*k])).collect::<Vec<_>>();
    if s(a, "username").is_empty() {
        vals[8] = email.to_string().into();
    }
    if s(a, "name").is_empty() {
        vals[0] = email.to_string().into();
    }
    if a["enabled"].is_null() {
        vals[10] = 1.into();
    }
    if a["auth_type"].is_null() {
        vals[9] = "password".to_owned().into();
    }
    let id = if let Some(id) = id {
        vals.push(id.into());
        ensure!(
            db.execute(
                &format!(
                    "UPDATE accounts SET {} WHERE id=?",
                    fields
                        .iter()
                        .map(|k| format!("{k}=?"))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                params_from_iter(vals)
            )? == 1,
            "Konto fehlt."
        );
        id
    } else {
        vals.push(now().into());
        db.execute(
            &format!(
                "INSERT INTO accounts({},created) VALUES(?,?,?,?,?,?,?,?,?,?,?,?)",
                fields.join(",")
            ),
            params_from_iter(vals),
        )?;
        db.last_insert_rowid()
    };
    db.execute(
        "UPDATE accounts SET protocol=? WHERE id=?",
        params![protocol, id],
    )?;
    crate::folder_navigation::account(db, id)?;
    Ok(id)
}
