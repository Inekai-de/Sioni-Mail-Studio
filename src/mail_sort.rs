use crate::store::s;
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::Value;
use std::cmp::Ordering;

pub fn compare(left: &str, right: &str) -> Ordering {
    if left.is_ascii() && right.is_ascii() {
        return left.bytes().map(|c| c.to_ascii_lowercase()).cmp(right.bytes().map(|c| c.to_ascii_lowercase()));
    }
    fn folded(value: &str) -> impl Iterator<Item=char> + '_ {
        value.chars().flat_map(char::to_lowercase).flat_map(|c| {
            let letter = match c { 'ä' => 'a', 'ö' => 'o', 'ü' => 'u', 'ß' => 's', _ => c };
            std::iter::once(letter).chain((c == 'ß').then_some('s'))
        })
    }
    folded(left).cmp(folded(right))
}

// Return only constant SQL fragments. Identical keys have a stable order across pages.
pub fn ordering(key: &str, threaded: bool) -> Option<&'static str> {
    Some(match key {
        "newest" => "pinned DESC,date_epoch IS NULL,date_epoch DESC,id DESC",
        "oldest" => "pinned DESC,date_epoch IS NULL,date_epoch,id",
        "sender" => "pinned DESC,display_sender COLLATE SIONI_NAME,date_epoch DESC,id DESC",
        "sender_desc" => "pinned DESC,display_sender COLLATE SIONI_NAME DESC,date_epoch DESC,id DESC",
        "subject" => "pinned DESC,subject COLLATE SIONI_NAME,date_epoch DESC,id DESC",
        "subject_desc" => "pinned DESC,subject COLLATE SIONI_NAME DESC,date_epoch DESC,id DESC",
        "size" => "pinned DESC,size DESC,date_epoch DESC,id DESC",
        "size_asc" => "pinned DESC,size,date_epoch DESC,id DESC",
        "attachment" if threaded => "pinned DESC,thread_attachments DESC,date_epoch DESC,id DESC",
        "attachment_asc" if threaded => "pinned DESC,thread_attachments,date_epoch DESC,id DESC",
        "attachment" => "pinned DESC,has_attachments DESC,date_epoch DESC,id DESC",
        "attachment_asc" => "pinned DESC,has_attachments,date_epoch DESC,id DESC",
        "favorite" => "pinned DESC,starred DESC,favorite_name COLLATE SIONI_NAME,date_epoch DESC,id DESC",
        "favorite_asc" => "pinned DESC,starred,favorite_name COLLATE SIONI_NAME DESC,date_epoch DESC,id DESC",
        "category" => "pinned DESC,category='',category COLLATE SIONI_NAME,date_epoch DESC,id DESC",
        "category_desc" => "pinned DESC,category='',category COLLATE SIONI_NAME DESC,date_epoch DESC,id DESC",
        _ => return None,
    })
}

pub fn save(db: &Connection, args: &Value) -> Result<()> {
    let scope = s(args,"scope");
    let key = s(args,"sort");
    ensure!(!scope.is_empty() && scope.len()<=2048 && (key=="automatic" || ordering(key,false).is_some()), "Unbekannte Sortierung.");
    db.execute("INSERT INTO mail_sort_views(scope,ordering) VALUES(?,?) ON CONFLICT(scope) DO UPDATE SET ordering=excluded.ordering",params![scope,key])?;
    Ok(())
}
