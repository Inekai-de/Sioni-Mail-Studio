use super::{folder, list, selection_ids, Store};
use anyhow::Result;
use rusqlite::params;
use serde_json::json;

#[test]
fn mail_search_combines_type_and_size_without_fetching_headers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = Store::open(dir.path())?.db()?;
    let inbox = folder(&db, None, "Inbox", "inbox", None)?;
    let bin = folder(&db, None, "Deleted", "trash", None)?;
    for (id, location, state, size) in [
        (1, inbox, "full", 1025),
        (2, inbox, "full", 1024),
        (3, inbox, "headers", 2048),
        (4, inbox, "full", 4096),
        (5, bin, "full", 8192),
    ] {
        db.execute(
            "INSERT INTO messages(id,folder_id,body_state,has_attachments,size,source_key)
             VALUES(?,?,?,1,?,?)",
            params![id, location, state, size, format!("search-{id}")],
        )?;
    }
    for (id, name, mime, real) in [
        (1, "Übersicht.PDF", "application/octet-stream", true),
        (1, "Plan.pdf", "application/pdf", true),
        (2, "Brief", "application/pdf", true),
        (3, "stale.pdf", "application/pdf", true),
        (4, "Inline.pdf", "application/pdf", false),
        (4, "Photos.zip", "application/zip", true),
        (5, "Deleted.pdf", "application/pdf", true),
    ] {
        db.execute(
            "INSERT INTO attachments(message_id,filename,content_type,is_attachment,size,path)
             VALUES(?,?,?,?,1,'')",
            params![id, name, mime, real],
        )?;
    }
    let filter = json!({"kind":"all","attachment_type":"pdf","larger_than_bytes":1024});
    assert_eq!(selection_ids(&db, &filter)?, [1]);
    let matches = list(&db, &filter)?;
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["id"], 1);
    let mut pdf = selection_ids(&db, &json!({"attachment_type":"pdf"}))?;
    pdf.sort_unstable();
    assert_eq!(pdf, [1, 2]);
    let mut large = selection_ids(&db, &json!({"larger_than_bytes":1024}))?;
    large.sort_unstable();
    assert_eq!(large, [1, 3, 4]);
    assert_eq!(
        selection_ids(&db, &json!({"attachment_type":"archive"}))?,
        [4]
    );
    assert!(selection_ids(&db, &json!({"attachment_type":"pdf' OR 1=1 --"}))?.is_empty());
    Ok(())
}
