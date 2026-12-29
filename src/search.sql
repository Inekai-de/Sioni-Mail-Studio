CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(subject,sender,sender_name,recipient,body_text,content='messages',content_rowid='id',tokenize='unicode61 remove_diacritics 2');
CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
    INSERT INTO messages_fts(rowid,subject,sender,sender_name,recipient,body_text) VALUES(new.id,new.subject,new.sender,new.sender_name,new.recipient,new.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
    INSERT INTO messages_fts(messages_fts,rowid,subject,sender,sender_name,recipient,body_text) VALUES('delete',old.id,old.subject,old.sender,old.sender_name,old.recipient,old.body_text);
END;
CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF subject,sender,sender_name,recipient,body_text ON messages BEGIN
    INSERT INTO messages_fts(messages_fts,rowid,subject,sender,sender_name,recipient,body_text) VALUES('delete',old.id,old.subject,old.sender,old.sender_name,old.recipient,old.body_text);
    INSERT INTO messages_fts(rowid,subject,sender,sender_name,recipient,body_text) VALUES(new.id,new.subject,new.sender,new.sender_name,new.recipient,new.body_text);
END;
