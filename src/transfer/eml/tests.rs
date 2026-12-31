use super::{save, BAD_TARGET, NO_ORIGINAL, WRITE_ERROR};
use crate::{favorites, message_notes, mime, service, store, transfer};
use anyhow::Result;
use rusqlite::Connection;
use serde_json::json;
use std::{fs, path::Path, sync::atomic::AtomicBool};
use tempfile::tempdir;

const WIRE: &str = concat!(
    "Received: by final.example.test from backup.example.test\r\n",
    "Received: by backup.example.test\r\n\tfrom source.example.test\r\n",
    "From: Absender <sender@example.test>\r\n",
    "Reply-To: service@different.example.test\r\n",
    "To: inbox@example.test\r\n",
    "Bcc: other@example.test\r\n",
    "Subject: Änderung für München\r\n",
    "Message-ID: <sample-114@example.test>\r\n",
    "MIME-Version: 1.0\r\n",
    "Content-Type: multipart/mixed; boundary=example114\r\n\r\n",
    "--example114\r\nContent-Type: text/plain; charset=UTF-8\r\n",
    "Content-Transfer-Encoding: 8bit\r\n\r\n",
    "Bitte prüfen: https://unbekannt.example.test/login?one=1&two=2\r\n",
    "--example114\r\nContent-Type: application/octet-stream\r\n",
    "Content-Disposition: attachment; filename=\"probe.bin\"\r\n",
    "Content-Transfer-Encoding: base64\r\n\r\nAP8QgA0K\r\n",
    "--example114--\r\n"
);
static READY: AtomicBool = AtomicBool::new(false);

fn example(dir: &Path) -> Result<(store::Store, Connection, i64)> {
    let profile = store::Store::open(&dir.join("Profil"))?;
    let mut db = profile.db()?;
    let folder = store::folder(&db, None, "Inbox", "inbox", None)?;
    let id = mime::store_raw(&profile, &db, WIRE.as_bytes(), folder, None, None, None)?;
    db.execute("UPDATE messages SET unread=1 WHERE id=?", [id])?;
    db.execute(
        "INSERT INTO favorite_labels(name,color) VALUES('Nur lokal','#aaff00')",
        [],
    )?;
    favorites::apply(&db, id, db.last_insert_rowid())?;
    message_notes::save(&mut db, id, "", "Private Rückfrage")?;
    Ok((profile, db, id))
}

#[test]
fn original_is_byte_identical_and_round_trips_without_private_metadata() -> Result<()> {
    let dir = tempdir()?;
    let (profile, db, id) = example(dir.path())?;
    let folder = dir.path().join("Meine Prüfungen");
    fs::create_dir(&folder)?;
    let dest = folder.join("Freie Auswahl ÄÖÜ.EML");
    let before = store::message(&db, id)?;
    assert_eq!(before["unread"], 1);
    assert_eq!(before["favorite_name"], "Nur lokal");
    for _ in 0..2 {
        service::run(
            &profile,
            "saveOriginalEml",
            &json!({"id":id,"path":dest}),
            &READY,
            &|_| {},
        )?;
        assert_eq!(fs::read(&dest)?, WIRE.as_bytes());
        assert_eq!(fs::read_dir(&folder)?.count(), 1);
        assert_eq!(store::message(&db, id)?, before);
        assert_eq!(message_notes::body(&db, id)?, "Private Rückfrage");
    }

    let other = store::Store::open(&dir.path().join("Neu"))?;
    let result = transfer::import(&other, &dest, &READY, &|_| {})?;
    assert_eq!(result["count"], 1, "{result}");
    let fresh = other.db()?;
    let imported: i64 = fresh.query_row("SELECT id FROM messages", [], |r| r.get(0))?;
    let mail = store::message(&fresh, imported)?;
    assert!(mail["favorite_label"].is_null());
    assert!(message_notes::body(&fresh, imported)?.is_empty());
    assert_eq!(mime::bytes(&other, &mail)?, WIRE.as_bytes());
    let file: String = fresh.query_row(
        "SELECT path FROM attachments WHERE message_id=? AND filename='probe.bin'",
        [imported],
        |r| r.get(0),
    )?;
    assert_eq!(
        fs::read(other.local_file(&file, "attachments")?)?,
        [0, 255, 16, 128, 13, 10]
    );
    Ok(())
}

