use crate::{
    rules,
    store::{self, n, s},
};
use anyhow::{ensure, Result};
use html5ever::{
    tendril::StrTendril,
    tokenizer::{BufferQueue, TagKind, Token, TokenSink, TokenSinkResult, Tokenizer},
};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashSet},
};
use url::Url;

#[derive(Default, Serialize, Deserialize)]
struct Pattern {
    phrases: BTreeSet<i64>,
    hosts: BTreeSet<String>,
    subject: String,
    #[serde(default)]
    sender: String,
}
#[derive(Default)]
struct Visible {
    words: String,
    hosts: BTreeSet<String>,
    hidden: bool,
}
#[derive(Default)]
struct Markup(RefCell<Visible>);
fn add_host(hosts: &mut BTreeSet<String>, url: &str) {
    if hosts.len() >= 12 || url.len() > 2048 {
        return;
    }
    if let Ok(u) = Url::parse(url.trim_matches(['<', '>', '(', ')', '"', ',', '.'])) {
        if matches!(u.scheme(), "https" | "http") {
            if let Some(h) = u.host_str() {
                hosts.insert(h.to_ascii_lowercase());
            }
        }
    }
}
impl TokenSink for Markup {
    type Handle = ();
    fn process_token(&self, t: Token, _: u64) -> TokenSinkResult<()> {
        let mut v = self.0.borrow_mut();
        match t {
            Token::TagToken(t) => {
                let name = t.name.as_ref();
                if matches!(name, "style" | "script" | "head" | "title") {
                    v.hidden = t.kind == TagKind::StartTag;
                }
                if !v.hidden && name == "a" && t.kind == TagKind::StartTag {
                    if let Some(a) = t.attrs.iter().find(|a| a.name.local.as_ref() == "href") {
                        add_host(&mut v.hosts, &a.value);
                    }
                }
                v.words.push(' ');
            }
            Token::CharacterTokens(t) if !v.hidden => v.words.push_str(&t),
            _ => (),
        }
        TokenSinkResult::Continue
    }
}
fn words(text: &str, limit: usize) -> Vec<String> {
    text.replace(['\u{200b}', '\u{2060}', '\u{ad}', '\u{feff}'], "")
        .split_whitespace()
        .filter(|w| !w.contains("://") && !w.contains('@'))
        .flat_map(|w| w.split(|c: char| !c.is_alphabetic()))
        .filter(|w| w.chars().count() > 1 && w.len() <= 60)
        .take(limit)
        .map(str::to_lowercase)
        .collect()
}
fn pattern(m: &Value) -> Pattern {
    let mut p = Pattern::default();
    let html = s(m, "body_html");
    let mut visible = if html.is_empty() {
        Visible::default()
    } else {
        let queue = BufferQueue::default();
        queue.push_back(StrTendril::from_slice(
            &html.chars().take(16384).collect::<String>(),
        ));
        let parser = Tokenizer::new(Markup::default(), Default::default());
        let _ = parser.feed(&queue);
        parser.end();
        parser.sink.0.into_inner()
    };
    let plain = s(m, "body_text");
    let text = if plain.trim().is_empty() {
        visible.words.as_str()
    } else {
        &plain[..plain.floor_char_boundary(8192.min(plain.len()))]
    };
    for token in text
        .split_whitespace()
        .filter(|w| w.contains("://"))
        .take(24)
    {
        add_host(&mut visible.hosts, token);
    }
    p.hosts = visible.hosts;
    let tokens = words(text, 180);
    if tokens.len() < 10 {
        return p;
    }
    let shingles = tokens
        .windows(4)
        .map(|w| {
            let mut h = 0xcbf29ce484222325u64;
            for word in w {
                for b in word.bytes().chain(std::iter::once(0)) {
                    h = (h ^ u64::from(b)).wrapping_mul(1099511628211);
                }
            }
            h as i64
        })
        .collect::<BTreeSet<_>>();
    p.phrases = shingles.into_iter().take(16).collect();
    p.subject = words(s(m, "subject"), 18).join(" ");
    p.sender = s(m, "sender").trim().to_lowercase();
    p
}
fn similar(a: &Pattern, b: &Pattern) -> bool {
    let total = a.phrases.len().max(b.phrases.len());
    if total < 6 {
        return false;
    }
    let shared = a.phrases.intersection(&b.phrases).count();
    let same_subject = a.subject.len() >= 12 && a.subject == b.subject;
    let same_host = !a.hosts.is_disjoint(&b.hosts);
    shared >= 5
        && ((same_host && 100 * shared >= 55 * total)
            || (same_subject && 100 * shared >= 75 * total)
            || (total >= 12 && 100 * shared >= 90 * total))
}
fn source_rows(db: &Connection, ids: &[i64]) -> Result<Vec<Value>> {
    store::rows(db,"SELECT id,sender,subject,substr(body_text,1,8192) body_text,substr(body_html,1,16384) body_html FROM messages
        WHERE id IN(SELECT value FROM json_each(?)) AND body_state='full'",[json!(ids).to_string()])
}
const ELIGIBLE: &str =
    "m.folder_id IN (SELECT folder FROM eligible_folders) AND m.body_state='full'
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
        AND NOT EXISTS(SELECT 1 FROM mail_screening sx WHERE sx.message=m.id AND sx.reviewed<0)";
fn candidates(
    db: &Connection,
    anchors: &[i64],
    after: i64,
    until: i64,
    selected: Option<&[i64]>,
) -> Result<(Vec<Value>, i64, bool)> {
    ensure!(
        anchors.len() <= 256,
        "Wähle höchstens 256 Ausgangsnachrichten aus."
    );
    let patterns = source_rows(db, anchors)?
        .iter()
        .map(pattern)
        .filter(|p| !p.phrases.is_empty())
        .collect::<Vec<_>>();
    if patterns.is_empty() {
        return Ok((vec![], after, true));
    }
    let seeds: HashSet<_> = anchors.iter().copied().collect();
    let mut sql=format!("WITH eligible_folders(folder) AS MATERIALIZED (
        SELECT f.id FROM folders f WHERE f.trash_root IS NULL AND NOT EXISTS (
        SELECT 1 FROM folders root WHERE root.account_id IS f.account_id AND root.kind IN ('junk','trash','sent','outbox','drafts')
        AND (root.id=f.id OR instr(lower(f.name),lower(root.name)||'/')=1 OR (root.remote_name IS NOT NULL
        AND instr(f.remote_name,root.remote_name||coalesce(nullif(root.delimiter,''),'/'))=1))))
        SELECT m.id,m.subject,m.sender,m.sender_name,m.account_id,coalesce(a.email,'') AS mailbox,substr(m.body_text,1,8192) body_text,
        substr(m.body_html,1,16384) body_html FROM messages m JOIN folders f ON f.id=m.folder_id LEFT JOIN accounts a ON a.id=m.account_id
        WHERE {ELIGIBLE} AND m.id>?1 AND m.id<=?2");
    if selected.is_some() {
        sql.push_str(" AND m.id IN(SELECT value FROM json_each(?3))");
    }
    sql.push_str(" ORDER BY m.id");
    if selected.is_none() {
        sql.push_str(" LIMIT 256");
    }
    let rows = if let Some(pick) = selected {
        store::rows(db, &sql, params![after, until, json!(pick).to_string()])?
    } else {
        store::rows(db, &sql, params![after, until])?
    };
    let next = rows.last().map(|m| n(m, "id")).unwrap_or(until);
    let done = rows.len() < 256 || next >= until;
    let mut result = Vec::new();
    for m in rows {
        if seeds.contains(&n(&m, "id")) {
            continue;
        }
        let candidate = pattern(&m);
        if patterns.iter().any(|p| similar(p, &candidate))
            && rules::sender_status(db, n(&m, "account_id"), s(&m, "sender"))? != Some(false)
        {
            result.push(json!({"id":m["id"],"subject":m["subject"],"sender":m["sender"],"mailbox":m["mailbox"]}));
        }
    }
    Ok((result, next, done))
}
pub(crate) fn page(db: &Connection, ids: &[i64], args: &Value) -> Result<Value> {
    let until = match args["until"].as_i64() {
        Some(id) => id,
        None => db.query_row("SELECT coalesce(max(id),0) FROM messages", [], |r| r.get(0))?,
    };
    let (items, next, done) = candidates(db, ids, n(args, "after"), until, None)?;
    Ok(json!({"items":items,"next":next,"until":until,"done":done}))
}
pub(crate) fn apply(db: &mut Connection, ids: &[i64], args: &Value) -> Result<Value> {
    let seeds: Vec<i64> = serde_json::from_value(args["anchors"].clone())?;
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let (found, _, _) = candidates(&tx, &seeds, 0, i64::MAX, Some(ids))?;
    let approved = found.iter().map(|m| n(m, "id")).collect::<Vec<_>>();
    let result = rules::mark_batch(
        &tx,
        &approved,
        true,
        Some("junk"),
        false,
        &approved.iter().copied().collect(),
    )?;
    tx.commit()?;
    Ok(result)
}

// Separate queues keep a spam flood from displacing corrections. Message IDs are
// AUTOINCREMENT. A purge can remove a message without reassigning its example.
const MAX_PER_LABEL: i64 = 2048;

fn fingerprint(mut p: Pattern) -> Pattern {
    let hash = |v: &str| crate::mime::digest(v.as_bytes());
    p.hosts = p.hosts.into_iter().map(|h| hash(&h)).collect();
    p.subject = if p.subject.len() >= 12 {
        hash(&p.subject)
    } else {
        String::new()
    };
    if !p.sender.is_empty() {
        p.sender = hash(&p.sender);
    }
    p
}

fn remember(db: &Connection, id: i64, spam: bool, p: Pattern) -> Result<()> {
    if p.phrases.len() < 6 {
        return Ok(());
    }
    let p = fingerprint(p);
    db.prepare_cached("INSERT INTO learned_patterns(source,spam,pattern) VALUES(?,?,?)")?
        .execute(params![id, spam, serde_json::to_string(&p)?])?;
    let mut stmt = db.prepare_cached("INSERT INTO learned_phrases(phrase,source) VALUES(?,?)")?;
    for key in p.phrases {
        stmt.execute(params![key, id])?;
    }
    Ok(())
}

pub(crate) fn trim(db: &Connection) -> Result<()> {
    for spam in [false, true] {
        db.prepare_cached(
            "DELETE FROM learned_patterns WHERE spam=?1 AND seq<=(
          SELECT seq FROM learned_patterns WHERE spam=?1 ORDER BY seq DESC LIMIT 1 OFFSET ?2)",
        )?
        .execute(params![spam, MAX_PER_LABEL])?;
    }
    Ok(())
}

