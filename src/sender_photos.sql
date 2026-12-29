CREATE TABLE IF NOT EXISTS sender_photo_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    revision TEXT NOT NULL
);
INSERT OR IGNORE INTO sender_photo_state VALUES (1, hex(randomblob(16)));
CREATE INDEX IF NOT EXISTS contacts_with_sender_photos ON contacts(id) WHERE photo_key <> '';

CREATE TRIGGER IF NOT EXISTS sender_photo_insert AFTER INSERT ON contacts
WHEN NEW.photo_key <> '' BEGIN
    UPDATE sender_photo_state SET revision = hex(randomblob(16)) WHERE id = 1;
END;
CREATE TRIGGER IF NOT EXISTS sender_photo_remove AFTER DELETE ON contacts
WHEN OLD.photo_key <> '' BEGIN
    UPDATE sender_photo_state SET revision = hex(randomblob(16)) WHERE id = 1;
END;
CREATE TRIGGER IF NOT EXISTS sender_photo_change
AFTER UPDATE OF email,contact_details,photo_key,raw_vcard ON contacts
WHEN (OLD.photo_key <> '' OR NEW.photo_key <> '') AND (
    OLD.photo_key IS NOT NEW.photo_key OR OLD.email IS NOT NEW.email OR
    OLD.contact_details IS NOT NEW.contact_details OR
    (NEW.contact_details = '' AND OLD.raw_vcard IS NOT NEW.raw_vcard)
) BEGIN
    UPDATE sender_photo_state SET revision = hex(randomblob(16)) WHERE id = 1;
END;
