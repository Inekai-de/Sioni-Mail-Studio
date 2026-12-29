// Local, reusable appointment defaults. No participant, meeting identity,
// description, source message or calendar identifier crosses this boundary.
use crate::store::{s, set, setting};
use anyhow::{ensure, Context, Result};
use rusqlite::Connection;
use serde_json::{json, Value};

const KEY: &str = "event_templates_126";
const INVALID: &str = "Bitte die Vorlagendaten prüfen.";

fn single_line(text: &str) -> bool {
    !text.chars().any(|c| c.is_control())
}

fn extract(v: &Value) -> Result<Value> {
    let name = s(v,"name").trim();
    let title = s(v,"title").trim();
    let color = s(v,"color");
    ensure!(!name.is_empty() && [name,title,s(v,"location"),s(v,"category")].into_iter().all(single_line),INVALID);
    ensure!(color=="auto" || (color.len()==7 && color.starts_with('#') && color[1..].bytes().all(|c| c.is_ascii_hexdigit())), INVALID);
    let minutes = v["duration"].as_u64().context(INVALID)?;
    let whole = v["whole"].as_bool().context(INVALID)?;
    ensure!(minutes>0 && minutes<=5259600000 && (!whole || minutes%1440==0),INVALID);
    ensure!(matches!(v["priority"].as_i64(),Some(1|3|5|9)),INVALID);
    for f in ["reminder_minutes","second_minutes"] {
        ensure!(matches!(v[f].as_i64(),Some(-1..=5256000)) || (f=="reminder_minutes" && v[f]=="original"),INVALID);
    }
    ensure!(v["second_minutes"]==-1 || v["second_minutes"]!=v["reminder_minutes"],
            "Bitte zwei verschiedene Erinnerungszeiten wählen.");
    crate::time_buffers::validate(v)?;
    let mut result=json!({"name":name,"title":title,"color":color,"category":s(v,"category"),"location":s(v,"location"),
                         "duration":minutes,"whole":whole,"priority":v["priority"],"private":v["private"]==true,
                         "reminder_minutes":v["reminder_minutes"],"second_minutes":v["second_minutes"]});
    for f in ["travel_before","followup_minutes","travel_after","preparation"] {
        result[f]=if whole {json!(0)} else {json!(v[f].as_u64().unwrap_or_default())};
    }
    Ok(result)
}

pub(crate) fn manage(db:&mut Connection, a:&Value) -> Result<Value> {
    let tx=db.transaction()?;
    let mut list=setting(&tx,KEY,json!([]))?;
    let items=list.as_array_mut().context(INVALID)?;
    match s(a,"op") {
        "list"=>return Ok(list),
        "create"=>{
            let mut item=extract(&a["template"])?;
            let label=s(&item,"name").to_lowercase();
            ensure!(!items.iter().any(|i|s(i,"name").to_lowercase()==label),"Dieser Vorlagenname ist bereits vergeben.");
            item["key"]=uuid::Uuid::new_v4().to_string().into();
            items.push(item);
        }
        "remove"=>{
            let key=s(a,"key");
            let index=items.iter().position(|v|!key.is_empty() && s(v,"key")==key).context(INVALID)?;
            items.remove(index);
        }
        _=>anyhow::bail!(INVALID),
    }
    set(&tx,KEY,&list)?;
    tx.commit()?;
    Ok(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn appointment_defaults_are_durable_and_exclude_meeting_identity() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let path=dir.path().join("local.db");
        let mut db=Connection::open(&path)?;
        db.execute_batch("CREATE TABLE settings(key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
        let mut a=json!({"op":"create","template":{"name":"Kundentermin","duration":90,"whole":false,
          "title":"Übergabe","priority":3,"private":true,"travel_before":20,"preparation":10,"travel_after":30,
          "reminder_minutes":15,"second_minutes":60,"color":"#12ab34","category":"Arbeit","location":"Büro",
          "guests":["do-not-copy@example.invalid"],"uid":"hidden","description":"hidden","source_message":444}});
        let list=manage(&mut db,&a)?;
        drop(db);
        let mut db=Connection::open(path)?;
        assert_eq!(list,manage(&mut db,&json!({"op":"list"}))?);
        assert_eq!(list[0]["private"],true);
        assert_eq!(list[0]["travel_after"],30);
        for f in ["guests","uid","description","source_message"]{assert!(list[0].get(f).is_none());}
        a["template"]["name"]=json!(" kundentermin ");
        assert!(manage(&mut db,&a).is_err());
        a["template"]["name"]=json!("Neu");
        a["template"]["travel_before"]=json!(-1);
        assert!(manage(&mut db,&a).is_err());
        let remove=json!({"op":"remove","key":list[0]["key"]});
        assert_eq!(manage(&mut db,&remove)?,json!([]));
        assert!(manage(&mut db,&remove).is_err());
        Ok(())
    }
}