// The caller owns the profile transaction. Copy only confirmed 1.1.2 patterns,
// retaining the old tables so a failed import never consumes the original data.
pub(crate) fn migrate(db: &Connection) -> Result<()> {
    if db.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('spam_patterns_v2','true')",
        [],
    )? == 0
    {
        return Ok(());
    }
    let mut old = db.prepare(
        "SELECT c.message,c.pattern,m.sender FROM campaign_samples c
      JOIN messages m ON m.id=c.message LEFT JOIN mail_screening s ON s.message=m.id
      WHERE coalesce(s.reviewed,0)>=0 ORDER BY c.message DESC LIMIT ?",
    )?;
    let mut rows = old.query([MAX_PER_LABEL])?;
    let mut examples = Vec::new();
    while let Some(row) = rows.next()? {
        let mut p: Pattern = serde_json::from_str(&row.get::<_, String>(1)?)?;
        p.sender = row.get::<_, String>(2)?.trim().to_lowercase();
        examples.push((row.get::<_, i64>(0)?, p));
    }
    for (id, p) in examples.into_iter().rev() {
        remember(db, id, true, p)?;
    }
    Ok(())
}

pub(crate) fn forget(db: &Connection, id: i64) -> Result<()> {
    db.prepare_cached("DELETE FROM campaign_samples WHERE message=?")?
        .execute([id])?;
    db.prepare_cached("DELETE FROM learned_patterns WHERE source=?")?
        .execute([id])?;
    db.prepare_cached("DELETE FROM pending_spam_training WHERE message=?")?
        .execute([id])?;
    Ok(())
}

