use crate::store::{n, on, rows, s, sql};
use anyhow::{bail, ensure, Result};
use rusqlite::{params_from_iter, Connection};
use serde_json::{json, Value};
fn fields(table: &str) -> Result<&'static [&'static str]> {
    Ok(match table {
        "contacts" => &["name", "email", "phone", "company", "notes","raw_vcard","birthday","contact_details","photo_key"],
        "events" => &[
            "title",
            "start",
            "end",
            "location",
            "description",
            "color",
            "category",
            "show_as",
            "in_person",
            "calendar_private",
            "meeting_type",
            "travel_before",
            "privacy133","followup_minutes","travel_after",
            "preparation",
            "local_calendar",
            "priority",
            "all_day",
            "recurrence",
        ],
        "tasks" => &["title", "due", "priority", "done"],
        "message_templates" => &["name", "name_key", "subject", "body"],
        "rules" => &[
            "name",
            "enabled",
            "match_all",
            "conditions",
            "owner",
            "exceptions",
            "actions",
            "stop",
            "position",
        ],
        _ => bail!("Unbekannter Bereich."),
    })
}
pub fn contact_cards(db: &Connection) -> Result<Vec<Value>> {
    let mut items=rows(db,"SELECT i.id,i.name,i.email,i.phone,i.company,i.notes,i.contact_details,i.birthday,i.photo_key,
          o.etag AS dav_etag,o.source AS dav_source,s.name AS dav_name FROM contacts i
          LEFT JOIN dav_links l ON l.kind='contacts' AND l.item=i.id LEFT JOIN dav_objects o ON o.id=l.object
          LEFT JOIN dav_sources s ON s.id=o.source ORDER BY i.name COLLATE NOCASE,i.email",[])?;
    for v in &mut items {crate::contact_details::expand(v);}
    Ok(items)
}
const EVENT_QUERY: &str = "SELECT i.*,o.etag AS dav_etag,o.source AS dav_source,s.name AS dav_name,coalesce(h.cancelled,r.cancelled,0) AS meeting_cancelled,
            r.account AS invitation_account,r.organizer AS invitation_organizer,p.minutes AS reminder_minutes,d.source_message,d.second_minutes,
            EXISTS(SELECT 1 FROM declined_invites di WHERE di.event=i.id) AS invitation_declined,
            EXISTS(SELECT 1 FROM followed_invites fi WHERE fi.event=i.id) AS invitation_following,
            (SELECT group_concat(m.address,' ') FROM meeting_members m WHERE m.event=i.id) AS meeting_addresses,
            h.organizer AS meeting_organizer
            FROM events i LEFT JOIN event_details d ON d.event=i.id LEFT JOIN event_reminder_preferences p ON p.event=i.id LEFT JOIN dav_links l ON l.kind='events' AND l.item=i.id LEFT JOIN dav_objects o ON o.id=l.object
            LEFT JOIN dav_sources s ON s.id=o.source LEFT JOIN meeting_hosts h ON h.event=i.id LEFT JOIN meeting_inbox r ON r.event=i.id WHERE NOT EXISTS (SELECT 1 FROM offline_calendar q WHERE q.object=o.id AND q.op='delete')";

pub fn event_by_id(db: &Connection, id: i64) -> Result<Value> {
    ensure!(id > 0, "Ungültiger Termin.");
    let sql = format!("{EVENT_QUERY} AND i.id=?1 LIMIT 1");
    Ok(rows(db, &sql, [id])?.into_iter().next().unwrap_or(Value::Null))
}

pub fn list(db: &Connection, table: &str) -> Result<Vec<Value>> {
    fields(table)?;
    if table == "rules" {
        return crate::rules::list(db);
    }
    if table == "tasks" {
        return crate::planning::tasks(db);
    }
    let order = match table {
        "events" => "start,id",
        "tasks" => "done,due='',due,id",
        "contacts" => "name COLLATE NOCASE,email",
        _ => "name COLLATE NOCASE",
    };
    if table == "events" {
        return rows(db,&format!("{EVENT_QUERY} ORDER BY i.start,i.id"),[]);
    }
    if table == "contacts" {
        let mut items=rows(db,&format!("SELECT i.*,o.etag AS dav_etag,o.source AS dav_source,s.name AS dav_name
          FROM {table} i LEFT JOIN dav_links l ON l.kind=? AND l.item=i.id LEFT JOIN dav_objects o ON o.id=l.object
          LEFT JOIN dav_sources s ON s.id=o.source ORDER BY i.{}",order.replace(",id",",i.id")), [table])?;
        for v in &mut items{crate::contact_details::expand(v);}
        return Ok(items);
    }
    rows(db, &format!("SELECT * FROM {table} ORDER BY {order}"), [])
}
pub fn save(db: &Connection, table: &str, v: &Value) -> Result<i64> {
    let keys = fields(table)?;
    let mut data = v.clone();
    let id = n(v, "id");
    if table=="events" {validate_status(v)?;crate::time_buffers::validate(v)?;}
    match table {
        "contacts" => data=crate::contact_details::prepare(db,v)?,
        "tasks" => ensure!(
            !s(v, "title").trim().is_empty(),
            "Bitte einen Titel angeben."
        ),
        "events" => ensure!(
            !s(v, "title").trim().is_empty()
                && !s(v, "start").is_empty()
                && (s(v, "end").is_empty() || s(v, "end") >= s(v, "start")),
            "Titel, Beginn und Ende prüfen."
        ),
        "message_templates" => {
            ensure!(
                !s(v, "name").trim().is_empty() && !s(v, "body").trim().is_empty(),
                "Bitte Name und Vorlagentext eingeben."
            );
            data["name_key"] = s(v, "name").trim().to_lowercase().into();
        }
        "rules" => {
            ensure!(
                !s(v, "name").trim().is_empty()
                    && v["conditions"]
                        .as_array()
                        .is_some_and(|x| !x.is_empty() && x.len() <= 50)
                    && v["actions"]
                        .as_array()
                        .is_some_and(|x| !x.is_empty() && x.len() <= 30),
                "Bitte Namen, Bedingungen und Aktionen angeben."
            );
            crate::rules::prepare(db, &mut data)?;
        }
        _ => (),
    }
    let mut vals = Vec::new();
    let mut selected = Vec::new();
    for &key in keys {
        if let Some(val) = data.get(key) {
            selected.push(key);
            vals.push(sql(val));
        } else if id == 0 && table == "message_templates" {
            selected.push(key);
            vals.push("".to_owned().into());
        }
    }
    if id > 0 {
        vals.push(id.into());
        ensure!(
            db.execute(
                &format!(
                    "UPDATE {table} SET {} WHERE id=?",
                    selected
                        .iter()
                        .map(|k| format!("{k}=?"))
                        .collect::<Vec<_>>()
                        .join(",")
                ),
                params_from_iter(vals)
            )? == 1,
            "Eintrag existiert nicht mehr."
        );
        Ok(id)
    } else {
        db.execute(
            &format!(
                "INSERT INTO {table}({}) VALUES({})",
                selected.join(","),
                vec!["?"; selected.len()].join(",")
            ),
            params_from_iter(vals),
        )?;
        Ok(db.last_insert_rowid())
    }
}
// Calendar server payloads never carry the user's local category or colour.
pub fn save_event_appearance(db: &Connection, id: i64, v: &Value) -> Result<()> {
    let color = v["color"].as_str();
    let category = v["category"].as_str();
    let present = v.get("in_person").filter(|p| !p.is_null()).map(on);
    let kind = v["meeting_type"].as_str();
    if color.is_some() || category.is_some() || present.is_some() || kind.is_some() {
        db.execute(
            "UPDATE events SET color=coalesce(?,color),category=coalesce(?,category),in_person=coalesce(?,in_person),meeting_type=coalesce(?,meeting_type) WHERE id=?",
            rusqlite::params![color, category, present, kind, id],
        )?;
    }
    Ok(())
}
pub fn delete(db: &Connection, table: &str, id: i64) -> Result<()> {
    fields(table)?;
    db.execute(&format!("DELETE FROM {table} WHERE id=?"), [id])?;
    Ok(())
}
pub fn demo(db: &Connection, store: &crate::store::Store) -> Result<()> {
    if on(&crate::store::setting(db, "demo_seeded", json!(false))?) {
        return Ok(());
    }
    let fid = crate::store::folder(db, None, "Posteingang", "inbox", None)?;
    for(sender,email,subject,body)in[("Sioni Team","studio@example.org","Willkommen im Sioni Mail Studio","Im Lesebereich findest du deine Nachricht. Ein Doppelklick öffnet ein eigenes Fenster."),
        ("Veranstaltungen","kultur@example.org","Das Programm für Freitag","Einlass ist um 18 Uhr. Wir freuen uns auf deinen Besuch."),("Werkstatt","team@example.org","Terminvorschlag für Mittwoch","Passt dir Mittwoch um 10 Uhr?")]{let raw=format!("From: {sender} <{email}>\r\nTo: Chris <chris@example.org>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n");
        crate::mime::store_raw(store,db,raw.as_bytes(),fid,None,None,None)?;}
    save(
        db,
        "contacts",
        &json!({"name":"Sioni Team","email":"studio@example.org"}),
    )?;
    save(db, "tasks", &json!({"title":"Einladung beantworten"}))?;
    crate::store::set(db, "demo_seeded", &json!(true))
}

pub(crate) fn validate_format(prefs:&Value) -> Result<()> {
    let clean=|text:&str,max:usize| !text.chars().any(char::is_control) && text.chars().count()<=max;
    for day in prefs["days"].as_array().into_iter().flatten() {
        if let Some(place)=day.get("place") {
            ensure!(place.as_str().is_some_and(|p|clean(p,80)),"Bitte den Arbeitsort prüfen.");
        }
    }
    if let Some(rules)=prefs.get("rules") {
        ensure!(rules.is_array(),"Bitte die Kalenderregeln prüfen.");
        for rule in rules.as_array().into_iter().flatten() {
            let term=s(rule,"match");
            let color=s(rule,"color");
            let valid=match s(rule,"field") {
                "priority"=>matches!(term,"urgent"|"important"|"normal"|"low"),
                "title"|"location"|"participants"|"meetingType"=>!term.trim().is_empty() && clean(term,160),
                _=>false,
            };
            ensure!(valid && color.len()==7 && color.starts_with('#') && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit),
                "Bitte die Kalenderregeln prüfen.");
        }
    }
    Ok(())
}

pub(crate) fn validate_status(v:&Value) -> Result<()> {
    ensure!(v.get("privacy133").is_none_or(|x|matches!(x.as_str(),Some(""|"confidential"))) && v.get("show_as").is_none_or(|value| matches!(value.as_str(),
        Some(""|"free"|"busy"|"tentative"|"oof"|"workingElsewhere"))) &&
        v.get("meeting_type").is_none_or(|value|matches!(value.as_str(),Some(""|"onsite"|"online"|"hybrid"|"unspecified"))) &&
        v.get("calendar_private").is_none_or(|value|value.is_boolean() || value.is_null() || matches!(value.as_i64(),Some(0|1))) &&
        v.get("in_person").is_none_or(|value|value.is_boolean() || value.is_null() || matches!(value.as_i64(),Some(0|1))),
        "Bitte die Verfügbarkeit des Termins prüfen.");
    Ok(())
}

fn property(raw:&str,name:&str) -> Option<String> {
    crate::transfer::unfolded(raw).into_iter().find_map(|line|{
        let (key,value)=line.split_once(':')?;
        key.split(';').next()?.eq_ignore_ascii_case(name).then(||value.to_ascii_uppercase())
    })
}
pub(crate) fn in_person(event:&Value) -> bool {
    if !event["in_person"].is_null() {return on(&event["in_person"]);}
    property(s(event,"ical_raw"),"X-SIONI-IN-PERSON").as_deref()==Some("TRUE")
}

pub(crate) fn is_private(event:&Value) -> bool {
    if !event["calendar_private"].is_null() { return on(&event["calendar_private"]); }
    matches!(property(s(event,"ical_raw"),"CLASS").as_deref(), Some("PRIVATE"|"CONFIDENTIAL"))
}
pub(crate) fn meeting_type(event:&Value) -> &'static str {
    match s(event,"meeting_type") {
        "hybrid"=>"hybrid",
        "online"=>"online",
        "onsite"=>"onsite",
        "unspecified"=>"",
        _=>match property(s(event,"ical_raw"),"X-SIONI-MEETING-TYPE").as_deref(){
            Some("HYBRID")=>"hybrid", Some("ONLINE")=>"online", Some("ONSITE")=>"onsite", _=>""
        }
    }
}
pub(crate) fn meeting_label(event:&Value) -> &'static str {
    if in_person(event) {return "Teilnahme vor Ort erforderlich";}
    match meeting_type(event) {
        "online"=>"Onlinebesprechung",
        "hybrid"=>"Teilnahme vor Ort oder online",
        "onsite"=>"Vor Ort",
        _=>""
    }
}

