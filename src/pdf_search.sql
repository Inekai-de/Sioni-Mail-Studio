CREATE INDEX IF NOT EXISTS recent_files16 ON messages(date DESC,id DESC) WHERE body_state='full';
CREATE INDEX IF NOT EXISTS message_attachment_lookup ON attachments(message_id);
CREATE TABLE IF NOT EXISTS pdf_problem26(attachment INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE,reason TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS pdf_search_queue (
    attachment INTEGER PRIMARY KEY REFERENCES attachments(id) ON DELETE CASCADE,
    available INTEGER NOT NULL DEFAULT 0, token TEXT NOT NULL DEFAULT '',
    next_page INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX IF NOT EXISTS pdf_search_ready ON pdf_search_queue(available, attachment DESC);
CREATE TABLE IF NOT EXISTS pdf_search_pages (
    id INTEGER PRIMARY KEY, attachment INTEGER NOT NULL REFERENCES attachments(id) ON DELETE CASCADE,
    page INTEGER NOT NULL, body TEXT NOT NULL, UNIQUE(attachment,page)
);
CREATE VIRTUAL TABLE IF NOT EXISTS pdf_text_fts USING fts5(body,content='pdf_search_pages',content_rowid='id',tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS pdf_page_added AFTER INSERT ON pdf_search_pages BEGIN
    INSERT INTO pdf_text_fts(rowid,body) VALUES(new.id,new.body);
END;
CREATE TRIGGER IF NOT EXISTS pdf_page_removed AFTER DELETE ON pdf_search_pages BEGIN
    INSERT INTO pdf_text_fts(pdf_text_fts,rowid,body) VALUES('delete',old.id,old.body);
END;
CREATE TRIGGER IF NOT EXISTS pdf_file_added AFTER INSERT ON attachments
WHEN new.is_attachment=1 AND new.size BETWEEN 1 AND 33554432 AND
     (lower(new.filename) GLOB '*.pdf' OR lower(new.content_type) LIKE 'application/pdf%') BEGIN
    INSERT OR IGNORE INTO pdf_search_queue(attachment) VALUES(new.id);
END;
CREATE TRIGGER IF NOT EXISTS pdf_file_changed AFTER UPDATE OF path,size,filename,content_type,is_attachment,message_id ON attachments
WHEN new.path<>old.path OR new.size<>old.size OR new.filename<>old.filename OR new.content_type<>old.content_type
     OR new.is_attachment<>old.is_attachment OR new.message_id<>old.message_id BEGIN
    DELETE FROM pdf_search_pages WHERE attachment=old.id;
    DELETE FROM pdf_search_queue WHERE attachment=old.id;
    INSERT INTO pdf_search_queue(attachment) SELECT new.id WHERE new.is_attachment=1 AND new.size BETWEEN 1 AND 33554432
        AND (lower(new.filename) GLOB '*.pdf' OR lower(new.content_type) LIKE 'application/pdf%');
END;