pub(crate) fn train(db: &Connection, id: i64, spam: bool) -> Result<()> {
    forget(db, id)?;
    if let Some(m) = source_rows(db, &[id])?.pop() {
        remember(db, id, spam, pattern(&m))?;
    } else {
        // Marking messages must never fetch bodies. If they are deliberately
        // fetched later, retry training in the same transaction as the body.
        db.prepare_cached(
            "INSERT INTO pending_spam_training(message,spam)
          SELECT id,? FROM messages WHERE id=? AND body_state='headers'",
        )?
        .execute(params![spam, id])?;
    }
    Ok(())
}

#[derive(Default, Debug)]
pub(crate) struct Evidence {
    matches: usize,
    strong: usize,
    same_sender_copy: bool,
    pub wanted: bool,
}
impl Evidence {
    pub fn file(&self, sensitivity: &str) -> bool {
        if self.wanted {
            return false;
        }
        match sensitivity {
            "low" => self.strong >= 2,
            "high" => self.matches >= 2 || self.strong > 0,
            _ => self.matches >= 2 || self.same_sender_copy,
        }
    }
}

pub(crate) fn has_spam(db: &Connection) -> Result<bool> {
    Ok(db
        .prepare_cached("SELECT EXISTS(SELECT 1 FROM learned_patterns WHERE spam=1)")?
        .query_row([], |r| r.get(0))?)
}

