use super::*;
use std::sync::Mutex;

// Only requests from the main list enter this lane. Never interrupt a write,
// a reader request, an export, or an auxiliary window.
static LIST: Mutex<(i64, Option<rusqlite::InterruptHandle>)> = Mutex::new((0, None));
#[cfg(windows)]
pub fn next() -> i64 {
    let mut slot = LIST.lock().unwrap();
    slot.0 += 1;
    if let Some(h) = slot.1.take() {
        h.interrupt();
    }
    slot.0
}
pub fn query(db: &Connection, a: &Value, periods: bool) -> Result<Vec<Value>> {
    let ticket = n(a, "lane139");
    if ticket > 0 {
        let mut slot = LIST.lock().unwrap();
        if slot.0 != ticket {
            return Ok(vec![]);
        }
        slot.1 = Some(db.get_interrupt_handle());
    }
    let result = if periods {
        list_periods(db, a)
    } else {
        list(db, a)
    };
    if ticket > 0 {
        let mut slot = LIST.lock().unwrap();
        if slot.0 != ticket {
            return Ok(vec![]);
        }
        slot.1 = None;
    }
    result
}

pub fn conditions(a: &Value, terms: &mut Vec<String>, args: &mut Vec<Sql>) {
    let mut positives = vec![];
    let mut negatives = vec![];
    let mut excluded = vec![];
    for c in a["clauses139"].as_array().into_iter().flatten().take(32) {
        let value = s(c, "value").trim();
        if value.is_empty() {
            continue;
        }
        let field = s(c, "field");
        let expr = match field {
            "domain" => {
                "substr(m.sender_key,instr(m.sender_key,'@')+1)=? COLLATE NOCASE".to_string()
            }
            _ => {
                let col = match field {
                    "from" => "m.sender||' '||m.sender_name",
                    "to" => "m.recipient||' '||m.cc||' '||m.bcc",
                    "subject" => "m.subject",
                    "body" => "m.body_text",
                    "category" => "m.category",
                    _ => continue,
                };
                if value.is_ascii() {
                    format!("instr(lower({col}),?)>0")
                } else {
                    format!("instr(sioni_search_fold({col}),?)>0")
                }
            }
        };
        let v = Sql::Text(search_fold(
            if field == "domain" {
                value.trim_start_matches('@')
            } else {
                value
            }
            .to_owned(),
        ));
        if on(&c["exclude"]) {
            excluded.push(format!("NOT ({expr})"));
            negatives.push(v);
        } else {
            positives.push(expr);
            args.push(v);
        }
    }
    if !positives.is_empty() {
        terms.push(format!(
            "({})",
            positives.join(if s(a, "logic139") == "or" {
                " OR "
            } else {
                " AND "
            })
        ));
    }
    terms.extend(excluded);
    args.extend(negatives);
    match s(a, "preset139") {
        "old" => terms.push("m.unread=1 AND unixepoch(m.date)<unixepoch('now','-7 days')".into()),
        "high"=>terms.push("coalesce((SELECT header_priority139(substr(content,1,32768)) FROM original_message_headers WHERE message_id=m.id),raw_priority14(m.raw_path))=1".into()),
        "empty" => terms.push("m.category=''".into()),
        "day" => terms
            .push("unixepoch(m.date) BETWEEN unixepoch('now','-24 hours') AND unixepoch()".into()),
        "late" => terms.push(
            "m.marked135=1 AND u.done=0 AND u.due<>'' AND u.due<date('now','localtime')".into(),
        ),
        _ => {}
    }
}
pub fn ordering(first: &str, a: &Value, threaded: bool) -> String {
    let second = s(a, "second139");
    let Some(other) = crate::mail_sort::ordering(second, threaded) else {
        return first.into();
    };
    fn core(order: &str) -> &str {
        let key = order.strip_prefix("pinned DESC,").unwrap_or(order);
        key.strip_suffix(",date_epoch DESC,id DESC")
            .or_else(|| key.strip_suffix(",id DESC"))
            .or_else(|| key.strip_suffix(",id"))
            .unwrap_or(key)
    }
    let mut keys = vec![core(first), core(other)];
    for key in ["third14", "fourth14"] {
        if let Some(extra) = crate::mail_sort::ordering(s(a, key), threaded) {
            keys.push(core(extra))
        }
    }
    format!("pinned DESC,{},date_epoch DESC,id DESC", keys.join(","))
}

