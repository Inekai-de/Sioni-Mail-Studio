use crate::{
    mime,
    store::{self, n, on, one, rows, s, set, setting},
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
pub fn list(db: &Connection) -> Result<Vec<Value>> {
    let mut rules = rows(db, "SELECT * FROM rules ORDER BY position,id", [])?;
    for r in &mut rules {
        for k in ["conditions", "actions", "exceptions"] {
            r[k] = serde_json::from_str(s(r, k))?;
        }
        // Older global rules may contain a folder ID that belongs to just one mailbox.
        match destination_owner(db, r)? {
            Some(owner) if owner < 0 || (n(r, "owner") >= 0 && n(r, "owner") != owner) => {
                r["unavailable"] = true.into()
            }
            Some(owner) => r["owner"] = owner.into(),
            None => (),
        }
    }
    Ok(rules)
}
fn destination_owner(db: &Connection, r: &Value) -> Result<Option<i64>> {
    let mut target = None;
    for action in r["actions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|a| matches!(s(a, "type"), "move" | "move_to"))
    {
        let owner = db
            .query_row(
                "SELECT coalesce(account_id,0) FROM folders WHERE id=? AND trash_root IS NULL",
                [n(action, "value")],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        if owner.is_none() || target.is_some() && target != owner {
            return Ok(Some(-2));
        }
        target = owner;
    }
    Ok(target)
}
pub fn prepare(db: &Connection, data: &mut Value) -> Result<()> {
    let mut owner = match data["owner"].as_i64() {
        Some(owner) => owner,
        None if n(data, "id") > 0 => {
            db.query_row("SELECT owner FROM rules WHERE id=?", [n(data, "id")], |r| {
                r.get::<_, i64>(0)
            })?
        }
        None => -1,
    };
    if let Some(target) = destination_owner(db, data)? {
        if owner == -1 && data.get("owner").is_none() {
            owner = target;
        }
        ensure!(
            target >= 0 && owner == target,
            "Bitte für „Verschieben“ das Postfach des Zielordners wählen."
        );
    }
    ensure!(
        owner == -1
            || owner == 0
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?)",
                [owner],
                |r| r.get::<_, bool>(0)
            )?,
        "Das gewählte Postfach fehlt."
    );
    ensure!(
        data["exceptions"].is_null()
            || data["exceptions"].as_array().is_some_and(|v| v.len() <= 50),
        "Ungültige Regelausnahmen."
    );
    crate::rule_forward::validate(db, owner, data)?;
    data["owner"] = owner.into();
    if n(data, "id") == 0 {
        data["position"] = db
            .query_row("SELECT coalesce(max(position),-1)+1 FROM rules", [], |r| {
                r.get::<_, i64>(0)
            })?
            .into();
    } else if let Some(object) = data.as_object_mut() {
        object.remove("position");
    }
    Ok(())
}
pub fn reorder(db: &Connection, id: i64, direction: &str) -> Result<()> {
    ensure!(matches!(direction, "up" | "down"), "Unbekannte Richtung.");
    let tx = db.unchecked_transaction()?;
    let mut ids = {
        let mut query = tx.prepare("SELECT id FROM rules ORDER BY position,id")?;
        let result = query
            .query_map([], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        result
    };
    let at = ids
        .iter()
        .position(|v| *v == id)
        .ok_or_else(|| anyhow::anyhow!("Regel fehlt."))?;
    let next = if direction == "up" {
        at.saturating_sub(1)
    } else {
        (at + 1).min(ids.len() - 1)
    };
    ids.swap(at, next);
    let mut update = tx.prepare_cached("UPDATE rules SET position=? WHERE id=?")?;
    for (idx, rid) in ids.iter().enumerate() {
        update.execute(params![idx as i64, rid])?;
    }
    drop(update);
    tx.commit()?;
    Ok(())
}
fn in_scope(r: &Value, owner: i64) -> bool {
    !on(&r["unavailable"]) && (n(r, "owner") == -1 || n(r, "owner") == owner)
}
fn bool_value(v: &Value) -> bool {
    on(v)
        || v.as_str().is_some_and(|v| {
            matches!(
                v.to_lowercase().as_str(),
                "1" | "true" | "yes" | "ja" | "on"
            )
        })
}
fn condition(m: &Value, c: &Value) -> bool {
    let f = match s(c, "field") {
        "from" => "sender",
        "to" => "recipient",
        "body" => "body_text",
        v => v,
    };
    let op = s(c, "operator");
    let w = &c["value"];
    if f == "all" {
        return bool_value(w);
    }
    if matches!(f, "starred" | "favorite14" | "unread" | "has_attachments") {
        return (bool_value(&m[f]) == bool_value(w)) ^ matches!(op, "is_not" | "not_equals");
    }
    if matches!(f, "sender" | "sender_key") && matches!(op, "equals" | "is" | "not_equals" | "is_not") {
        if let Some((wanted, _)) = w.as_str().and_then(crate::safe_senders::rule_keys) {
            let found = crate::safe_senders::rule_keys(s(m,"sender"))
                .is_some_and(|(address, _)| address == wanted);
            return found ^ matches!(op, "not_equals" | "is_not");
        }
    }
    let norm = |v: &Value| {
        v.as_str()
            .map(str::to_lowercase)
            .unwrap_or_else(|| v.to_string())
    };
    let (hay, needle) = (norm(&m[f]), norm(w));
    match op {
        "equals" | "is" => hay == needle,
        "not_equals" | "is_not" => hay != needle,
        "starts_with" => hay.starts_with(&needle),
        "ends_with" => hay.ends_with(&needle),
        "before" => hay < needle,
        "after" => hay > needle,
        "not_contains" => !hay.contains(&needle),
        "greater_than" | "less_than" => hay
            .parse::<f64>()
            .ok()
            .zip(needle.parse::<f64>().ok())
            .is_some_and(|(a, b)| if op == "greater_than" { a > b } else { a < b }),
        "contains" | "" => hay.contains(&needle),
        _ => false,
    }
}
// A missing body is unknown even for a negative comparison.
fn evaluate(m: &Value, r: &Value, full: bool) -> Option<bool> {
    let test = |c: &Value| {
        let field = s(c, "field");
        if !full && (matches!(field, "body" | "body_text") ||
            field == "has_attachments" && !on(&m["attachment_checked"]) && crate::rule_forward::has_action(r)) {
            None
        } else {
            Some(condition(m, c))
        }
    };
    let conditions = r["conditions"].as_array()?;
    if conditions.is_empty() {
        return Some(false);
    }
    let all = on(&r["match_all"]);
    let mut uncertain = false;
    let mut matched = all;
    for c in conditions {
        match test(c) {
            Some(v) if v != all => {
                matched = v;
                uncertain = false;
                break;
            }
            None => uncertain = true,
            _ => (),
        }
    }
    if !matched && !uncertain {
        return Some(false);
    }
    for c in r["exceptions"].as_array().into_iter().flatten() {
        match test(c) {
            Some(true) => return Some(false),
            None => uncertain = true,
            _ => (),
        }
    }
    if uncertain {
        None
    } else {
        Some(matched)
    }
}
pub(crate) fn record_move(db:&Connection, id:i64, source:i64, rule:i64) -> Result<()> {
    db.execute("INSERT INTO rule_filing_reason(message,rule,rule_name)
        SELECT m.id,r.id,r.name FROM messages m JOIN rules r ON r.id=?3 WHERE m.id=?1 AND m.folder_id<>?2
        ON CONFLICT(message) DO UPDATE SET rule=excluded.rule,rule_name=excluded.rule_name",params![id,source,rule])?;
    Ok(())
}

pub(crate) fn filing_reason(db:&Connection,id:i64) -> Result<Value> {
    let mut data=rows(db,"SELECT r.rule,r.rule_name,f.name,f.remote_name,f.kind FROM rule_filing_reason r
        JOIN messages m ON m.id=r.message JOIN folders f ON f.id=m.folder_id WHERE r.message=?",[id])?;
    if let Some(mut item)=data.pop(){
        item["folder"]=crate::mailboxes::path(&item).into();
        return Ok(item);
    }
    Ok(Value::Null)
}

pub fn apply(db: &Connection, m: &Value, r: &Value) -> Result<()> {
    apply_actions(db, m, r, false)
}
fn apply_actions(db: &Connection, m: &Value, r: &Value, new_arrival: bool) -> Result<()> {
    for action in r["actions"].as_array().into_iter().flatten() {
        if s(action, "type") == "forward" {
            if new_arrival {
                crate::rule_forward::schedule(db, m, r, s(action, "value"))?;
            }
            continue;
        }
        let mut val = action["value"].clone();
        let op = match s(action, "type") {
            "move" | "move_to" => {
                val = n(action, "value").into();
                "move"
            }
            "archive" => "archive",
            "delete" | "trash" => "trash",
            "mark_read" => {
                val = true.into();
                "read"
            }
            "mark_unread" => {
                val = false.into();
                "read"
            }
            "star" => {
                val = true.into();
                "star"
            }
            "unstar" => {
                val = false.into();
                "star"
            }
            "category" | "set_category" => "category",
            _ => bail!("Unbekannte Regelaktion."),
        };
        let id=n(m,"id");
        if matches!(op,"move"|"archive"|"trash") {
            let source=db.query_row("SELECT folder_id FROM messages WHERE id=?",[id],|r|r.get(0))?;
            store::action_with_read_origin(db,id,op,&val,"rule")?;
            record_move(db,id,source,n(r,"id"))?;
        } else {
            store::action_with_read_origin(db,id,op,&val,"rule")?;
        }
    }
    let summary=r["actions"].as_array().into_iter().flatten().map(|x|if s(x,"type")=="forward"{if new_arrival{"Weiterleitung zur Prüfung"}else{"Weiterleitung übersprungen"}}else{s(x,"type")}).collect::<Vec<_>>().join(", ");
    db.execute("INSERT INTO rule_runs14(stamp,rule,mid,summary) VALUES(datetime('now','localtime'),?,?,?)",params![s(r,"name"),n(m,"id"),summary])?;
    db.execute("DELETE FROM rule_runs14 WHERE id<=(SELECT max(id)-2000 FROM rule_runs14)",[])?;
    Ok(())
}
pub fn test14(db:&Connection,id:i64)->Result<Value>{
 // The real local rule executor only writes to this connection. Never schedule
 // forwarding or commit the speculative folder, queue and flag changes.
 let tx=db.unchecked_transaction()?;
 let output=simulate24(&tx,id);
 tx.rollback()?;
 output
}
fn simulate24(db:&Connection,id:i64)->Result<Value>{
 let mut halted=crate::protection::skip_rules(db,id)?;
 let mut pending=false;
 let mut m=one(db,"SELECT m.*,m.marked135 AS starred,m.favorite135 AS favorite14 FROM mail_marks135 m WHERE id=?",[id])?;
 let mut out=vec![];
 for r in list(db)?{
 let reason=if halted{"Übersprungen"}else if pending{"Wartet auf vollständigen Inhalt"}else if !in_scope(&r,n(&m,"account_id")){"Anderes Postfach"}else if !on(&r["enabled"]){"Deaktiviert"}else{match evaluate(&m,&r,s(&m,"body_state")=="full"){None=>"Inhalt nicht vollständig geladen",Some(true)=>"Treffer",Some(false)=>"Kein Treffer"}};
 let mut detail=vec![];
 for key in ["conditions","exceptions"]{for c in r[key].as_array().into_iter().flatten(){let hit=if s(c,"field").starts_with("body")&&s(&m,"body_state")!="full"{"?"}else if condition(&m,c){"✓"}else{"×"};
 detail.push(format!("{}{} {} {} {}",if key=="exceptions"{"Ausnahme "}else{""},hit,s(c,"field"),s(c,"operator"),c["value"]));}}
 if reason=="Treffer"{
   apply_actions(db,&m,&r,false)?;
   if crate::rule_forward::has_action(&r){detail.push("Weiterleitung nur beim Eingang, im Test gesperrt".to_owned())}
   m=one(db,"SELECT m.*,m.marked135 AS starred,m.favorite135 AS favorite14 FROM mail_marks135 m WHERE id=?",[id])?;
   if on(&r["stop"]){halted=true;detail.push("Weitere Regeln stoppen".to_owned())}
 }else if reason=="Inhalt nicht vollständig geladen"{pending=true}
 out.push(json!({"rule":r["name"],"summary":reason,"details":detail}));}
 let folder:String=db.query_row("SELECT name FROM folders WHERE id=?",[n(&m,"folder_id")],|row|row.get(0))?;
 out.push(json!({"rule":"Zielordner","summary":folder,"details":[if pending{"Vorläufig"}else{"Lokale Regeln"}]}));
 Ok(out.into())
}
pub(crate) fn save_with_filing(db: &mut Connection, data: &Value, message_id: i64) -> Result<Value> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let rule_id = crate::organizer::save(&tx, "rules", data)?;
    let rule = list(&tx)?.into_iter().find(|r| n(r, "id") == rule_id).context("Regel fehlt")?;
    let action = rule["actions"].as_array().and_then(|steps| steps.iter().rev().find(|a|
        matches!(s(a,"type"), "move" | "move_to" | "archive" | "trash" | "delete")))
        .filter(|a| matches!(s(a,"type"), "move" | "move_to")).context("Zielordner fehlt")?;
    let target = crate::import_sync::logical_folder(&tx, n(action, "value"))?;
    let message = store::message(&tx, message_id)?;
    let matched = evaluate(&message, &rule, s(&message,"body_state") == "full");
    let status = if !on(&rule["enabled"]) || !in_scope(&rule, n(&message,"account_id")) || matched == Some(false) {
        "no_match"
    } else if crate::protection::skip_rules(&tx, message_id)? || s(&message,"body_state") == "blocked" {
        "protected"
    } else if matched.is_none() {
        "needs_body"
    } else if n(&message,"folder_id") == target {
        "already"
    } else {
        store::action_with_read_origin(&tx, message_id, "move", &target.into(), "rule")?;
        record_move(&tx,message_id,n(&message,"folder_id"),rule_id)?;
        "moved"
    };
    let moved = status == "moved";
    let queued = moved && message["uid"].is_string();
    tx.commit()?;
    Ok(json!({"rule":rule_id,"status":status,"ids":if moved{vec![message_id]}else{Vec::new()},"queued":queued}))
}
pub fn run(db: &Connection, rule: &Value, write: bool) -> Result<Value> {
    ensure!(
        !on(&rule["unavailable"]),
        "Bitte den Zielordner dieser Regel erneut auswählen."
    );
    ensure!(!write || !crate::rule_forward::has_action(rule), "Weiterleitungsregeln gelten nur für neu eingehende Nachrichten.");
    let owner = n(rule, "owner");
    let limit: i64 = db.query_row("SELECT coalesce(max(id),0) FROM messages", [], |r| r.get(0))?;
    let (mut last, mut count, mut unknown) = (0, 0, 0);
    let mut examples = Vec::new();
    let mut queued = Vec::new();
    let actions = rule["actions"].as_array().context("Regelaktionen fehlen")?;
    let target = match actions.as_slice() {
        [action] if matches!(s(action,"type"),"move"|"move_to") =>
            crate::import_sync::logical_folder(db, n(action,"value"))?,
        _ => 0,
    };
    let body = if uses_body(rule) { "m.body_text" } else { "''" };
    let query = format!("SELECT m.id,m.account_id,m.folder_id,m.uid,m.subject,m.sender,m.sender_key,m.sender_name,m.recipient,m.cc,m.date,m.size,m.unread,m.marked135 AS starred,m.favorite135 AS favorite14,m.category,m.has_attachments,m.attachment_checked,m.body_state,{body} AS body_text FROM mail_marks135 m WHERE m.id>? AND m.id<=? AND (? = -1 OR coalesce(m.account_id,0)=?) AND m.folder_id<>? AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) ORDER BY m.id LIMIT 100");
    loop {
        let tx = db.unchecked_transaction()?;
        let messages = rows(&tx, &query, params![last, limit, owner, owner, target])?;
        if messages.is_empty() {
            break;
        }
        for m in messages {
            last = n(&m, "id");
            match evaluate(&m, rule, s(&m, "body_state") == "full") {
                Some(true) => {
                    count += 1;
                    if write {
                        apply(&tx, &m, rule)?;
                        if m["uid"].is_string() && tx.query_row(
                            "SELECT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=? AND operation='move')",
                            [last], |r| r.get::<_,bool>(0))? {
                            queued.push(last);
                        }
                    } else if examples.len() < 5 {
                        examples.push(json!({"subject":m["subject"],"sender":m["sender"]}));
                    }
                }
                None => unknown += 1,
                _ => (),
            }
        }
        tx.commit()?;
    }
    Ok(json!({"count":count,"unknown":unknown,"examples":examples,"queued_ids":queued}))
}
fn uses_body(r: &Value) -> bool {
    ["conditions", "exceptions"].iter().any(|key| {
        r[key].as_array().is_some_and(|a| {
            a.iter()
                .any(|x| matches!(s(x, "field"), "body" | "body_text"))
        })
    })
}
pub struct BodyFilters {
    pub content_rules: bool,
    pub trained_spam: bool,
}
pub fn body_filters(db: &Connection, owner: i64) -> Result<BodyFilters> {
    let content_rules = list(db)?
        .iter()
        .any(|r| in_scope(r, owner) && on(&r["enabled"]) && uses_body(r));
    let trained_spam = on(&setting(db, "spam_enabled", json!(true))?)
        && on(&setting(db, "guard_sort", json!(true))?)
        && (crate::spam_similarity::has_spam(db)? || trained_words(db)?);
    Ok(BodyFilters {
        content_rules,
        trained_spam,
    })
}
pub fn pending(m: &Value) -> bool {
    let queue = s(m, "rule_queue");
    queue.starts_with('[') && queue != "[]"
}
pub fn incoming(db: &Connection, ids: &[i64], full: bool) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    for chunk in ids.chunks(40) {
        let tx = db.unchecked_transaction()?;
        incoming_batch(&tx, chunk, full, &[])?;
        tx.commit()?;
    }
    Ok(())
}
// Account sync calls this in the transaction that records the new IMAP UID or POP3 UIDL.
pub(crate) fn incoming_batch(db: &Connection, ids: &[i64], full: bool, arrivals: &[i64]) -> Result<()> {
    if ids.is_empty() { return Ok(()); }
    let rules = list(db)?;
    if !arrivals.is_empty() && db.query_row("SELECT EXISTS(SELECT 1 FROM prefs19 WHERE json_extract(data,'$.reply')=1)",[],|r|r.get::<_,bool>(0))? {
      db.execute("INSERT OR IGNORE INTO prepared19 SELECT m.id,m.sender_key,json_extract(template.value,'$.body') FROM mail_sender_keys m JOIN accounts a ON m.account_id=a.id JOIN prefs19 p ON p.owner=a.id JOIN json_each(json_insert(coalesce(json_extract(p.data,'$.extraReplies'),'[]'),'$[#]',json_object('sender',json_extract(p.data,'$.sender'),'body',json_extract(p.data,'$.body')))) template JOIN folders f ON f.id=m.folder_id WHERE m.id IN (SELECT value FROM json_each(?)) AND f.kind='inbox' AND json_extract(p.data,'$.reply')=1 AND m.sender_key=json_extract(template.value,'$.sender') AND m.sender_key<>lower(a.email) AND length(json_extract(template.value,'$.body'))>0 AND trim(m.cc)='' AND (lower(trim(m.recipient))=lower(a.email) OR (lower(trim(m.recipient)) LIKE '%<'||lower(a.email)||'>' AND instr(m.recipient,',')=0)) AND EXISTS(SELECT 1 FROM contacts WHERE trim(email)=m.sender_key COLLATE NOCASE) AND NOT EXISTS(SELECT 1 FROM original_message_headers h WHERE h.message_id=m.id AND (instr(lower(cast(h.content AS text)),'list-id:')>0 OR instr(lower(cast(h.content AS text)),'auto-submitted:')>0 OR instr(lower(cast(h.content AS text)),'precedence:')>0))",[serde_json::to_string(arrivals)?])?;
    }
    let level=setting(db,"spam_level",json!("normal"))?;
    let threshold=match level.as_str(){Some("high")=>0.97,Some("low")=>0.9995,_=>0.995};
    let learning_enabled = full && on(&setting(db, "spam_enabled", json!(true))?)
        && on(&setting(db, "guard_sort", json!(true))?);
    let patterns = learning_enabled && crate::spam_similarity::has_spam(db)?;
    let mut model = None;
    for id in ids {
        if crate::protection::skip_rules(db,*id)? {
            if full { db.execute("DELETE FROM forward_rule_pending WHERE message=?", [id])?; }
            continue;
        }
        let mut m = one(db, "SELECT m.*,m.marked135 AS starred,m.favorite135 AS favorite14 FROM mail_marks135 m WHERE id=?", [id])?;
        if full && s(&m,"body_state") == "blocked" {
            db.execute("DELETE FROM forward_rule_pending WHERE message=?", [id])?;
            continue;
        }
        let queue = s(&m, "rule_queue");
        if queue == "done" || !full && !queue.is_empty() {
            continue;
        }
        let fresh = arrivals.contains(id) || full && db.query_row(
            "SELECT EXISTS(SELECT 1 FROM forward_rule_pending WHERE message=?)", [id], |row| row.get::<_,bool>(0))?;
        let owner = n(&m, "account_id");
        let enabled = |r: &&Value| on(&r["enabled"]) && in_scope(r, owner);
        let applicable: Vec<&Value> = if full && !queue.is_empty() {
            let remaining: Vec<i64> = serde_json::from_str(queue)?;
            remaining
                .iter()
                .filter_map(|id| rules.iter().filter(enabled).find(|r| n(r, "id") == *id))
                .collect()
        } else {
            // Existing 0.1.13 headers have already passed their header-only rules.
            rules
                .iter()
                .filter(enabled)
                .filter(|r| !full || uses_body(r))
                .collect()
        };
        let mut hit = on(&m["rule_hit"]);
        let mut remaining = Vec::new();
        for (index, r) in applicable.iter().enumerate() {
            if !fresh && r["actions"].as_array().is_some_and(|actions| actions.iter().all(|a| s(a,"type") == "forward")) {
                continue;
            }
            let matched = evaluate(&m, r, full && s(&m, "body_state") == "full");
            // Fetch only a possible match. Its other actions and stop flag keep their normal order.
            let needs_original = !full && fresh && matched == Some(true) && crate::rule_forward::has_action(r);
            match if needs_original { None } else { matched } {
                None => {
                    remaining.extend(applicable[index..].iter().map(|r| n(r, "id")));
                    break;
                }
                Some(true) => {
                    apply_actions(db, &m, r, fresh && s(&m, "body_state") == "full")?;
                    hit = true;
                    if on(&r["stop"]) {
                        break;
                    }
                    m = one(db, "SELECT m.*,m.marked135 AS starred,m.favorite135 AS favorite14 FROM mail_marks135 m WHERE id=?", [id])?;
                }
                _ => (),
            }
        }
        if learning_enabled && !hit && remaining.is_empty() && s(&m,"body_state") == "full"
            && crate::protection::eligible_for_learning(db, *id)?
            && sender_status(db, owner, s(&m,"sender"))? != Some(false)
        {
            // Campaign feedback is usable before the more general word model
            // has enough examples. A wanted match vetoes both local classifiers.
            let evidence = if patterns {
                crate::spam_similarity::assess(db, *id, &m)?
            } else {
                Default::default()
            };
            if evidence.file(level.as_str().unwrap_or("normal")) {
                crate::protection::file_if_allowed(db, *id, "campaign")?;
            } else if !evidence.wanted {
                if model.is_none() {
                    model = Some(if trained_words(db)? {
                        setting(db,"spam_model",json!({}))?
                    } else {Value::Null});
                }
                if model.as_ref().is_some_and(|v|is_spam(v,&m,threshold)) {
                    crate::protection::file_if_allowed(db,*id,"learned")?;
                }
            }
        }
        if fresh {
            let waits_for_forward = applicable.iter().any(|r| remaining.contains(&n(r, "id")) && crate::rule_forward::has_action(r));
            if waits_for_forward {
                db.execute("INSERT OR IGNORE INTO forward_rule_pending(message) VALUES(?)", [id])?;
            } else if full {
                db.execute("DELETE FROM forward_rule_pending WHERE message=?", [id])?;
            }
        }
        let next = if full && remaining.is_empty() {
            "done".to_owned()
        } else {
            serde_json::to_string(&remaining)?
        };
        db.execute(
            "UPDATE messages SET rule_queue=?,rule_hit=? WHERE id=?",
            params![next, hit, id],
        )?;
    }
    crate::inbox_cleanup::incoming(db,ids)
}
const WORD_EXAMPLES_PER_LABEL: usize = 500;
const MIN_WORD_EXAMPLES: i64 = 10;

fn trained_words(db: &Connection) -> Result<bool> {
    Ok(db.prepare_cached("SELECT EXISTS(SELECT 1 FROM settings WHERE key='spam_model'
        AND json_extract(value,'$.spam_docs')>=?1 AND json_extract(value,'$.ham_docs')>=?1)")?
        .query_row([MIN_WORD_EXAMPLES],|row| row.get(0))?)
}

// Only a deliberate user action supplies wanted examples. Never infer them
// from being read, having a matching display name or merely being in the inbox.
pub(crate) fn learn_wanted(db: &mut Connection, ids: &[i64]) -> Result<Value> {
    ensure!(!ids.is_empty() && ids.len()<=256, "Bitte 1 bis 256 Nachrichten auswählen.");
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let mut query=tx.prepare("SELECT m.id FROM messages m JOIN folders f ON m.folder_id=f.id
       WHERE m.id IN (SELECT value FROM json_each(?)) AND f.kind='inbox' AND f.trash_root IS NULL
       AND m.body_state IN ('headers','full')
       AND NOT EXISTS(SELECT 1 FROM scheduled_mail WHERE message_id=m.id)
       AND NOT EXISTS(SELECT 1 FROM mail_screening WHERE message=m.id AND reviewed>0)")?;
    let current=query.query_map([json!(ids).to_string()], |r|r.get::<_,i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(query);
    ensure!(current.len()==ids.len(),"Diese Auswahl hat sich inzwischen geändert.");
    for id in &current { crate::protection::reviewed(&tx,*id,false)?; }
    let result=mark_batch(&tx,&current,false,None,false,&current.iter().copied().collect())?;
    tx.commit()?;
    Ok(result)
}

pub(crate) fn complete_pending(db:&Connection,id:i64) -> Result<()> {
    let spam = db.prepare_cached("SELECT spam FROM pending_spam_training WHERE message=?")?
        .query_row([id],|row|row.get::<_,bool>(0)).optional()?;
    if let Some(spam)=spam {
        mark_batch(db,&[id],spam,None,false,&HashSet::from([id]))?;
    }
    Ok(())
}

fn features(m: &Value) -> (String, Vec<String>) {
    let subj = s(m, "subject").chars().take(2000).collect::<String>();
    let text = s(m, "body_text").chars().take(64000).collect::<String>();
    let sender = s(m, "sender").to_lowercase();
    let hash = mime::digest(format!("{sender}\n{subj}\n{text}").trim().as_bytes());
    let mut seen = HashSet::new();
    let mut tokens = Vec::new();
    if let Some((_, d)) = sender.split_once('@') {
        tokens.push(format!("domain:{d}"))
    }
    for term in format!("{subj} {text}")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
    {
        if term.chars().count() >= 3
            && term.len() <= 64
            && !term.chars().all(char::is_numeric)
            && !include_str!("stopwords.txt")
                .split_whitespace()
                .any(|v| v == term)
            && seen.insert(term.to_owned())
        {
            tokens.push(term.into());
            if tokens.len() >= 160 {
                break;
            }
        }
    }
    (hash, tokens)
}
pub fn sender_status(db: &Connection, owner: i64, address: &str) -> Result<Option<bool>> {
    Ok(crate::safe_senders::lookup(db, owner, address)?.spam_policy())
}
pub fn sender_rule(db: &Connection, owner: i64, address: &str, policy: Option<bool>) -> Result<()> {
    let addr = address.trim().to_lowercase();
    ensure!(
        owner == 0
            || db.query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE id=?)",
                [owner],
                |r| r.get::<_, bool>(0)
            )?,
        "Das Postfach existiert nicht mehr."
    );
    ensure!(
        store::valid_email(&addr),
        "Bitte die genaue Absenderadresse eingeben."
    );
    let (source,legacy)=crate::safe_senders::rule_keys(&addr).context("Keine eindeutige Absenderadresse")?;
    match policy {
        Some(true) => crate::safe_senders::block(db,"address",&source)?,
        Some(false) => {
            if legacy!=source {db.execute("DELETE FROM spam_senders WHERE owner=? AND address=?",params![owner,legacy])?;}
            db.execute("INSERT INTO spam_senders(owner,address,blocked) VALUES(?,?,0)
                ON CONFLICT(owner,address) DO UPDATE SET blocked=0",params![owner,source])?;
        }
        None => {
            db.execute("DELETE FROM spam_senders WHERE owner=? AND address IN (?2,?3)",params![owner,source,legacy])?;
            db.execute("DELETE FROM global_sender_rules WHERE kind='address' AND source=? AND blocked=1",[source])?;
        }
    }
    Ok(())
}
#[derive(serde::Serialize,serde::Deserialize,PartialEq,Eq)]
struct SpamAnchor { id:i64, address:String }

fn spam_anchors(db:&Connection, ids:&[i64], spam:bool) -> Result<Vec<SpamAnchor>> {
    let source=if spam {"f.kind!='junk'"} else {"f.kind='junk' AND f.trash_root IS NULL"};
    let found=rows(db,&format!("SELECT m.id,m.sender_key FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id
        WHERE m.id IN (SELECT value FROM json_each(?)) AND {source}
        AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) ORDER BY m.id"),[json!(ids).to_string()])?;
    Ok(found.iter().map(|row| {
        let address=s(row,"sender_key");
        SpamAnchor{id:n(row,"id"),address:if store::valid_email(address){address.into()}else{String::new()}}
    }).collect())
}
fn matching_spam_ids(db:&Connection, anchors:&[SpamAnchor], approved:Option<&[i64]>, spam:bool) -> Result<Vec<i64>> {
    let senders:std::collections::BTreeSet<&str>=anchors.iter().map(|x|x.address.as_str()).filter(|s|!s.is_empty()).collect();
    let mut result:std::collections::BTreeSet<i64>=anchors.iter().map(|x|x.id).collect();
    if !senders.is_empty() {
        let folders=if spam {"f.kind NOT IN ('junk','trash','drafts','sent','outbox')"} else {"f.kind='junk'"};
        let mut q=db.prepare_cached(&format!("SELECT m.id FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id
            WHERE m.sender_key IN (SELECT value FROM json_each(?1)) AND f.trash_root IS NULL
            AND {folders}
            AND NOT EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id)
            AND (?2 IS NULL OR m.id IN (SELECT value FROM json_each(?2)))"))?;
        for id in q.query_map(params![json!(senders).to_string(),approved.map(|ids|json!(ids).to_string())],|row|row.get(0))? {
            result.insert(id?);
        }
    }
    Ok(result.into_iter().collect())
}
pub fn spam_plan(db:&Connection, ids:&[i64], spam:bool) -> Result<Value> {
    let tx=db.unchecked_transaction()?;
    let anchors=spam_anchors(&tx,ids,spam)?;
    let all=matching_spam_ids(&tx,&anchors,None,spam)?;
    tx.commit()?;
    Ok(json!({"anchors":anchors,"ids":all}))
}
pub fn apply_spam_plan(db:&mut Connection, request:&Value, spam:bool) -> Result<Value> {
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let approved:Vec<SpamAnchor>=serde_json::from_value(request["anchors"].clone())?;
    let identities:BTreeMap<i64,&str>=approved.iter().map(|a|(a.id,a.address.as_str())).collect();
    let selected=identities.keys().copied().collect::<Vec<_>>();
    let mut anchors=spam_anchors(&tx,&selected,spam)?;
    anchors.retain(|a|identities.get(&a.id)==Some(&a.address.as_str()));
    let seeds:Vec<i64>=anchors.iter().map(|a|a.id).collect();
    let ids=match s(request,"scope") {
        "selected"=>seeds.clone(),
        "senders"=>{
            let snapshot:Vec<i64>=serde_json::from_value(request["ids"].clone())?;
            matching_spam_ids(&tx,&anchors,Some(&snapshot),spam)?
        },
        _=>bail!("Unbekannte Spamauswahl."),
    };
    if ids.is_empty() {return Ok(json!({"ids":[],"count":0,"missing":0,"queued":false}));}
    let destination=if spam {"junk"} else {"trash"};
    let remember=!spam || on(&request["remember"]);
    let result=mark_batch(&tx,&ids,spam,Some(destination),remember,&seeds.into_iter().collect())?;
    tx.commit()?;
    Ok(result)
}
pub fn mark(db: &Connection, ids: &[i64], spam: bool, move_mail: bool) -> Result<Value> {
    ensure!(!ids.is_empty(), "Bitte Nachrichten auswählen.");
    let tx = db.unchecked_transaction()?;
    let destination=move_mail.then_some(if spam {"junk"} else {"inbox"});
    let result=mark_batch(&tx,ids,spam,destination,true,&ids.iter().copied().collect())?;
    tx.commit()?;
    Ok(result)
}
pub fn correct_spam(db:&mut Connection, ids:&[i64], destination:&str) -> Result<Value> {
    correct_spam_scope(db, ids, destination, false)
}

// The quick action corrects the selected messages without changing sender rules.
pub(crate) fn correct_spam_scope(db:&mut Connection, ids:&[i64], destination:&str, selected_only:bool) -> Result<Value> {
    ensure!(destination=="inbox" || (!selected_only && destination=="trash"),"Ungültiger Zielordner.");
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let sql=format!("SELECT m.id FROM messages m JOIN folders f ON f.id=m.folder_id
        WHERE m.id IN (SELECT value FROM json_each(?)) AND f.kind='junk' AND {}
        AND NOT EXISTS (SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) ORDER BY m.id",store::ACTIVE_JUNK);
    let mut stmt=tx.prepare_cached(&sql)?;
    let current=stmt.query_map([json!(ids).to_string()],|r|r.get(0))?.collect::<rusqlite::Result<Vec<i64>>>()?;
    drop(stmt);
    if current.is_empty() {return Ok(json!({"ids":[],"count":0,"missing":0,"queued":false}));}
    let result=mark_batch(&tx,&current,false,Some(destination),!selected_only,&current.iter().copied().collect())?;
    tx.commit()?;
    Ok(result)
}
pub(crate) fn mark_batch(tx:&Connection, ids:&[i64], spam:bool, destination:Option<&str>, remember:bool, examples:&HashSet<i64>) -> Result<Value> {
    let snapshot=if !ids.is_empty()&&matches!(destination,Some("inbox"|"junk")) {Some(crate::daily::before(tx,ids)?)}else{None};
    let model = setting(tx, "spam_model", json!({}))?;
    let mut samples = model["samples"].as_array().cloned().unwrap_or_default();
    let mut missing = 0;
    let mut queued = false;
    let mut remembered=HashSet::new();
    for &id in ids {
        let train=examples.contains(&id);
        if train { crate::spam_similarity::train(tx,id,spam)?; }
        else if !spam { crate::spam_similarity::forget(tx,id)?; }
        let m=one(tx,"SELECT m.account_id,m.uid,m.subject,CASE WHEN ?2 THEN substr(m.body_text,1,64000) ELSE '' END AS body_text,
            m.sender,m.sender_key,f.kind FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id WHERE m.id=?1",params![id,train])?;
        if let Some(destination)=destination {
            crate::protection::reviewed(tx,id,spam)?;
            queued |= m["uid"].is_string() && m["account_id"].is_i64();
            let addr=s(&m,"sender_key");
            let owner=n(&m,"account_id");
            if !store::valid_email(addr) {missing+=1;}
            else if remember && remembered.insert((owner,addr.to_owned())) {sender_rule(tx,owner,addr,Some(spam))?;}
            if spam || s(&m,"kind")=="junk" {
                store::action(tx,id,destination,&Value::Null)?;
            }
        }
        if train {
            let (key,tokens)=features(&m);
            if !tokens.is_empty() {
                samples.retain(|v| s(v,"key") != key && n(v,"source") != id);
                samples.push(json!({"key":key,"spam":spam,"tokens":tokens,"source":id}));
                if samples.len() > WORD_EXAMPLES_PER_LABEL {
                    let mut matching=samples.iter().enumerate().filter(|(_,v)|on(&v["spam"])==spam);
                    if let Some((oldest,_))=matching.next() {
                        if matching.count() >= WORD_EXAMPLES_PER_LABEL {
                            samples.remove(oldest);
                        }
                    }
                }
            }
        }
    }
    crate::spam_similarity::trim(tx)?;
    let mut docs = [0usize; 2];
    let mut terms = BTreeMap::<String, [usize; 2]>::new();
    for v in &samples {
        let i = on(&v["spam"]) as usize;
        docs[i] += 1;
        for t in v["tokens"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            terms.entry(t.into()).or_default()[i] += 1
        }
    }
    set(
        &tx,
        "spam_model",
        &json!({"version":1,"spam_docs":docs[1],"ham_docs":docs[0],"terms":terms,"samples":samples}),
    )?;
    let mut result=json!({"ids":ids,"count":ids.len(),"missing":missing,"queued":queued});
    if let Some(snapshot)=snapshot { result["undo132"]=crate::daily::after(tx,ids,snapshot)?.into(); }
    Ok(result)
}
fn is_spam(model: &Value, m: &Value,threshold:f64) -> bool {
    let (spam, ham) = (n(model, "spam_docs") as f64, n(model, "ham_docs") as f64);
    if spam.min(ham) < MIN_WORD_EXAMPLES as f64 {
        return false;
    }
    let mut weights = vec![];
    for t in features(m).1 {
        if let Some(a) = model["terms"][t].as_array() {
            if a.len() != 2 {
                continue;
            }
            let (h, s) = (a[0].as_f64().unwrap_or(0.), a[1].as_f64().unwrap_or(0.));
            if h + s < 2. {
                continue;
            }
            let weight = (((s + 2.) / (spam + 4.)) / ((h + 2.) / (ham + 4.)))
                .ln()
                .clamp(-1.5, 1.5);
            if weight.abs() >= 0.25 {
                weights.push(weight);
            }
        }
    }
    weights.sort_by(|a, b| b.abs().total_cmp(&a.abs()));
    weights.len() >= 6 && 1. / (1. + (-weights.iter().take(12).sum::<f64>()).exp()) >= threshold
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{organizer, store::Store};

    #[test]
    fn account_order_body_exceptions_and_preview_survive_restart() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = Store::open(temp.path())?;
        let db = profile.db()?;
        for owner in 1..=2 {
            db.execute(
                "INSERT INTO accounts(id,email) VALUES(?,?)",
                params![owner, format!("konto{owner}@example.test")],
            )?;
            let folder = store::folder(&db, Some(owner), "Inbox", "inbox", None)?;
            db.execute("INSERT INTO messages(id,account_id,folder_id,subject,sender,source_key,body_state) VALUES(?,?,?,'Rechnung','post@example.test',?,'headers')",params![owner,owner,folder,format!("m{owner}")])?;
        }
        let condition = json!([{"field":"subject","operator":"contains","value":"Rechnung"}]);
        let first = organizer::save(
            &db,
            "rules",
            &json!({"name":"Mit Ausnahme","owner":1,"conditions":condition,
            "exceptions":[{"field":"body","operator":"contains","value":"Privat"}],"actions":[{"type":"category","value":"Buchhaltung"}],"stop":true}),
        )?;
        let second = organizer::save(
            &db,
            "rules",
            &json!({"name":"Danach","owner":1,"conditions":condition,"actions":[{"type":"star"}]}),
        )?;
        let rule = list(&db)?.remove(0);
        assert_eq!(run(&db, &rule, false)?["unknown"], 1);
        assert!(body_filters(&db, 1)?.content_rules && !body_filters(&db, 2)?.content_rules);
        incoming(&db, &[1, 2], false)?;
        assert_eq!(store::message(&db, 1)?["starred"], 0);
        drop(db);
        let db = Store::open(temp.path())?.db()?;
        db.execute(
            "UPDATE messages SET body_state='full',body_text='Privat'",
            [],
        )?;
        incoming(&db, &[1, 2], true)?;
        assert_eq!(store::message(&db, 1)?["starred"], 1);
        assert_eq!(store::message(&db, 2)?["starred"], 0);
        assert_eq!(store::message(&db, 1)?["category"], "");
        db.execute(
            "UPDATE messages SET body_text='Neu',starred=0,rule_queue='',rule_hit=0",
            [],
        )?;
        incoming(&db, &[1, 2], false)?;
        incoming(&db, &[1, 2], true)?;
        let m = store::message(&db, 1)?;
        assert_eq!(m["category"], "Buchhaltung");
        assert_eq!(m["starred"], 0);
        reorder(&db, second, "up")?;
        assert_eq!(list(&db)?[0]["id"], second);
        assert_eq!(list(&db)?[1]["id"], first);
        let preview = run(&db, &list(&db)?[0], false)?;
        assert_eq!(preview["count"], 1);
        assert_eq!(preview["examples"][0]["subject"], "Rechnung");
        assert_eq!(store::message(&db, 1)?["starred"], 0);
        run(&db, &list(&db)?[0], true)?;
        assert_eq!(store::message(&db, 1)?["starred"], 1);
        assert_eq!(store::message(&db, 2)?["starred"], 0);
        Ok(())
    }
    #[test]
    fn creating_a_rule_from_mail_files_only_the_matching_source_until_applied() -> Result<()> {
        let profile=tempfile::tempdir()?;
        let store=Store::open(profile.path())?;
        let db=store.db()?;
        let source=store::folder(&db,None,"Eingang","inbox",None)?;
        let target=store::folder(&db,None,"Schule","custom",None)?;
        for (id,subject) in [(1,"Tag eins"),(2,"Tag zwei"),(3,"Privat")] {
            db.execute("INSERT INTO messages(id,folder_id,source_key,sender,subject) VALUES(?,?,?,'Sekretariat <post@example.test>',?)",
                params![id,source,format!("mail-{id}"),subject])?;
        }
        let rule=json!({"name":"Elternbriefe","owner":0,"enabled":true,
            "conditions":[{"field":"sender","operator":"equals","value":"POST@example.test"}],
            "exceptions":[{"field":"subject","operator":"equals","value":"Privat"}],"actions":[{"type":"move","value":target}]});
        let execute=|cmd,args:&Value|crate::service::run(&store,cmd,args,&std::sync::atomic::AtomicBool::new(false),&|_|{});
        let filed=execute("saveItem",&json!({"table":"rules","data":rule,"moveMessage":1}))?;
        assert_eq!(filed["ids"],json!([1]));assert_eq!(filed["status"],"moved");
        assert_eq!(store::message(&db,2)?["folder_id"],source);
        let mut update=rule;update["id"]=filed["rule"].clone();
        let skip=execute("saveItem",&json!({"table":"rules","data":update,"moveMessage":3}))?;
        assert_eq!(skip["status"],"no_match");
        let preview=execute("ruleRun",&json!({"id":filed["rule"],"apply":false}))?;
        assert_eq!(preview["count"],1);
        assert_eq!(execute("ruleRun",&json!({"id":filed["rule"],"apply":true}))?["count"],1);
        assert_eq!(store::message(&db,2)?["folder_id"],target);
        assert_eq!(store::message(&db,3)?["folder_id"],source);
        assert_eq!(execute("ruleRun",&json!({"id":filed["rule"],"apply":true}))?["count"],0);
        Ok(())
    }
    #[test]
    fn legacy_fixed_destinations_are_limited_to_the_owning_mailbox() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = Store::open(temp.path())?;
        let db = profile.db()?;
        db.execute("INSERT INTO accounts(email) VALUES('a@example.test')", [])?;
        let folder = store::folder(&db, Some(1), "Ablage", "custom", None)?;
        let action = json!([{"type":"move_to","value":folder}]);
        db.execute(
            "INSERT INTO rules(name,conditions,actions) VALUES('Alt',?,?)",
            params![r#"[{"field":"all","value":true}]"#, action.to_string()],
        )?;
        assert_eq!(list(&db)?[0]["owner"], 1);
        assert!(organizer::save(&db,"rules",&json!({"name":"Falsches Konto","owner":0,"conditions":[{"field":"all","value":true}],"actions":action})).is_err());
        db.execute("DELETE FROM folders WHERE id=?", [folder])?;
        let rule = &list(&db)?[0];
        assert_eq!(rule["unavailable"], true);
        assert!(run(&db, rule, true).is_err());
        Ok(())
    }
}