pub(crate) fn assess(db: &Connection, id: i64, m: &Value) -> Result<Evidence> {
    let mut decision = Evidence::default();
    let candidate = pattern(m);
    if candidate.phrases.len() < 6 {
        return Ok(decision);
    }
    let candidate = fingerprint(candidate);
    // Retrieve only matching four-word sequences. Check wanted examples first
    // so even a large number of similar spam samples cannot override a correction.
    let mut stmt = db.prepare_cached(
        "SELECT p.spam,p.pattern FROM learned_patterns p JOIN (
        SELECT source FROM learned_phrases WHERE phrase IN (SELECT value FROM json_each(?1))
        AND source<>?2 GROUP BY source HAVING count(*)>=5
        ) hits ON hits.source=p.source ORDER BY p.spam,p.seq DESC",
    )?;
    let mut rows = stmt.query(params![serde_json::to_string(&candidate.phrases)?, id])?;
    while let Some(row) = rows.next()? {
        let sample: Pattern = serde_json::from_str(&row.get::<_, String>(1)?)?;
        if !similar(&candidate, &sample) {
            continue;
        }
        if !row.get::<_, bool>(0)? {
            decision.wanted = true;
            break;
        }
        let shared = candidate.phrases.intersection(&sample.phrases).count();
        let size = candidate.phrases.len().max(sample.phrases.len());
        let subject = !candidate.subject.is_empty() && candidate.subject == sample.subject;
        let host = !candidate.hosts.is_disjoint(&sample.hosts);
        // A lone link, a name or an address can never trigger a match.
        // For automatic sorting allow a changed subject only with a matching
        // target or a nearly identical long text.
        if host || subject || (size >= 12 && shared * 100 >= size * 95) {
            decision.matches += 1;
        }
        if shared >= 8 && shared * 100 >= size * 85 && host && subject {
            decision.strong += 1;
            decision.same_sender_copy |=
                !candidate.sender.is_empty() && candidate.sender == sample.sender;
        }
        if decision.strong >= 2 {
            break;
        }
    }
    Ok(decision)
}

pub(crate) fn recurring(db: &Connection, id: i64, m: &Value) -> Result<bool> {
    if !has_spam(db)? {
        return Ok(false);
    }
    let result = assess(db, id, m)?;
    Ok(!result.wanted && result.matches >= 2)
}
