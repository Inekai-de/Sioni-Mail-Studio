// Personal scheduling metadata. Kept in the profile, never encoded into invitations.
use anyhow::{ensure, Result};
use serde_json::Value;

pub(crate) fn validate(v: &Value) -> Result<()> {
    for k in ["travel_before", "followup_minutes","travel_after", "preparation"] {
        if let Some(duration) = v.get(k) {
            ensure!(matches!(duration.as_u64(), Some(0..=1440)),
                "Bitte für jede Zusatzzeit 0 bis 1440 ganze Minuten eintragen.");
        }
    }
    Ok(())
}

pub(crate) fn validate_week(prefs: &Value) -> Result<()> {
    if let Some(plan)=prefs.get("plan133").filter(|p|**p!=serde_json::json!({})){
        let valid=|text:&str| text.len()==5 && chrono::NaiveTime::parse_from_str(text,"%H:%M").is_ok();
        ensure!(["business","private"].iter().all(|k|matches!(plan[*k].as_u64(),Some(1..=1440)))
          && plan["zone"].as_str().is_some_and(|z|z.len()<128 && z.chars().all(|ch|ch.is_ascii_alphanumeric()||"/_+-".contains(ch)))
          && plan["blocks"].as_array().is_some_and(|rows|rows.iter().all(|v|{
            let (a,b)=(crate::store::s(v,"from"),crate::store::s(v,"to"));
            valid(a)&&valid(b)&&b>a&&matches!(v["day"].as_i64(),Some(-2..=6))
          })),"Bitte die Kalenderregeln prüfen.");
    }
    let Some(days) = prefs["days"].as_array() else { return Ok(()) };
    for d in days {
        if d.get("start2").is_none() && d.get("end2").is_none() { continue; }
        let parse = |k: &str| {
            let time = d[k].as_str()?;
            if time.len()!=5 { return None; }
            chrono::NaiveTime::parse_from_str(time,"%H:%M").ok()
        };
        ensure!(matches!((parse("end"),parse("start2"),parse("end2")),
               (Some(a),Some(b),Some(c)) if a<=b && b<c),
               "Der zweite Zeitraum muss nach dem ersten beginnen und ein gültiges Ende haben.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn split_periods_and_personal_intervals_are_validated() {
        assert!(validate_week(&json!({"days":[{"end":"12:00","start2":"12:45","end2":"17:00"}]})).is_ok());
        for v in [json!({"end":"12:00","start2":"11:45","end2":"17:00"}),
                  json!({"end":"12:00","start2":"13:15","end2":"13:15"}),
                  json!({"end":"12:00","end2":"13:15"})] {
            assert!(validate_week(&json!({"days":[v]})).is_err());
        }
        for v in [json!(-1),json!(1441),json!(1.5),json!("12")] {
            assert!(validate(&json!({"travel_before":v})).is_err());
        }
    }

    #[test]
    fn moving_and_restoring_preserves_travel_and_prep() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let store = crate::store::Store::open(dir.path())?;
        let mut db = store.db()?;
        let item = json!({"title":"Probe","start":"2030-07-26T12:15","end":"2030-07-26T13:15",
             "travel_before":45,"preparation":10,"travel_after":20});
        let id = crate::organizer::save(&db,"events",&item)?;
        let version:i64 = db.query_row("SELECT version FROM calendar_revision WHERE id=1",[],|row|row.get(0))?;
        let mut moved=crate::calendar_actions::command(&mut db,"calendarBatch",
            &json!({"revision":version,"changes":[{"id":id,"start":"2030-07-26T14:15",
            "end":"2030-07-26T15:15","audience":[]}]}))?;
        assert_eq!(moved["after"][0]["travel_before"],45);
        assert_eq!(moved["after"][0]["preparation"],10);
        moved["audiences"]=json!({"main":[]});
        crate::calendar_actions::command(&mut db,"calendarUndo",&moved)?;
        let restored = crate::store::one(&db,"SELECT * FROM events WHERE id=?",[id])?;
        for key in ["travel_before","travel_after","preparation","start","end"] {
            assert_eq!(restored[key],item[key]);
        }
        Ok(())
    }
}
