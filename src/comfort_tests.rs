use crate::{import_sync,mail_comfort,move_rules,store::{self,Store}};
use anyhow::Result;
use rusqlite::{params,Connection};
use serde_json::{json,Value};

fn profile()->Result<(tempfile::TempDir,Store,Connection)>{
    let dir=tempfile::tempdir()?;
    let store=Store::open(dir.path())?;
    let db=store.db()?;
    db.execute("INSERT INTO accounts(id,email,protocol) VALUES(1,'owner@example.test','imap'),(2,'pop@example.test','pop3')",[])?;
    Ok((dir,store,db))
}
fn mail(db:&Connection,id:i64,folder:i64,sender:&str,to:&str)->Result<()>{
    db.execute("INSERT INTO messages(id,account_id,folder_id,sender,recipient,subject,date,source_key)
        SELECT ?,account_id,id,?,?,?,datetime('now'),? FROM folders WHERE id=?",
        params![id,sender,to,format!("Nachricht {id}"),format!("test-{id}"),folder])?;
    Ok(())
}
fn location(db:&Connection,id:i64)->Result<i64>{
    Ok(db.query_row("SELECT folder_id FROM messages WHERE id=?",[id],|r|r.get(0))?)
}

#[test]
fn comfort_filing_restores_separate_origins_and_never_overrides_later_moves()->Result<()>{
    let (dir,_,mut db)=profile()?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    let archive=store::folder(&db,Some(1),"Archiv","archive",None)?;
    let other=store::folder(&db,Some(2),"Archiv","archive",None)?;
    let target=store::folder(&db,Some(1),"Projekte/NASA","custom",None)?;
    for (id,f) in [(1,inbox),(2,archive),(3,inbox),(4,other)]{mail(&db,id,f,"NASA@example.test","")?;}
    assert!(move_rules::file(&mut db,&json!({"ids":[1,4],"folder":target})).is_err());
    assert_eq!(location(&db,1)?,inbox);
    let moved=move_rules::file(&mut db,&json!({"ids":[1,2,3],"folder":target}))?;
    store::action(&db,3,"move",&json!(archive))?;store::action(&db,3,"move",&json!(target))?;
    drop(db);let reopened=Store::open(dir.path())?;let mut db=reopened.db()?;
    assert_eq!(move_rules::seed(&db,&json!({"ids":[2]}))?["recent"][0]["folder"],target);
    assert_eq!(move_rules::seed(&db,&json!({"ids":[4]}))?["recent"],json!([]));
    let undo=move_rules::undo(&mut db,&moved)?;
    assert_eq!(undo["ids"],json!([1,2]));assert_eq!(undo["skipped"],1);
    assert_eq!((location(&db,1)?,location(&db,2)?,location(&db,3)?),(inbox,archive,target));
    assert!(move_rules::undo(&mut db,&moved).is_err());
    assert_eq!(db.query_row("SELECT sum(unread) FROM messages",[],|r|r.get::<_,i64>(0))?,4);
    Ok(())
}
#[test]
fn comfort_rule_undo_distinguishes_a_new_rule_from_an_existing_rule()->Result<()>{
    let (_dir,_store,mut db)=profile()?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    let target=store::folder(&db,Some(1),"NASA","custom",None)?;
    for id in [1,2,3]{mail(&db,id,inbox,"nasa@example.test","")?;}
    let args=json!({"ids":[1],"field":"sender","value":"nasa@example.test","folder":target,"reviewed":[2]});
    let first=move_rules::apply(&mut db,&args)?;
    assert_eq!(first["ids"],json!([2,1]));
    move_rules::undo(&mut db,&first)?;
    assert!(crate::rules::list(&db)?.is_empty());
    move_rules::apply(&mut db,&args)?;
    let reused=move_rules::apply(&mut db,&json!({"ids":[3],"field":"sender","value":"nasa@example.test","folder":target,"reviewed":[]}))?;
    move_rules::undo(&mut db,&reused)?;
    assert_eq!(crate::rules::list(&db)?.len(),1);assert_eq!(location(&db,3)?,inbox);
    Ok(())
}

