use crate::store::{self, rows};
use anyhow::{bail, ensure, Context, Result};
use chrono::{Datelike, Days, Local, NaiveDate};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

pub fn day(db: &Connection, account_id: i64) -> Result<Vec<Value>> {
    let today = Local::now().date_naive().to_string();
    rows(db, "SELECT m.id,m.subject,m.sender,m.sender_name,m.account_id,f.kind AS folder_kind,
              u.due AS followup_due,u.done AS followup_done
              FROM mail_followups u JOIN messages m ON m.id=u.message_id JOIN folders f ON f.id=m.folder_id
              WHERE u.done=0 AND u.due<=?1 AND (?2=0 OR m.account_id=?2) AND f.trash_root IS NULL AND f.kind NOT IN ('trash','junk')
              ORDER BY u.due,m.date DESC,m.id DESC LIMIT 5", params![today,account_id])
}

pub fn status(db: &Connection, id: i64) -> Result<Value> {
    let mut mark=rows(
        db,
        "SELECT m.folder_id,m.account_id,(m.favorite135 OR m.marked135) AS starred,m.favorite135,m.marked135,m.opened_at,m.sender_key,m.favorite_sender,fl.id AS favorite_label,fl.name AS favorite_name,fl.color AS favorite_color,CASE WHEN EXISTS(SELECT 1 FROM scheduled_mail q WHERE q.message_id=m.id) THEN 'outbox' WHEN f.trash_root IS NULL THEN f.kind ELSE 'trash' END AS folder_kind,u.due AS followup_due,u.done AS followup_done FROM mail_marks135 m JOIN folders f ON f.id=m.folder_id LEFT JOIN mail_followups u ON u.message_id=m.id LEFT JOIN favorite_labels fl ON fl.id=m.favorite_id WHERE m.id=?",
        [id],
    )?
    .pop()
    .unwrap_or(Value::Null);
    if !mark.is_null() && !store::valid_email(store::s(&mark, "sender_key")) {
        mark["sender_key"] = Value::Null;
    }
    Ok(mark)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Followup {
    Today,
    Tomorrow,
    NextWeek,
    Date(String),
    Done,
    Reopen,
    Clear,
}

impl Followup {
    fn due(&self, today: NaiveDate) -> Result<Option<NaiveDate>> {
        let offset = match self {
            Self::Today => 0,
            Self::Tomorrow => 1,
            Self::NextWeek => 7 - today.weekday().num_days_from_monday() as u64,
            Self::Date(value) => {
                let date = NaiveDate::parse_from_str(value, "%Y-%m-%d")
                    .ok()
                    .filter(|d| (1..=9999).contains(&d.year()) && d.to_string() == *value)
                    .context("Bitte ein gültiges Fälligkeitsdatum angeben.")?;
                return Ok(Some(date));
            }
            _ => return Ok(None),
        };
        Ok(Some(
            today
                .checked_add_days(Days::new(offset))
                .context("Datum liegt außerhalb des gültigen Bereichs.")?,
        ))
    }

    fn apply(&self, db: &Connection, id: i64, today: NaiveDate) -> Result<()> {
        if let Some(due) = self.due(today)? {
            db.execute(
                "INSERT INTO mail_followups(message_id,due,done) VALUES(?,?,0)
                        ON CONFLICT(message_id) DO UPDATE SET due=excluded.due,done=0",
                params![id, due.to_string()],
            )?;
        } else if matches!(self, Self::Clear) {
            db.execute("DELETE FROM mail_followups WHERE message_id=?", [id])?;
        } else {
            db.execute(
                "UPDATE mail_followups SET done=? WHERE message_id=?",
                params![matches!(self, Self::Done), id],
            )?;
        }
        Ok(())
    }
}

pub fn followup(db: &Connection, id: i64, choice: &Value) -> Result<()> {
    let flag: Followup =
        serde_json::from_value(choice.clone()).context("Unbekannte Nachverfolgungsaktion.")?;
    flag.apply(db, id, Local::now().date_naive())
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Destination {
    Archive,
    Inbox,
    Folder(i64),
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Actions {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    chain14: Vec<Actions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    favorite14: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    add14: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    remove14: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    draft14: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    key14: Option<String>,
    read: Option<bool>,
    star: Option<bool>,
    category: Option<String>,
    followup: Option<Followup>,
    destination: Option<Destination>,
}

impl Actions {
    fn validate(&self, db: &Connection) -> Result<()> {
        ensure!(
            !self.chain14.is_empty()
                || self.favorite14.is_some()
                || self.add14.is_some()
                || self.remove14.is_some()
                || self.draft14.is_some()
                || self.read.is_some()
                || self.star.is_some()
                || self.category.is_some()
                || self.followup.is_some()
                || self.destination.is_some(),
            "Bitte mindestens eine Aktion wählen."
        );
        ensure!(self.chain14.len() <= 64, "Maximal 64 Aktionen.");
        for x in &self.chain14 {
            ensure!(x.chain14.is_empty(), "Keine verschachtelten Aktionsketten.");
            x.validate(db)?;
        }
        if let Some(d) = &self.draft14 {
            ensure!(
                matches!(store::s(d, "type"), "reply" | "forward")
                    && store::s(d, "text").len() <= 65536,
                "Ungültiger Entwurf"
            );
        }
        if let Some(category) = &self.category {
            ensure!(
                !category.chars().any(char::is_control) && category.chars().count() <= 120,
                "Ungültige Kategorie."
            );
        }
        if let Some(Followup::Date(_)) = self.followup {
            bail!("Bitte für einen Schnellschritt ein relatives Fälligkeitsdatum wählen.");
        }
        if let Some(Destination::Folder(fid)) = self.destination {
            ensure!(
                db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM folders WHERE id=?)",
                    [fid],
                    |r| r.get::<_, bool>(0)
                )?,
                "Der Zielordner existiert nicht mehr. Bitte den Schnellschritt bearbeiten."
            );
        }
        Ok(())
    }

    fn apply(&self, db: &Connection, id: i64, today: NaiveDate) -> Result<()> {
        for item in &self.chain14 {
            item.apply(db, id, today)?;
        }
        if let Some(fav) = self.favorite14 {
            store::action(db, id, "favorite", &json!(if fav { 0 } else { -1 }))?;
        }
        if self.add14.is_some() || self.remove14.is_some() {
            store::v14::modify(db, id, self.add14.as_slice(), self.remove14.as_slice())?;
        }
        if let Some(read) = self.read {
            store::action_with_read_origin(db, id, "read", &json!(read), "quick_step")?;
        }
        if let Some(star) = self.star {
            store::action(db, id, "star", &json!(star))?;
        }
        if let Some(category) = &self.category {
            store::action(db, id, "category", &json!(category))?;
        }
        if let Some(followup) = &self.followup {
            followup.apply(db, id, today)?;
        }
        match self.destination {
            Some(Destination::Archive) => store::action(db, id, "archive", &Value::Null)?,
            Some(Destination::Inbox) => store::action(db, id, "inbox", &Value::Null)?,
            Some(Destination::Folder(fid)) => store::action(db, id, "move", &json!(fid))
                .context("Ein fester Zielordner gilt nur für Nachrichten desselben Kontos.")?,
            None => (),
        }
        Ok(())
    }
}

fn default_steps() -> [(&'static str, Value); 2] {
    [
        (
            "Gelesen und archivieren",
            json!({"read":true,"destination":"archive"}),
        ),
        ("Morgen nachfassen", json!({"followup":"tomorrow"})),
    ]
}

pub fn identify_original_steps(db: &Connection) -> Result<()> {
    // Older profiles have no origin flag. Recognise only the original IDs and unedited rows.
    for (index, (name, actions)) in default_steps().into_iter().enumerate() {
        db.execute(
            "UPDATE quick_steps SET preset_label=1 WHERE id=? AND name=? AND actions=?",
            params![index as i64 + 1, name, actions.to_string()],
        )?;
    }
    Ok(())
}

pub fn seed_steps(db: &Connection) -> Result<()> {
    if db.execute(
        "INSERT OR IGNORE INTO settings(key,value) VALUES('quick_steps_initialized','true')",
        [],
    )? != 0
    {
        for (name, actions) in default_steps() {
            db.execute(
                "INSERT INTO quick_steps(name,actions,preset_label) VALUES(?,?,1)",
                params![name, actions.to_string()],
            )?;
        }
    }
    Ok(())
}

pub fn steps(db: &Connection) -> Result<Vec<Value>> {
    let mut items = rows(
        db,
        "SELECT id,name,actions,preset_label FROM quick_steps ORDER BY id",
        [],
    )?;
    for item in &mut items {
        item["actions"] = serde_json::from_str(store::s(item, "actions"))?;
    }
    Ok(items)
}

pub fn save_step(db: &Connection, data: &Value) -> Result<i64> {
    let name = store::s(data, "name").trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 80 && !name.chars().any(char::is_control),
        "Bitte einen Namen mit höchstens 80 Zeichen eingeben."
    );
    let actions: Actions = serde_json::from_value(data["actions"].clone())
        .context("Ungültige Schnellschritt-Aktionen.")?;
    actions.validate(db)?;
    let body = serde_json::to_string(&actions)?;
    let id = store::n(data, "id");
    let tx = db.unchecked_transaction()?;
    ensure!(
        !tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM quick_steps WHERE name=? COLLATE NOCASE AND id<>?)",
            params![name, id],
            |r| r.get::<_, bool>(0)
        )?,
        "Ein Schnellschritt mit diesem Namen existiert bereits."
    );
    let saved = if id > 0 {
        ensure!(
            tx.execute(
                "UPDATE quick_steps SET preset_label=CASE WHEN name=?1 THEN preset_label ELSE 0 END, name=?1,actions=?2 WHERE id=?3",
                params![name, body, id]
            )? == 1,
            "Dieser Schnellschritt wurde bereits entfernt."
        );
        id
    } else {
        tx.execute(
            "INSERT INTO quick_steps(name,actions) VALUES(?,?)",
            params![name, body],
        )?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(saved)
}

pub fn delete_step(db: &Connection, id: i64) -> Result<()> {
    db.execute("DELETE FROM quick_steps WHERE id=?", [id])?;
    Ok(())
}

pub fn run_step(db: &mut Connection, id: i64, mut ids: Vec<i64>) -> Result<usize> {
    ids.sort_unstable();
    ids.dedup();
    ensure!(
        !ids.is_empty(),
        "Bitte mindestens eine Nachricht auswählen."
    );
    let tx = db.transaction()?;
    let raw: String = tx
        .query_row("SELECT actions FROM quick_steps WHERE id=?", [id], |row| {
            row.get(0)
        })
        .optional()?
        .context("Dieser Schnellschritt existiert nicht mehr.")?;
    let actions: Actions = serde_json::from_str(&raw)?;
    actions.validate(&tx)?;
    let old = store::v14::before(&tx, &ids)?;
    let today = Local::now().date_naive();
    for mid in &ids {
        ensure!(
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM messages WHERE id=?)",
                [mid],
                |r| r.get::<_, bool>(0)
            )?,
            "Eine ausgewählte Nachricht existiert nicht mehr."
        );
        actions.apply(&tx, *mid, today)?;
    }
    if !std::iter::once(&actions)
        .chain(actions.chain14.iter())
        .any(|x| x.favorite14.is_some() || x.star.is_some())
    {
        store::v14::remember(&tx, &ids, old)?;
    }
    tx.commit()?;
    Ok(ids.len())
}

pub fn simulate14(db: &mut Connection, id: i64, ids: Vec<i64>) -> Result<Value> {
    ensure!(!ids.is_empty(), "Keine Nachrichten ausgewählt.");
    let tx = db.transaction()?;
    let raw: String = tx.query_row("SELECT actions FROM quick_steps WHERE id=?", [id], |r| {
        r.get(0)
    })?;
    let steps: Actions = serde_json::from_str(&raw)?;
    steps.validate(&tx)?;
    let old = store::v14::before(&tx, &ids)?;
    for mid in &ids {
        steps.apply(&tx, *mid, Local::now().date_naive())?;
    }
    let new = store::v14::before(&tx, &ids)?;
    tx.rollback()?;
    Ok(json!({"before":old,"after":new}))
}
