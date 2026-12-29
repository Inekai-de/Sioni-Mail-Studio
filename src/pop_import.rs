use crate::store::{n, on, s};
use crate::{mime, store};
use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::Value;

fn candidates(db: &Connection, account: i64, header: &Value) -> Result<Vec<Value>> {
    let mid = s(header, "message_id").trim();
    if !mime::valid_message_id(mid) {
        return Ok(Vec::new());
    }
    let bare = mid
        .strip_prefix('<')
        .and_then(|v| v.strip_suffix('>'))
        .unwrap_or(mid);
    store::rows(
        db,
        "SELECT * FROM pop_import_candidates WHERE account_id=?1 AND message_id<>''
        AND trim(message_id) IN (?2,?3) ORDER BY id LIMIT 3",
        params![account, bare, format!("<{bare}>")],
    )
}

fn compatible(a: &Value, b: &Value) -> bool {
    let (from, other) = (s(a, "sender").trim(), s(b, "sender").trim());
    let (subject, other_subject) = (s(a, "subject").trim(), s(b, "subject").trim());
    (from.is_empty() || other.is_empty() || from.eq_ignore_ascii_case(other))
        && (subject.is_empty() || other_subject.is_empty() || subject == other_subject)
}

pub fn imported_message(db: &Connection, account: i64, header: &Value) -> Result<Option<i64>> {
    let rows = candidates(db, account, header)?;
    Ok(match rows.as_slice() {
        [mail]
            if on(&mail["from_archive"])
                && !on(&mail["has_download"])
                && (s(mail, "body_state")=="full" || (s(mail, "body_state")=="blocked" &&
                    db.query_row("SELECT EXISTS(SELECT 1 FROM pop_converted_mail WHERE message=?)",[n(mail,"id")],|r|r.get::<_,bool>(0))?))
                && compatible(mail, header) =>
        {
            Some(n(mail, "id"))
        }
        _ => None,
    })
}

pub fn eligible_folder(db: &Connection, folder: i64) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pop_import_folders WHERE id=?)",
        [folder],
        |r| r.get(0),
    )?)
}

pub fn inbox_download(db: &Connection, account: i64, header: &Value) -> Result<Option<i64>> {
    let rows = candidates(db, account, header)?;
    Ok(match rows.as_slice() {
        [mail]
            if on(&mail["has_download"])
                && !on(&mail["claimed"])
                && s(mail, "kind") == "inbox"
                && s(mail, "source_key").starts_with("pop:")
                && matches!(s(mail, "body_state"), "headers" | "full")
                && compatible(mail, header) =>
        {
            Some(n(mail, "id"))
        }
        _ => None,
    })
}

pub fn remember(db: &Connection, id: i64) -> Result<()> {
    db.execute("INSERT OR IGNORE INTO pop_import_links(message_id) SELECT message_id FROM pop_downloads WHERE message_id=?",[id])?;
    Ok(())
}

struct Review {
    // Server copy, complete import, destination folder, folder path.
    pairs: Vec<(i64, i64, i64, String)>,
    token: String,
}

