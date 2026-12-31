CREATE TABLE IF NOT EXISTS accounts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL DEFAULT '', email TEXT NOT NULL,
    imap_host TEXT NOT NULL DEFAULT '', imap_port INTEGER NOT NULL DEFAULT 993,
    imap_security TEXT NOT NULL DEFAULT 'ssl', smtp_host TEXT NOT NULL DEFAULT '',
    smtp_port INTEGER NOT NULL DEFAULT 465, smtp_security TEXT NOT NULL DEFAULT 'ssl',
    username TEXT NOT NULL DEFAULT '', auth_type TEXT NOT NULL DEFAULT 'password',
    enabled INTEGER NOT NULL DEFAULT 1, created TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS folders (
    id INTEGER PRIMARY KEY AUTOINCREMENT, account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL, remote_name TEXT, kind TEXT NOT NULL DEFAULT 'custom',
    uidvalidity TEXT NOT NULL DEFAULT '', last_uid INTEGER NOT NULL DEFAULT 0
);
CREATE UNIQUE INDEX IF NOT EXISTS folder_identity ON folders(COALESCE(account_id,0), COALESCE(remote_name,name));
CREATE TABLE IF NOT EXISTS messages (
    id INTEGER PRIMARY KEY AUTOINCREMENT, account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    uid TEXT, uidvalidity TEXT, message_id TEXT NOT NULL DEFAULT '',
    subject TEXT NOT NULL DEFAULT '', sender TEXT NOT NULL DEFAULT '', sender_name TEXT NOT NULL DEFAULT '',
    recipient TEXT NOT NULL DEFAULT '', cc TEXT NOT NULL DEFAULT '', date TEXT NOT NULL DEFAULT '',
    body_text TEXT NOT NULL DEFAULT '', body_html TEXT NOT NULL DEFAULT '',
    unread INTEGER NOT NULL DEFAULT 1, starred INTEGER NOT NULL DEFAULT 0,
    category TEXT NOT NULL DEFAULT '', has_attachments INTEGER NOT NULL DEFAULT 0,
    preview TEXT NOT NULL DEFAULT '', source_key TEXT NOT NULL UNIQUE,
    raw_path TEXT NOT NULL DEFAULT '', size INTEGER NOT NULL DEFAULT 0,
    sync_state TEXT NOT NULL DEFAULT 'local', created TEXT NOT NULL DEFAULT '',
    rule_queue TEXT NOT NULL DEFAULT '', rule_hit INTEGER NOT NULL DEFAULT 0,
    remote_folder_id INTEGER
);
CREATE INDEX IF NOT EXISTS local_mail_raw ON messages(folder_id,raw_path) WHERE account_id IS NULL;
CREATE INDEX IF NOT EXISTS local_mail_identity ON messages(folder_id,trim(message_id)) WHERE account_id IS NULL AND message_id<>'';
CREATE INDEX IF NOT EXISTS messages_import_raw ON messages(folder_id,raw_path);
CREATE INDEX IF NOT EXISTS messages_import_identity ON messages(folder_id,trim(message_id)) WHERE message_id<>'';
CREATE INDEX IF NOT EXISTS messages_folder_date ON messages(folder_id,date DESC,id DESC);
CREATE INDEX IF NOT EXISTS messages_account_uid ON messages(account_id,folder_id,uidvalidity,uid);
CREATE INDEX IF NOT EXISTS messages_unread ON messages(unread,folder_id);
CREATE INDEX IF NOT EXISTS messages_category ON messages(category) WHERE category<>'';
CREATE TABLE IF NOT EXISTS imported_imap_mail(
 message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,marker TEXT NOT NULL UNIQUE,
 publish INTEGER NOT NULL DEFAULT 0,attempt_folder INTEGER REFERENCES folders(id) ON DELETE SET NULL
);
CREATE INDEX IF NOT EXISTS imported_imap_held ON imported_imap_mail(publish) WHERE publish=2;
CREATE INDEX IF NOT EXISTS imported_imap_pending ON imported_imap_mail(publish,attempt_folder) WHERE publish=1;
CREATE INDEX IF NOT EXISTS imported_imap_attempt_folder ON imported_imap_mail(attempt_folder) WHERE attempt_folder IS NOT NULL;
CREATE TABLE IF NOT EXISTS import_server_folders(
 folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,parent INTEGER REFERENCES folders(id) ON DELETE SET NULL,leaf TEXT NOT NULL, paused INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS import_upload_control(
 account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, generation INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS import_folder_merges(
 source INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
 target INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE CHECK(source<>target)
);
CREATE INDEX IF NOT EXISTS import_merge_target ON import_folder_merges(target);
CREATE TRIGGER IF NOT EXISTS import_merge_insert AFTER INSERT ON messages
 WHEN EXISTS(SELECT 1 FROM import_folder_merges WHERE source=NEW.folder_id) BEGIN
 UPDATE messages SET remote_folder_id=CASE WHEN uid IS NOT NULL THEN coalesce(remote_folder_id,folder_id) ELSE remote_folder_id END,
   folder_id=(SELECT target FROM import_folder_merges WHERE source=NEW.folder_id) WHERE id=NEW.id;
END;
CREATE TRIGGER IF NOT EXISTS import_merge_move AFTER UPDATE OF folder_id ON messages
 WHEN EXISTS(SELECT 1 FROM import_folder_merges WHERE source=NEW.folder_id) BEGIN
 UPDATE messages SET folder_id=(SELECT target FROM import_folder_merges WHERE source=NEW.folder_id) WHERE id=NEW.id;
END;
CREATE TABLE IF NOT EXISTS import_merged_uids(
 folder INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE, validity TEXT NOT NULL, uid TEXT NOT NULL,
 PRIMARY KEY(folder,validity,uid)
);
CREATE TABLE IF NOT EXISTS import_merged_markers(
 marker TEXT PRIMARY KEY, folder INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS attachments (
    id INTEGER PRIMARY KEY AUTOINCREMENT, message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    filename TEXT NOT NULL, content_type TEXT NOT NULL, size INTEGER NOT NULL,
    path TEXT NOT NULL, content_id TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS pending_attachment_review (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS contacts (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL DEFAULT '', email TEXT NOT NULL DEFAULT '',
    phone TEXT NOT NULL DEFAULT '', company TEXT NOT NULL DEFAULT '', notes TEXT NOT NULL DEFAULT '',
    contact_details TEXT NOT NULL DEFAULT '', birthday TEXT NOT NULL DEFAULT '',
    raw_vcard TEXT NOT NULL DEFAULT '', photo_key TEXT NOT NULL DEFAULT '', source_key TEXT, metadata TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS birthday_alerts (
    contact INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE, day TEXT NOT NULL,
    wake INTEGER NOT NULL DEFAULT 0, dismissed INTEGER NOT NULL DEFAULT 0, alerted INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY(contact,day)
);
CREATE INDEX IF NOT EXISTS contacts_normalized_email ON contacts(trim(email) COLLATE NOCASE);
CREATE TABLE IF NOT EXISTS local_calendars (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS calendar_appearance (
    key TEXT PRIMARY KEY, color TEXT, visible INTEGER NOT NULL DEFAULT 1
);
CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL DEFAULT '', start TEXT NOT NULL DEFAULT '',
    end TEXT NOT NULL DEFAULT '', location TEXT NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '',
    priority INTEGER NOT NULL DEFAULT 0 CHECK(priority BETWEEN 0 AND 9),
    category TEXT NOT NULL DEFAULT '',
    show_as TEXT NOT NULL DEFAULT '', in_person INTEGER,
    calendar_private INTEGER, meeting_type TEXT NOT NULL DEFAULT '',
    color TEXT NOT NULL DEFAULT '#3985ff', all_day INTEGER NOT NULL DEFAULT 0, uid TEXT,
    local_calendar INTEGER REFERENCES local_calendars(id) ON DELETE SET NULL, series_origin INTEGER,
    ical_raw TEXT NOT NULL DEFAULT '', recurrence TEXT NOT NULL DEFAULT '', source_key TEXT, metadata TEXT NOT NULL DEFAULT '{}'
);
CREATE TABLE IF NOT EXISTS tasks (
    id INTEGER PRIMARY KEY AUTOINCREMENT, title TEXT NOT NULL DEFAULT '', due TEXT NOT NULL DEFAULT '',
    priority INTEGER NOT NULL DEFAULT 1, done INTEGER NOT NULL DEFAULT 0, source_key TEXT
);
CREATE TABLE IF NOT EXISTS rules (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1,
    owner INTEGER NOT NULL DEFAULT -1, exceptions TEXT NOT NULL DEFAULT '[]',
    match_all INTEGER NOT NULL DEFAULT 1, conditions TEXT NOT NULL DEFAULT '[]',
    actions TEXT NOT NULL DEFAULT '[]', stop INTEGER NOT NULL DEFAULT 0, position INTEGER NOT NULL DEFAULT 0
);
-- Only fresh arrivals waiting for body-dependent rules are kept here.
CREATE TABLE IF NOT EXISTS forward_rule_pending (
 message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
-- The delivery identity survives deleting the original or its sent copy.
CREATE TABLE IF NOT EXISTS rule_forwards (
 token TEXT PRIMARY KEY, account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
 identity TEXT NOT NULL, recipient TEXT NOT NULL COLLATE NOCASE,
 source INTEGER REFERENCES messages(id) ON DELETE SET NULL, rule INTEGER REFERENCES rules(id) ON DELETE SET NULL,
 due INTEGER, attempts INTEGER NOT NULL DEFAULT 0, UNIQUE(account,identity,recipient)
);
CREATE INDEX IF NOT EXISTS rule_forward_due ON rule_forwards(due) WHERE due IS NOT NULL;
CREATE INDEX IF NOT EXISTS rule_forward_source ON rule_forwards(source) WHERE source IS NOT NULL;
CREATE INDEX IF NOT EXISTS rule_forward_rule ON rule_forwards(rule) WHERE rule IS NOT NULL;
CREATE TABLE IF NOT EXISTS pending_folder_creates (
    folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS blocked_mail_files (digest TEXT PRIMARY KEY, reason TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS message_templates (
    id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL,
    name_key TEXT NOT NULL UNIQUE, subject TEXT NOT NULL, body TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS recent_mail (message_id INTEGER NOT NULL UNIQUE REFERENCES messages(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS recent_search (criteria TEXT NOT NULL UNIQUE);
CREATE TABLE IF NOT EXISTS remote_operations (
    id INTEGER PRIMARY KEY AUTOINCREMENT, account_id INTEGER NOT NULL,
    message_id INTEGER, source_folder_id INTEGER NOT NULL,
    uid TEXT NOT NULL, uidvalidity TEXT NOT NULL,
    operation TEXT NOT NULL, payload TEXT NOT NULL DEFAULT '{}',
    created TEXT NOT NULL, error TEXT NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS mail_followups (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    due TEXT NOT NULL, done INTEGER NOT NULL DEFAULT 0 CHECK(done IN (0,1))
);
CREATE INDEX IF NOT EXISTS followups_by_due ON mail_followups(done,due,message_id);
CREATE TABLE IF NOT EXISTS quick_steps (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE, actions TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS spam_senders (
    owner INTEGER NOT NULL, address TEXT NOT NULL COLLATE NOCASE, blocked INTEGER NOT NULL,
    PRIMARY KEY(owner,address)
);
CREATE TABLE IF NOT EXISTS mail_trusted_sources (
    owner INTEGER NOT NULL, kind TEXT NOT NULL CHECK(kind IN('address','domain')), source TEXT NOT NULL,
    PRIMARY KEY(owner,kind,source)
);
CREATE TABLE IF NOT EXISTS global_sender_rules (
    kind TEXT NOT NULL CHECK(kind IN ('address','domain')),
    source TEXT NOT NULL COLLATE NOCASE,
    blocked INTEGER NOT NULL CHECK(blocked IN (0,1) AND (blocked=1 OR kind='address')),
    PRIMARY KEY(kind,source)
);
CREATE TABLE IF NOT EXISTS mail_blocked_domains (
    owner INTEGER NOT NULL, domain TEXT NOT NULL, PRIMARY KEY(owner,domain)
);
CREATE TRIGGER IF NOT EXISTS remove_account_blocked_domains AFTER DELETE ON accounts BEGIN
    DELETE FROM mail_blocked_domains WHERE owner=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS remove_account_trusted_sources AFTER DELETE ON accounts BEGIN
    DELETE FROM mail_trusted_sources WHERE owner=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS remove_account_spam_senders AFTER DELETE ON accounts BEGIN
    DELETE FROM spam_senders WHERE owner=OLD.id;
END;

CREATE TABLE IF NOT EXISTS folder_jobs (
    folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    op TEXT NOT NULL, argument TEXT NOT NULL DEFAULT '', parent_id INTEGER,
    source TEXT NOT NULL DEFAULT '', target TEXT NOT NULL DEFAULT '', validity TEXT NOT NULL DEFAULT '',
    started INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS trashed_folders (
    folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE, previous_name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS thread_nodes (
    id INTEGER PRIMARY KEY, owner INTEGER NOT NULL, token TEXT NOT NULL,
    thread_id INTEGER NOT NULL DEFAULT 0, UNIQUE(owner,token)
);
CREATE INDEX IF NOT EXISTS thread_node_group ON thread_nodes(thread_id);
CREATE TABLE IF NOT EXISTS thread_members (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    thread_id INTEGER NOT NULL, complete INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS thread_member_group ON thread_members(thread_id);
CREATE TABLE IF NOT EXISTS pending_thread_index (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS queue_thread_index AFTER INSERT ON messages BEGIN
    INSERT OR IGNORE INTO pending_thread_index(message_id) VALUES(NEW.id);
END;
CREATE TRIGGER IF NOT EXISTS finish_thread_index AFTER INSERT ON thread_members BEGIN
    DELETE FROM pending_thread_index WHERE message_id=NEW.message_id;
END;
CREATE TRIGGER IF NOT EXISTS requeue_thread_index AFTER DELETE ON thread_members BEGIN
    INSERT OR IGNORE INTO pending_thread_index(message_id) SELECT id FROM messages WHERE id=OLD.message_id;
END;
CREATE TRIGGER IF NOT EXISTS remove_account_thread_nodes AFTER DELETE ON accounts BEGIN
    DELETE FROM thread_nodes WHERE owner=OLD.id;
END;
CREATE TABLE IF NOT EXISTS mail_attention (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    pinned INTEGER NOT NULL DEFAULT 0, wake INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS mail_wake ON mail_attention(wake) WHERE wake>0;
CREATE TABLE IF NOT EXISTS scheduled_mail (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    token TEXT NOT NULL UNIQUE, due INTEGER NOT NULL, state TEXT NOT NULL DEFAULT 'ready',
    error TEXT NOT NULL DEFAULT '', envelope TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS scheduled_due ON scheduled_mail(state,due);
CREATE TABLE IF NOT EXISTS contact_lists (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL COLLATE NOCASE UNIQUE
);
CREATE TABLE IF NOT EXISTS contact_members (
    list_id INTEGER NOT NULL REFERENCES contact_lists(id) ON DELETE CASCADE,
    email TEXT NOT NULL COLLATE NOCASE, PRIMARY KEY(list_id,email)
);
-- Keep direct addresses independent of the contact directory. Removing a
-- contact releases its association without deleting a saved list member.
CREATE TABLE IF NOT EXISTS contact_list_options (
    list_id INTEGER PRIMARY KEY REFERENCES contact_lists(id) ON DELETE CASCADE,
    category TEXT NOT NULL DEFAULT '',
    kind TEXT NOT NULL DEFAULT 'neutral' CHECK(kind IN ('neutral','private','business'))
);
CREATE TABLE IF NOT EXISTS contact_list_links (
    list_id INTEGER NOT NULL, email TEXT NOT NULL COLLATE NOCASE,
    contact INTEGER NOT NULL REFERENCES contacts(id) ON DELETE CASCADE,
    slot TEXT NOT NULL CHECK(slot IN ('home','work','other')),
    PRIMARY KEY(list_id,email),
    FOREIGN KEY(list_id,email) REFERENCES contact_members(list_id,email) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS contact_list_people ON contact_list_links(contact);
CREATE TABLE IF NOT EXISTS contact_list_children (
    list_id INTEGER NOT NULL REFERENCES contact_lists(id) ON DELETE CASCADE,
    child_id INTEGER NOT NULL REFERENCES contact_lists(id) ON DELETE RESTRICT,
    CHECK(list_id<>child_id), PRIMARY KEY(list_id,child_id)
);
CREATE INDEX IF NOT EXISTS contact_list_parents ON contact_list_children(child_id);


CREATE TABLE IF NOT EXISTS dav_sources (
    id INTEGER PRIMARY KEY, kind TEXT NOT NULL, name TEXT NOT NULL, url TEXT NOT NULL,
    username TEXT NOT NULL DEFAULT '', last_sync TEXT NOT NULL DEFAULT '', UNIQUE(kind,url)
);
CREATE TABLE IF NOT EXISTS ms_calendars (
    source INTEGER PRIMARY KEY REFERENCES dav_sources(id) ON DELETE CASCADE, calendar_id TEXT NOT NULL,
    owner TEXT NOT NULL, editable INTEGER NOT NULL, grant_id TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS ms_windows (
    source INTEGER NOT NULL REFERENCES ms_calendars(source) ON DELETE CASCADE, day_from TEXT NOT NULL,
    day_until TEXT NOT NULL, stamp INTEGER NOT NULL, PRIMARY KEY(source,day_from,day_until)
);
CREATE TABLE IF NOT EXISTS dav_objects (
    id INTEGER PRIMARY KEY, source INTEGER NOT NULL REFERENCES dav_sources(id) ON DELETE CASCADE,
    href TEXT NOT NULL, etag TEXT NOT NULL, body TEXT NOT NULL, UNIQUE(source,href)
);
CREATE TABLE IF NOT EXISTS ms_event_times (
    object INTEGER PRIMARY KEY REFERENCES dav_objects(id) ON DELETE CASCADE,
    start_utc TEXT NOT NULL, end_utc TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS dav_links (
    object INTEGER NOT NULL REFERENCES dav_objects(id) ON DELETE CASCADE,
    kind TEXT NOT NULL, item INTEGER NOT NULL, slot TEXT NOT NULL,
    PRIMARY KEY(kind,item), UNIQUE(object,slot)
);
CREATE TABLE IF NOT EXISTS calendar_revision (id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL);
INSERT OR IGNORE INTO calendar_revision VALUES(1,1);
CREATE TRIGGER IF NOT EXISTS calendar_revision_i AFTER INSERT ON events BEGIN UPDATE calendar_revision SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS calendar_revision_u AFTER UPDATE ON events BEGIN UPDATE calendar_revision SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS calendar_revision_d AFTER DELETE ON events BEGIN UPDATE calendar_revision SET version=version+1; END;
CREATE TABLE IF NOT EXISTS pop_downloads (
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    uidl TEXT NOT NULL, message_id INTEGER REFERENCES messages(id) ON DELETE SET NULL,
    PRIMARY KEY(account,uidl)
);
CREATE UNIQUE INDEX IF NOT EXISTS pop_message ON pop_downloads(message_id) WHERE message_id IS NOT NULL;
CREATE TABLE IF NOT EXISTS reply_watch (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    answered INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS reply_links (
    message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    owner INTEGER NOT NULL, parent TEXT NOT NULL, PRIMARY KEY(message_id,parent)
);
CREATE INDEX IF NOT EXISTS reply_link_parent ON reply_links(owner,parent,message_id);
CREATE INDEX IF NOT EXISTS message_reply_id ON messages(account_id,message_id) WHERE message_id<>'';
CREATE TABLE IF NOT EXISTS feeds (
    id INTEGER PRIMARY KEY, name TEXT NOT NULL, url TEXT NOT NULL UNIQUE,
    etag TEXT NOT NULL DEFAULT '', modified TEXT NOT NULL DEFAULT '', refreshed TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS feed_items (
    id INTEGER PRIMARY KEY, feed INTEGER NOT NULL REFERENCES feeds(id) ON DELETE CASCADE, identity TEXT NOT NULL,
    title TEXT NOT NULL, link TEXT NOT NULL DEFAULT '', body TEXT NOT NULL DEFAULT '', date TEXT NOT NULL,
    unread INTEGER NOT NULL DEFAULT 1, starred INTEGER NOT NULL DEFAULT 0, UNIQUE(feed,identity)
);
CREATE INDEX IF NOT EXISTS feed_by_date ON feed_items(feed,date DESC,id DESC);

CREATE TABLE IF NOT EXISTS pgp_bindings (
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    address TEXT COLLATE NOCASE NOT NULL, fingerprint TEXT NOT NULL,
    PRIMARY KEY(account,address)
);
CREATE TABLE IF NOT EXISTS meeting_review(
 event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
 notes TEXT NOT NULL DEFAULT '', revision INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS meeting_minutes(
 event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
 content TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meeting_actions(
 event INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
 task INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE,
 PRIMARY KEY(event,task)
);
CREATE TABLE IF NOT EXISTS meeting_hosts(
  event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, organizer TEXT COLLATE NOCASE NOT NULL,
  sequence INTEGER NOT NULL, cancelled INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS meeting_members(
  event INTEGER NOT NULL REFERENCES meeting_hosts(event) ON DELETE CASCADE,
  address TEXT COLLATE NOCASE NOT NULL, status TEXT NOT NULL DEFAULT 'NEEDS-ACTION', stamp TEXT NOT NULL DEFAULT '',
  PRIMARY KEY(event,address)
);
-- Legacy meetings are required by default. Removing a member clears its role.
CREATE TABLE IF NOT EXISTS meeting_optional(
  event INTEGER NOT NULL, address TEXT COLLATE NOCASE NOT NULL,
  PRIMARY KEY(event,address),
  FOREIGN KEY(event,address) REFERENCES meeting_members(event,address) ON DELETE CASCADE
);
-- Organizer delivery snapshots and per-attendee sequence tracking.
CREATE TABLE IF NOT EXISTS meeting_content(
  event INTEGER PRIMARY KEY REFERENCES meeting_hosts(event) ON DELETE CASCADE,
  fingerprint TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS meeting_versions(
  event INTEGER NOT NULL, address TEXT COLLATE NOCASE NOT NULL, sequence INTEGER NOT NULL,
  PRIMARY KEY(event,address),
  FOREIGN KEY(event,address) REFERENCES meeting_members(event,address) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS meeting_deliveries(
  message INTEGER PRIMARY KEY REFERENCES scheduled_mail(message_id) ON DELETE CASCADE,
  event INTEGER NOT NULL REFERENCES meeting_hosts(event) ON DELETE RESTRICT,
  method TEXT NOT NULL, sequence INTEGER NOT NULL, recipients TEXT NOT NULL,
  fingerprint TEXT NOT NULL, reset_replies INTEGER NOT NULL, UNIQUE(event,method)
);
CREATE TABLE IF NOT EXISTS meeting_queue(
  message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  event INTEGER UNIQUE NOT NULL REFERENCES events(id) ON DELETE RESTRICT,
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, organizer TEXT NOT NULL,
  sequence INTEGER NOT NULL, method TEXT NOT NULL, members TEXT NOT NULL
);
-- Keep pending answers separate from organizer requests. Cancelling a send
-- removes its pending action without touching the invitation or the calendar.
CREATE TABLE IF NOT EXISTS invite_pending(
  message INTEGER PRIMARY KEY REFERENCES scheduled_mail(message_id) ON DELETE CASCADE,
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  source INTEGER REFERENCES messages(id) ON DELETE SET NULL,
  organizer TEXT NOT NULL, uid TEXT NOT NULL, slot TEXT NOT NULL,
  sequence INTEGER NOT NULL, stamp TEXT NOT NULL, status TEXT NOT NULL,
  automatic INTEGER NOT NULL, attachment INTEGER, snapshot TEXT,
  UNIQUE(account,organizer,uid,slot,sequence)
);
CREATE TABLE IF NOT EXISTS invite_answers(
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  organizer TEXT NOT NULL, uid TEXT NOT NULL, slot TEXT NOT NULL,
  sequence INTEGER NOT NULL, status TEXT NOT NULL,
  PRIMARY KEY(account,organizer,uid,slot)
);
CREATE TABLE IF NOT EXISTS declined_invites(
  event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
  previous_show TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS followed_invites(
  event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
  previous_show TEXT NOT NULL, after_id INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS invite_policy_log(
  source INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  reason TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS follow_checked(
  source INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS invite_checked(
  source INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE TABLE IF NOT EXISTS meeting_inbox(
  account INTEGER NOT NULL, organizer TEXT COLLATE NOCASE NOT NULL, uid TEXT NOT NULL, slot TEXT NOT NULL,
  event INTEGER UNIQUE REFERENCES events(id) ON DELETE SET NULL, sequence INTEGER NOT NULL,
  stamp TEXT NOT NULL, cancelled INTEGER NOT NULL DEFAULT 0,
  PRIMARY KEY(account,organizer,uid,slot)
);
CREATE TRIGGER IF NOT EXISTS discard_meeting_queue AFTER DELETE ON scheduled_mail BEGIN
  DELETE FROM meeting_queue WHERE message=old.message_id;
END;

CREATE TABLE IF NOT EXISTS task_details (
 task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
 notes TEXT NOT NULL DEFAULT '', steps TEXT NOT NULL DEFAULT '[]', repeat TEXT NOT NULL DEFAULT '',
 anchor TEXT NOT NULL DEFAULT '', next_created INTEGER NOT NULL DEFAULT 0,
 next_task INTEGER REFERENCES tasks(id) ON DELETE SET NULL,
 source_message INTEGER REFERENCES messages(id) ON DELETE SET NULL,
 remind_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS event_reminder_preferences (
 event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE, minutes INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS event_details (
 event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
 source_message INTEGER REFERENCES messages(id) ON DELETE SET NULL,
 second_minutes INTEGER CHECK(second_minutes BETWEEN 0 AND 10080)
);
CREATE TABLE IF NOT EXISTS inline_replies (
 message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 body TEXT NOT NULL, html TEXT NOT NULL DEFAULT ''
);
CREATE TABLE IF NOT EXISTS reminder_entries (
 kind TEXT NOT NULL CHECK(kind IN ('tasks','events')), item INTEGER NOT NULL, slot TEXT NOT NULL,
 due INTEGER NOT NULL, wake INTEGER NOT NULL DEFAULT 0, dismissed INTEGER NOT NULL DEFAULT 0,
 alerted INTEGER NOT NULL DEFAULT 0, active INTEGER NOT NULL DEFAULT 1, occurrence INTEGER NOT NULL DEFAULT 0,
 popup_shown INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(kind,item,slot)
);
CREATE INDEX IF NOT EXISTS reminder_due ON reminder_entries(dismissed,due);
CREATE TABLE IF NOT EXISTS reminder_schedule (
 id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL DEFAULT 0, refreshed INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO reminder_schedule(id) VALUES(1);
CREATE TRIGGER IF NOT EXISTS remove_task_reminders AFTER DELETE ON tasks BEGIN
 DELETE FROM reminder_entries WHERE kind='tasks' AND item=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS remove_event_reminders AFTER DELETE ON events BEGIN
 DELETE FROM reminder_entries WHERE kind='events' AND item=OLD.id;
END;
CREATE TRIGGER IF NOT EXISTS event_reminder_change AFTER INSERT ON event_reminder_preferences BEGIN
 UPDATE calendar_revision SET version=version+1 WHERE id=1;
END;
CREATE TRIGGER IF NOT EXISTS event_reminder_update AFTER UPDATE ON event_reminder_preferences BEGIN
 UPDATE calendar_revision SET version=version+1 WHERE id=1;
END;
CREATE TABLE IF NOT EXISTS meeting_response_log (
 message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, result TEXT NOT NULL DEFAULT ''
);

CREATE TRIGGER IF NOT EXISTS event_reminder_remove AFTER DELETE ON event_reminder_preferences BEGIN
 UPDATE calendar_revision SET version=version+1 WHERE id=1;
END;

CREATE TABLE IF NOT EXISTS folder_favorites (
 folder_id INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
 position INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS mailbox_navigation (
 account_id INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS task_ical (
 task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
 uid TEXT NOT NULL, raw TEXT NOT NULL DEFAULT '', metadata TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX IF NOT EXISTS task_ical_uid ON task_ical(uid);

CREATE TABLE IF NOT EXISTS mail_screening (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    flags INTEGER NOT NULL DEFAULT 0, complete INTEGER NOT NULL DEFAULT 0,
    inbound INTEGER NOT NULL DEFAULT 0, server_mark INTEGER NOT NULL DEFAULT 0,
    reviewed INTEGER NOT NULL DEFAULT 0, filed TEXT NOT NULL DEFAULT '',
    engine TEXT NOT NULL DEFAULT '', retry_at INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS mail_file_notices (
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    filename TEXT NOT NULL, reason TEXT NOT NULL, PRIMARY KEY(message,filename)
);
CREATE INDEX IF NOT EXISTS contacts_guard_name ON contacts(name COLLATE NOCASE);
CREATE INDEX IF NOT EXISTS messages_guard_name ON messages(sender_name COLLATE NOCASE, sender);
CREATE TABLE IF NOT EXISTS import_findings (
    run TEXT NOT NULL, seq INTEGER NOT NULL, kind TEXT NOT NULL, folder TEXT NOT NULL,
    subject TEXT NOT NULL, reason TEXT NOT NULL, created INTEGER NOT NULL DEFAULT (unixepoch()), PRIMARY KEY(run,seq)
);
CREATE INDEX IF NOT EXISTS import_findings_age ON import_findings(created);
CREATE TABLE IF NOT EXISTS campaign_samples (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, pattern TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS campaign_phrases (
    message INTEGER NOT NULL REFERENCES campaign_samples(message) ON DELETE CASCADE, phrase INTEGER NOT NULL,
    PRIMARY KEY(message,phrase)
);
CREATE INDEX IF NOT EXISTS campaign_phrase_search ON campaign_phrases(phrase,message);
-- Local training v2. A source number identifies a correction, not an ownership
-- relation: removing the original mail must not delete its statistical example.
CREATE TABLE IF NOT EXISTS learned_patterns (
    seq INTEGER PRIMARY KEY AUTOINCREMENT, source INTEGER NOT NULL UNIQUE,
    spam INTEGER NOT NULL CHECK(spam IN (0,1)), pattern TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS learned_by_label ON learned_patterns(spam,seq);
CREATE TABLE IF NOT EXISTS learned_phrases (
    phrase INTEGER NOT NULL, source INTEGER NOT NULL REFERENCES learned_patterns(source) ON DELETE CASCADE,
    PRIMARY KEY (phrase,source)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS learned_by_source ON learned_phrases(source);
CREATE TABLE IF NOT EXISTS pending_spam_training (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    spam INTEGER NOT NULL CHECK(spam IN (0,1))
);
CREATE TABLE IF NOT EXISTS mailbox_auth_services (
    owner INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE, endpoint TEXT NOT NULL, host TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS provider_auth_results (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    outcome TEXT NOT NULL CHECK(outcome IN ('pass','fail')), host TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS screening_pending ON mail_screening(retry_at,message) WHERE engine='pending';

CREATE INDEX IF NOT EXISTS attachments_by_path ON attachments(path);
CREATE INDEX IF NOT EXISTS messages_by_raw ON messages(raw_path) WHERE raw_path<>'';
CREATE INDEX IF NOT EXISTS remote_by_source_uid ON remote_operations(source_folder_id,uidvalidity,uid,operation);
CREATE TABLE IF NOT EXISTS purge_identity (
    id INTEGER PRIMARY KEY, account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    message_id TEXT NOT NULL, size INTEGER NOT NULL, raw_path TEXT NOT NULL, move_digest TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS original_message_headers (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    content BLOB NOT NULL
);

CREATE TABLE IF NOT EXISTS smime_contacts(email TEXT PRIMARY KEY COLLATE NOCASE,cert BLOB NOT NULL);

CREATE TABLE IF NOT EXISTS favorite_labels (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL COLLATE NOCASE UNIQUE,
    color TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS message_favorites (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
    label_id INTEGER NOT NULL REFERENCES favorite_labels(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS message_favorites_label ON message_favorites(label_id,message_id);
DROP TRIGGER IF EXISTS clear_favorite_color;
CREATE TABLE IF NOT EXISTS local_favorites135 (
 message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
INSERT OR IGNORE INTO favorite_labels(name,color)
SELECT name,color FROM (SELECT 'Wichtig' AS name,'#ef827c' AS color UNION ALL SELECT 'Arbeit','#65b5f8' UNION ALL SELECT 'Privat','#68c59a')
WHERE NOT EXISTS(SELECT 1 FROM settings WHERE key='favorite_labels_initialized');
INSERT OR IGNORE INTO settings(key,value) VALUES('favorite_labels_initialized','true');
CREATE TABLE IF NOT EXISTS sender_favorites (
    sender TEXT PRIMARY KEY, label_id INTEGER REFERENCES favorite_labels(id) ON DELETE SET NULL
);
-- Header imports store the parsed mailbox. Also recognise legacy "Name <address>" rows.
CREATE VIEW IF NOT EXISTS mail_sender_keys AS
SELECT m.*,lower(trim(CASE WHEN instr(m.sender,'<')>0 AND substr(trim(m.sender),-1)='>'
    THEN substr(trim(m.sender),instr(trim(m.sender),'<')+1,length(trim(m.sender))-instr(trim(m.sender),'<')-1)
    ELSE m.sender END)) AS sender_key FROM messages m;
CREATE INDEX IF NOT EXISTS messages_sender_key ON messages(lower(trim(CASE WHEN instr(sender,'<')>0 AND substr(trim(sender),-1)='>'
    THEN substr(trim(sender),instr(trim(sender),'<')+1,length(trim(sender))-instr(trim(sender),'<')-1)
    ELSE sender END)));
CREATE VIEW IF NOT EXISTS mail_with_favorites AS
SELECT m.*,sf.sender AS favorite_sender,(sf.sender IS NOT NULL OR m.starred<>0) AS favorite_starred,
    CASE WHEN sf.sender IS NOT NULL THEN sf.label_id ELSE v.label_id END AS favorite_id
    FROM mail_sender_keys m LEFT JOIN sender_favorites sf ON sf.sender=m.sender_key
    LEFT JOIN message_favorites v ON v.message_id=m.id;
CREATE TABLE IF NOT EXISTS mail_sort_views (scope TEXT PRIMARY KEY, ordering TEXT NOT NULL);

CREATE TABLE IF NOT EXISTS calendar_shares (
 id INTEGER PRIMARY KEY AUTOINCREMENT, account INTEGER NOT NULL REFERENCES accounts ON DELETE CASCADE,
 channel TEXT NOT NULL, side TEXT NOT NULL CHECK(side IN ('owner','reader')), local_email TEXT NOT NULL,
 peer TEXT NOT NULL, spec TEXT NOT NULL, source INTEGER NOT NULL DEFAULT 0,
 secret TEXT NOT NULL, challenge TEXT NOT NULL DEFAULT '', phase TEXT NOT NULL,
 visible INTEGER NOT NULL DEFAULT 1, seq INTEGER NOT NULL DEFAULT 0,
 prepared_revision INTEGER NOT NULL DEFAULT -1, digest TEXT NOT NULL DEFAULT '',
 invite_message TEXT NOT NULL DEFAULT '', stamp INTEGER NOT NULL DEFAULT 0,
 problem TEXT NOT NULL DEFAULT '', UNIQUE(account,channel)
);
CREATE INDEX IF NOT EXISTS calendar_shares_active ON calendar_shares(side,phase);
CREATE TABLE IF NOT EXISTS calendar_share_cache (
 share INTEGER PRIMARY KEY REFERENCES calendar_shares ON DELETE CASCADE, records TEXT NOT NULL, extent TEXT
);
CREATE TABLE IF NOT EXISTS calendar_share_queue (
 id INTEGER PRIMARY KEY AUTOINCREMENT, share INTEGER NOT NULL REFERENCES calendar_shares ON DELETE CASCADE,
 op TEXT NOT NULL, packet TEXT NOT NULL, tries INTEGER NOT NULL DEFAULT 0, retry INTEGER NOT NULL DEFAULT 0,
 UNIQUE(share,op)
);
CREATE TABLE IF NOT EXISTS calendar_imap_seen (
 account INTEGER NOT NULL REFERENCES accounts ON DELETE CASCADE, mailbox TEXT NOT NULL, validity TEXT NOT NULL, uid INTEGER NOT NULL,
 PRIMARY KEY(account,mailbox,validity,uid)
);
CREATE TABLE IF NOT EXISTS calendar_imap_cursor (
 account INTEGER PRIMARY KEY REFERENCES accounts ON DELETE CASCADE, validity TEXT NOT NULL, uid INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS calendar_share_clock (id INTEGER PRIMARY KEY CHECK(id=1), version INTEGER NOT NULL);
INSERT OR IGNORE INTO calendar_share_clock VALUES(1,1);
CREATE TRIGGER IF NOT EXISTS share_clock_insert AFTER INSERT ON calendar_shares BEGIN UPDATE calendar_share_clock SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS share_clock_delete AFTER DELETE ON calendar_shares BEGIN UPDATE calendar_share_clock SET version=version+1; END;
CREATE TRIGGER IF NOT EXISTS share_clock_update AFTER UPDATE OF phase,visible,stamp,problem ON calendar_shares BEGIN UPDATE calendar_share_clock SET version=version+1; END;
CREATE TABLE IF NOT EXISTS calendar_early_end (
 account INTEGER NOT NULL REFERENCES accounts ON DELETE CASCADE, channel TEXT NOT NULL, peer TEXT NOT NULL,
 packet TEXT NOT NULL, expires INTEGER NOT NULL, PRIMARY KEY(account,channel,peer)
);

CREATE TABLE IF NOT EXISTS pop_notice_baseline (
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    uidl TEXT NOT NULL,
    PRIMARY KEY(account,uidl)
) WITHOUT ROWID;

CREATE TABLE IF NOT EXISTS protocol_endpoints (
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    protocol TEXT NOT NULL, email TEXT NOT NULL, host TEXT NOT NULL, port INTEGER NOT NULL,
    security TEXT NOT NULL, username TEXT NOT NULL, secret_key TEXT NOT NULL, auth TEXT NOT NULL,
    PRIMARY KEY(account,protocol)
);

-- Preserve POP-only favourites until an explicit change or a matching IMAP flag.
CREATE TABLE IF NOT EXISTS protocol_local_stars (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);

-- Inbox rules are scoped to a single account. Keep receipts separate from the
-- short-lived undo queue so an old mute can be stopped after a restart.
CREATE TABLE IF NOT EXISTS inbox_cleanup (
    id INTEGER PRIMARY KEY AUTOINCREMENT, owner INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK(mode IN ('thread','latest','age')),
    match_key TEXT NOT NULL, label TEXT NOT NULL, days INTEGER NOT NULL,
    created INTEGER NOT NULL DEFAULT (unixepoch())
);
CREATE UNIQUE INDEX IF NOT EXISTS cleanup_owner_kind ON inbox_cleanup(owner,match_key,mode='thread');
CREATE TABLE IF NOT EXISTS inbox_cleanup_moves (
    rule INTEGER NOT NULL REFERENCES inbox_cleanup(id) ON DELETE CASCADE,
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    source INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    target INTEGER NOT NULL, revision INTEGER NOT NULL,
    PRIMARY KEY(rule,message)
);
CREATE INDEX IF NOT EXISTS cleanup_message ON inbox_cleanup_moves(message);
CREATE TRIGGER IF NOT EXISTS remove_account_cleanup AFTER DELETE ON accounts BEGIN
    DELETE FROM inbox_cleanup WHERE owner=OLD.id;
END;

-- Local RFC 8098 decisions are independent of a message's current folder.
CREATE TABLE IF NOT EXISTS mdn_decisions (
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  original TEXT NOT NULL, target TEXT NOT NULL COLLATE NOCASE,
  outgoing INTEGER UNIQUE REFERENCES messages(id) ON DELETE SET NULL,
  PRIMARY KEY(account, original, target)
);
CREATE TABLE IF NOT EXISTS mdn_reports (
  message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  original TEXT NOT NULL, recipient TEXT NOT NULL, kind TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS mdn_reports_original ON mdn_reports(original);

CREATE TABLE IF NOT EXISTS offline_mail_images(
    message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
    original TEXT NOT NULL, source TEXT NOT NULL, part INTEGER NOT NULL,
    content BLOB NOT NULL,
    PRIMARY KEY (message,original,source,part)
) WITHOUT ROWID;
CREATE TRIGGER IF NOT EXISTS offline_pictures_replaced AFTER UPDATE OF raw_path ON messages
WHEN NEW.raw_path IS NOT OLD.raw_path BEGIN
    DELETE FROM offline_mail_images WHERE message=OLD.id;
END;

CREATE TABLE IF NOT EXISTS offline_calendar (
 object INTEGER PRIMARY KEY REFERENCES dav_objects(id) ON DELETE CASCADE,
 op TEXT NOT NULL CHECK(op IN ('create','edit','delete')), expected TEXT NOT NULL,
 payload TEXT NOT NULL, previous TEXT NOT NULL, attempted INTEGER NOT NULL DEFAULT 0,
 error TEXT NOT NULL DEFAULT ''
);

-- Shared by profiles and the in-memory DAV parser.
CREATE TABLE IF NOT EXISTS task_estimates(
task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,
minutes INTEGER NOT NULL CHECK(minutes>0));
CREATE TABLE IF NOT EXISTS task_blocks(
event INTEGER PRIMARY KEY REFERENCES events(id) ON DELETE CASCADE,
task INTEGER NOT NULL REFERENCES tasks(id) ON DELETE CASCADE);
CREATE INDEX IF NOT EXISTS task_blocks_task ON task_blocks(task);

-- Private address-book copies are independent contacts. Losing the mailbox
-- removes its synchronization links, not the user's saved contacts.
CREATE TABLE IF NOT EXISTS org_people(
  account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  actor TEXT NOT NULL, person TEXT NOT NULL,
  contact INTEGER NOT NULL UNIQUE REFERENCES contacts(id) ON DELETE CASCADE,
  PRIMARY KEY(account, actor, person)
);

-- A NULL folder is the account default. Specific folder rules override it.
CREATE TABLE IF NOT EXISTS offline_policies(
    account INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    folder INTEGER REFERENCES folders(id) ON DELETE CASCADE,
    days INTEGER NOT NULL CHECK(days IN (-1,0,30,90,365)),
    children INTEGER NOT NULL CHECK(children IN (0,1))
);
CREATE UNIQUE INDEX IF NOT EXISTS offline_policy_scope ON offline_policies(account,coalesce(folder,0));

-- Local per-account classifications. Never send these rules with the message.
CREATE TABLE IF NOT EXISTS mail_policies(
 account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
 config TEXT NOT NULL);

-- A delegated mailbox owns a normal IMAP tree but never a copied password or
-- OAuth refresh token. The authorized mailbox remains the only login principal.
CREATE TABLE IF NOT EXISTS shared_accounts(
    account INTEGER PRIMARY KEY REFERENCES accounts(id) ON DELETE CASCADE,
    parent INTEGER NOT NULL REFERENCES accounts(id) ON DELETE RESTRICT,
    actor TEXT NOT NULL, target TEXT NOT NULL COLLATE NOCASE UNIQUE,
    send_mode TEXT NOT NULL DEFAULT 'none' CHECK(send_mode IN('none','as','behalf')),
    revoked INTEGER NOT NULL DEFAULT 0 CHECK(revoked IN(0,1)),
    auto_sync INTEGER NOT NULL DEFAULT 1 CHECK(auto_sync IN(0,1)),
    notify INTEGER NOT NULL DEFAULT 1 CHECK(notify IN(0,1)),
    revision INTEGER NOT NULL DEFAULT 1,
    CHECK(parent<>account)
);
CREATE INDEX IF NOT EXISTS shared_accounts_parent ON shared_accounts(parent);

CREATE TABLE IF NOT EXISTS offline_pins132(id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS last_correction132(slot INTEGER PRIMARY KEY CHECK(slot=1), stamp INTEGER NOT NULL, payload TEXT NOT NULL);

-- 1.3.4 wrote a remote star when selecting a sender colour. Never erase
-- these ambiguous flags on upgrade, or send an automatic IMAP change.
CREATE TABLE IF NOT EXISTS legacy_color_stars135 (
 message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE TRIGGER IF NOT EXISTS clear_legacy_color135 AFTER UPDATE OF starred ON messages
WHEN OLD.starred<>0 AND NEW.starred=0 BEGIN
 DELETE FROM legacy_color_stars135 WHERE message_id=NEW.id;
END;
CREATE VIEW IF NOT EXISTS mail_marks135 AS
 SELECT m.*,
 (m.starred<>0 AND l.message_id IS NULL) AS marked135,
 (m.favorite_sender IS NOT NULL OR m.favorite_id IS NOT NULL OR g.message_id IS NOT NULL) AS favorite135
 FROM mail_with_favorites m LEFT JOIN legacy_color_stars135 l ON l.message_id=m.id
 LEFT JOIN local_favorites135 g ON g.message_id=m.id;

-- 1.4 keeps the first label readable by old profiles and exports.
CREATE TABLE IF NOT EXISTS labels14(mid INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,label TEXT NOT NULL, PRIMARY KEY(mid,label));
CREATE INDEX IF NOT EXISTS labels14_name ON labels14(label,mid);
CREATE TABLE IF NOT EXISTS rule_runs14(id INTEGER PRIMARY KEY,stamp TEXT,rule TEXT,mid INTEGER,summary TEXT);
CREATE TABLE IF NOT EXISTS undo14(id INTEGER PRIMARY KEY,stamp TEXT,items TEXT);
CREATE INDEX IF NOT EXISTS received14 ON messages(unixepoch(date) DESC,id DESC);
CREATE INDEX IF NOT EXISTS storage29size ON messages(size DESC,id);
CREATE INDEX IF NOT EXISTS storage29date ON messages(date,id);
CREATE INDEX IF NOT EXISTS size14 ON messages(size DESC,unixepoch(date) DESC,id DESC);
CREATE INDEX IF NOT EXISTS folder_date14 ON messages(folder_id,unixepoch(date) DESC,id DESC);
CREATE INDEX IF NOT EXISTS pins14 ON mail_attention(message_id) WHERE pinned<>0;
CREATE TABLE IF NOT EXISTS received_times14(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, stamp TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS revisions14(folder INTEGER PRIMARY KEY, rev INTEGER NOT NULL);
CREATE TRIGGER IF NOT EXISTS bump14_insert AFTER INSERT ON messages BEGIN
 INSERT INTO revisions14 VALUES(new.folder_id,1) ON CONFLICT(folder) DO UPDATE SET rev=rev+1;
END;
CREATE TRIGGER IF NOT EXISTS bump14_remove AFTER DELETE ON messages BEGIN
 INSERT INTO revisions14 VALUES(old.folder_id,1) ON CONFLICT(folder) DO UPDATE SET rev=rev+1;
END;
CREATE TRIGGER IF NOT EXISTS bump14_edit AFTER UPDATE OF folder_id,category,starred,unread,body_state,subject,sender,recipient,date,size,has_attachments ON messages BEGIN
 INSERT INTO revisions14 VALUES(new.folder_id,1) ON CONFLICT(folder) DO UPDATE SET rev=rev+1;
 UPDATE revisions14 SET rev=rev+1 WHERE folder=old.folder_id AND old.folder_id<>new.folder_id;
END;

CREATE TABLE IF NOT EXISTS expiration16(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, expires INTEGER NOT NULL);

-- Unsigned local suggestions. Never treat a draft as a sent invitation.
CREATE TABLE IF NOT EXISTS followup_guests221(
 event INTEGER NOT NULL REFERENCES events(id) ON DELETE CASCADE,
 address TEXT COLLATE NOCASE NOT NULL, optional INTEGER NOT NULL,
 PRIMARY KEY(event,address)
);
CREATE TRIGGER IF NOT EXISTS followup_sent221 AFTER INSERT ON meeting_hosts BEGIN
 DELETE FROM followup_guests221 WHERE event=NEW.event;
END;

CREATE TABLE IF NOT EXISTS archive_answer26(
 sent INTEGER PRIMARY KEY REFERENCES scheduled_mail(message_id) ON DELETE CASCADE,
 original INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE, revision INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS distinct_contacts27(a INTEGER REFERENCES contacts(id) ON DELETE CASCADE,b INTEGER REFERENCES contacts(id) ON DELETE CASCADE,PRIMARY KEY(a,b));
CREATE TABLE IF NOT EXISTS merge_history26(id INTEGER PRIMARY KEY, snapshot TEXT NOT NULL);

-- 2.8: profile-local additions, independent of the original MIME content.
CREATE TABLE IF NOT EXISTS titles28(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,title TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS alerts28(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,until_time INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS receipts28(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,info TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS decisions28(account INTEGER REFERENCES accounts(id) ON DELETE CASCADE,original TEXT,target TEXT COLLATE NOCASE,action TEXT,stamp INTEGER,outgoing INTEGER,PRIMARY KEY(account,original,target));
CREATE INDEX IF NOT EXISTS decisions28_out ON decisions28(outgoing);
CREATE TABLE IF NOT EXISTS plans28(mid INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE);
CREATE TABLE IF NOT EXISTS board28(task INTEGER PRIMARY KEY REFERENCES tasks(id) ON DELETE CASCADE,lane INTEGER DEFAULT 0,shift INTEGER DEFAULT 0,nominal TEXT DEFAULT '');
