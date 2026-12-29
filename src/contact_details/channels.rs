use super::{decode_property, esc, parts, prop, property, s, ADDRESS};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

const PHONE: [&str; 9] = [
    "home",
    "work",
    "mobile",
    "work_mobile",
    "fax",
    "home_fax",
    "work_fax",
    "pager",
    "other",
];
const PRIMARY: [(&str, &str); 3] = [
    ("home", "phone"),
    ("mobile", "mobile"),
    ("work", "work_phone"),
];
pub(super) const ARRAYS: [&str; 2] = ["other_phones", "other_addresses"];

struct Entry {
    postal: bool,
    data: Value,
    line: String,
}
pub(super) struct Channels(Vec<Entry>);

fn postal_data(kind: &str, fields: impl Iterator<Item = String>) -> Value {
    let mut data = json!({"kind":kind});
    for (name, value) in ADDRESS.into_iter().zip(fields) {
        data[name] = value.into();
    }
    data
}
fn filled(postal: bool, data: &Value) -> bool {
    if postal {
        ADDRESS.iter().any(|k| !s(data, k).trim().is_empty())
    } else {
        !s(data, "value").trim().is_empty()
    }
}
fn slot(postal: bool, kind: &str) -> Option<&'static str> {
    if postal {
        match kind {
            "home" => Some("home"),
            "work" => Some("work"),
            _ => None,
        }
    } else {
        PRIMARY.iter().find(|(k, _)| *k == kind).map(|p| p.1)
    }
}
fn group(left: &str) -> Option<String> {
    let (g, _) = left.split(';').next()?.rsplit_once('.')?;
    Some(g.to_ascii_lowercase())
}
pub(super) fn companion(left: &str) -> bool {
    matches!(property(left).0.as_str(), "X-ABLABEL" | "X-ABADR" | "LABEL")
}
impl Channels {
    pub(super) fn parse(lines: &[String]) -> Self {
        let mut entries = Vec::new();
        for line in lines {
            let Some((left, right)) = line.split_once(':') else {
                continue;
            };
            let (key, t) = property(left);
            let postal = key == "ADR";
            if !postal && key != "TEL" {
                continue;
            }
            let value = decode_property(left, right);
            let data = if postal {
                let kind = if t.contains("WORK") {
                    "work"
                } else if t.contains("OTHER") {
                    "other"
                } else {
                    "home"
                };
                postal_data(
                    kind,
                    parts(&value)
                        .into_iter()
                        .chain(std::iter::repeat(String::new())),
                )
            } else {
                let kind = if t.contains("FAX") {
                    if t.contains("WORK") {
                        "work_fax"
                    } else if t.contains("HOME") {
                        "home_fax"
                    } else {
                        "fax"
                    }
                } else if t.contains("PAGER") {
                    "pager"
                } else if t.contains("CELL") && t.contains("WORK") {
                    "work_mobile"
                } else if t.contains("CELL") {
                    "mobile"
                } else if t.contains("WORK") {
                    "work"
                } else if t.contains("OTHER") {
                    "other"
                } else {
                    "home"
                };
                let number = prop(&value);
                let number = if number
                    .get(..4)
                    .is_some_and(|p| p.eq_ignore_ascii_case("tel:"))
                {
                    &number[4..]
                } else {
                    &number
                };
                json!({"kind":kind,"value":number})
            };
            entries.push(Entry {
                postal,
                data,
                line: line.clone(),
            });
        }
        Self(entries)
    }

    // A primary address always comes from one ADR line, including its empty components.
    pub(super) fn project(&self, v: &mut Value, retain_missing: bool) {
        for postal in [false, true] {
            if retain_missing
                && !self
                    .0
                    .iter()
                    .any(|e| e.postal == postal && filled(postal, &e.data))
            {
                continue;
            }
            let mut used = HashSet::new();
            let mut extra = Vec::new();
            if postal {
                for p in ["home", "work"] {
                    for k in ADDRESS {
                        v[format!("{p}_{k}")] = "".into();
                    }
                }
            } else {
                for (_, k) in PRIMARY {
                    v[k] = "".into();
                }
            }
            for (index, e) in self
                .0
                .iter()
                .enumerate()
                .filter(|(_, e)| e.postal == postal && filled(postal, &e.data))
            {
                let primary = slot(postal, s(&e.data, "kind")).filter(|key| used.insert(*key));
                if let Some(key) = primary {
                    if postal {
                        for k in ADDRESS {
                            v[format!("{key}_{k}")] = e.data[k].clone();
                        }
                    } else {
                        v[key] = e.data["value"].clone();
                    }
                } else {
                    let mut row = e.data.clone();
                    row["source"] = (index + 1).into();
                    extra.push(row);
                }
            }
            v[ARRAYS[usize::from(postal)]] = extra.into();
        }
    }

