use super::*;
use chrono::{FixedOffset, Utc};
use serde_json::json;

#[test]
fn legacy_settings_stay_audible_and_invalid_times_are_rejected() -> Result<()> {
    let legacy = Options::from_value(&json!({"sound":true,"close_mode":"minimize"}))?;
    assert!(legacy.sound && legacy.notify && !legacy.quiet_daily);
    assert_eq!(legacy.close_mode, CloseMode::Minimize);
    assert!(!legacy.mail_paused_at(Utc::now()));
    for invalid in [
        json!({"quiet_daily":true,"quiet_start":420,"quiet_end":420}),
        json!({"quiet_start":1440}),
        json!({"quiet_end":-1}),
        json!({"quiet_until":-1}),
        json!({"quiet_until":i64::MAX}),
    ] {
        assert!(Options::from_value(&invalid).is_err());
    }
    Ok(())
}

#[test]
fn daily_hours_are_local_start_inclusive_and_end_exclusive() -> Result<()> {
    let zone = FixedOffset::east_opt(7200).unwrap();
    let at = |h, m| zone.with_ymd_and_hms(2026, 6, 18, h, m, 0).unwrap();
    let mut opts = Options::from_value(&json!({"quiet_daily":true}))?;
    assert!(!opts.mail_paused_at(at(21, 59)));
    assert!(opts.mail_paused_at(at(22, 0)));
    assert!(opts.mail_paused_at(at(0, 0)));
    assert!(opts.mail_paused_at(at(6, 59)));
    assert!(!opts.mail_paused_at(at(7, 0)));
    opts.quiet_start = 13 * 60 + 15;
    opts.quiet_end = 14 * 60;
    assert!(!opts.mail_paused_at(at(13, 14)));
    assert!(opts.mail_paused_at(at(13, 15)));
    assert!(!opts.mail_paused_at(at(14, 0)));
    opts.quiet_until = at(14, 30).timestamp();
    assert!(opts.mail_paused_at(at(14, 29)));
    assert!(!opts.mail_paused_at(at(14, 30)));
    opts.quiet_until = 0;
    assert!(opts.mail_paused_at(at(13, 30)));
    Ok(())
}

#[test]
fn a_paused_batch_is_not_replayed_when_the_next_account_finishes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store::Store::open(dir.path())?;
    let db = store.db()?;
    let folder = store::folder(&db, None, "Inbox", "inbox", None)?;
    let insert = |key| -> Result<i64> {
        db.execute(
            "INSERT INTO messages(folder_id,source_key,unread,subject) VALUES(?,?,1,'Message')",
            rusqlite::params![folder, key],
        )?;
        Ok(db.last_insert_rowid())
    };
    let prefs = |until| store::set(&db, "desktop_options", &json!({"quiet_until":until}));
    prefs(Utc::now().timestamp() + 3600)?;
    let first = insert("first")?;
    let mut notice = Arrival::from_messages(&db, &[first])?;
    assert!(notice.ids.is_empty());
    prefs(Utc::now().timestamp() - 1)?;
    let next = insert("next")?;
    notice.merge(Arrival::from_messages(&db, &[next])?);
    assert_eq!(notice.ids, vec![next]);
    let unread: i64 = db.query_row(
        "SELECT count(*) FROM messages WHERE folder_id=? AND unread=1",
        [folder],
        |row| row.get(0),
    )?;
    assert_eq!(unread, 2);
    Ok(())
}