fn review_pairs(
    db: &Connection,
    account: i64,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Review> {
    use anyhow::ensure;
    use std::sync::atomic::Ordering;
    ensure!(
        db.query_row(
            "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=? AND protocol='pop3')",
            [account],
            |r| r.get::<_, bool>(0)
        )?,
        "Bitte ein POP3-Postfach auswählen."
    );
    let mut scan = db.prepare_cached("SELECT c.id,c.message_id,c.sender,c.subject FROM pop_import_candidates c JOIN messages m ON m.id=c.id
        WHERE c.account_id=? AND c.has_download AND NOT c.claimed AND c.kind='inbox' AND c.source_key GLOB 'pop:*'
        AND c.body_state IN ('headers','full') AND m.rule_queue IN ('','[]','done')
        AND NOT EXISTS(SELECT 1 FROM mail_followups WHERE message_id=c.id)
        AND NOT EXISTS(SELECT 1 FROM mail_attention WHERE message_id=c.id AND (pinned<>0 OR wake<>0))
        AND NOT EXISTS(SELECT 1 FROM reply_watch WHERE message_id=c.id)
        AND NOT EXISTS(SELECT 1 FROM task_details WHERE source_message=c.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_queue WHERE message=c.id)
        AND NOT EXISTS(SELECT 1 FROM meeting_response_log WHERE message=c.id)
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=c.id)
        AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=c.id)
        ORDER BY c.id")?;
    let mut rows = scan.query([account])?;
    let mut pairs = Vec::new();
    while let Some(r) = rows.next()? {
        ensure!(!stop.load(Ordering::Relaxed), "Abgebrochen.");
        let incoming: i64 = r.get(0)?;
        let h = serde_json::json!({"message_id":r.get::<_,String>(1)?,"sender":r.get::<_,String>(2)?,"subject":r.get::<_,String>(3)?});
        let matches = candidates(db, account, &h)?;
        let [first, second] = matches.as_slice() else {
            continue;
        };
        let (pop, archive) = if n(first, "id") == incoming {
            (first, second)
        } else {
            (second, first)
        };
        if n(pop, "id") != incoming
            || !on(&archive["from_archive"])
            || on(&archive["has_download"])
            || s(archive, "body_state") != "full"
            || !compatible(pop, archive)
            || (s(pop, "body_state") == "full" && s(pop, "raw_path") != s(archive, "raw_path"))
        {
            continue;
        }
        let retained = n(archive, "id");
        let conflict:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM messages a JOIN messages b ON a.id=?1 AND b.id=?2
            WHERE a.category<>'' AND b.category<>'' AND a.category<>b.category) OR EXISTS(SELECT 1 FROM message_favorites a
            JOIN message_favorites b ON a.message_id=?1 AND b.message_id=?2 WHERE a.label_id<>b.label_id)",params![incoming,retained],|r|r.get(0))?;
        if !conflict {
            pairs.push((
                incoming,
                retained,
                n(archive, "folder_id"),
                s(archive, "folder").to_owned(),
            ));
        }
    }
    let token = mime::digest(&serde_json::to_vec(&(account, &pairs))?);
    Ok(Review { pairs, token })
}

pub fn review(
    db: &mut Connection,
    account: i64,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Value> {
    use std::collections::BTreeMap;
    let tx = db.transaction()?;
    let review = review_pairs(&tx, account, stop)?;
    let mut groups = BTreeMap::new();
    for (_, _, folder, path) in &review.pairs {
        *groups.entry((path, folder)).or_insert(0usize) += 1;
    }
    let folders: Vec<_> = groups
        .into_iter()
        .map(|((path, id), count)| serde_json::json!({"id":id,"name":path,"count":count}))
        .collect();
    tx.commit()?;
    Ok(serde_json::json!({"groups":folders,"count":review.pairs.len(),"token":review.token}))
}

pub fn repair(
    store: &store::Store,
    db: &mut Connection,
    args: &Value,
    stop: &std::sync::atomic::AtomicBool,
) -> Result<Value> {
    use anyhow::{ensure, Context};
    use std::collections::HashSet;
    use std::sync::atomic::Ordering;
    let selected: HashSet<i64> =
        serde_json::from_value(args["folders"].clone()).context("Ordnerauswahl fehlt.")?;
    ensure!(
        !selected.is_empty(),
        "Bitte mindestens einen Zielordner auswählen."
    );
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let review = review_pairs(&tx, n(args, "account"), stop)?;
    ensure!(
        review.token == s(args, "token"),
        "Der Bestand hat sich geändert. Bitte Vorschau erneut öffnen."
    );
    ensure!(
        selected
            .iter()
            .all(|f| review.pairs.iter().any(|p| p.2 == *f)),
        "Diese Ordnerauswahl ist nicht mehr gültig."
    );
    let mut files = Vec::new();
    let mut count = 0;
    for (incoming, keep, folder, _) in review.pairs {
        if !selected.contains(&folder) {
            continue;
        }
        ensure!(!stop.load(Ordering::Relaxed), "Abgebrochen.");
        tx.execute("INSERT OR IGNORE INTO message_favorites(message_id,label_id) SELECT ?2,label_id FROM message_favorites WHERE message_id=?1",params![incoming,keep])?;
        tx.execute("INSERT OR IGNORE INTO reply_links(message_id,owner,parent) SELECT ?2,owner,parent FROM reply_links WHERE message_id=?1",params![incoming,keep])?;
        tx.execute("INSERT OR IGNORE INTO original_message_headers(message_id,content) SELECT ?2,content FROM original_message_headers WHERE message_id=?1",params![incoming,keep])?;
        crate::transfer::combine_duplicate(&tx, incoming, keep, false, &mut files)?;
        remember(&tx, keep)?;
        count += 1;
    }
    ensure!(!stop.load(Ordering::Relaxed), "Abgebrochen.");
    tx.commit()?;
    files.sort();
    files.dedup();
    mime::remove_unreferenced(store, db, &files)?;
    Ok(serde_json::json!({"count":count}))
}