    pub(super) fn edits(&self, v: &Value, lines: &[String]) -> Changes {
        let mut desired = Vec::new();
        for postal in [false, true] {
            for (kind, field) in PRIMARY {
                if postal && kind == "mobile" {
                    continue;
                }
                let row = if postal {
                    postal_data(
                        kind,
                        ADDRESS.iter().map(|k| s(v, &format!("{kind}_{k}")).into()),
                    )
                } else {
                    json!({"kind":kind,"value":s(v,field)})
                };
                if filled(postal, &row) {
                    let index = self.0.iter().position(|e| {
                        e.postal == postal && s(&e.data, "kind") == kind && filled(postal, &e.data)
                    });
                    desired.push((postal, index, row));
                }
            }
            for row in v[ARRAYS[usize::from(postal)]]
                .as_array()
                .into_iter()
                .flatten()
            {
                let index = row["source"]
                    .as_u64()
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|i| i.checked_sub(1));
                if filled(postal, row) {
                    desired.push((postal, index, row.clone()));
                }
            }
        }
        let version = lines
            .iter()
            .find_map(|l| {
                l.split_once(':')
                    .filter(|(k, _)| k.eq_ignore_ascii_case("VERSION"))
                    .map(|(_, v)| v.trim())
            })
            .unwrap_or("3.0");
        let mut assign = HashMap::new();
        let mut append = Vec::new();
        for (postal, index, data) in desired {
            if let Some(i) = index.filter(|&i| {
                self.0.get(i).is_some_and(|e| e.postal == postal) && !assign.contains_key(&i)
            }) {
                assign.insert(i, data);
            } else {
                append.push(encode(postal, &data, None, version));
            }
        }
        let mut removed = HashSet::new();
        let mut live = HashSet::new();
        let mut replacements = Vec::new();
        for (i, old) in self.0.iter().enumerate() {
            let left = old.line.split_once(':').unwrap().0;
            let next = assign.remove(&i).map(|data| {
                let same = s(&data, "kind") == s(&old.data, "kind");
                let unchanged = same
                    && if old.postal {
                        ADDRESS.iter().all(|k| s(&data, k) == s(&old.data, k))
                    } else {
                        s(&data, "value") == s(&old.data, "value")
                    };
                if unchanged {
                    old.line.clone()
                } else {
                    encode(old.postal, &data, Some((left, same)), version)
                }
            });
            if let Some(g) = group(left) {
                if next.is_some() {
                    live.insert(g);
                } else {
                    removed.insert(g);
                }
            }
            replacements.push(next);
        }
        for line in lines {
            if let Some((left, _)) = line.split_once(':') {
                if !matches!(property(left).0.as_str(), "TEL" | "ADR") && !companion(left) {
                    if let Some(g) = group(left) {
                        live.insert(g);
                    }
                }
            }
        }
        removed.retain(|g| !live.contains(g));
        Changes {
            replacements: replacements.into_iter(),
            append,
            removed,
        }
    }
}
pub(super) struct Changes {
    pub(super) replacements: std::vec::IntoIter<Option<String>>,
    pub(super) append: Vec<String>,
    removed: HashSet<String>,
}
impl Changes {
    pub(super) fn orphan(&self, left: &str) -> bool {
        companion(left) && group(left).is_some_and(|g| self.removed.contains(&g))
    }
}
fn encode(postal: bool, data: &Value, prior: Option<(&str, bool)>, version: &str) -> String {
    let kind = s(data, "kind");
    let property = if postal { "ADR" } else { "TEL" };
    let mut left = prior
        .map(|(l, _)| l.split(';').next().unwrap_or(property))
        .unwrap_or(property)
        .to_owned();
    let mut typed = false;
    if let Some((original, same)) = prior {
        for param in original.split(';').skip(1) {
            let key = param
                .split('=')
                .next()
                .unwrap_or(param)
                .to_ascii_uppercase();
            let is_type = key == "TYPE" || !param.contains('=');
            if is_type && !same || matches!(key.as_str(), "ENCODING" | "CHARSET" | "VALUE") {
                continue;
            }
            typed |= is_type;
            left.push(';');
            left.push_str(param);
        }
    }
    if !typed {
        let tag = match kind {
            "home" => "HOME",
            "work" => "WORK",
            "mobile" => "CELL",
            "work_mobile" => "WORK,CELL",
            "fax" => "FAX",
            "home_fax" => "HOME,FAX",
            "work_fax" => "WORK,FAX",
            "pager" => "PAGER",
            _ => "OTHER",
        };
        left.push_str(";TYPE=");
        left.push_str(tag);
    }
    if version.starts_with('4') && !postal {
        left.push_str(";VALUE=text");
    }
    if version.starts_with('2') {
        left.push_str(";CHARSET=UTF-8");
    }
    let value = if postal {
        ADDRESS.map(|k| esc(s(data, k))).join(";")
    } else {
        esc(s(data, "value"))
    };
    crate::contact_photo::fold(&format!("{left}:{value}"))
}
pub(super) fn validate(v: &Value) -> Result<()> {
    for (postal, key) in [(false, ARRAYS[0]), (true, ARRAYS[1])] {
        let list = v[key]
            .as_array()
            .context("Weitere Kontaktdaten müssen eine Liste sein.")?;
        for row in list {
            let kind = s(row, "kind");
            ensure!(
                if postal {
                    ["home", "work", "other"].contains(&kind)
                } else {
                    PHONE.contains(&kind)
                },
                "Unbekannter Typ für einen Kontakteintrag."
            );
            let fields: &[&str] = if postal { &ADDRESS } else { &["value"] };
            ensure!(
                fields
                    .iter()
                    .all(|k| row.get(k).is_none_or(Value::is_string)),
                "Ungültiger Wert in den Kontaktdaten."
            );
        }
    }
    Ok(())
}
