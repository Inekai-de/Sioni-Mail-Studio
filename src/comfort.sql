CREATE TABLE IF NOT EXISTS filing_recent(
    folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE, used INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS filing_batches(
    token TEXT PRIMARY KEY, created INTEGER NOT NULL, rule_snapshot TEXT
);
CREATE TABLE IF NOT EXISTS filing_entries(
    token TEXT NOT NULL REFERENCES filing_batches(token) ON DELETE CASCADE,
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    source INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    target INTEGER NOT NULL, revision INTEGER NOT NULL, prior_revision INTEGER, source_trash_root INTEGER, wake INTEGER NOT NULL,
    PRIMARY KEY(token,message)
);
CREATE INDEX IF NOT EXISTS filing_by_message_revision ON filing_entries(message,target,revision);
CREATE TABLE IF NOT EXISTS mail_trash_origins(
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    source INTEGER REFERENCES folders(id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS trash_origins_by_folder ON mail_trash_origins(source);
CREATE TRIGGER IF NOT EXISTS mail_enters_trash AFTER UPDATE OF folder_id ON messages
WHEN OLD.folder_id<>NEW.folder_id
 AND EXISTS(SELECT 1 FROM folders WHERE id=OLD.folder_id AND kind<>'trash' AND trash_root IS NULL)
 AND EXISTS(SELECT 1 FROM folders WHERE id=NEW.folder_id AND (kind='trash' OR trash_root IS NOT NULL))
BEGIN
    INSERT INTO mail_trash_origins(message,source) VALUES(NEW.id,OLD.folder_id)
        ON CONFLICT(message) DO UPDATE SET source=excluded.source;
END;
CREATE TRIGGER IF NOT EXISTS mail_leaves_trash AFTER UPDATE OF folder_id ON messages
WHEN OLD.folder_id<>NEW.folder_id AND EXISTS(SELECT 1 FROM mail_trash_origins WHERE message=NEW.id)
 AND EXISTS(SELECT 1 FROM folders WHERE id=NEW.folder_id AND kind<>'trash' AND trash_root IS NULL)
BEGIN
    DELETE FROM mail_trash_origins WHERE message=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS filing_revision AFTER UPDATE OF folder_id ON messages
WHEN OLD.folder_id<>NEW.folder_id BEGIN
    UPDATE messages SET filing_revision=filing_revision+1 WHERE id=NEW.id;
END;
CREATE INDEX IF NOT EXISTS contact_history_order ON messages((CASE WHEN substr(date,1,1) BETWEEN '0' AND '9' THEN coalesce(unixepoch(date),0) ELSE 0 END) DESC,id DESC);
CREATE TABLE IF NOT EXISTS mail_activity(
    account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    received INTEGER NOT NULL DEFAULT 0, detail TEXT NOT NULL DEFAULT '', finished TEXT NOT NULL DEFAULT '',
    cancelled INTEGER NOT NULL DEFAULT 0, started TEXT NOT NULL DEFAULT '', upload_detail TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS message_notes(
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    body TEXT NOT NULL, updated INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS message_notes_recent ON message_notes(updated DESC,message DESC);
CREATE TABLE IF NOT EXISTS paused_import_accounts(
    account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS rule_filing_reason (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    rule INTEGER REFERENCES rules(id) ON DELETE SET NULL,
    rule_name TEXT NOT NULL
);
CREATE TRIGGER IF NOT EXISTS rule_filing_moved AFTER UPDATE OF folder_id ON messages
WHEN OLD.folder_id<>NEW.folder_id BEGIN
    DELETE FROM rule_filing_reason WHERE message=NEW.id;
END;
CREATE TABLE IF NOT EXISTS reply_alert (
    message INTEGER PRIMARY KEY REFERENCES reply_watch(message_id) ON DELETE CASCADE,
    due INTEGER NOT NULL, wake INTEGER NOT NULL DEFAULT 0, dismissed INTEGER NOT NULL DEFAULT 0, alerted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS reply_alert_due ON reply_alert(dismissed,due);

CREATE TABLE IF NOT EXISTS people18(mid INTEGER REFERENCES messages(id) ON DELETE CASCADE,email TEXT COLLATE NOCASE,done INTEGER DEFAULT 0,PRIMARY KEY(mid,email));
CREATE TABLE IF NOT EXISTS branches18(owner INTEGER,token TEXT,PRIMARY KEY(owner,token));
CREATE INDEX IF NOT EXISTS replies18 ON reply_links(message_id,owner,parent);
CREATE TABLE IF NOT EXISTS known18(owner INTEGER,email TEXT,PRIMARY KEY(owner,email));
CREATE TABLE IF NOT EXISTS travel_text18(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,content TEXT NOT NULL);
CREATE TRIGGER IF NOT EXISTS travel_done18 AFTER UPDATE OF body_state ON messages WHEN new.body_state<>'headers' BEGIN DELETE FROM travel_text18 WHERE mid=new.id; END;

CREATE TABLE IF NOT EXISTS prefs19(owner INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, data TEXT NOT NULL CHECK(json_valid(data)));
CREATE TABLE IF NOT EXISTS aside19(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS prepared19(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, sender TEXT NOT NULL, body TEXT NOT NULL);
CREATE VIEW IF NOT EXISTS direct21 AS SELECT m.id FROM messages m JOIN accounts a ON m.account_id=a.id JOIN prefs19 p ON p.owner=a.id WHERE json_extract(p.data,'$.direct') AND (instr(','||replace(replace(replace(lower(m.recipient),' ',''),'<',','),'>',',')||',',','||lower(a.email)||',')>0 OR EXISTS(SELECT 1 FROM json_each(p.data,'$.aliases') j WHERE j.value LIKE '%@%' AND instr(','||replace(replace(replace(lower(m.recipient),' ',''),'<',','),'>',',')||',',','||lower(j.value)||',')>0));
