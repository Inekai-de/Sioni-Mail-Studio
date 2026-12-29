use anyhow::Result;
use rusqlite::{Connection, OptionalExtension};
use serde_json::{Value, json};
use std::sync::OnceLock;

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    De,
    En,
    Es,
    Fr,
    It,
    Pt,
}

impl Language {
    pub fn saved(db: &Connection) -> Result<Self> {
        let stored: Option<String> = db
            .query_row(
                "SELECT value FROM settings WHERE key='ui_language'",
                [],
                |row| row.get(0),
            )
            .optional()?;
        Ok(stored
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default())
    }

    fn catalog(self) -> &'static Value {
        static PACKS: [OnceLock<Value>; 6] = [const { OnceLock::new() }; 6];
        let source = match self {
            Self::De => "{}",
            Self::En => include_str!("../ui/locales/en.json"),
            Self::Es => include_str!("../ui/locales/es.json"),
            Self::Fr => include_str!("../ui/locales/fr.json"),
            Self::It => include_str!("../ui/locales/it.json"),
            Self::Pt => include_str!("../ui/locales/pt.json"),
        };
        PACKS[self as usize]
            .get_or_init(|| serde_json::from_str(source).expect("Embedded language catalog"))
    }

    pub fn label(self, source: &str) -> &str {
        self.catalog()["ui"][source].as_str().unwrap_or(source)
    }

    pub fn bundle(self) -> Value {
        json!({"code":self,"messages":&self.catalog()["ui"],"help":&self.catalog()["help"]})
    }

    #[cfg(any(windows, test))]
    pub fn window_bundle(self) -> &'static str {
        static SERIALIZED: [OnceLock<String>; 6] = [const { OnceLock::new() }; 6];
        SERIALIZED[self as usize].get_or_init(|| self.bundle().to_string())
    }

    pub fn save(db: &Connection, value: &Value) -> Result<Value> {
        let language: Self = serde_json::from_value(value.clone())
            .map_err(|_| anyhow::anyhow!("Unbekannte Sprache."))?;
        crate::store::set(db, "ui_language", value)?;
        Ok(language.bundle())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(text: &str) -> Vec<&str> {
        let mut names = Vec::new();
        for tail in text.split('{').skip(1) {
            if let Some((name, _)) = tail.split_once('}') {
                if !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    names.push(name);
                }
            }
        }
        names.sort_unstable();
        names
    }

    #[test]
    fn all_languages_have_matching_labels_and_help_topics() {
        let reference = Language::En.catalog();
        for language in [
            Language::En,
            Language::Es,
            Language::Fr,
            Language::It,
            Language::Pt,
        ] {
            let target = language.catalog();
            let window: Value = serde_json::from_str(language.window_bundle()).unwrap();
            assert_eq!(window, language.bundle());
            let labels = target["ui"].as_object().unwrap();
            assert_eq!(labels.len(), reference["ui"].as_object().unwrap().len());
            for (key, _) in reference["ui"].as_object().unwrap() {
                assert!(
                    labels
                        .get(key)
                        .and_then(Value::as_str)
                        .is_some_and(|text| !text.trim().is_empty()),
                    "{language:?}: {key}"
                );
            }
            for (source, value) in labels {
                let text = value.as_str().unwrap();
                assert_eq!(placeholders(source), placeholders(text), "{language:?}: {source}");
                assert!(!text.contains('\u{fffd}'), "{language:?}: {source}");
            }
            assert_eq!(target["help"].as_object().unwrap().len(), reference["help"].as_object().unwrap().len());
            for key in reference["help"].as_object().unwrap().keys() {
                let topic = target["help"][key].as_array().unwrap();
                assert_eq!(topic.len(), 2);
                assert!(
                    topic
                        .iter()
                        .all(|part| part.as_str().is_some_and(|text| !text.is_empty()))
                );
            }
            assert_ne!(language.label("Posteingang"), "Posteingang");
            assert_eq!(language.label("Untitled project X"), "Untitled project X");
        }
    }

    #[test]
    fn language_defaults_and_persistence_are_profile_local() -> Result<()> {
        let db = Connection::open_in_memory()?;
        db.execute(
            "CREATE TABLE settings(key TEXT PRIMARY KEY,value TEXT NOT NULL)",
            [],
        )?;
        assert_eq!(Language::saved(&db)?, Language::De);
        let bundle = Language::save(&db, &json!("fr"))?;
        assert_eq!(bundle["code"], "fr");
        assert_eq!(bundle["messages"]["Posteingang"], "Boîte de réception");
        assert!(Language::save(&db, &json!("unknown")).is_err());
        assert_eq!(Language::saved(&db)?, Language::Fr);
        db.execute("UPDATE settings SET value='broken'", [])?;
        assert_eq!(Language::saved(&db)?, Language::De);
        Ok(())
    }
}
