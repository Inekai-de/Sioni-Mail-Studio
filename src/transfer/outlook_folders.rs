use super::*;

pub(super) fn legacy_name(name:&str)->Option<bool>{
    let name=name.trim().to_lowercase();
    match name.as_str(){
        "aufgaben"|"tasks"|"kalender"|"calendar"|"kontakte"|"contacts"|"journal"|
        "notizen"|"notes"|"rss-feeds"|"rss feeds"|"rss-abonnements"|"rss subscriptions"|
        "einstellungen für unterhaltungsaktionen"|"conversation action settings"|
        "einstellungen für quicksteps"|"einstellungen für schnelle schritte"|"quick step settings"|
        "einstellungen für personenmetadaten"|"peoplecentricconversation buddies"=>Some(true),
        _ if name.starts_with("einstellungen für ") || name.ends_with(" settings")=>Some(false),
        _=>None,
    }
}
pub(super) fn eligible_path(parts:&[String],email:&str)->bool{
    parts.split_last().is_some_and(|(_,parents)|parents.iter().all(|p|{
        let v=p.to_lowercase();
        matches!(v.as_str(),"inbox"|"archive"|"archiv"|"outlook-datendatei"|"outlook data file"|"[gmail]"|"[google mail]")
            || p.eq_ignore_ascii_case(email)
    }))
}
pub(super) fn is_outbox(name:&str)->bool{matches!(name.trim().to_lowercase().as_str(),"postausgang"|"outbox")}
pub(super) fn organizer(meta:&Value)->bool{
    let name=s(meta,"name");
    if matches!(s(meta,"usage"),"organizer"|"settings"|"rss"){return true;}
    let class=s(meta,"containerClass").to_ascii_lowercase();
    if ["ipf.appointment","ipf.contact","ipf.task","ipf.journal","ipf.stickynote","ipf.configuration"]
        .iter().any(|prefix|class==*prefix || class.starts_with(&format!("{prefix}."))){return true;}
    if meta["itemType"].as_i64().is_some_and(|k|matches!(k,1|2|3|4|5|7)){return true;}
    // A real mail folder may have a name such as Kontakte. Its Outlook type wins.
    if meta["itemType"].is_number() || !class.is_empty(){
        return legacy_name(name)==Some(true) && (name.to_lowercase().starts_with("einstellungen für ") || name.to_lowercase().ends_with(" settings"));
    }
    legacy_name(name)==Some(true)
}


pub(super) fn standard_role(kind:&str)->Option<&'static str>{
    if kind=="outbox"{return Some("outbox");}
    store::FOLDERS.iter().find(|(_,k)|*k==kind).map(|(_,k)|*k)
}
pub(super) fn outbox(db:&Connection,owner:i64)->Result<i64>{
    let pick:Option<i64>=db.query_row("SELECT f.id FROM folders f WHERE f.account_id=? AND f.trash_root IS NULL
        AND (f.kind='outbox' OR (f.kind='custom' AND lower(coalesce(f.remote_name,f.name)) IN('outbox','postausgang')))
        AND f.id NOT IN(SELECT source FROM import_folder_merges) ORDER BY f.kind='outbox' DESC,f.remote_name IS NULL,f.id LIMIT 1",[owner],|r|r.get(0)).optional()?;
    let id=if let Some(id)=pick{id}else{store::folder(db,Some(owner),"Postausgang","outbox",None)?};
    db.execute("UPDATE folders SET kind='outbox' WHERE id=? AND kind<>'outbox'",[id])?;
    Ok(id)
}