pub fn counts(db: &Connection, a: &Value) -> Result<Value> {
    let (filtered, args, _, _) = list_source(a);
    let filtered = narrow(filtered, a, "");
    let (all, unread): (i64, i64) = db.query_row(
        &format!("SELECT count(*),coalesce(sum(unread),0) FROM ({filtered})"),
        params_from_iter(args),
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(json!([all, unread]))
}

// Derive display priority from local data only. Do not fetch a missing body.
pub fn priority(store: &Store, db: &Connection, row: &mut Value) {
    use std::io::Read;
    let Ok((cached,path))=db.query_row("SELECT substr(h.content,1,32768),m.raw_path FROM messages m LEFT JOIN original_message_headers h ON h.message_id=m.id WHERE m.id=?",[n(row,"id")],|r|Ok((r.get::<_,Option<Vec<u8>>>(0)?,r.get::<_,String>(1)?))) else{return};
    let bytes = if let Some(v) = cached {
        v
    } else {
        if path.is_empty() {
            return;
        }
        let Ok(file) = store
            .local_file(&path, "raw")
            .and_then(|p| Ok(fs::File::open(p)?))
        else {
            return;
        };
        let mut v = vec![];
        if file.take(32768).read_to_end(&mut v).is_err() {
            return;
        }
        v
    };
    row["priority139"] = json!(header_priority(&bytes));
}
pub fn header_priority(bytes: &[u8]) -> i32 {
    let mut value = 0;
    for line in String::from_utf8_lossy(bytes)
        .lines()
        .take_while(|l| !l.is_empty())
    {
        let Some((key, v)) = line.split_once(':') else {
            continue;
        };
        if !matches!(
            key.to_ascii_lowercase().as_str(),
            "importance" | "x-priority" | "priority" | "x-msmail-priority"
        ) {
            continue;
        }
        value = match v
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "1" | "2" | "high" | "urgent" => 1,
            "4" | "5" | "low" | "non-urgent" => -1,
            _ => 0,
        };
        if key.eq_ignore_ascii_case("importance") {
            break;
        }
    }
    value
}