#[test]
fn comfort_contact_history_matches_exact_aliases_and_keeps_the_read_state()->Result<()>{
    let (_dir,_store,db)=profile()?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    let sent=store::folder(&db,Some(2),"Gesendet","sent",None)?;
    let drafts=store::folder(&db,Some(1),"Entwürfe","drafts",None)?;
    let detail=json!({"home_email":"p@example.test","work_email":"w@example.test","other_emails":["other@example.test"]});
    db.execute("INSERT INTO contacts(id,name,email,contact_details) VALUES(9,'Test','p@example.test',?)",[detail.to_string()])?;
    mail(&db,1,inbox,"P@Example.Test","")?;mail(&db,2,sent,"pop@example.test","Person <w@example.test>")?;
    mail(&db,3,sent,"pop@example.test","")?;db.execute("UPDATE messages SET bcc='Other <other@example.test>',has_attachments=1 WHERE id=3",[])?;
    mail(&db,4,inbox,"xp@example.test","")?;mail(&db,5,sent,"pop@example.test","\"p@example.test\" <different@example.test>")?;
    mail(&db,6,drafts,"owner@example.test","p@example.test")?;
    mail(&db,7,inbox,"someone@example.test","p@example.test")?;
    let first=mail_comfort::history(&db,&json!({"id":9,"limit":2}))?;
    let items=first["items"].as_array().unwrap();assert_eq!(items.iter().map(|m|m["id"].as_i64().unwrap()).collect::<Vec<_>>(),[3,2]);
    assert_eq!(first["more"],true);assert_eq!(items[0]["outgoing"],true);
    let next=mail_comfort::history(&db,&json!({"id":9,"before":items[1]}))?;
    assert_eq!(next["items"][0]["id"],1);assert_eq!(next["items"][0]["outgoing"],false);assert_eq!(next["more"],false);
    let filtered=mail_comfort::history(&db,&json!({"id":9,"attachments":true}))?;
    assert_eq!(filtered["items"].as_array().unwrap().len(),1);assert_eq!(filtered["items"][0]["id"],3);
    assert_eq!(db.query_row("SELECT sum(unread) FROM messages WHERE opened_at IS NULL",[],|r|r.get::<_,i64>(0))?,7);
    Ok(())
}

#[test]
fn comfort_pause_and_cancel_keep_new_import_items_and_accounts_separate()->Result<()>{
    let (dir,_,mut db)=profile()?;
    let target=store::folder(&db,Some(1),"NASA","custom",None)?;
    let ticket=import_sync::generation(&db,1)?;
    for id in [1,2,3]{mail(&db,id,target,"nasa@example.test","")?;}
    import_sync::remember(&db,1,Some(ticket))?;
    import_sync::change(&mut db,&json!({"account":1,"action":"pause"}))?;
    import_sync::remember(&db,2,Some(ticket))?;import_sync::request_folder(&db,target,None,"NASA")?;
    drop(db);let reopened=Store::open(dir.path())?;let mut db=reopened.db()?;
    let snapshot=mail_comfort::activities(&db)?;
    assert_eq!(snapshot["accounts"].as_array().unwrap().len(),2);
    assert_eq!(snapshot["uploads"][0]["held"],2);assert_eq!(snapshot["uploads"][0]["heldFolders"],1);
    import_sync::change(&mut db,&json!({"account":1,"action":"resume"}))?;
    assert_eq!(import_sync::status(&db)?[0]["active"],2);
    import_sync::change(&mut db,&json!({"account":1,"action":"cancel"}))?;
    import_sync::remember(&db,3,Some(ticket))?;
    db.execute("INSERT INTO mail_activity(account,started) VALUES(1,'2026-11-19T10:00:00Z')",[])?;
    drop(db);let db=Store::open(dir.path())?.db()?;
    let snapshot=mail_comfort::activities(&db)?;
    assert_eq!(snapshot["accounts"][0]["cancelled"],1);
    assert_eq!(snapshot["accounts"][0]["detail"],"Abruf durch Beenden der App unterbrochen");
    assert_eq!(snapshot["uploads"],json!([]));assert_eq!(snapshot["accounts"][0]["last_upload_action"],"cancel");
    assert_eq!(db.query_row("SELECT count(*) FROM messages",[],|r|r.get::<_,i64>(0))?,3);
    assert_eq!(db.query_row("SELECT sum(enabled) FROM accounts",[],|r|r.get::<_,i64>(0))?,2);
    Ok(())
}
#[test]
fn comfort_mailbox_color_and_rolling_search_survive_restart()->Result<()>{
    let (dir,_,db)=profile()?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",None)?;
    let other=store::folder(&db,Some(2),"Posteingang","inbox",None)?;
    for (id,f,age) in [(1,inbox,0),(2,inbox,29),(3,inbox,30),(4,other,1),(5,inbox,-1)] {
        mail(&db,id,f,"nasa@example.test","")?;
        db.execute("UPDATE messages SET date=datetime('now',?),has_attachments=1 WHERE id=?",params![format!("{} days",-age),id])?;
    }
    mail_comfort::color(&db,&json!({"id":1,"color":"#B8A0E6"}))?;
    assert!(mail_comfort::color(&db,&json!({"id":1,"color":"blue;"})).is_err());
    drop(db);let db=Store::open(dir.path())?.db()?;
    assert_eq!(store::account(&db,1)?["mail_color"],"#b8a0e6");
    assert_eq!(store::account(&db,2)?["mail_color"],"");
    let mut ids=store::selection_ids(&db,&json!({"account":1,"kind":"all","period_days":30,"from":"nasa","attachments":true}))?;
    ids.sort();assert_eq!(ids,[1,2]);
    assert_eq!(mail_comfort::color(&db,&json!({"id":1,"color":""}))?,Value::from(""));
    Ok(())
}

