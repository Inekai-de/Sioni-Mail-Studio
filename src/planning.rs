use crate::{
    organizer,
    store::{self, n, on, s, Store},
};
use anyhow::{ensure, Context, Result};
use chrono::{Datelike, Days, Local, Months, NaiveDate, TimeZone, Weekday};
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub fn tasks(db: &Connection) -> Result<Vec<Value>> {
    task_rows(db, 0)
}
pub(crate) fn task_rows(db: &Connection, id: i64) -> Result<Vec<Value>> {
    let mut list=store::rows(db,"SELECT t.*,coalesce((SELECT lane FROM board28 WHERE task=t.id),0) AS lane28,coalesce((SELECT shift FROM board28 WHERE task=t.id),0) AS shift28,t.due AS due_original,coalesce((SELECT minutes FROM task_estimates WHERE task=t.id),0) AS estimate,coalesce(d.notes,'') AS notes,coalesce(d.steps,'[]') AS steps,
        coalesce(d.repeat,'') AS repeat,coalesce(d.anchor,'') AS anchor,coalesce(d.remind_at,0) AS remind_at,
        coalesce(d.next_created,0) AS next_created,d.next_task,d.source_message,m.subject AS source_subject,
        m.sender AS source_sender,i.uid,i.raw AS ical_raw,i.metadata AS task_metadata,o.etag AS dav_etag,o.source AS dav_source,ds.name AS dav_name,
        (SELECT count(*) FROM dav_links p WHERE p.object=o.id) AS dav_parts
        FROM tasks t LEFT JOIN task_details d ON d.task=t.id
        LEFT JOIN task_ical i ON i.task=t.id
        LEFT JOIN dav_links l ON l.kind='tasks' AND l.item=t.id LEFT JOIN dav_objects o ON o.id=l.object LEFT JOIN dav_sources ds ON ds.id=o.source
        LEFT JOIN messages m ON m.id=d.source_message WHERE (?1=0 OR t.id=?1) ORDER BY t.done,t.due='',t.due,t.priority DESC,t.id",[id])?;
    for v in &mut list {
        // Imported VTODO deadlines may include a time. The task editor uses dates;
        // keep the complete original deadline when only other fields change.
        let due = s(v, "due");
        if due.as_bytes().get(10) == Some(&b'T') {
            if let Some(prefix) = due.get(..10).filter(|p| date(p).is_ok()) {
                v["due"] = prefix.to_owned().into();
            }
        }
        v["steps"] = serde_json::from_str(s(v, "steps"))?;
        let meta: Value = serde_json::from_str(s(v, "task_metadata")).unwrap_or_default();
        v["task_readonly"]=if !s(&meta,"readonly").is_empty(){s(&meta,"readonly")}else if n(v,"dav_source")>0 && (!s(&meta,"recurrence").is_empty()||n(v,"dav_parts")>1){"Diese Aufgabenserie wird vollständig angezeigt. Änderungen an der Serie bitte im ursprünglichen Aufgabenprogramm vornehmen."}else{""}.into();
    }
    Ok(list)
}
fn date(s: &str) -> Result<NaiveDate> {
    let d = NaiveDate::parse_from_str(s, "%Y-%m-%d")
        .context("Bitte ein gültiges Fälligkeitsdatum angeben.")?;
    ensure!(
        (1..=9999).contains(&d.year()) && d.to_string() == s,
        "Ungültiges Fälligkeitsdatum."
    );
    Ok(d)
}
fn interval27(value:&str)->Option<(&str,i32,bool)>{
    let mut parts=value.split(':');
    let unit=parts.next()?;
    let count=parts.next()?.parse::<i32>().ok()?;
    let done=match parts.next()?{"done"=>true,"due"=>false,_=>return None};
    (matches!(unit,"weeks"|"months") && (1..=99).contains(&count) && parts.next().is_none()).then_some((unit,count,done))
}

pub(crate) fn next_date(
    current: NaiveDate,
    anchor: NaiveDate,
    repeat: &str,
    today: NaiveDate,
) -> Result<NaiveDate> {
    let after = current.max(today);
    let add = |d: NaiveDate, n| {
        d.checked_add_days(Days::new(n))
            .context("Der nächste Termin liegt außerhalb des Datumsbereichs.")
    };
    if let Some((unit,count,done))=interval27(repeat){
        let base=if done{today}else{anchor};
        let cutoff=if done{today}else{after};
        if unit=="weeks"{
            let step=i64::from(count)*7;
            return add(base,(((cutoff-base).num_days().max(0)/step+1)*step) as u64)
        }
        let delta=(cutoff.year()-base.year())*12+cutoff.month() as i32-base.month() as i32;
        let mut offset=(delta/count).max(1)*count;
        loop {
            let next=base.checked_add_months(Months::new(offset as u32)).context("Datum außerhalb des gültigen Bereichs.")?;
            if next>cutoff{return Ok(next)}
            offset+=count;
        }
    }
    match repeat {
        "daily" => add(after, 1),
        "weekdays" => {
            let mut d = add(after, 1)?;
            while matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                d = add(d, 1)?;
            }
            Ok(d)
        }
        "fortnight" => add(current, (((after-current).num_days()/14+1)*14) as u64),
        "weekly" => add(current, (((after - current).num_days() / 7 + 1) * 7) as u64),
        "monthly" | "yearly" | "quarterly" => {
            let step = if repeat == "yearly" { 12 } else if repeat=="quarterly"{3} else { 1 };
            let elapsed = ((after.year() - anchor.year()) * 12 + after.month() as i32
                - anchor.month() as i32)
                .max(0) as u32;
            let mut months = (elapsed / step) * step;
            loop {
                let d = anchor
                    .checked_add_months(Months::new(months))
                    .context("Wiederholung liegt außerhalb des Datumsbereichs.")?;
                if d > after && d.year() <= 9999 {
                    return Ok(d);
                }
                ensure!(
                    d.year() < 9999,
                    "Wiederholung liegt außerhalb des Datumsbereichs."
                );
                months += step;
            }
        }
        _ => anyhow::bail!("Unbekannte Aufgabenwiederholung."),
    }
}
fn schedule(db: &Connection, kind: &str, item: i64, slot: &str, due: i64) -> Result<()> {
    db.execute(
        "INSERT INTO reminder_entries(kind,item,slot,due) VALUES(?,?,?,?)
        ON CONFLICT(kind,item,slot) DO UPDATE SET due=excluded.due,active=1,
        wake=CASE WHEN due=excluded.due THEN wake ELSE 0 END,
        dismissed=CASE WHEN due=excluded.due THEN dismissed ELSE 0 END,
        popup_shown=CASE WHEN due=excluded.due THEN popup_shown ELSE 0 END,
        alerted=CASE WHEN due=excluded.due THEN alerted ELSE 0 END",
        params![kind, item, slot, due],
    )?;
    Ok(())
}
pub(crate) fn schedule_task(db: &Connection, id: i64, done: bool, reminder: i64) -> Result<()> {
    if done || reminder == 0 {
        db.execute(
            "DELETE FROM reminder_entries WHERE kind='tasks' AND item=?",
            [id],
        )?;
    } else {
        schedule(db, "tasks", id, "task", reminder)?;
    }
    Ok(())
}
pub fn save_task(db: &Connection, v: &Value) -> Result<i64> {
    let tx = db.unchecked_transaction()?;
    let task=save_task29(&tx,v)?;
    tx.commit()?;
    Ok(task)
}
pub(crate) fn save_task29(tx:&Connection,v:&Value)->Result<i64>{
    let id = n(v, "id");
    let old = if id > 0 {
        task_rows(&tx, id)?
            .into_iter()
            .next()
            .context("Die Aufgabe existiert nicht mehr.")?
    } else {
        json!({})
    };
    ensure!(
        s(&old, "task_readonly").is_empty(),
        "{}",
        s(&old, "task_readonly")
    );
    let mut item = old.clone();
    for (key, value) in v.as_object().context("Aufgabendaten fehlen.")? {
        item[key] = value.clone();
    }
    ensure!(
        !s(&item, "title").trim().is_empty() && s(&item, "title").len() <= 4096,
        "Bitte einen Aufgabentitel angeben."
    );
    let due_string = s(&item, "due").to_owned();
    let due = due_string.as_str();
    if !due.is_empty() {
        date(due)?;
    }
    let repeat_string = s(&item, "repeat").to_owned();
    let repeat = repeat_string.as_str();
    ensure!(
        matches!(
            repeat,
            "" | "daily" | "weekdays" | "weekly" | "monthly" | "yearly" | "quarterly" | "fortnight"
        ) || interval27(repeat).is_some(),
        "Unbekannte Aufgabenwiederholung."
    );
    ensure!(
        repeat.is_empty() || !due.is_empty(),
        "Für eine Wiederholung ein Fälligkeitsdatum angeben."
    );
    ensure!(
        s(&item, "notes").len() <= 64 * 1024,
        "Die Notizen sind zu lang."
    );
    ensure!(
        (0..=2).contains(&n(&item, "priority")),
        "Ungültige Priorität."
    );
    ensure!(
        item["steps"].is_null() || item["steps"].is_array(),
        "Ungültige Unterpunkte."
    );
    let steps = item["steps"].as_array().cloned().unwrap_or_default();
    ensure!(
        steps.len() <= 100
            && steps.iter().all(|p| !s(p, "text").trim().is_empty()
                && s(p, "text").len() <= 1000
                && p["done"].is_boolean()),
        "Bis zu 100 Unterpunkte mit Text sind möglich."
    );
    item["steps"] = json!(steps);
    let reminder = n(&item, "remind_at");
    ensure!(
        (0..=253402214400i64).contains(&reminder),
        "Ungültige Erinnerungszeit."
    );
    let link = item["source_message"].as_i64().filter(|x| *x > 0);
    if let Some(mid) = link {
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)",
                [mid],
                |r| r.get::<_, bool>(0)
            )?,
            "Die verknüpfte Mail wurde inzwischen gelöscht."
        );
    }
    // Keep the original month/day when a recurring task is shortened by February.
    let anchor =
        if s(&old, "due") != due || s(&old, "repeat") != repeat || s(&old, "anchor").is_empty() {
            due
        } else {
            s(&old, "anchor")
        };
    let mut stored = item.clone();
    if due == s(&old, "due") && !s(&old, "due_original").is_empty() {
        stored["due"] = old["due_original"].clone();
    }
    let task = organizer::save(&tx, "tasks", &stored)?;
    if s(&old,"due")!=due||s(&old,"repeat")!=repeat{tx.execute("UPDATE board28 SET nominal='' WHERE task=?",[task])?;}
    if let Some(value) = v.get("estimate") {
        crate::task_blocks::estimate(&tx, task, value)?;
    }
    tx.execute("INSERT INTO task_details(task,notes,steps,repeat,anchor,source_message,remind_at)
        VALUES(?,?,?,?,?,?,?) ON CONFLICT(task) DO UPDATE SET notes=excluded.notes,steps=excluded.steps,
        repeat=excluded.repeat,anchor=excluded.anchor,source_message=excluded.source_message,remind_at=excluded.remind_at",
        params![task,s(&item,"notes"),item["steps"].to_string(),repeat,anchor,link,reminder])?;
    if on(&item["done"]) || reminder == 0 {
        tx.execute(
            "DELETE FROM reminder_entries WHERE kind='tasks' AND item=?",
            [task],
        )?;
    } else {
        schedule(&tx, "tasks", task, "task", reminder)?;
    }
    if on(&item["done"]) && !on(&old["done"]) && !on(&old["next_created"]) && !repeat.is_empty() {
        let dir=if old["dav_source"].is_null(){n(&old,"shift28")}else{0};
        let (nominal,future)=if dir!=0{crate::comfort28::upcoming(&tx,task,date(due)?,date(anchor)?,repeat,dir,1)?[0]}else{let d=next_date(date(due)?,date(anchor)?,repeat,Local::now().date_naive())?;(d,d)};
        let mut follow = item.clone();
        follow["id"] = 0.into();
        follow["done"] = false.into();
        follow["due"] = future.to_string().into();
        for step in follow["steps"].as_array_mut().unwrap() {
            step["done"] = false.into();
        }
        let next = organizer::save(&tx, "tasks", &follow)?;
        if dir!=0{tx.execute("INSERT INTO board28(task,shift,nominal) VALUES(?,?,?)",params![next,dir,nominal.to_string()])?;}
        let next_reminder = if reminder > 0 {
            let old_time = chrono::DateTime::from_timestamp(reminder, 0)
                .context("Ungültige Erinnerungszeit.")?
                .with_timezone(&Local)
                .naive_local();
            let shifted = old_time + chrono::Duration::days((future - date(due)?).num_days());
            Local
                .from_local_datetime(&shifted)
                .earliest()
                .or_else(|| {
                    Local
                        .from_local_datetime(&(shifted + chrono::Duration::hours(1)))
                        .earliest()
                })
                .context("Ungültige Erinnerungszeit.")?
                .timestamp()
        } else {
            0
        };
        tx.execute("INSERT INTO task_details(task,notes,steps,repeat,anchor,source_message,remind_at) VALUES(?,?,?,?,?,?,?)",
            params![next,s(&item,"notes"),follow["steps"].to_string(),repeat,anchor,link,next_reminder])?;
        if n(&item,"estimate")>0 { crate::task_blocks::estimate(&tx,next,&item["estimate"])?; }
        if next_reminder > 0 {
            schedule(&tx, "tasks", next, "task", next_reminder)?;
        }
        tx.execute(
            "UPDATE task_details SET next_created=1,next_task=? WHERE task=?",
            params![next, task],
        )?;
    }
    crate::task_format::seed(tx)?;
    Ok(task)
}
pub fn event_minutes(v: &Value) -> Result<Option<i64>> {
    if v.get("reminder_minutes").is_none() || v["reminder_minutes"].is_null() {
        return Ok(None);
    }
    let value = v["reminder_minutes"]
        .as_i64()
        .context("Ungültiger Erinnerungsvorlauf.")?;
    ensure!(
        (-1..=10080).contains(&value),
        "Erinnerungen sind bis zu sieben Tage vor dem Termin möglich."
    );
    Ok(Some(value))
}
pub fn save_event_reminder(db: &Connection, id: i64, minutes: Option<i64>) -> Result<()> {
    if let Some(minutes) = minutes {
        db.execute("INSERT INTO event_reminder_preferences(event,minutes) VALUES(?,?) ON CONFLICT(event) DO UPDATE SET minutes=excluded.minutes",params![id,minutes])?;
    } else {
        db.execute("DELETE FROM event_reminder_preferences WHERE event=?", [id])?;
    }
    Ok(())
}
pub fn sync_reminders(db: &Connection, v: &Value) -> Result<bool> {
    let tx = db.unchecked_transaction()?;
    let revision = tx.query_row(
        "SELECT version FROM calendar_revision WHERE id=1",
        [],
        |r| r.get::<_, i64>(0),
    )?;
    if n(v, "revision") != revision {
        return Ok(false);
    }
    let jobs = v["items"].as_array().context("Erinnerungsplan fehlt.")?;
    ensure!(
        jobs.len() <= 6000,
        "Zu viele Erinnerungen für diesen Zeitraum."
    );
    tx.execute(
        "UPDATE reminder_entries SET active=0 WHERE kind='events'",
        [],
    )?;
    for row in jobs {
        let id = n(row, "id");
        let due = n(row, "due");
        let slot = s(row, "slot");
        ensure!(
            !slot.is_empty() && slot.len() <= 100 && due > 0 && due <= 253402214400,
            "Ungültige Terminerinnerung."
        );
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM events WHERE id=?)",
                [id],
                |r| r.get::<_, bool>(0)
            )?,
            "Ein Termin wurde inzwischen entfernt."
        );
        let occurrence = n(row, "occurrence");
        ensure!(
            (0..=253402214400).contains(&occurrence),
            "Ungültiges Termindatum."
        );
        schedule(&tx, "events", id, slot, due)?;
        tx.execute(
            "UPDATE reminder_entries SET occurrence=? WHERE kind='events' AND item=? AND slot=?",
            params![occurrence, id, slot],
        )?;
    }
    tx.execute(
        "DELETE FROM reminder_entries WHERE kind='events' AND active=0",
        [],
    )?;
    tx.execute(
        "UPDATE reminder_schedule SET version=?,refreshed=? WHERE id=1",
        params![revision, chrono::Utc::now().timestamp()],
    )?;
    tx.commit()?;
    Ok(true)
}
fn birthdays(db:&Connection,now:i64)->Result<Vec<Value>>{
    let today=Local.timestamp_opt(now,0).single().context("Ungültiges Erinnerungsdatum.")?.date_naive();
    let day=today.to_string();let md=today.format("%m-%d").to_string();
    let leap=md=="02-28" && NaiveDate::from_ymd_opt(today.year(),2,29).is_none();
    db.execute("DELETE FROM birthday_alerts WHERE day<? AND wake<? AND (dismissed=1 OR wake=0 OR day<?)",params![day,now,(today-Days::new(2)).to_string()])?;
    if !on(&store::setting(db,"birthday_reminders",json!(true))?){return Ok(vec![]);}
    db.execute("INSERT OR IGNORE INTO birthday_alerts(contact,day)
        SELECT id,?1 FROM contacts WHERE birthday<>'' AND (substr(birthday,-5)=?2 OR (?3 AND substr(birthday,-5)='02-29'))
          AND (birthday LIKE '--%' OR birthday<=?1)",params![day,md,leap])?;
    store::rows(db,"SELECT 'contacts' AS kind,c.id AS item,a.day AS slot,a.day AS date,a.alerted,
        'Geburtstag von '||coalesce(nullif(c.name,''),c.email) AS title FROM birthday_alerts a JOIN contacts c ON c.id=a.contact
        WHERE a.dismissed=0 AND a.wake<=?1 AND (a.day=?2 OR a.wake>0) AND c.birthday<>'' AND
        (substr(c.birthday,-5)=substr(a.day,-5) OR (substr(c.birthday,-5)='02-29' AND substr(a.day,-5)='02-28' AND date(substr(a.day,1,4)||'-03-01','-1 day')=a.day))
        ORDER BY c.name COLLATE NOCASE,c.id",params![now,day])
}
pub fn reminders(db: &Connection, now: i64, claim: bool) -> Result<Value> {
    let tx = db.unchecked_transaction()?;
    let revision = tx.query_row(
        "SELECT version FROM calendar_revision WHERE id=1",
        [],
        |r| r.get::<_, i64>(0),
    )?;
    let plan = store::one(&tx, "SELECT * FROM reminder_schedule WHERE id=1", [])?;
    let mut due = store::rows(
        &tx,
        "SELECT q.*,coalesce(t.title,e.title) AS title,coalesce(t.due,e.start) AS date,e.location
        FROM reminder_entries q LEFT JOIN tasks t ON q.kind='tasks' AND t.id=q.item
        LEFT JOIN events e ON q.kind='events' AND e.id=q.item
        WHERE q.dismissed=0 AND max(q.due,q.wake)<=?1
        AND ((q.kind='tasks' AND t.done=0) OR(q.kind='events' AND e.id IS NOT NULL AND ?2=?3))
        ORDER BY max(q.due,q.wake),q.kind,q.item LIMIT 200",
        params![now, revision, n(&plan, "version")],
    )?;
    due.extend(store::rows(&tx,"SELECT 'reply' AS kind,a.message AS item,'reply' AS slot,m.subject AS title,
        u.due AS date,a.due,a.wake,a.alerted FROM reply_alert a JOIN messages m ON m.id=a.message
        JOIN mail_followups u ON u.message_id=m.id JOIN folders f ON f.id=m.folder_id
        WHERE a.dismissed=0 AND u.done=0 AND f.kind NOT IN ('junk','trash') AND f.trash_root IS NULL
        AND a.due<=?1 AND a.wake<=?1 ORDER BY a.due,m.id LIMIT 200",[now])?);
    due.extend(birthdays(&tx,now)?);
    let enabled = on(&store::setting(&tx, "reminders_enabled", json!(true))?);
    let fresh = if claim && enabled {
        due.iter().filter(|v| !on(&v["alerted"])).count()
    } else {
        0
    };
    if claim && enabled {
        for row in &due {
            if on(&row["alerted"]){continue;}
            if s(row,"kind")=="reply" {tx.execute("UPDATE reply_alert SET alerted=1 WHERE message=?",[n(row,"item")])?;continue;}
            if s(row,"kind")=="contacts" {tx.execute("UPDATE birthday_alerts SET alerted=1 WHERE contact=? AND day=?",params![n(row,"item"),s(row,"slot")])?;continue;}
            tx.execute(
                "UPDATE reminder_entries SET alerted=1 WHERE kind=? AND item=? AND slot=?",
                params![s(row, "kind"), n(row, "item"), s(row, "slot")],
            )?;
        }
    }
    let popup_due = claim && enabled && calendar_popup_pending(&tx, now)?;
    tx.commit()?;
    Ok(json!({"items":due,"fresh":fresh,"calendarPopupDue":popup_due,"birthdayNotice":due.iter().filter(|r|s(r,"kind")=="contacts" && !on(&r["alerted"])).map(|r|s(r,"title")).next(),"revision":revision,"scheduled":plan,"enabled":enabled}))
}
// A bell entry can already have been announced by an older release without ever opening a window.
const DUE_EVENTS: &str = " FROM reminder_entries q JOIN events e ON e.id=q.item
    WHERE q.kind='events' AND q.active=1 AND q.dismissed=0 AND max(q.due,q.wake)<=?1
    AND (SELECT version FROM reminder_schedule WHERE id=1)=(SELECT version FROM calendar_revision WHERE id=1)";

pub fn calendar_popup_pending(db: &Connection, now: i64) -> Result<bool> {
    if !on(&store::setting(db, "reminders_enabled", json!(true))?) { return Ok(false); }
    Ok(db.query_row(&format!("SELECT EXISTS(SELECT 1{DUE_EVENTS} AND q.popup_shown=0)"), [now], |r| r.get(0))?)
}

pub fn calendar_popup_items(db: &Connection, now: i64) -> Result<Value> {
    let tx=db.unchecked_transaction()?;
    if !on(&store::setting(&tx, "reminders_enabled", json!(true))?) { return Ok(json!([])); }
    let current:bool=tx.query_row("SELECT s.version=c.version FROM reminder_schedule s,calendar_revision c WHERE s.id=1 AND c.id=1",[],|r|r.get(0))?;
    if !current {return Ok(Value::Null);}
    let rows=store::rows(&tx, &format!("SELECT q.kind,q.item,q.slot,q.due,q.wake,q.occurrence,q.popup_shown,
        e.title,e.start AS date,e.location,e.all_day{DUE_EVENTS}
        ORDER BY max(q.due,q.wake) DESC,q.occurrence,q.item,q.slot"), [now])?;
    tx.commit()?;
    Ok(json!(rows))
}

pub fn acknowledge_popup(db: &Connection, args: &Value) -> Result<()> {
    let items=args["items"].as_array().context("Erinnerungsplan fehlt.")?;
    ensure!(items.len()<=6000, "Zu viele Erinnerungen für diesen Zeitraum.");
    let tx=db.unchecked_transaction()?;
    {
        // A delayed acknowledgement must not consume a snoozed or rescheduled occurrence.
        let mut seen=tx.prepare_cached("UPDATE reminder_entries SET popup_shown=1 WHERE kind='events'
            AND item=? AND slot=? AND due=? AND wake=? AND active=1 AND dismissed=0 AND popup_shown=0")?;
        for item in items { seen.execute(params![n(item,"item"),s(item,"slot"),n(item,"due"),n(item,"wake")])?; }
    }
    tx.commit()?;
    Ok(())
}

pub fn change_reminder(db: &Connection, v: &Value) -> Result<()> {
    let op = s(v, "op");
    let wake = if op == "snooze_at" {
        let when = v["wake_at"].as_i64().unwrap_or_default();
        ensure!(when > chrono::Utc::now().timestamp() && when <= 253402214400,
                "Bitte einen zukünftigen Zeitpunkt wählen.");
        when
    } else if op == "snooze" {
        let minutes = n(v, "minutes");
        ensure!(
            matches!(minutes, 5 | 10 | 15 | 30 | 60 | 180 | 1440),
            "Ungültige Schlummerzeit."
        );
        chrono::Utc::now().timestamp() + minutes * 60
    } else {
        ensure!(op == "dismiss", "Unbekannte Erinnerungsaktion.");
        0
    };
    if s(v,"kind")=="reply" {
        db.execute("UPDATE reply_alert SET wake=?,dismissed=?,alerted=0 WHERE message=?",params![wake,op=="dismiss",n(v,"item")])?;
        return Ok(());
    }
    if s(v,"kind")=="contacts"{
        db.execute("UPDATE birthday_alerts SET wake=?,dismissed=?,alerted=0 WHERE contact=? AND day=?",params![wake,op=="dismiss",n(v,"item"),s(v,"slot")])?;return Ok(());
    }
    db.execute("UPDATE reminder_entries SET wake=?1,dismissed=?2,alerted=0,popup_shown=0
        WHERE kind=?3 AND item=?4 AND slot=?5 AND (?6 IS NULL OR (due=?6 AND wake=?7))",
        params![wake,op=="dismiss",s(v,"kind"),n(v,"item"),s(v,"slot"),v["shownDue"].as_i64(),v["shownWake"].as_i64()])?;
    Ok(())
}

pub fn process_replies(store: &Store, db: &Connection) -> Result<usize> {
    let queued = crate::invite_policy::scan(store,db)?;
    if !on(&store::setting(db, "auto_meeting_replies", json!(false))?) {
        return Ok(queued);
    }
    let mut query=db.prepare_cached("SELECT m.id,m.account_id,m.sender FROM messages m JOIN folders f ON f.id=m.folder_id
        WHERE m.body_state='full' AND m.account_id IS NOT NULL AND f.trash_root IS NULL AND f.kind IN('inbox','custom')
        AND EXISTS(SELECT 1 FROM attachments a WHERE a.message_id=m.id AND (a.content_type='text/calendar' OR lower(a.filename) LIKE '%.ics'))
        AND NOT EXISTS(SELECT 1 FROM meeting_response_log l WHERE l.message=m.id) ORDER BY m.id DESC")?;
    let mut messages=Vec::new();
    let mut rows=query.query([])?;
    while let Some(row)=rows.next()? {
        if crate::rules::sender_status(db,row.get(1)?,&row.get::<_,String>(2)?)? != Some(true) {
            messages.push(row.get::<_,i64>(0)?);
            if messages.len()==20 {break;}
        }
    }
    drop(rows);
    let mut changed = queued;
    for id in messages {
        let files=store::rows(db,"SELECT id FROM attachments WHERE message_id=? AND (content_type='text/calendar' OR lower(filename) LIKE '%.ics')",[id])?;
        let mut result = String::new();
        for f in files {
            let aid = n(&f, "id");
            let parsed = crate::invitations::attachment(store, db, aid)
                .and_then(|s| crate::invitations::primary(&s));
            if !parsed.is_ok_and(|(_, method)| method == "REPLY") {
                continue;
            }
            match crate::meetings::apply(store, db, aid, "reply") {
                Ok(count) => {
                    changed += count;
                    result = "Teilnehmerstatus übernommen".into();
                }
                Err(e) => result = e.to_string(),
            }
        }
        db.execute(
            "INSERT OR IGNORE INTO meeting_response_log(message,result) VALUES(?,?)",
            params![id, result],
        )?;
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recurring_tasks_keep_month_day_steps_link_and_create_next_once() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Store::open(dir.path())?;
        let db = profile.db()?;
        let folder = store::folder(&db, None, "Posteingang", "inbox", None)?;
        let mail = crate::mime::store_raw(
            &profile,
            &db,
            b"From: user@example.test\r\nSubject: Rechnung\r\n\r\nPruefen",
            folder,
            None,
            None,
            None,
        )?;
        let id = save_task(
            &db,
            &json!({"title":"Monatsrechnung","due":"2032-01-31","priority":2,"repeat":"monthly","notes":"Bearbeitung","source_message":mail,"steps":[{"text":"Prüfen","done":true}],"remind_at":chrono::Utc::now().timestamp()-60}),
        )?;
        let old = tasks(&db)?.into_iter().find(|t| n(t, "id") == id).unwrap();
        assert_eq!(old["source_subject"], "Rechnung");
        assert_eq!(old["notes"], "Bearbeitung");
        assert_eq!(
            reminders(&db, chrono::Utc::now().timestamp(), true)?["fresh"],
            1
        );
        assert_eq!(
            reminders(&db, chrono::Utc::now().timestamp(), true)?["fresh"],
            0
        );
        save_task(&db, &json!({"id":id,"done":true}))?;
        save_task(&db, &json!({"id":id,"done":true}))?;
        let rows = tasks(&db)?;
        assert_eq!(rows.len(), 2);
        let next = rows.iter().find(|v| !on(&v["done"])).unwrap();
        assert_eq!(next["due"], "2032-02-29");
        assert_eq!(next["steps"][0]["done"], false);
        assert_eq!(next["source_message"], mail);
        let next = n(next, "id");
        save_task(&db, &json!({"id":next,"done":true}))?;
        assert_eq!(
            tasks(&db)?.iter().find(|v| !on(&v["done"])).unwrap()["due"],
            "2032-03-31"
        );
        save_task(&db, &json!({"id":id,"done":false}))?;
        save_task(&db, &json!({"id":id,"done":true}))?;
        assert_eq!(tasks(&db)?.len(), 3);
        db.execute("DELETE FROM messages WHERE id=?", [mail])?;
        assert!(tasks(&db)?.iter().all(|v| v["source_message"].is_null()));
        let reopened = Store::open(dir.path())?;
        assert_eq!(tasks(&reopened.db()?)?.len(), 3);
        assert_eq!(
            next_date(
                date("2032-02-28")?,
                date("2032-02-28")?,
                "weekdays",
                date("2032-02-28")?
            )?,
            date("2032-03-01")?
        );
        assert_eq!(
            next_date(
                date("2032-02-29")?,
                date("2032-02-29")?,
                "yearly",
                date("2032-02-29")?
            )?,
            date("2033-02-28")?
        );
        Ok(())
    }
    #[test]
    fn imported_todo_deadlines_remain_editable_without_losing_the_original_time() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Store::open(dir.path())?;
        let db = profile.db()?;
        crate::transfer::import_cards(&db, "BEGIN:VCALENDAR\r\nVERSION:2.0\r\nBEGIN:VTODO\r\nUID:todo@example.test\r\nSUMMARY:Frist\r\nDUE:20320131T173000Z\r\nEND:VTODO\r\nEND:VCALENDAR\r\n")?;
        let row = tasks(&db)?.remove(0);
        assert_eq!(row["due"], "2032-01-31");
        let id = n(&row, "id");
        save_task(&db, &json!({"id":id,"notes":"Notiz","due":"2032-01-31"}))?;
        save_task(&db, &json!({"id":id,"done":true}))?;
        let row = tasks(&db)?.remove(0);
        assert_eq!(row["done"], 1);
        assert_eq!(row["notes"], "Notiz");
        assert_eq!(row["due_original"], "2032-01-31T17:30:00Z");
        let target = dir.path().join("tasks.ics");
        crate::transfer::export(
            &profile,
            "ics",
            &[],
            &target,
            &std::sync::atomic::AtomicBool::new(false),
            &|_| {},
        )?;
        assert!(std::fs::read_to_string(target)?.contains("DUE:20320131T173000Z"));
        Ok(())
    }
    #[test]
    fn calendar_popups_deliver_existing_bell_entries_once_per_occurrence() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(dir.path())?;
        let db = store.db()?;
        let id = organizer::save(&db,"events",&json!({"title":"Kalenderprobe","start":"2030-01-01T10:00","end":"2030-01-01T11:00"}))?;
        let now = chrono::Utc::now().timestamp();
        let revision = n(&reminders(&db,now,false)?,"revision");
        let plan = json!({"revision":revision,"items":[{"id":id,"slot":"first","due":now-1,"occurrence":now+120},
                                                     {"id":id,"slot":"next","due":now+10000,"occurrence":now+10500}]});
        sync_reminders(&db,&plan)?;
        db.execute("UPDATE reminder_entries SET alerted=1 WHERE slot='first'",[])?;
        db.execute("ALTER TABLE reminder_entries DROP COLUMN popup_shown",[])?;
        drop(db);
        let upgraded = Store::open(dir.path())?;
        let db = upgraded.db()?;
        let status = reminders(&db,now,true)?;
        assert_eq!(status["fresh"],0);
        assert_eq!(status["calendarPopupDue"],true);
        let item = calendar_popup_items(&db,now)?[0].clone();
        assert_eq!(item["title"],"Kalenderprobe");
        assert!(calendar_popup_pending(&db,now)?);
        let receipt=json!({"items":[item]});
        acknowledge_popup(&db,&receipt)?;
        assert!(!calendar_popup_pending(&db,now)?);
        assert_eq!(reminders(&db,now,true)?["items"].as_array().unwrap().len(),1);
        assert_eq!(calendar_popup_items(&db,now)?[0]["popup_shown"],1);
        let mut click = item.clone();
        click["shownDue"]=item["due"].clone();click["shownWake"]=item["wake"].clone();
        click["op"]=json!("snooze");click["minutes"]=json!(5);
        change_reminder(&db,&click)?;
        acknowledge_popup(&db,&receipt)?;
        click["op"]=json!("dismiss");
        change_reminder(&db,&click)?; // the old row may still have been visible
        assert!(!calendar_popup_pending(&db,now+2)?);
        assert!(calendar_popup_pending(&db,now+302)?);
        store::set(&db,"reminders_enabled",&json!(false))?;
        assert!(!calendar_popup_pending(&db,now+302)?);
        assert_eq!(calendar_popup_items(&db,now+302)?,json!([]));
        store::set(&db,"reminders_enabled",&json!(true))?;
        let mut reopened = calendar_popup_items(&db,now+302)?[0].clone();
        assert_eq!(reopened["popup_shown"],0);
        db.execute("UPDATE reminder_schedule SET version=version-1",[])?;
        assert!(calendar_popup_items(&db,now+302)?.is_null());
        assert!(!calendar_popup_pending(&db,now+302)?);
        sync_reminders(&db,&plan)?;
        reopened["op"]=json!("dismiss");change_reminder(&db,&reopened)?;
        assert!(!calendar_popup_pending(&db,now+302)?);
        assert!(calendar_popup_pending(&db,now+10001)?);
        assert_eq!(calendar_popup_items(&db,now+10001)?[0]["slot"],"next");
        Ok(())
    }
    #[test]
    fn reminders_snooze_reopen_reconcile_and_cancel_without_duplicates() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let profile = Store::open(dir.path())?;
        let db = profile.db()?;
        let id = organizer::save(
            &db,
            "events",
            &json!({"title":"Runde","start":"2030-01-01T10:00","end":"2030-01-01T11:00"}),
        )?;
        save_event_reminder(&db, id, Some(15))?;
        let rev = n(&reminders(&db, 0, false)?, "revision");
        let now = chrono::Utc::now().timestamp();
        let plan = json!({"revision":rev,"items":[{"id":id,"slot":"a","due":now-30}]});
        assert!(sync_reminders(&db, &plan)?);
        let row = reminders(&db, now, true)?["items"][0].clone();
        assert_eq!(row["title"], "Runde");
        let mut a = row.clone();
        a["op"] = "snooze".into();
        a["minutes"] = 15.into();
        change_reminder(&db, &a)?;
        assert_eq!(
            reminders(&db, now, true)?["items"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        let restored = Store::open(dir.path())?;
        let conn = restored.db()?;
        sync_reminders(&conn, &plan)?;
        assert_eq!(reminders(&conn, now + 901, true)?["fresh"], 1);
        a["op"] = "dismiss".into();
        change_reminder(&conn, &a)?;
        sync_reminders(&conn, &plan)?;
        assert!(reminders(&conn, now + 1000, true)?["items"]
            .as_array()
            .unwrap()
            .is_empty());
        save_event_reminder(&conn, id, Some(-1))?;
        assert!(!sync_reminders(&conn, &plan)?);
        let rev = n(&reminders(&conn, now, false)?, "revision");
        assert!(sync_reminders(&conn, &json!({"revision":rev,"items":[]}))?);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM reminder_entries", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        save_event_reminder(&conn, id, None)?;
        assert_eq!(
            conn.query_row("SELECT count(*) FROM event_reminder_preferences", [], |r| r
                .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
}

#[test]
fn intervals26_keep_anchor() -> Result<()> {
    let date=|y,m,d|NaiveDate::from_ymd_opt(y,m,d).unwrap();
    let w=date(2026,12,30);
    assert_eq!(next_date(date(2027,1,1),date(2027,1,1),"weeks:2:done",date(2027,1,4))?,date(2027,1,18));
    assert_eq!(next_date(date(2027,1,1),date(2027,1,1),"weeks:2:due",date(2027,1,4))?,date(2027,1,15));
    assert_eq!(next_date(date(2027,2,28),date(2026,12,31),"months:2:due",date(2027,2,28))?,date(2027,4,30));
    assert!(interval27("weeks:0:done").is_none());
    assert_eq!(next_date(w,w,"fortnight",w)?,date(2027,1,13));
    let anchor=date(2023,11,30);
    let leap=next_date(anchor,anchor,"quarterly",anchor)?;
    assert_eq!(leap,date(2024,2,29));
    assert_eq!(next_date(leap,anchor,"quarterly",leap)?,date(2024,5,30));
    Ok(())
}