// Limit both the number of group headings and each initial sample. Key strings
// are bound parameters and never interpolated into SQL or CSS selectors.
pub fn grouped(db: &Connection, a: &Value) -> Result<Vec<Value>> {
    fn bucket(key: &str) -> Result<&'static str> {
        Ok(match key{
        "read26"=>"CASE WHEN unread<>0 THEN '0' ELSE '1' END",
        "year"=>"coalesce(strftime('%Y',date_epoch,'unixepoch','localtime'),'–')",
        "date"=>"coalesce(date(date_epoch,'unixepoch','localtime'),'–')",
        "sender"=>"lower(CASE WHEN sender_key139='' THEN sender ELSE sender_key139 END)",
        "account"=>"CAST(coalesce(account_id,0) AS TEXT)",
        "category"=>"coalesce(category,'')",
        "size"=>"CASE WHEN size<102400 THEN '0' WHEN size<1048576 THEN '1' WHEN size<10485760 THEN '2' ELSE '3' END",
        _=>bail!("Ungültige Gruppe")
    })
    }
    let mut keys = vec![bucket(s(a, "group139"))?];
    for key in ["sub14", "last14"] {
        if !s(a, key).is_empty() {
            keys.push(bucket(s(a, key))?);
        }
    }
    let expr = if keys.len() == 1 {
        keys[0].to_owned()
    } else {
        format!("json_array({})", keys.join(","))
    };
    let (filtered, args, first, threaded) = list_source(a);
    let bare = !keys.iter().any(|v|v.contains("unread")) && filtered.ends_with(" WHERE 1=1 AND q.message_id IS NULL")
        && !threaded
        && !on(&a["archive_group"])
        && args.is_empty()
        && !db.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_mail)", [], |r| {
            r.get::<_, bool>(0)
        })?;
    let quick = bare
        && s(a, "second139").is_empty()
        && first == "pinned DESC,date_epoch IS NULL,date_epoch DESC,id DESC"
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM mail_attention WHERE pinned<>0)",
            [],
            |r| r.get::<_, bool>(0),
        )?;
    let raw_expr = expr
        .replace("sender_key139", "sender_key")
        .replace("date_epoch", "unixepoch(date)");
    let order = ordering(first, a, threaded);
    let filtered = narrow(filtered, a, &order);
    let archive = on(&a["archive_group"]);
    let mut fields =
        String::from("id,pinned,date_epoch,date,account_id,sender_key139,sender,category,size,unread");
    for name in [
        "wake",
        "send_due",
        "followup_due",
        "display_sender",
        "subject",
        "has_attachments",
        "starred",
        "favorite_name",
    ] {
        if order
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .any(|x| x == name)
        {
            fields.push(',');
            fields.push_str(name);
        }
    }
    if archive {
        fields.push_str(",archive_copies");
    }
    let ranked = representatives(threaded, &fields);
    let base=format!("WITH filtered AS NOT MATERIALIZED ({filtered}), entries AS (SELECT *,{expr} AS bucket FROM ({ranked}))");
    let page = a.get("periodPage");
    let take = n(a, "groupLimit139").clamp(40, 1000000);
    let mut result = vec![];
    let mut ranges = vec![];
    let mut query_args = args.clone();
    let mut sql = format!("{base} SELECT bucket,count(*) AS total FROM entries");
    if bare {
        sql = format!("SELECT {raw_expr} AS bucket,count(*) AS total FROM mail_sender_keys");
    }
    if let Some(p) = page {
        sql.push_str(" WHERE bucket=?");
        query_args.push(s(p, "label").to_string().into());
    }
    sql.push_str(" GROUP BY bucket ORDER BY bucket LIMIT ?");
    query_args.push((take + 1).into());
    let mut index = std::collections::HashMap::new();
    for g in rows(db, &sql, params_from_iter(query_args))? {
        if result.len() == take as usize {
            if let Some(row) = result.last_mut() {
                let v: &mut Value = row;
                v["more139"] = true.into();
            }
            break;
        }
        let label = s(&g, "bucket");
        let key = format!(
            "v{}",
            label
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        );
        let closed = on(&a["allClosed139"])
            != a["fold139"]
                .as_array()
                .is_some_and(|l| l.iter().any(|x| x == &key));
        let (start, end) = if let Some(p) = page {
            let skip = n(p, "offset").clamp(1, 1_000_000_000);
            (skip, skip + PERIOD_PAGE)
        } else {
            (
                1,
                a["limits"][&key]
                    .as_i64()
                    .unwrap_or(if take > 80 { 1 } else { 10 })
                    .clamp(1, 1_000_000),
            )
        };
        if !closed {
            ranges.push(json!([label, start, end]));
        }
        index.insert(label.to_owned(), result.len());
        result.push(json!({"key":key,"label139":label,"total":g["total"],"rows":[]}));
    }
    if ranges.is_empty() {
        return Ok(result);
    }
    // For ordinary date order stream the covering index until each requested
    // group is filled, then inflate only the collected IDs.
    if quick {
        let mut wanted = std::collections::HashMap::<String, (i64, i64, i64)>::new();
        for r in &ranges {
            let name = r[0].as_str().unwrap_or("");
            let total = n(&result[index[name]], "total");
            wanted.insert(
                name.into(),
                (
                    r[1].as_i64().unwrap_or(1),
                    r[2].as_i64().unwrap_or(10).min(total),
                    0,
                ),
            );
        }
        let mut page_ids = vec![];
        let mut stmt=db.prepare(&format!("SELECT id,{raw_expr} FROM mail_sender_keys ORDER BY unixepoch(date) DESC,id DESC"))?;
        let mut cursor = stmt.query([])?;
        while let Some(row) = cursor.next()? {
            let key = row.get_ref(1)?.as_str()?;
            if let Some((lo, hi, num)) = wanted.get_mut(key) {
                *num += 1;
                if *num >= *lo && *num <= *hi {
                    page_ids.push(json!([index[key], row.get::<_, i64>(0)?]));
                }
                if *num >= *hi {
                    wanted.remove(key);
                    if wanted.is_empty() {
                        break;
                    }
                }
            }
        }
        for mut m in rows(db,&format!("SELECT json_extract(p.value,'$[0]') AS bucket14,{MAIL_LIST_COLUMNS} FROM json_each(?) p CROSS JOIN {MAIL_LIST_TABLES} WHERE m.id=json_extract(p.value,'$[1]') ORDER BY p.key"),[serde_json::to_string(&page_ids)?])?{
          let i=n(&m,"bucket14") as usize;m.as_object_mut().unwrap().remove("bucket14");result[i]["rows"].as_array_mut().unwrap().push(m);
        }
        return Ok(result);
    }
    let stats = if threaded {
        ",page.thread_count,page.thread_unread,page.thread_attachments"
    } else if archive {
        ",page.archive_copies"
    } else {
        ""
    };
    let carry = stats.replace("page.", "");
    let sql=format!("{base}, selected AS MATERIALIZED (SELECT json_extract(value,'$[0]') AS name,json_extract(value,'$[1]') AS lo,json_extract(value,'$[2]') AS hi FROM json_each(?)),
        numbered AS (SELECT id,bucket{carry},row_number() OVER (PARTITION BY bucket ORDER BY {order}) AS pos FROM entries WHERE bucket IN (SELECT name FROM selected)),
        page AS MATERIALIZED (SELECT numbered.* FROM numbered JOIN selected ON name=bucket WHERE pos BETWEEN lo AND hi)
        SELECT page.bucket,{MAIL_LIST_COLUMNS}{stats} FROM page CROSS JOIN {MAIL_LIST_TABLES} WHERE m.id=page.id ORDER BY page.bucket,page.pos");
    let mut args = args;
    args.push(serde_json::to_string(&ranges)?.into());
    for mut item in rows(db, &sql, params_from_iter(args))? {
        if let Some(&i) = index.get(s(&item, "bucket")) {
            item.as_object_mut().unwrap().remove("bucket");
            result[i]["rows"].as_array_mut().unwrap().push(item);
        }
    }
    Ok(result)
}