#[test]
fn refused_targets_and_cancellation_leave_original_and_destination_intact() -> Result<()> {
    let dir = tempdir()?;
    let (profile, db, id) = example(dir.path())?;
    let folder = dir.path().join("Ziel");
    fs::create_dir(&folder)?;
    let original = profile
        .root
        .join(format!("raw/{}.eml", mime::digest(WIRE.as_bytes())));
    for path in [
        original.clone(),
        profile.root.join("attachments/neu.eml"),
        folder.join("versteckt.eml.exe"),
        folder.join("Datei\u{202e}.eml"),
        folder.join("Datei:stream.eml"),
        folder.join("../nebenan.eml"),
        Path::new("relativ.eml").to_owned(),
    ] {
        assert_eq!(
            save(&profile, &db, id, &path, &READY)
                .unwrap_err()
                .to_string(),
            BAD_TARGET
        );
    }
    let missing = folder.join("fehlt/neu.eml");
    assert_eq!(
        save(&profile, &db, id, &missing, &READY)
            .unwrap_err()
            .to_string(),
        WRITE_ERROR
    );
    let target = folder.join("Datei.eml");
    fs::create_dir(&target)?;
    assert!(save(&profile, &db, id, &target, &READY).is_err());
    fs::remove_dir(&target)?;
    fs::write(&target, b"behalten")?;
    assert!(save(&profile, &db, id, &target, &AtomicBool::new(true)).is_err());
    assert!(save(&profile, &db, id + 1, &target, &READY).is_err());
    assert_eq!(fs::read(&target)?, b"behalten");
    assert_eq!(fs::read(&original)?, WIRE.as_bytes());
    assert_eq!(fs::read_dir(folder)?.count(), 1);
    Ok(())
}

#[test]
fn missing_corrupt_and_blocked_mail_never_replaces_existing_file() -> Result<()> {
    let dir = tempdir()?;
    let (profile, db, id) = example(dir.path())?;
    let folder = dir.path().join("Ziel");
    fs::create_dir(&folder)?;
    let target = folder.join("Behalten.eml");
    fs::write(&target, b"behalten")?;
    let digest = mime::digest(WIRE.as_bytes());
    let raw = profile.root.join(format!("raw/{digest}.eml"));
    let refused = |reason: &str| -> Result<()> {
        let err = save(&profile, &db, id, &target, &READY).unwrap_err();
        assert!(err.to_string().contains(reason), "{err}");
        assert_eq!(fs::read(&target)?, b"behalten");
        assert_eq!(fs::read_dir(&folder)?.count(), 1);
        Ok(())
    };
    fs::remove_file(&raw)?;
    refused(NO_ORIGINAL)?;
    for changed in [
        String::new(),
        WIRE[..120].to_owned(),
        WIRE.replace("one=1", "one=9"),
    ] {
        fs::write(&raw, changed)?;
        refused(NO_ORIGINAL)?;
    }
    fs::write(&raw, WIRE)?;
    db.execute(
        "INSERT INTO mail_file_notices VALUES(?,'probe.bin','Vom Virenschutz gesperrt')",
        [id],
    )?;
    refused("Vom Virenschutz gesperrt")?;
    db.execute("DELETE FROM mail_file_notices WHERE message=?", [id])?;
    db.execute("INSERT INTO blocked_mail_files VALUES(?,'Test')", [digest])?;
    refused("Vom Virenschutz gesperrt")?;
    db.execute("DELETE FROM blocked_mail_files", [])?;
    db.execute("UPDATE messages SET body_state='blocked' WHERE id=?", [id])?;
    refused("Vom Virenschutz gesperrt")?;
    db.execute(
        "UPDATE messages SET body_state='headers',raw_path='' WHERE id=?",
        [id],
    )?;
    refused("Die vollständige E-Mail konnte nicht geladen werden")?;
    Ok(())
}

#[test]
fn edited_copy28_preserves_original_and_flags()->Result<()>{
 let d=tempdir()?;let (p,db,id)=example(d.path())?;
 let mut args=json!({"id":id});let info=super::copy28(&p,&db,&args,&READY)?;
 let path=d.path().join("Kopie.eml");
 args["path"]=json!(path);args["digest"]=info["digest"].clone();args["omit"]=json!([1]);
 super::copy28(&p,&db,&args,&READY)?;
 let v=fs::read_to_string(&path)?;
 assert!(!v.contains("probe.bin")&&!v.contains("AP8QgA0K")&&v.contains("Bitte prüfen"));
 assert!(super::copy28(&p,&db,&args,&READY).is_err());
 assert_eq!(db.query_row("SELECT unread FROM messages WHERE id=?",[id],|r|r.get::<_,i64>(0))?,1);
 assert_eq!(fs::read(p.root.join(format!("raw/{}.eml",mime::digest(WIRE.as_bytes()))))?,WIRE.as_bytes());
 Ok(())
}
