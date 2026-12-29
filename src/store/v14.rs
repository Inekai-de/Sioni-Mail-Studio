use super::*;
use std::io::Read;
pub const ANSWER:&str="EXISTS(SELECT 1 FROM reply_links rl JOIN messages child ON child.id=rl.message_id JOIN folders dest ON dest.id=child.folder_id WHERE rl.owner=coalesce(m.account_id,0) AND rl.parent=trim(m.message_id) AND dest.kind='sent' AND dest.trash_root IS NULL AND child.account_id IS m.account_id)";
pub fn labels(db: &Connection, id: i64) -> Result<Vec<String>> {
    let mut q=db.prepare_cached("SELECT category FROM messages WHERE id=?1 AND category<>'' UNION ALL SELECT label FROM labels14 WHERE mid=?1")?;
    let v = q
        .query_map([id], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<String>>>()?;
    Ok(v)
}
pub fn assign(db: &Connection, id: i64, names: &[String]) -> Result<()> {
    ensure!(
        names.iter().all(|x| !x.trim().is_empty()
            && x.chars().count() <= 120
            && !x.chars().any(char::is_control)),
        "Ungültige Kategorie"
    );
    db.execute("DELETE FROM labels14 WHERE mid=?", [id])?;
    ensure!(
        db.execute(
            "UPDATE messages SET category=? WHERE id=?",
            params![names.first().map(String::as_str).unwrap_or(""), id]
        )? == 1,
        "Mail fehlt"
    );
    for label in names.iter().skip(1) {
        db.execute(
            "INSERT OR IGNORE INTO labels14 VALUES(?,?)",
            params![id, label],
        )?;
    }
    Ok(())
}
pub fn modify(db: &Connection, id: i64, add: &[String], remove: &[String]) -> Result<()> {
    let mut v = labels(db, id)?;
    v.retain(|x| !remove.contains(x));
    for k in add {
        if !v.contains(k) {
            v.push(k.clone());
        }
    }
    assign(db, id, &v)
}
pub fn local_priority(store: &Store, path: &str) -> Option<i32> {
    if path.is_empty() {
        return None;
    }
    let mut bytes = vec![];
    fs::File::open(store.local_file(path, "raw").ok()?)
        .ok()?
        .take(32768)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(views139::header_priority(&bytes))
}
fn expression(c: &Value, values: &mut Vec<Sql>, depth: usize) -> Option<String> {
    if depth > 5 {
        return None;
    }
    if let Some(children) = c["children"].as_array() {
        let exprs = children
            .iter()
            .take(32)
            .filter_map(|x| expression(x, values, depth + 1))
            .collect::<Vec<_>>();
        if exprs.is_empty() {
            return None;
        }
        return Some(format!(
            "({})",
            exprs.join(if s(c, "logic") == "or" {
                " OR "
            } else {
                " AND "
            })
        ));
    }
    let v = s(c, "value").trim();
    if v.is_empty() {
        return None;
    }
    let col = match s(c, "field") {
        "from" => "m.sender||' '||m.sender_name",
        "to" => "m.recipient||' '||m.cc||' '||m.bcc",
        "domain" => "m.sender_key",
        "body" => "m.body_text",
        "subject" => "m.subject",
        "category" => "m.category",
        _ => return None,
    };
    let test = if col == "m.category" {
        values.push(v.to_string().into());
        values.push(v.to_string().into());
        "(m.category=? OR EXISTS(SELECT 1 FROM labels14 WHERE mid=m.id AND label=?))".to_string()
    } else if col == "m.sender_key" {
        values.push(v.trim_start_matches('@').to_string().into());
        "substr(m.sender_key,instr(m.sender_key,'@')+1)=? COLLATE NOCASE".to_string()
    } else {
        values.push(search_fold(v.into()).into());
        format!("instr(sioni_search_fold({col}),?)>0")
    };
    Some(if on(&c["neg"]) {
        format!("NOT ({test})")
    } else {
        test
    })
}
pub fn filters(a: &Value, terms: &mut Vec<String>, args: &mut Vec<Sql>) {
    for (k, op) in [("include14", "IN"), ("exclude14", "NOT IN")] {
        if a[k].as_array().is_some_and(|x| !x.is_empty()) {
            terms.push(format!("m.folder_id {op} (SELECT value FROM json_each(?))"));
            args.push(a[k].to_string().into());
        }
    }
    match s(a, "answer14") {
        "yes" => terms.push(ANSWER.into()),
        "no" => terms.push(format!("NOT {ANSWER}")),
        _ => {}
    }
    let date = "date(m.date,'localtime')";
    match s(a,"when14"){
 "week"=>terms.push(format!("{date} BETWEEN date('now','localtime','weekday 0','-13 days') AND date('now','localtime','weekday 0','-7 days')")),
 "month"=>terms.push(format!("{date} BETWEEN date('now','localtime','start of month','-1 month') AND date('now','localtime','start of month','-1 day')")),
 "year"=>terms.push(format!("strftime('%Y',m.date,'localtime')=strftime('%Y','now','localtime')")),_=>{}}
    if let Some(x) = expression(&a["tree14"], args, 0) {
        terms.push(x)
    }
}
pub fn info(db: &Connection, row: &mut Value, a: &Value) -> Result<()> {
    let id = n(row, "id");
    if let Some(raw) = row["labels14"].as_str() {
        row["labels14"] = serde_json::from_str(raw)?;
    }
    if on(&a["meta14"]) {
        let mut st=db.prepare_cached(&format!("SELECT coalesce((SELECT stamp FROM received_times14 WHERE mid=m.id),''),(SELECT count(*) FROM attachments WHERE message_id=m.id AND is_attachment=1),{ANSWER} FROM messages m WHERE m.id=?"))?;
        let info: Value = st.query_row([id], |r| {
            Ok(json!([
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, bool>(2)?
            ]))
        })?;
        row["meta14"] = info;
    }
    Ok(())
}
pub fn before(db: &Connection, ids: &[i64]) -> Result<Value> {
    let mut out = vec![];
    for id in ids {
        let mut m=one(db,"SELECT m.id,m.folder_id,m.unread,m.marked135,m.favorite135,u.due,u.done FROM mail_marks135 m LEFT JOIN mail_followups u ON u.message_id=m.id WHERE m.id=?",[id])?;
        m["cats"] = json!(labels(db, *id)?);
        out.push(m);
    }
    Ok(Value::Array(out))
}
pub fn remember(db: &Connection, ids: &[i64], old: Value) -> Result<()> {
    let new = before(db, ids)?;
    if old == new {
        return Ok(());
    }
    db.execute(
        "INSERT INTO undo14(stamp,items) VALUES(datetime('now'),?)",
        [json!([ids, old, new]).to_string()],
    )?;
    db.execute("DELETE FROM undo14 WHERE id<=(SELECT max(id)-10 FROM undo14) OR stamp<datetime('now','-7 days')",[])?;
    Ok(())
}
fn undo(db: &Connection) -> Result<Value> {
    let t = db.unchecked_transaction()?;
    let (key,raw):(i64,String)=t.query_row("SELECT id,items FROM undo14 WHERE stamp>=datetime('now','-7 days') ORDER BY id DESC LIMIT 1",[],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.context("Keine Sammelaktion zum Rückgängigmachen.")?;
    let data: Value = serde_json::from_str(&raw)?;
    let ids: Vec<i64> = serde_json::from_value(data[0].clone())?;
    ensure!(
        before(&t, &ids)? == data[2],
        "Nachrichten wurden inzwischen geändert. Keine Änderung vorgenommen."
    );
    for (i, id) in ids.iter().enumerate() {
        let m = &data[1][i];
        let cur = &data[2][i];
        for (k, op) in [
            ("folder_id", "move"),
            ("unread", "read"),
            ("marked135", "star"),
        ] {
            if m[k] != cur[k] {
                let val = if op == "read" {
                    json!(!on(&m[k]))
                } else {
                    m[k].clone()
                };
                action(&t, *id, op, &val)?;
            }
        }
        if m["cats"] != cur["cats"] {
            assign(
                &t,
                *id,
                &serde_json::from_value::<Vec<String>>(m["cats"].clone())?,
            )?;
        }
        if m["due"] != cur["due"] || m["done"] != cur["done"] {
            t.execute("DELETE FROM mail_followups WHERE message_id=?", [id])?;
            if !m["due"].is_null() {
                t.execute(
                    "INSERT INTO mail_followups(message_id,due,done) VALUES(?,?,?)",
                    params![id, s(m, "due"), n(m, "done")],
                )?;
            }
        }
    }
    t.execute("DELETE FROM undo14 WHERE id=?", [key])?;
    t.commit()?;
    Ok(ids.len().into())
}
fn norm(text: &str) -> String {
    text.lines()
        .map(|l| l.trim_start_matches(|c: char| c == '>' || c.is_whitespace()))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
fn thread(db: &Connection, id: i64, clean: bool) -> Result<Vec<Value>> {
    let mut out = vec![];
    loop {
        let items = crate::conversations::members(db, id, out.len() as i64)?;
        let done = items.len() < 100;
        out.extend(items);
        if done {
            break;
        }
    }
    let mut ancestors = std::collections::HashMap::<String, i64>::new();
    let mut texts = vec![];
    for m in &mut out {
        let mid = n(m, "id");
        let meta=one(db,"SELECT m.message_id,m.body_state,m.has_attachments,m.marked135,m.favorite135,m.category,EXISTS(SELECT 1 FROM mail_followups WHERE message_id=m.id) AS flag,EXISTS(SELECT 1 FROM attachments WHERE message_id=m.id) AS files FROM mail_marks135 m WHERE m.id=?",[mid])?;
        let links = rows(
            db,
            "SELECT parent FROM reply_links WHERE message_id=? ORDER BY rowid DESC",
            [mid],
        )?;
        if let Some(parent) = links.iter().find_map(|r| ancestors.get(s(r, "parent"))) {
            m["parent14"] = json!(parent);
        }
        if !s(&meta, "message_id").is_empty() {
            ancestors.insert(s(&meta, "message_id").trim().to_owned(), mid);
        }
        if clean {
            let text = if s(&meta, "body_state") == "full" {
                db.query_row("SELECT body_text FROM messages WHERE id=?", [mid], |r| {
                    r.get::<_, String>(0)
                })?
            } else {
                String::new()
            };
            let eligible = !on(&m["unread"])
                && !["drafts", "sent", "trash", "junk"].contains(&s(m, "folder_kind"))
                && ![
                    "has_attachments",
                    "marked135",
                    "favorite135",
                    "files",
                    "flag",
                ]
                .iter()
                .any(|k| on(&meta[k]))
                && s(&meta, "category").is_empty()
                && text.trim().chars().count() >= 40;
            texts.push((norm(&text), eligible, links));
        }
    }
    if clean {
        for i in 0..out.len() {
            if !texts[i].1 || texts[i].0.is_empty() {
                continue;
            }
            let mid = n(&out[i], "id");
            if let Some(j) = ((i + 1)..out.len()).find(|j| {
                texts[*j]
                    .2
                    .iter()
                    .any(|r| ancestors.get(s(r, "parent")) == Some(&mid))
                    && texts[*j].0.contains(&texts[i].0)
            }) {
                out[i]["quoted14"] = out[j]["id"].clone();
            }
        }
    }
    Ok(out)
}
pub fn command(db: &Connection, a: &Value, ids: Vec<i64>) -> Result<Value> {
    match s(a, "op") {
        "undo" => undo(db),
        "labels" => Ok(json!(ids
            .iter()
            .map(|id| labels(db, *id))
            .collect::<Result<Vec<_>>>()?)),
        "tag" => {
            let tx = db.unchecked_transaction()?;
            let old = before(&tx, &ids)?;
            let add: Vec<String> = serde_json::from_value(a["add"].clone())?;
            let remove: Vec<String> = serde_json::from_value(a["remove"].clone())?;
            for id in &ids {
                modify(&tx, *id, &add, &remove)?;
            }
            remember(&tx, &ids, old)?;
            tx.commit()?;
            Ok(ids.len().into())
        }
        "thread" | "review" => Ok(thread(db, n(a, "id"), s(a, "op") == "review")?.into()),
        "clean" => {
            let tx = db.unchecked_transaction()?;
            let list = thread(&tx, n(a, "id"), true)?;
            let old = before(&tx, &ids)?;
            for id in &ids {
                ensure!(
                    list.iter().any(|m| n(m, "id") == *id
                        && n(m, "quoted14") > 0
                        && !ids.contains(&n(m, "quoted14"))),
                    "Vorschau nicht mehr aktuell."
                );
                action(&tx, *id, "trash", &Value::Null)?;
            }
            remember(&tx, &ids, old)?;
            tx.commit()?;
            Ok(ids.len().into())
        }
        "log" => Ok(rows(
            db,
            "SELECT * FROM rule_runs14 ORDER BY id DESC LIMIT 200",
            [],
        )?
        .into()),
        "test" => crate::rules::test14(db, n(a, "id")),
        _ => bail!("Ungültige Aktion"),
    }
}

// Query disjoint date ranges against the local date index. Calendar boundaries
// can overlap (e.g. the first Monday of a month), so retain the tightest upper
// bound, exactly like the CASE expression in the fallback for conversations.
pub fn periods(
    db: &Connection,
    filtered: &str,
    args: Vec<Sql>,
    bounds: &[i64],
    limits: &[i64],
    page: Option<&Value>,
) -> Result<Vec<Value>> {
    let mut result = vec![];
    let mut hi = None;
    for bucket in 1..=10 {
        let key = MAIL_PERIODS[bucket];
        let lo = bounds.get(bucket - 1).copied();
        let end = hi;
        if let Some(low) = lo {
            if hi.is_some_and(|h| low >= h) {
                continue;
            }
            hi = Some(low);
        }
        if page.is_some_and(|p| s(p, "key") != key) {
            continue;
        }
        let mut terms = vec![];
        if bucket == 10 {
            terms.push("date_epoch IS NULL".to_string())
        } else {
            if let Some(k) = lo {
                terms.push(format!("date_epoch>={k}"))
            }
            if let Some(k) = end {
                terms.push(format!("date_epoch<{k}"))
            }
        }
        let source = format!("FROM ({filtered}) WHERE {}", terms.join(" AND "));
        let total: i64 = db.query_row(
            &format!("SELECT count(*) {source}"),
            params_from_iter(args.clone()),
            |r| r.get(0),
        )?;
        if total == 0 {
            continue;
        }
        let (offset, take) = if let Some(p) = page {
            (n(p, "offset") - 1, PERIOD_PAGE + 1)
        } else {
            (0, limits[bucket])
        };
        if offset >= total {
            continue;
        }
        let items = if take > 0 {
            rows(db,&format!("WITH page AS MATERIALIZED (SELECT id {source} ORDER BY date_epoch DESC,id DESC LIMIT {take} OFFSET {offset}) SELECT {MAIL_LIST_COLUMNS} FROM page CROSS JOIN {MAIL_LIST_TABLES} WHERE m.id=page.id ORDER BY date_epoch DESC,m.id DESC"),params_from_iter(args.clone()))?
        } else {
            vec![]
        };
        result.push(json!({"key":key,"total":total,"rows":items}));
    }
    Ok(result)
}
