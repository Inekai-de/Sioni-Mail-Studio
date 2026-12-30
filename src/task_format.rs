use crate::{
    organizer, planning,
    store::{self, n, on, s},
    transfer::{self, esc, prop, unfolded},
};
use anyhow::{ensure, Context, Result};
use chrono::{Local, NaiveDateTime, TimeZone, Utc};
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub fn seed(db: &Connection) -> Result<()> {
    for row in store::rows(
        db,
        "SELECT id,source_key FROM tasks WHERE id NOT IN(SELECT task FROM task_ical)",
        [],
    )? {
        db.execute(
            "INSERT INTO task_ical(task,uid) VALUES(?,?)",
            params![
                n(&row, "id"),
                if s(&row, "source_key").is_empty() {
                    format!("{}@sioni", uuid::Uuid::new_v4())
                } else {
                    s(&row, "source_key").to_owned()
                }
            ],
        )?;
    }
    Ok(())
}
fn fields(raw: &str) -> BTreeMap<String, (String, String)> {
    let mut depth = 0;
    let mut out = BTreeMap::new();
    for line in unfolded(raw) {
        if line.starts_with("BEGIN:") {
            depth += 1;
            continue;
        }
        if line.starts_with("END:") {
            depth -= 1;
            continue;
        }
        if depth == 1 {
            if let Some((key, value)) = line.split_once(':') {
                out.entry(key.split(';').next().unwrap_or(key).to_uppercase())
                    .or_insert((key.to_owned(), value.to_owned()));
            }
        }
    }
    out
}
fn duration(value: &str) -> Option<i64> {
    let (sign, raw) = if let Some(s) = value.strip_prefix('-') {
        (-1, s)
    } else {
        (1, value.strip_prefix('+').unwrap_or(value))
    };
    let mut seconds = 0i64;
    let mut digits = String::new();
    for c in raw.strip_prefix('P')?.chars() {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if c == 'T' && digits.is_empty() {
            continue;
        }
        let factor = match c {
            'W' => 604800,
            'D' => 86400,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        seconds = seconds.checked_add(digits.parse::<i64>().ok()?.checked_mul(factor)?)?;
        digits.clear();
    }
    if !digits.is_empty() {
        return None;
    }
    seconds.checked_mul(sign)
}
fn timestamp(key: &str, value: &str) -> Option<i64> {
    if key.to_uppercase().contains("TZID=") {
        return None;
    }
    let value = if value.len() == 8 {
        format!("{value}T000000")
    } else {
        value.to_owned()
    };
    let d = NaiveDateTime::parse_from_str(value.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    if value.ends_with('Z') {
        Some(d.and_utc().timestamp())
    } else {
        Local
            .from_local_datetime(&d)
            .earliest()
            .map(|d| d.timestamp())
    }
}
fn alarm(raw: &str, props: &BTreeMap<String, (String, String)>) -> i64 {
    let mut block = Vec::new();
    for line in unfolded(raw) {
        if line == "BEGIN:VALARM" {
            block = vec![line];
            continue;
        }
        if !block.is_empty() {
            let end = line == "END:VALARM";
            block.push(line);
            if end {
                let f = fields(&block.join("\r\n"));
                if f.get("ACTION").is_some_and(|v| v.1 == "DISPLAY") {
                    if let Some((k, v)) = f.get("TRIGGER") {
                        let at = if k.to_uppercase().contains("VALUE=DATE-TIME") {
                            timestamp(k, v)
                        } else {
                            let base = if k.to_uppercase().contains("RELATED=END") {
                                "DUE"
                            } else {
                                "DTSTART"
                            };
                            props
                                .get(base)
                                .and_then(|(k, v)| timestamp(k, v))
                                .zip(duration(v))
                                .and_then(|(a, b)| a.checked_add(b))
                        };
                        if let Some(at) = at.filter(|v| (1..=253402214400).contains(v)) {
                            return at;
                        }
                    }
                }
                block.clear();
            }
        }
    }
    0
}
pub fn parse(raw: &str, zones: &[String]) -> Result<Value> {
    let f = fields(raw);
    let get = |k: &str| f.get(k).map(|v| v.1.as_str()).unwrap_or("");
    let uid = if get("UID").is_empty() {
        format!("{}@import", crate::mime::digest(raw.as_bytes()))
    } else {
        prop(get("UID"))
    };
    let rule = get("RRULE");
    let repeat = match rule {
        "" => "",
        "FREQ=DAILY" => "daily",
        "FREQ=WEEKLY" => "weekly",
        "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR" => "weekdays",
        "FREQ=MONTHLY" => "monthly",
        "FREQ=YEARLY" => "yearly",
        _ => "",
    };
    let due = transfer::idate(get("DUE"));
    let repeat = if due.is_empty() { "" } else { repeat };
    let priority = get("PRIORITY").parse::<i64>().unwrap_or(0);
    let steps: Value = if get("X-SIONI-STEPS").is_empty() {
        json!([])
    } else {
        serde_json::from_str(&prop(get("X-SIONI-STEPS")))
            .context("Ungültige Aufgaben-Unterpunkte.")?
    };
    ensure!(
        steps.as_array().is_some_and(|a| a.len() <= 100
            && a.iter().all(|p| s(p, "text").len() <= 1000
                && !s(p, "text").trim().is_empty()
                && p["done"].is_boolean())),
        "Ungültige Aufgaben-Unterpunkte."
    );
    let complex = (!rule.is_empty() && repeat.is_empty())
        || [
            "RECURRENCE-ID",
            "RDATE",
            "EXDATE",
            "DURATION",
            "ORGANIZER",
            "ATTENDEE",
        ]
        .iter()
        .any(|k| f.contains_key(*k))
        || get("STATUS") == "CANCELLED";
    let reason = if complex {
        "Diese Aufgabe enthält eine komplexe Serie, Zuweisung oder Zeitvorgabe. Sie bleibt zum Schutz der Originaldaten schreibgeschützt."
    } else {
        ""
    };
    Ok(
        json!({"title":if get("SUMMARY").is_empty(){"Aufgabe ohne Titel".into()}else{prop(get("SUMMARY"))},"due":due,"done":get("STATUS")=="COMPLETED"||get("PERCENT-COMPLETE")=="100",
        "priority":if (1..=4).contains(&priority){2}else if priority>=6{0}else{1},"notes":prop(get("DESCRIPTION")),"steps":steps,"repeat":repeat,
        "anchor":if get("X-SIONI-ANCHOR").is_empty(){due.get(..10).unwrap_or("").to_owned()}else{prop(get("X-SIONI-ANCHOR"))},
        "next_created":get("X-SIONI-NEXT-CREATED")=="TRUE","remind_at":alarm(raw,&f),"uid":uid,"ical_raw":raw,
        "task_metadata":json!({"timezones":zones,"recurrence_id":get("RECURRENCE-ID"),"recurrence":rule,"readonly":reason}).to_string()}),
    )
}
// Import/synchronization must never generate a second occurrence as a side effect.
pub fn install(db: &Connection, value: &Value) -> Result<i64> {
    let id = organizer::save(db, "tasks", value)?;
    db.execute("INSERT INTO task_details(task,notes,steps,repeat,anchor,remind_at,next_created) VALUES(?,?,?,?,?,?,?)
        ON CONFLICT(task) DO UPDATE SET notes=excluded.notes,steps=excluded.steps,repeat=excluded.repeat,anchor=excluded.anchor,remind_at=excluded.remind_at,next_created=excluded.next_created",
        params![id,s(value,"notes"),value["steps"].to_string(),s(value,"repeat"),s(value,"anchor"),n(value,"remind_at"),on(&value["next_created"])])?;
    db.execute("INSERT INTO task_ical(task,uid,raw,metadata) VALUES(?,?,?,?) ON CONFLICT(task) DO UPDATE SET uid=excluded.uid,raw=excluded.raw,metadata=excluded.metadata",
        params![id,s(value,"uid"),s(value,"ical_raw"),s(value,"task_metadata")])?;
    planning::schedule_task(db, id, on(&value["done"]), n(value, "remind_at"))?;
    Ok(id)
}
pub fn import(db: &Connection, raw: &str, zones: &[String]) -> Result<bool> {
    let value = parse(raw, zones)?;
    let meta: Value = serde_json::from_str(s(&value, "task_metadata"))?;
    let duplicate = store::rows(
        db,
        "SELECT i.metadata FROM task_ical i WHERE i.uid=?",
        [s(&value, "uid")],
    )?
    .iter()
    .any(|v| {
        let m: Value = serde_json::from_str(s(v, "metadata")).unwrap_or_default();
        s(&m, "recurrence_id") == s(&meta, "recurrence_id")
    });
    if duplicate {
        return Ok(false);
    }
    let tx = db.unchecked_transaction()?;
    let id = install(&tx, &value)?;
    tx.execute(
        "UPDATE tasks SET source_key=? WHERE id=?",
        params![s(&value, "uid"), id],
    )?;
    tx.commit()?;
    Ok(true)
}
fn strip_alarms(raw: &str) -> String {
    let mut alarm = false;
    unfolded(raw)
        .into_iter()
        .filter(|l| {
            if l == "BEGIN:VALARM" {
                alarm = true;
            }
            let keep = !alarm;
            if l == "END:VALARM" {
                alarm = false;
            }
            keep
        })
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n"
}
pub fn component(v: &Value) -> Result<String> {
    let uid = s(v, "uid");
    ensure!(!uid.is_empty(), "Aufgabenkennung fehlt.");
    let original = s(v, "ical_raw");
    let meta: Value = serde_json::from_str(s(v, "task_metadata")).unwrap_or_default();
    if !s(&meta, "readonly").is_empty() {
        return Ok(original.to_owned());
    }
    let base = if original.is_empty() {
        format!(
            "BEGIN:VTODO\r\nUID:{}\r\nDTSTAMP:{}\r\nEND:VTODO\r\n",
            esc(uid),
            Utc::now().format("%Y%m%dT%H%M%SZ")
        )
    } else {
        original.to_owned()
    };
    let f = fields(&base);
    let get = |k: &str| f.get(k).map(|v| v.1.as_str()).unwrap_or("");
    let prior = parse(&base, &[])?;
    let due = s(v, "due");
    let prior_due = s(&prior, "due");
    let mut fields = vec![
        ("SUMMARY", esc(s(v, "title"))),
        ("DESCRIPTION", esc(s(v, "notes"))),
        (
            "X-SIONI-STEPS",
            esc(&v["steps"]
                .as_array()
                .map(|a| json!(a))
                .unwrap_or(json!([]))
                .to_string()),
        ),
        ("X-SIONI-ANCHOR", esc(s(v, "anchor"))),
        (
            "X-SIONI-NEXT-CREATED",
            if on(&v["next_created"]) {
                "TRUE"
            } else {
                "FALSE"
            }
            .into(),
        ),
        (
            "LAST-MODIFIED",
            Utc::now().format("%Y%m%dT%H%M%SZ").to_string(),
        ),
    ];
    if original.is_empty() || n(v, "priority") != n(&prior, "priority") {
        fields.push((
            "PRIORITY",
            match n(v, "priority") {
                2 => "1",
                0 => "9",
                _ => "5",
            }
            .into(),
        ));
    }
    if original.is_empty() || on(&v["done"]) != on(&prior["done"]) {
        fields.push((
            "STATUS",
            if on(&v["done"]) {
                "COMPLETED"
            } else {
                "NEEDS-ACTION"
            }
            .into(),
        ));
        fields.push((
            "PERCENT-COMPLETE",
            if on(&v["done"]) { "100" } else { "0" }.into(),
        ));
        fields.push((
            "COMPLETED",
            if on(&v["done"]) {
                Utc::now().format("%Y%m%dT%H%M%SZ").to_string()
            } else {
                String::new()
            },
        ));
    }
    if due != prior_due && !(due.len() == 10 && prior_due.starts_with(due)) {
        let date = transfer::calendar_field(due);
        if !get("DTSTART").is_empty() {
            ensure!(date.is_empty() || date.contains('T')==get("DTSTART").contains('T'),"Diese Aufgabe hat eine Startzeit. Die Fälligkeit bitte im ursprünglichen Aufgabenprogramm ändern.");
            ensure!(
                date.is_empty() || date.as_str() > get("DTSTART"),
                "Die Fälligkeit muss nach dem Aufgabenbeginn liegen."
            );
        }
        fields.push(("DUE", date));
    }
    if s(v, "repeat") != s(&prior, "repeat") || original.is_empty() {
        let rule = match s(v, "repeat") {
            "daily" => "FREQ=DAILY",
            "weekdays" => "FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR",
            "fortnight" => "FREQ=WEEKLY;INTERVAL=2",
            "quarterly" => "FREQ=MONTHLY;INTERVAL=3",
            "weekly" => "FREQ=WEEKLY",
            "monthly" => "FREQ=MONTHLY",
            "yearly" => "FREQ=YEARLY",
            _ => "",
        };
        fields.push(("RRULE", rule.into()));
        if !rule.is_empty() && get("DTSTART").is_empty() {
            fields.push(("DTSTART", transfer::calendar_field(due)));
        }
    }
    let change_alarm = n(v, "remind_at") != n(&prior, "remind_at");
    let base = if change_alarm {
        strip_alarms(&base)
    } else {
        base
    };
    let mut raw = transfer::merge_component(&base, "VTODO", &fields);
    raw = unfolded(&raw)
        .into_iter()
        .map(|l| {
            if let Some((key, value)) = l.split_once(':') {
                if matches!(key, "DUE" | "DTSTART") && value.len() == 8 {
                    return format!("{key};VALUE=DATE:{value}");
                }
            }
            l
        })
        .collect::<Vec<_>>()
        .join("\r\n")
        + "\r\n";
    if change_alarm && n(v, "remind_at") > 0 {
        let stamp = chrono::DateTime::from_timestamp(n(v, "remind_at"), 0)
            .context("Ungültige Erinnerungszeit.")?;
        raw=raw.replace("END:VTODO",&format!("BEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER;VALUE=DATE-TIME:{}\r\nDESCRIPTION:{}\r\nEND:VALARM\r\nEND:VTODO",stamp.format("%Y%m%dT%H%M%SZ"),esc(s(v,"title"))));
    }
    Ok(fold(&raw))
}
pub fn fold(raw: &str) -> String {
    let mut out = String::new();
    for line in unfolded(raw) {
        let mut col = 0;
        for c in line.chars() {
            if col + c.len_utf8() > 75 {
                out.push_str("\r\n ");
                col = 1;
            }
            out.push(c);
            col += c.len_utf8();
        }
        out.push_str("\r\n");
    }
    out
}
pub fn calendar(v: &Value) -> Result<String> {
    let meta: Value = serde_json::from_str(s(v, "task_metadata")).unwrap_or_default();
    let zones = meta["timezones"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("");
    Ok(format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\nPRODID:-//Sioni//Mail Studio//DE\r\n{zones}{}END:VCALENDAR\r\n",component(v)?))
}
pub fn editable(db: &Connection, id: i64, input: &Value, uid: &str) -> Result<Value> {
    let mut value = if id > 0 {
        planning::task_rows(db, id)?
            .into_iter()
            .next()
            .context("Die Aufgabe existiert nicht mehr.")?
    } else {
        json!({"title":"","due":"","done":false,"priority":1,"notes":"","steps":[],"repeat":"","remind_at":0,"uid":uid})
    };
    ensure!(
        s(&value, "task_readonly").is_empty(),
        "{}",
        s(&value, "task_readonly")
    );
    for key in [
        "title",
        "due",
        "done",
        "priority",
        "notes",
        "steps",
        "repeat",
        "remind_at",
        "source_message",
    ] {
        if let Some(v) = input.get(key) {
            value[key] = v.clone();
        }
    }
    ensure!(s(&value,"repeat").is_empty(),"Wiederholende Aufgaben bitte lokal speichern. Der Abgleich von Aufgabenserien ist noch schreibgeschützt.");
    ensure!(
        !s(&value, "title").trim().is_empty()
            && s(&value, "title").len() <= 4096
            && s(&value, "notes").len() <= 65536,
        "Titel oder Notizen prüfen."
    );
    let due = s(&value, "due");
    ensure!(
        due.is_empty()
            || chrono::NaiveDate::parse_from_str(due, "%Y-%m-%d")
                .is_ok_and(|d| d.to_string() == due),
        "Ungültiges Fälligkeitsdatum."
    );
    ensure!(
        (0..=2).contains(&n(&value, "priority"))
            && (0..=253402214400i64).contains(&n(&value, "remind_at")),
        "Priorität oder Erinnerung prüfen."
    );
    ensure!(
        value["steps"].as_array().is_some_and(|a| a.len() <= 100
            && a.iter().all(|p| s(p, "text").len() <= 1000
                && !s(p, "text").trim().is_empty()
                && p["done"].is_boolean())),
        "Unterpunkte prüfen."
    );
    Ok(value)
}
