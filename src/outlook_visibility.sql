CREATE TABLE IF NOT EXISTS outlook_folder_visibility (
    folder INTEGER PRIMARY KEY REFERENCES folders(id) ON DELETE CASCADE,
    hidden INTEGER NOT NULL CHECK(hidden IN (0,1))
);
CREATE VIEW IF NOT EXISTS hidden_outlook_folders AS
SELECT v.folder FROM outlook_folder_visibility v JOIN folders f ON f.id=v.folder
WHERE v.hidden=1 AND f.kind='custom' AND f.trash_root IS NULL
AND NOT EXISTS (SELECT 1 FROM messages m WHERE m.folder_id=f.id)
AND NOT EXISTS (
    SELECT 1 FROM folders c WHERE c.account_id IS f.account_id AND c.id<>f.id AND c.trash_root IS NULL
    AND c.id NOT IN(SELECT source FROM import_folder_merges)
    AND coalesce(f.delimiter,'/')<>''
    AND (substr(c.name,1,length(f.name||coalesce(f.delimiter,'/')))=f.name||coalesce(f.delimiter,'/')
        OR substr(coalesce(c.remote_name,c.name),1,length(coalesce(f.remote_name,f.name)||coalesce(f.delimiter,'/')))=coalesce(f.remote_name,f.name)||coalesce(f.delimiter,'/'))
);


CREATE VIEW IF NOT EXISTS local_outlook_outbox_tree AS
SELECT f.id FROM folders f JOIN folders box ON box.account_id=f.account_id AND box.kind='outbox' AND box.trash_root IS NULL
WHERE f.id=box.id OR (coalesce(box.delimiter,'/')<>'' AND
  substr(f.name,1,length(box.name||coalesce(box.delimiter,'/')))=box.name||coalesce(box.delimiter,'/'));
