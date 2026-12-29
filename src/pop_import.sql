CREATE TABLE IF NOT EXISTS pop_import_links (
    message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE INDEX IF NOT EXISTS pop_import_identity ON messages(account_id, trim(message_id)) WHERE message_id <> '';
CREATE VIEW IF NOT EXISTS pop_import_folders AS
SELECT f.id, f.account_id, f.kind, f.name
FROM folders f JOIN accounts a ON a.id=f.account_id
WHERE a.protocol='pop3' AND f.trash_root IS NULL AND f.kind IN ('inbox','archive','custom')
  AND f.id NOT IN (SELECT source FROM import_folder_merges)
  AND f.id NOT IN (SELECT id FROM local_outlook_outbox_tree);
CREATE TABLE IF NOT EXISTS pop_converted_mail (
    message INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE
);
CREATE VIEW IF NOT EXISTS pop_import_candidates AS
SELECT m.id, m.account_id, m.folder_id, f.kind, m.sender, m.subject, m.message_id,
       m.body_state, m.raw_path, m.source_key, f.name AS folder,
       (m.source_key GLOB 'archive:*' OR m.source_key GLOB 'import:*' OR old.message IS NOT NULL) AS from_archive,
       p.message_id IS NOT NULL AS has_download, l.message_id IS NOT NULL AS claimed
FROM messages m JOIN pop_import_folders f ON f.id=m.folder_id AND f.account_id=m.account_id
LEFT JOIN pop_downloads p ON p.message_id=m.id AND p.account=m.account_id
LEFT JOIN pop_converted_mail old ON old.message=m.id
LEFT JOIN pop_import_links l ON l.message_id=m.id
WHERE m.message_id<>'' AND (p.message_id IS NOT NULL OR m.source_key GLOB 'archive:*' OR m.source_key GLOB 'import:*' OR old.message IS NOT NULL);