// Preserve imported properties until a user explicitly chooses a new value.
// Other applications can rely on TRANSP even if they ignore vendor fields.
pub(crate) fn status_fields(event:&Value) -> Vec<(&'static str,String)> {
    let raw=s(event,"ical_raw");
    let mut fields=Vec::new();
    if let Some((transp,availability))=match s(event,"show_as") {
        "free"=>Some(("TRANSPARENT","FREE")),
        "workingElsewhere"=>Some(("TRANSPARENT","WORKINGELSEWHERE")),
        "tentative"=>Some(("OPAQUE","TENTATIVE")),
        "oof"=>Some(("OPAQUE","OOF")),
        "busy"=>Some(("OPAQUE","BUSY")),
        _=>None,
    } {
        fields.push(("TRANSP",transp.to_owned()));
        fields.push(("X-MICROSOFT-CDO-BUSYSTATUS",availability.to_owned()));
        match property(raw,"STATUS").as_deref() {
            Some("CANCELLED")=>(),
            _ if availability=="TENTATIVE"=>fields.push(("STATUS","TENTATIVE".into())),
            Some("TENTATIVE")=>fields.push(("STATUS","CONFIRMED".into())),
            _=>(),
        }
    }
    if !event["calendar_private"].is_null() {
        fields.push(("CLASS", if s(event,"privacy133")=="confidential" {"CONFIDENTIAL"} else if is_private(event) {"PRIVATE"} else {"PUBLIC"}.into()));
    }
    if !s(event,"meeting_type").is_empty() {
        fields.push(("X-SIONI-MEETING-TYPE",meeting_type(event).to_ascii_uppercase()));
    }
    if !event["in_person"].is_null() {
        fields.push(("X-SIONI-IN-PERSON",if in_person(event) {"TRUE".into()}else{String::new()}));
    }
    fields
}
pub(crate) fn invitation_status(event:&Value) -> String {
    let mut fields=status_fields(event);
    if event["calendar_private"].is_null() && is_private(event) {
        fields.push(("CLASS",property(s(event,"ical_raw"),"CLASS").unwrap_or("PRIVATE".into())));
    }
    if s(event,"meeting_type").is_empty() && !meeting_type(event).is_empty() {
        fields.push(("X-SIONI-MEETING-TYPE",meeting_type(event).to_ascii_uppercase()));
    }
    if in_person(event) && event["in_person"].is_null() {
        fields.push(("X-SIONI-IN-PERSON","TRUE".to_owned()));
    }
    if s(event,"show_as").is_empty() {
        for name in ["TRANSP","X-MICROSOFT-CDO-BUSYSTATUS","STATUS"] {
            if let Some(v)=property(s(event,"ical_raw"),name).filter(|v| matches!(v.as_str(),
                "TRANSPARENT"|"OPAQUE"|"BUSY"|"WORKINGELSEWHERE"|"OOF"|"FREE"|"TENTATIVE"|"CONFIRMED")) {
                fields.push((name,v));
            }
        }
    }
    fields.into_iter().filter(|(_,value)|!value.is_empty()).map(|(key,value)|format!("{key}:{value}\r\n")).collect()
}

