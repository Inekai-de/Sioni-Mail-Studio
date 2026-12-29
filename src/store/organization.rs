// Local presentation preferences. Folder and contact keys are profile-local AUTOINCREMENT IDs.
use serde_json::Value;

pub fn valid(key: &str, value: &Value) -> bool {
    fn color(v: &Value) -> bool {
        v.as_str().is_some_and(|s| {
            s.len() == 7
                && s.starts_with('#')
                && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
        })
    }
    fn names(v: &Value) -> bool {
        v.as_array().is_some_and(|items| {
            let mut seen = std::collections::HashSet::new();
            items.iter().all(|n| {
                n.as_str()
                    .is_some_and(|s| !s.trim().is_empty() && seen.insert(s))
            })
        })
    }
    fn id(s: &str) -> bool {
        s.parse::<i64>().is_ok_and(|i| i > 0 && s == i.to_string())
    }
    match key {
        "folder_colors" => value
            .as_object()
            .is_some_and(|v| v.iter().all(|(k, c)| id(k) && color(c))),
        "pinned_categories" => names(value),
        "contact_labels" => value.as_object().is_some_and(|v| {
            v.iter().all(|(k, entry)| {
                id(k) && entry["favorite"].is_boolean() && names(&entry["categories"])
            })
        }),
        "row_styles" => value.as_array().is_some_and(|rows| {
            rows.iter().all(|r| {
                let text = |k: &str| r[k].as_str().is_some_and(|s| !s.trim().is_empty());
                color(&r["color"])
                    && text("name")
                    && ["enabled", "bold", "unread", "attachment", "starred"]
                        .iter()
                        .all(|&k| r[k].is_boolean())
                    && ["sender", "recipient", "subject", "category"]
                        .iter()
                        .all(|&k| r[k].is_string())
                    && (["sender", "recipient", "subject", "category"]
                        .iter()
                        .any(|k| text(k))
                        || ["unread", "attachment", "starred","favorite14"]
                            .iter()
                            .any(|&k| r[k] == true))
            })
        }),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::{service, store::Store};
    use serde_json::json;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn organization_styles_are_validated_and_survive_reopening_the_profile() -> anyhow::Result<()> {
        let path = tempfile::tempdir()?;
        let db = Store::open(path.path())?;
        let cancel = AtomicBool::new(false);
        let prefs = json!({
            "folder_colors":{"42":"#aabb55"},
            "pinned_categories":["Freunde","Familie"],
            "contact_labels":{"33":{"favorite": true, "categories":["Familie","Freunde"]}},
            "row_styles":[{"name":"Kunden", "enabled":true, "color":"#4154FF","bold":true,"unread":false,
                "starred":false,"attachment":true,"sender":"@kunden.test","recipient":"","subject":"","category":""}]
        });
        for (k, v) in prefs.as_object().unwrap() {
            service::run(
                &db,
                "setting",
                &json!({"key":k,"value":v}),
                &cancel,
                &|_| {},
            )?;
        }
        let mut bad_rule = prefs["row_styles"].clone();
        bad_rule[0]["sender"] = json!("");
        bad_rule[0]["attachment"] = json!(false);
        for (k, v) in [
            ("row_styles", bad_rule),
            ("folder_colors", json!({"42":"#abcdef; display:none"})),
            (
                "contact_labels",
                json!({"0":{"favorite":true,"categories":[]}}),
            ),
            ("pinned_categories", json!(["Name", "Name"])),
        ] {
            assert!(service::run(
                &db,
                "setting",
                &json!({"key":k,"value":v}),
                &cancel,
                &|_| {}
            )
            .is_err());
        }
        drop(db);
        let db = Store::open(path.path())?;
        let snap = service::run(&db, "snapshot", &json!({}), &cancel, &|_| {})?;
        for (k, v) in prefs.as_object().unwrap() {
            assert_eq!(snap["prefs"][k], *v);
        }
        Ok(())
    }
}