#[test]
fn appearance_is_local_to_the_profile_and_survives_reopening() -> Result<()> {
    use crate::store::UiTheme;
    use std::sync::atomic::AtomicBool;

    let (dir, store, db) = profile()?;
    let save = |theme: Value| crate::service::run(
        &store, "setting", &json!({"key":"ui_theme", "value":theme}), &AtomicBool::new(false), &|_| {},
    );
    assert_eq!(store::ui_theme(&db)?, UiTheme::Graphite);
    for (name, theme) in [("silver", UiTheme::Silver), ("stone", UiTheme::Stone), ("graphite", UiTheme::Graphite), ("midnight", UiTheme::Midnight), ("sage", UiTheme::Sage), ("dark", UiTheme::Dark), ("ultrablack", UiTheme::Ultrablack), ("amber", UiTheme::Amber), ("emerald", UiTheme::Emerald), ("copper", UiTheme::Copper), ("ocean", UiTheme::Ocean), ("arctic", UiTheme::Arctic), ("porcelain", UiTheme::Porcelain)] {
        save(json!(name))?;
        let reopened = Store::open(dir.path())?.db()?;
        assert_eq!(store::ui_theme(&reopened)?, theme);
        assert_eq!(store::summary(&reopened)?["prefs"]["ui_theme"], json!(name));
    }
    save(json!("stone"))?;
    for invalid in [json!("unknown"), json!(1), Value::Null] {
        assert!(save(invalid).is_err());
        assert_eq!(store::ui_theme(&db)?, UiTheme::Stone);
    }
    for raw in ["broken JSON", "\"unknown\""] {
        db.execute("UPDATE settings SET value=? WHERE key='ui_theme'", [raw])?;
        assert_eq!(store::ui_theme(&db)?, UiTheme::Graphite);
    }
    let (_other, _, separate) = profile()?;
    assert_eq!(store::ui_theme(&separate)?, UiTheme::Graphite);
    Ok(())
}

#[test]
fn message_preview_is_a_boolean_profile_preference_independent_of_reading_pane() -> Result<()> {
    let (dir, store, db) = profile()?;
    let set = |key: &str, value: Value| crate::service::run(&store, "setting", &json!({"key":key,"value":value}),
        &std::sync::atomic::AtomicBool::new(false), &|_| {});
    assert!(store::summary(&db)?["prefs"].get("mail_preview_text").is_none());
    set("reading_pane_enabled", json!(true))?;
    for enabled in [false, true, false] {
        set("mail_preview_text", json!(enabled))?;
        let reopened = Store::open(dir.path())?.db()?;
        let summary = store::summary(&reopened)?;
        assert_eq!(summary["prefs"]["mail_preview_text"], enabled);
        assert_eq!(summary["prefs"]["reading_pane_enabled"], true);
    }
    assert!(set("mail_preview_text", json!("false")).is_err());
    assert_eq!(store::summary(&db)?["prefs"]["mail_preview_text"], false);
    Ok(())
}

#[test]
fn mail_column_preferences_validate_and_survive_restart() -> Result<()> {
    let (dir, store, db) = profile()?;
    let set = |value: Value| crate::service::run(&store, "setting", &json!({"key":"mail_column_layout","value":value}),
        &std::sync::atomic::AtomicBool::new(false), &|_| {});
    let layout = json!({"order":["subject","from","date","size","star","attachment","category"],
        "widths":{"table":{"subject":370.25,"from":195.5},"compact":{"from":120,"subject":230}}});
    assert!(store::summary(&db)?["prefs"].get("mail_column_layout").is_none());
    set(layout.clone())?;
    let mut duplicate=layout.clone(); duplicate["order"][0]="from".into();
    let mut invalid=layout.clone(); invalid["widths"]["compact"]["from"]=(-1).into();
    assert!(set(duplicate).is_err());
    assert!(set(invalid).is_err());
    let reopened=Store::open(dir.path())?.db()?;
    assert_eq!(store::summary(&reopened)?["prefs"]["mail_column_layout"],layout);
    Ok(())
}

#[test]
fn settings_layout_137_is_validated_and_profile_local() -> Result<()> {
    use std::sync::atomic::AtomicBool;
    let (dir, store, db) = profile()?;
    let save = |value: Value| crate::service::run(
        &store, "setting", &json!({"key":"settings_layout", "value":value}), &AtomicBool::new(false), &|_| {},
    );
    for layout in ["D","C","B","A"] {
        save(json!(layout))?;
        let reopened = Store::open(dir.path())?.db()?;
        assert_eq!(store::summary(&reopened)?["prefs"]["settings_layout"],json!(layout));
    }
    for bad in [json!("X"),json!(1),Value::Null] {
        assert!(save(bad).is_err());
    }
    assert_eq!(store::summary(&db)?["prefs"]["settings_layout"],json!("A"));
    let (_other, _, separate) = profile()?;
    assert!(store::summary(&separate)?["prefs"]["settings_layout"].is_null());
    Ok(())
}