#[cfg(test)]
mod presentation_tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn private_and_hybrid_round_trip() -> Result<()> {
        let temp=tempfile::tempdir()?;
        let store=crate::store::Store::open(temp.path())?;
        let db=store.db()?;
        let id=save(&db,"events",&json!({"title":"Probe","start":"2026-03-05T10:00","end":"2026-03-05T11:00",
            "calendar_private":true,"meeting_type":"hybrid","color":"#FFFFAA","category":"Test"}))?;
        let data=crate::store::one(&db,"SELECT * FROM events WHERE id=?",[id])?;
        assert!(is_private(&data));
        assert_eq!(meeting_type(&data),"hybrid");
        let body=invitation_status(&data);
        assert!(body.contains("CLASS:PRIVATE")&&body.contains("X-SIONI-MEETING-TYPE:HYBRID"));
        let inherited=json!({"ical_raw":body});
        assert!(is_private(&inherited));
        assert_eq!(meeting_type(&inherited),"hybrid");
        let imported=json!({"calendar_private":false,"meeting_type":"unspecified","ical_raw":body});
        assert!(!is_private(&imported));
        assert!(!invitation_status(&imported).contains("CLASS:PRIVATE"));
        assert_eq!(meeting_type(&imported),"");
        assert!(validate_status(&json!({"calendar_private":42})).is_err());
        assert!(validate_status(&json!({"meeting_type":"bad"})).is_err());
        Ok(())
    }

    #[test]
    fn status_and_presence_survive_export_and_invitation() -> Result<()> {
        let home=tempfile::tempdir()?;
        let store=crate::store::Store::open(home.path())?;
        let db=store.db()?;
        db.execute("INSERT INTO accounts(email) VALUES('host@example.test')",[])?;
        let account=crate::store::account(&db,1)?;
        let mut v=json!({"title":"Vor Ort","location":"Büro","start":"2028-04-04T10:00","end":"2028-04-04T11:00",
            "show_as":"workingElsewhere","in_person":true,"description":"Projekt"});
        let id=save(&db,"events",&v)?;
        let form=json!({"to":"gast@example.test","calendar":{"method":"REQUEST","event":id}});
        let (_,body)=crate::invitations::build(&store,&db,&form,&account)?.unwrap();
        let path=home.path().join("test.ics");
        crate::transfer::export(&store,"ics",&[],&path,&AtomicBool::new(false),&|_|{})?;
        let exported=std::fs::read_to_string(path)?;
        for raw in [&body,&exported] {
            assert!(raw.contains("TRANSP:TRANSPARENT"));
            assert!(raw.contains("X-MICROSOFT-CDO-BUSYSTATUS:WORKINGELSEWHERE"));
            assert!(raw.contains("X-SIONI-IN-PERSON:TRUE"));
        }
        assert!(body.contains("Teilnahme vor Ort erforderlich."));
        assert!(body.contains("Projekt"));
        assert!(in_person(&json!({"ical_raw":exported})));
        v["show_as"]="busy\r\nSUMMARY:not allowed".into();
        assert!(save(&db,"events",&v).is_err());
        assert!(validate_format(&json!({"rules":[{"field":"title","match":"Tag","color":"red"}]})).is_err());
        assert!(validate_format(&json!({"days":[{"place":"Büro"}],"rules":[{"field":"participants","match":"team","color":"#abcd00"}]})).is_ok());
        Ok(())
    }
}
