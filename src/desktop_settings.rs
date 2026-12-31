use anyhow::{ensure, Result};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use crate::store;
use chrono::{DateTime, TimeZone, Timelike};

#[cfg(test)]
#[path = "quiet_hours_tests.rs"]
mod quiet_hours_tests;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CloseMode { #[default] Ask, Minimize, Quit }

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartMode { #[default] Normal, Maximized, Minimized }

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Detail { Count, Sender, #[default] Subject }

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Corner { #[default] BottomRight, BottomLeft, TopRight, TopLeft }

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpamCleanup { #[default] Off, Selected, All }

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub remember_window: bool,
    pub remember_composer: bool,
    pub remember_reader: bool,
    pub empty_trash_on_exit: bool,
    pub spam_cleanup: SpamCleanup,
    pub spam_folder_ids: Vec<i64>,
    pub remember_view: bool,
    pub close_mode: CloseMode,
    pub start_mode: StartMode,
    pub notify: bool,
    /// UTC expiry for a single pause. Daily hours use local minutes since midnight.
    pub quiet_until: i64,
    pub quiet_daily: bool,
    pub quiet_start: u16,
    pub quiet_end: u16,
    pub detail: Detail,
    pub corner: Corner,
    pub seconds: u32,
    pub background_only: bool,
    pub sound: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self { remember_window: true, remember_composer: true, remember_reader: true, empty_trash_on_exit: false,
            spam_cleanup: SpamCleanup::Off, spam_folder_ids: Vec::new(), remember_view: true, close_mode: CloseMode::Ask, start_mode:StartMode::Normal,
            notify: true, detail: Detail::Subject, corner: Corner::BottomRight,
            quiet_until: 0, quiet_daily: false, quiet_start: 22 * 60, quiet_end: 7 * 60,
            seconds: 10, background_only: false, sound: false }
    }
}

impl Options {
    pub fn from_value(value: &Value) -> Result<Self> {
        let mut options: Self = serde_json::from_value(value.clone())?;
        ensure!(matches!(options.seconds, 4 | 7 | 10 | 15 | 30), "Ungültige Anzeigedauer.");
        ensure!(options.spam_folder_ids.iter().all(|id| *id > 0), "Ungültige Ordnerauswahl.");
        ensure!(
            (0..=253_402_300_799).contains(&options.quiet_until)
                && options.quiet_start < 1440 && options.quiet_end < 1440
                && options.quiet_start != options.quiet_end,
            "Wähle für die Ruhezeit zwei unterschiedliche Uhrzeiten."
        );
        options.spam_folder_ids.sort_unstable();
        options.spam_folder_ids.dedup();
        Ok(options)
    }

    pub fn cleanup_on_exit(&self) -> bool {
        self.empty_trash_on_exit || self.spam_cleanup == SpamCleanup::All
            || (self.spam_cleanup == SpamCleanup::Selected && !self.spam_folder_ids.is_empty())
    }

    pub fn mail_paused_at<T: TimeZone>(&self, now: DateTime<T>) -> bool {
        if self.quiet_until > now.timestamp() {
            return true;
        }
        if !self.quiet_daily {
            return false;
        }
        let minute = (now.hour() * 60 + now.minute()) as u16;
        if self.quiet_start < self.quiet_end {
            (self.quiet_start..self.quiet_end).contains(&minute)
        } else {
            minute >= self.quiet_start || minute < self.quiet_end
        }
    }

    pub fn load(db: &Connection) -> Self {
        store::setting(db, "desktop_options", serde_json::json!({}))
            .ok().and_then(|v| Self::from_value(&v).ok()).unwrap_or_default()
    }
}

pub const ARRIVAL_FOLDER: &str = "f.trash_root IS NULL AND f.kind NOT IN ('junk','trash','sent','drafts','outbox')
    AND NOT EXISTS(SELECT 1 FROM inbox_cleanup_moves h WHERE h.message=m.id AND h.target=m.folder_id AND h.revision=m.filing_revision)
    AND NOT EXISTS(SELECT 1 FROM thread_members t JOIN thread_nodes x ON x.thread_id=t.thread_id
       JOIN inbox_cleanup r ON r.owner=x.owner AND r.match_key=x.token AND r.mode='thread'
       WHERE t.message_id=m.id AND x.owner=coalesce(m.account_id,0))";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Arrival {
    pub count: u64,
    pub ids: Vec<i64>,
    pub(crate) stamp: (i64, i64),
    pub sender: String,
    pub subject: String,
}

pub(crate) fn allows19(cfg:&Value,sender:&str,folder:i64,day:i64,minute:i64)->bool{
 if cfg["schedule"]==true{
 let (start,end)=(store::n(cfg,"start"),store::n(cfg,"end"));
 let d=if start>end && minute<end {(day+6)%7}else{day};
 if !cfg["days"].as_array().is_some_and(|v|v.contains(&d.into())) || !(if start>end{minute>=start||minute<end}else{minute>=start&&minute<end}){return false}
 }
 cfg["only"]!=true||cfg["senders"].as_array().is_some_and(|v|v.iter().any(|e|e.as_str()==Some(sender)))||cfg["folders"].as_array().is_some_and(|v|v.contains(&folder.into()))
}
impl Arrival {
    // Only IDs inserted by this receive operation qualify. Apply final mail rules before selecting a preview.
    pub fn from_messages(db: &Connection, ids: &[i64]) -> Result<Self> {
        // Discard the notification, never the mail. A later account in this sync may
        // finish after the quiet period has ended, and must not replay earlier alerts.
        if ids.is_empty() || Options::load(db).mail_paused_at(chrono::Local::now()) {
            return Ok(Self::default());
        }
        let watch_only=store::setting(db,"watch_only28",Value::Bool(false))?==true;
        let mut query = db.prepare(&format!("SELECT m.id,coalesce(unixepoch(m.date),0),
            coalesce(nullif(m.sender_name,''),m.sender,''),m.subject,m.sender_key,m.folder_id,p.data,
            CASE WHEN json_extract(p.data,'$.mute') THEN EXISTS(SELECT 1 FROM reply_links l JOIN branches18 b ON b.owner=l.owner AND b.token=l.parent WHERE l.message_id=m.id AND l.owner=m.account_id) AND NOT EXISTS(SELECT 1 FROM direct21 d WHERE d.id=m.id) ELSE 0 END
            ,(SELECT min(a.until_time) FROM alerts28 a JOIN thread_members t ON t.message_id=a.mid WHERE t.thread_id=(SELECT thread_id FROM thread_members WHERE message_id=m.id) AND (a.until_time=-1 OR a.until_time>unixepoch()))
            FROM mail_sender_keys m JOIN folders f ON f.id=m.folder_id LEFT JOIN prefs19 p ON p.owner=m.account_id
            WHERE m.id IN (SELECT value FROM json_each(?1)) AND m.unread=1
            AND NOT EXISTS(SELECT 1 FROM shared_accounts sa WHERE sa.account=m.account_id AND (sa.notify=0 OR sa.revoked=1))
            AND {ARRIVAL_FOLDER}"))?;
        let mut rows = query.query([serde_json::to_string(ids)?])?;
        let mut arrival = Self::default();
        while let Some(row) = rows.next()? {
            let id = row.get(0)?;
            let alert=row.get::<_,Option<i64>>(8)?;
            if alert.is_some_and(|v|v>0)||row.get::<_,bool>(7)? {continue;}
            if alert!=Some(-1)&&watch_only{continue;}
            if let Some(raw)=row.get::<_,Option<String>>(6)? {
             use chrono::Datelike;
             let now=chrono::Local::now();
             let cfg:Value=serde_json::from_str(&raw).unwrap_or_default();
             if !allows19(&cfg,&row.get::<_,String>(4)?,row.get(5)?,now.weekday().num_days_from_monday() as i64,(now.hour()*60+now.minute()) as i64){continue}
            }
            let stamp = (row.get(1)?, id);
            if arrival.ids.is_empty() || stamp > arrival.stamp {
                arrival.stamp = stamp;
                arrival.sender = row.get(2)?;
                arrival.subject = row.get(3)?;
            }
            arrival.ids.push(id);
        }
        arrival.count = arrival.ids.len() as u64;
        Ok(arrival)
    }

    pub fn merge(&mut self, mut other: Self) {
        if other.ids.is_empty() { return; }
        if self.ids.is_empty() {
            *self = other;
            return;
        }
        if other.stamp > self.stamp {
            self.stamp = other.stamp;
            self.sender = other.sender;
            self.subject = other.subject;
        }
        self.ids.append(&mut other.ids);
        self.ids.sort_unstable();
        self.ids.dedup();
        self.count = self.ids.len() as u64;
    }
}

// Some POP servers deliver only one old header per connection. Remember the entire first UIDL
// inventory until each old item has actually been processed, including across app restarts.
pub fn baseline_pop<'a>(db:&Connection, account:i64, initial:impl Iterator<Item=&'a str>) -> Result<()> {
    let tx=db.unchecked_transaction()?;
    if tx.execute("INSERT OR IGNORE INTO pop_notice_baseline(account,uidl) VALUES(?1,'')",[account])?!=0 {
        let mut insert=tx.prepare("INSERT OR IGNORE INTO pop_notice_baseline(account,uidl) VALUES(?1,?2)")?;
        for uid in initial {insert.execute(rusqlite::params![account,uid])?;}
    }
    tx.commit()?;
    Ok(())
}