// Only rank message keys for ordinary lists. Rejoin display data after LIMIT.
// Keep the full source for favourites, conversation and archive semantics.
pub fn narrow(source: String, a: &Value, order: &str) -> String {
    let prefix = format!("SELECT {MAIL_LIST_COLUMNS} FROM {MAIL_LIST_TABLES} WHERE ");
    let Some(predicate) = source.strip_prefix(&prefix) else {
        return source;
    };
    if on(&a["threads"])
        || order.contains("favorite")
        || order.contains("starred")
        || ["favorite", "marked135", "fl.", "t.thread_id"]
            .iter()
            .any(|k| predicate.contains(k))
    {
        return source;
    }
    let follow = if predicate.contains("u.") || order.contains("followup_due") {
        "LEFT JOIN mail_followups u ON u.message_id=m.id"
    } else {
        ""
    };
    let due = if follow.is_empty() { "NULL" } else { "u.due" };
    format!("SELECT m.id,m.account_id,m.folder_id,m.subject,(SELECT title FROM titles28 WHERE mid=m.id) AS title28,m.sender,m.sender_name,(SELECT expires FROM expiration16 WHERE mid=m.id) AS expires16,m.sender_key AS sender_key139,
        m.date,unixepoch(m.date) AS date_epoch,m.size,m.unread,m.category,
        coalesce(nullif(trim(m.sender_name),''),m.sender) AS display_sender,m.has_attachments,
        {due} AS followup_due,coalesce(x.pinned,0) AS pinned,coalesce(x.wake,0) AS wake,q.due AS send_due
        FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id
        LEFT JOIN mail_attention x ON x.message_id=m.id LEFT JOIN scheduled_mail q ON q.message_id=m.id {follow} WHERE {predicate}")
}
