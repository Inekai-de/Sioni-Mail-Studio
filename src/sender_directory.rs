use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

const PAGE_SIZE: i64 = 10;
const ALLOWED: &str = "
    SELECT owner,kind,source,'full' AS scope FROM mail_trusted_sources
    UNION ALL SELECT -1,kind,source,'always' FROM global_sender_rules WHERE blocked=0
    UNION ALL SELECT owner,'address',address,'filter' FROM spam_senders WHERE blocked=0
    UNION ALL SELECT NULL,'address',j.value,'images'
        FROM settings p, json_each(p.value) j
        WHERE p.key='mail_image_senders' AND j.type='text'";
const BLOCKED: &str = "SELECT -1 AS owner,kind,source,'blocked' AS scope FROM global_sender_rules WHERE blocked=1";

pub fn page(db: &mut Connection, args: &Value) -> Result<Value> {
    let records = match args["list"].as_str().unwrap_or("safe") {
        "safe" => ALLOWED,
        "blocked" => BLOCKED,
        _ => anyhow::bail!("Ungültige Absenderliste."),
    };
    let owner = args["owner"].as_i64();
    ensure!(
        args["owner"].is_null() || owner.is_some(),
        "Ungültiges Postfach."
    );
    let search = args["search"].as_str().unwrap_or("").trim().to_lowercase();
    let search = search.strip_prefix("*@").unwrap_or(&search);
    let from = format!(" FROM ({records}) r LEFT JOIN accounts a ON a.id=r.owner
        WHERE (?1 IS NULL OR r.owner IS NULL OR r.owner=-1 OR r.owner=?1)
        AND (?2='' OR instr(lower(CASE WHEN r.kind='domain' THEN '@'||r.source ELSE r.source END),?2)>0
            OR instr(lower(coalesce(a.email,'')),?2)>0)");
    let tx = db.transaction()?;
    let total: i64 = tx
        .prepare_cached(&format!("SELECT count(*){from}"))?
        .query_row(params![owner, search], |row| row.get(0))?;
    let pages = ((total + PAGE_SIZE - 1) / PAGE_SIZE).max(1);
    let page = args["page"].as_i64().unwrap_or(1).clamp(1, pages);
    let sql = format!(
        "SELECT r.owner,a.email,r.kind,r.source,r.scope {from}
        ORDER BY r.source COLLATE NOCASE, r.source, r.owner, r.kind, r.scope LIMIT ?3 OFFSET ?4"
    );
    let entries = tx.prepare_cached(&sql)?
        .query_map(params![owner,search,PAGE_SIZE,(page-1)*PAGE_SIZE],|row| {
            Ok(json!({"owner":row.get::<_,Option<i64>>(0)?, "mailbox":row.get::<_,Option<String>>(1)?,
                "kind":row.get::<_,String>(2)?, "source":row.get::<_,String>(3)?, "scope":row.get::<_,String>(4)?}))
        })?.collect::<rusqlite::Result<Vec<_>>>()?;
    tx.commit()?;
    Ok(json!({"entries":entries,"total":total,"page":page,"pages":pages}))
}
