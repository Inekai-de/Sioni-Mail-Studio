use crate::{mime, store};
use anyhow::Result;
use rusqlite::params;
use serde_json::{json, Value};

fn day_start(day: &str) -> i64 {
    chrono::DateTime::parse_from_rfc3339(&format!("{day}T00:00:00+01:00"))
        .unwrap()
        .timestamp()
}

#[test]
fn periods_include_complete_results_and_keep_filters_order_and_threads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = store::Store::open(dir.path())?;
    let mut db = profile.db()?;
    let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let archive = store::folder(&db, None, "Archiv", "archive", None)?;
    let tx = db.transaction()?;
    for i in 0..135 {
        tx.execute("INSERT INTO messages(folder_id,date,source_key,unread) VALUES(?,'2026-11-17T10:00:00Z',?,?)", params![inbox,format!("today-{i}"), i%2==0])?;
    }
    for (key, date, folder) in [
        ("edge", "2026-11-16 23:00:00", inbox),
        ("yesterday", "2026-11-16T22:59:59Z", inbox),
        ("last", "2026-11-13T11:00:00Z", inbox),
        ("two", "2026-11-06T11:00:00Z", inbox),
        ("old", "2025-01-01T07:00:00Z", inbox),
        ("unknown", "", inbox),
        ("other", "2026-11-17T09:00:00Z", archive),
    ] {
        tx.execute(
            "INSERT INTO messages(folder_id,date,source_key) VALUES(?,?,?)",
            params![folder, date, key],
        )?;
    }
    tx.commit()?;
    let mut a = json!({"kind":"inbox","boundaries":{"tomorrow":day_start("2026-11-18"),
        "today":day_start("2026-11-17"),"yesterday":day_start("2026-11-16"),"week":day_start("2026-11-16"),
        "last_week":day_start("2026-11-09"),"two_weeks":day_start("2026-11-02"),"month":day_start("2026-11-01"),"last_month":day_start("2026-10-01")}});
    let groups = store::list_periods(&db, &a)?;
    let mut incremental=a.clone();
    incremental["periodPage"]=json!({"key":"today","offset":40});
    let second=store::list_periods(&db,&incremental)?;
    let today=groups.iter().find(|g|g["key"]=="today").unwrap();
    assert_eq!(second.len(),1);
    assert_eq!(second[0]["rows"].as_array().unwrap().len(),41);
    assert_eq!(second[0]["rows"][0]["id"],today["rows"][39]["id"]);
    assert_eq!(second[0]["total"],today["total"]);
    incremental["periodPage"]=json!({"key":"today","offset":120});
    assert_eq!(store::list_periods(&db,&incremental)?[0]["rows"].as_array().unwrap().len(),today["total"].as_u64().unwrap() as usize - 119);
    incremental["periodPage"]=json!({"key":"invalid","offset":40});
    assert!(store::list_periods(&db,&incremental).is_err());

    assert_eq!(
        groups
            .iter()
            .map(|g| store::s(g, "key"))
            .collect::<Vec<_>>(),
        [
            "today",
            "yesterday",
            "last_week",
            "two_weeks",
            "older",
            "undated"
        ]
    );
    assert_eq!(groups[0]["total"], 136);
    assert_eq!(groups[0]["rows"].as_array().unwrap().len(), 40);
    assert_eq!(groups[0]["rows"][0]["id"], 135);
    a["limits"] = json!({"today":0,"last_week":1});
    let collapsed = store::list_periods(&db, &a)?;
    assert_eq!(collapsed[0]["rows"], json!([]));
    assert_eq!(collapsed[0]["total"], 136);
    a["limits"] = json!({"today":140});
    a["sort"] = "oldest".into();
    let ascending = store::list_periods(&db, &a)?;
    assert_eq!(ascending[0]["key"], "older");
    let today = ascending.iter().find(|g| g["key"] == "today").unwrap();
    assert_eq!(today["rows"].as_array().unwrap().len(), 136);
    assert_eq!(today["rows"][0]["id"], 136);
    assert_eq!(today["rows"][0]["date_epoch"], day_start("2026-11-17"));
    a["unread"] = true.into();
    a["sort"] = "newest".into();
    assert_eq!(store::list_periods(&db, &a)?[0]["total"], 69);
    db.execute("INSERT INTO thread_members VALUES(1,22,1),(135,22,1)", [])?;
    db.execute("UPDATE messages SET has_attachments=1 WHERE id=1", [])?;
    a["threads"] = true.into();
    let thread = &store::list_periods(&db, &a)?[0]["rows"][0];
    assert_eq!(thread["id"], 135);
    assert_eq!(thread["thread_count"], 2);
    assert_eq!(thread["thread_attachments"], 1);
    db.execute(
        "INSERT INTO mail_attention(message_id,pinned) VALUES(1,1)",
        [],
    )?;
    assert_eq!(store::list_periods(&db, &a)?[0]["key"], "pinned");
    let scoped = json!({"scope":"[0,\"inbox\",\"\"]","key":"today","collapsed":true});
    store::save_period(&mut db, &scoped)?;
    store::save_period(
        &mut db,
        &json!({"scope":"[\"folder\",2]","key":"older","collapsed":true}),
    )?;
    store::save_period(
        &mut db,
        &json!({"collapsed":false,"scope":scoped["scope"],"key":"today"}),
    )?;
    drop(db);
    let restored = store::Store::open(dir.path())?.db()?;
    assert_eq!(
        store::summary(&restored)?["prefs"]["collapsed_mail_periods"],
        json!({"[\"folder\",2]":["older"]})
    );
    Ok(())
}

#[test]
fn list_and_reader_agree_on_files_and_embedded_images() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = store::Store::open(dir.path())?;
    let db = profile.db()?;
    let folder = store::folder(&db, None, "Posteingang", "inbox", None)?;
    for (disp, cid, listed) in [
        ("inline", "logo", false),
        ("inline", "", false),
        ("attachment", "photo", true),
        ("attachment", "", true),
    ] {
        let cid_header = if cid.is_empty() {
            String::new()
        } else {
            format!("Content-ID: <{cid}>\r\n")
        };
        let raw=format!("Subject: Foto\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=x\r\n\r\n--x\r\nContent-Type: text/plain\r\n\r\nText\r\n--x\r\nContent-Type: image/png; name=Foto.png\r\nContent-Disposition: {disp}; filename=Foto.png\r\n{cid_header}\r\nBild\r\n--x--\r\n");
        let id = mime::store_raw(&profile, &db, raw.as_bytes(), folder, None, None, None)?;
        let m = store::message(&db, id)?;
        assert_eq!(store::on(&m["has_attachments"]), listed);
        assert_eq!(store::on(&m["attachments"][0]["is_attachment"]), listed);
        assert_eq!(m["size"], raw.len());
        // Recreate the incomplete metadata retained by an older profile.
        db.execute(
            "UPDATE attachments SET is_attachment=? WHERE message_id=?",
            params![!listed, id],
        )?;
        db.execute(
            "UPDATE messages SET has_attachments=? WHERE id=?",
            params![!listed, id],
        )?;
        db.execute("INSERT INTO pending_attachment_review VALUES(?)", [id])?;
        let corrected = mime::details(&profile, &db, id)?;
        assert_eq!(store::on(&corrected["has_attachments"]), listed);
        assert_eq!(
            store::on(&corrected["attachments"][0]["is_attachment"]),
            listed
        );
        assert!(!mime::review_old_attachments(&profile, &db, None)?);
        let structure=format!("* 1 FETCH (BODYSTRUCTURE ((\"TEXT\" \"PLAIN\" NIL NIL NIL \"7BIT\" 4 1)(\"IMAGE\" \"PNG\" (\"NAME\" \"Foto.png\") {} NIL \"BASE64\" 4 NIL (\"{disp}\" (\"FILENAME\" \"Foto.png\"))) \"MIXED\" NIL NIL NIL))\r\n", if cid.is_empty(){"NIL".to_owned()}else{format!("\"<{cid}>\"")});
        let (_, imap_proto::Response::Fetch(_, items)) =
            imap_proto::parse_response(structure.as_bytes()).unwrap()
        else {
            panic!("FETCH expected")
        };
        let imap_proto::AttributeValue::BodyStructure(body) = &items[0] else {
            panic!("BODYSTRUCTURE expected")
        };
        assert_eq!(mime::structure_attachment(body), listed);
    }
    let mixed = mime::headers(b"Content-Type: multipart/mixed; boundary=x\r\n\r\n")?;
    assert!(!store::on(&mixed["attachment_known"]));
    assert!(!store::on(&mixed["has_attachments"]));
    let no_date = mime::headers(b"Subject: Alte Mail\r\n\r\n")?;
    assert_eq!(no_date["date"], Value::from(""));
    assert!(!store::on(&no_date["has_attachments"]));
    Ok(())
}

#[test]
fn favorites_persist_and_columns_sort_all_matching_messages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store::Store::open(dir.path())?;
    let mut db = store.db()?;
    let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
    let tx=db.transaction()?;
    for i in 1..=143 {
        let name=if i==143 {"Äbel".to_owned()} else {format!("Zeller {i:03}")};
        tx.execute("INSERT INTO messages(folder_id,source_key,sender,sender_name,subject,date,size,has_attachments)
            VALUES(?,?,'mail@example.test',?,?,'2026-11-18T10:00:00Z',?,?)",params![inbox,format!("sort{i}"),name,format!("Betreff {:03}",144-i),i,i==101])?;
    }
    tx.commit()?;
    let list=|sort:&str, offset:i64|store::list(&db,&json!({"folder":inbox,"sort":sort,"offset":offset}));
    assert_eq!(list("sender",0)?[0]["id"],143);
    assert_eq!(list("sender_desc",0)?[0]["id"],142);
    assert_eq!(list("size_asc",100)?[0]["id"],101);
    assert_eq!(list("subject",100)?[0]["id"],43);
    assert_eq!(list("attachment",0)?[0]["id"],101);
    let label=crate::favorites::change_label(&mut db,&json!({"op":"save","name":"Kunde","color":"#0d91be","ids":[1,143]}))?;
    let filtered=json!({"folder":inbox,"favorite_label":label,"sort":"size"});
    assert_eq!(store::list(&db,&filtered)?.len(),100);
    assert_eq!(store::list(&db,&filtered)?[0]["favorite_color"],"#0d91be");
    assert_eq!(store::selection_ids(&db,&filtered)?.len(),143);
    assert!(crate::favorites::change_label(&mut db,&json!({"op":"save","name":"KUNDE","color":"#abc012"})).is_err());
    crate::mail_sort::save(&db,&json!({"scope":"[1]","sort":"subject_desc"}))?;
    drop(db);
    let mut db=store::Store::open(dir.path())?.db()?;
    assert_eq!(store::summary(&db)?["sort_views"][0]["ordering"],"subject_desc");
    assert_eq!(store::message(&db,1)?["favorite_label"],label);
    crate::favorites::change_label(&mut db,&json!({"op":"save","id":label,"name":"Kundenpost","color":"#12fe33"}))?;
    assert_eq!(crate::workflows::status(&db,1)?["favorite_color"],"#12fe33");
    db.execute("UPDATE messages SET starred=0 WHERE id=1",[])?;
    assert_eq!(store::message(&db,1)?["favorite_label"],label);
    crate::favorites::change_label(&mut db,&json!({"op":"remove","id":label}))?;
    let remaining=store::message(&db,143)?;
    assert_eq!(remaining["starred"],1);
    assert!(remaining["favorite_label"].is_null());
    Ok(())
}

#[test]
fn favorites_exclude_trashed_mail_from_results_counts_and_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let profile = store::Store::open(dir.path())?;
    let mut db = profile.db()?;
    let local = store::folder(&db, None, "Posteingang", "inbox", None)?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'konto@example.test')", [])?;
    let inbox = store::folder(&db, Some(1), "Eingang", "inbox", Some("INBOX"))?;
    let trash = store::folder(&db, Some(1), "Gelöschte Elemente", "trash", Some("Deleted"))?;
    let subtree = store::folder(&db, None, "Papierkorb/Ablage", "custom", None)?;
    db.execute("UPDATE folders SET trash_root=id WHERE id=?", [subtree])?;
    for (key, owner, folder, sender, starred) in [
        ("old", Some(1), inbox, "angebot@example.test", false),
        ("keep", None, local, "angebot@example.test", false),
        ("remote", Some(1), trash, "angebot@example.test", false),
        ("subfolder", None, subtree, "ohne Adresse", true),
        ("gold", None, local, "manuell@example.test", true),
    ] {
        db.execute("INSERT INTO messages(source_key,account_id,folder_id,sender,subject,starred)
            VALUES(?,?,?,?,'Angebot',?)", params![key, owner, folder, sender, starred])?;
    }
    let label = crate::favorites::change_label(&mut db, &json!({
        "op":"save", "name":"Werbung", "color":"#9364a8", "ids":[1,4]
    }))?;
    let removed = crate::deletion::apply(&profile, &mut db, &json!({
        "op":"trash", "source":"selected", "folder":0, "owner":-1, "ids":[1,5]
    }))?;
    assert_eq!(removed["count"], 2);
    assert_eq!(store::selection_ids(&db, &json!({"kind":"all","favorites_only":true}))?, vec![2]);
    assert!(store::selection_ids(&db, &json!({"kind":"all","starred":true}))?.is_empty());
    assert_eq!(store::counter134(&db, &json!({"kind":"all","starred":true}))?,0);
    drop(db);
    let db = store::Store::open(dir.path())?.db()?;
    let mut search = json!({"kind":"all", "favorite_label":label, "query":"Angebot", "threads":true});
    let matches = store::list(&db, &search)?;
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0]["id"], 2);
    search["boundaries"] = json!({"tomorrow":9,"today":8,"yesterday":7,"week":6,
        "last_week":5,"two_weeks":4,"month":3,"last_month":2});
    let groups = store::list_periods(&db, &search)?;
    assert_eq!(groups.len(), 1);
    assert_eq!(groups[0]["total"], 1);
    assert_eq!(store::selection_ids(&db, &search)?, vec![2]);
    let trash_ids = |filter:&str| -> Result<Vec<i64>> {
        let mut items=store::selection_ids(&db,&json!({"kind":"trash", (filter):true}))?;
        items.sort_unstable();
        Ok(items)
    };
    assert_eq!(trash_ids("starred")?,vec![4,5]);
    assert_eq!(trash_ids("favorites_only")?,vec![1,3,4]);
    store::action(&db, 1, "move", &json!(inbox))?;
    let restored = store::list(&db, &search)?;
    assert_eq!(restored.len(), 2);
    assert!(restored.iter().any(|m| m["id"] == 1 && m["favorite_color"] == "#9364a8"));
    Ok(())
}

#[test]
fn rich_draft_roundtrip_keeps_inline_picture_and_file_separate() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let profile=store::Store::open(dir.path())?;
    let png="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO9iBu0AAAAASUVORK5CYII=";
    let path=dir.path().join("Anlage.txt");std::fs::write(&path,"Anlage")?;
    let html=r##"<div style="font-family:Georgia;color:#49378a"><h2>Einladung</h2><table><tr><td>Freitag</td></tr></table><img src="cid:testbild@example.test"><a href="https://example.org/">Termin</a></div>"##;
    let mut form=json!({"subject":"Einladung","text":"Einladung Freitag","html":html,"inline_images":[{"cid":"testbild@example.test","name":"Logo.png","data":png}],"files":[{"path":path}],"draft_id":0});
    let first=crate::compose::deliver(&profile,&form,true)?;
    let db=profile.db()?;let id=store::n(&first,"id");
    crate::attachment_guard::TEST_PROVIDER.with(|s|s.set(Some(|_,_|crate::security_providers::Scan::Checked)));
    let m=crate::mime::details(&profile,&db,id)?;
    assert_eq!(m["body_html"],html);
    crate::attachment_guard::TEST_PROVIDER.with(|s|s.set(None));
    assert!(m["cids"]["testbild@example.test"].as_str().unwrap().starts_with("data:image/png;base64,"));
    let files=m["attachments"].as_array().unwrap();
    assert_eq!(files.len(),2);assert_eq!(files[0]["is_attachment"],0);
    assert_eq!(first["file_refs"][0]["id"],files[1]["id"]);
    assert_eq!(first["file_refs"].as_array().unwrap().len(),1);
    form["draft_id"]=id.into();form["files"]=first["file_refs"].clone();
    let label=db.query_row("SELECT id FROM favorite_labels LIMIT 1",[],|r|r.get::<_,i64>(0))?;
    store::action(&db,id,"favorite",&json!(label))?;
    let next=crate::compose::deliver(&profile,&form,true)?;
    let changed=crate::mime::details(&profile,&db,store::n(&next,"id"))?;
    assert_eq!(changed["favorite_label"],label);
    assert_eq!(changed["attachments"][1]["filename"],"Anlage.txt");
    form["inline_images"][0]["data"]="bm8gaW1hZ2U=".into();
    assert!(crate::compose::deliver(&profile,&form,true).is_err());
    Ok(())
}

#[test]
fn sender_favorites_cover_history_new_arrivals_and_independent_mailboxes() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let profile=store::Store::open(dir.path())?;
    let mut db=profile.db()?;
    let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'ich@example.test')",[])?;
    let archive=store::folder(&db,Some(1),"Archiv","archive",None)?;
    for (folder,key,sender) in [
        (inbox,"one","Susi@EXAMPLE.test"),(archive,"two","Susanne <susi@example.test>"),
        (archive,"three","susi+liste@example.test"),(inbox,"unknown1","Familie"),(inbox,"unknown2","Familie")
    ] {
        db.execute("INSERT INTO messages(folder_id,source_key,sender,sender_name) VALUES(?,?,?,'Susanne')",params![folder,key,sender])?;
    }
    let color=crate::favorites::change_label(&mut db,&json!({"op":"save","name":"Familie","color":"#ab3322","ids":[1]}))?;
    let marks=|db:&rusqlite::Connection,id|crate::workflows::status(db,id);
    assert_eq!(marks(&db,2)?["favorite_color"],"#ab3322");
    assert_eq!(marks(&db,3)?["starred"],0);
    db.execute("UPDATE messages SET starred=0 WHERE id=1",[])?; // IMAP delivers an independent server flag.
    assert_eq!(store::message(&db,1)?["favorite_label"],color);
    let new=crate::mime::store_raw(&profile,&db,b"From: Susi Neu <susi@example.test>\r\nSubject: Antwort\r\n\r\nNeu",inbox,None,None,None)?;
    assert_eq!(marks(&db,new)?["favorite_label"],color);
    assert_eq!(store::selection_ids(&db,&json!({"favorite_label":color}))?.len(),3);
    let other=crate::favorites::change_label(&mut db,&json!({"op":"save","name":"Team","color":"#aa7700","ids":[2]}))?;
    assert_eq!(marks(&db,1)?["favorite_label"],other);
    assert_eq!(marks(&db,new)?["favorite_label"],other);
    store::action(&db,4,"favorite",&other)?;
    assert_eq!(marks(&db,4)?["favorite_label"],other);
    assert_eq!(marks(&db,5)?["starred"],0);
    drop(db);
    let db=store::Store::open(dir.path())?.db()?;
    assert_eq!(marks(&db,new)?["favorite_label"],other);
    store::action(&db,2,"favorite",&json!(-1))?;
    assert_eq!(marks(&db,new)?["starred"],0);
    assert_eq!(marks(&db,1)?["starred"],0);
    store::action(&db,1,"favorite",&json!(0))?;
    assert_eq!(marks(&db,new)?["starred"],1);
    assert!(marks(&db,new)?["favorite_label"].is_null());
    Ok(())
}
#[test]
fn legacy_sender_favorites_preserve_ambiguous_colors_until_an_explicit_choice() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let profile=store::Store::open(dir.path())?;
    let db=profile.db()?;
    let inbox=store::folder(&db,None,"Posteingang","inbox",None)?;
    for (i,from) in ["a@example.test","A@example.test","b@example.test","b@example.test","b@example.test","gold@example.test","GOLD@example.test"].iter().enumerate() {
        db.execute("INSERT INTO messages(folder_id,source_key,sender,starred) VALUES(?,?,?,?)",params![inbox,format!("old{i}"),from,[0,2,3,5].contains(&i)])?;
    }
    db.execute_batch("INSERT INTO message_favorites VALUES(1,1),(3,1),(4,2); DELETE FROM settings WHERE key='sender_favorites_migrated';")?;
    drop(db);
    let db=store::Store::open(dir.path())?.db()?;
    assert_eq!(crate::workflows::status(&db,2)?["favorite_label"],1);
    assert_eq!(crate::workflows::status(&db,3)?["favorite_label"],1);
    assert_eq!(crate::workflows::status(&db,4)?["favorite_label"],2);
    assert_eq!(crate::workflows::status(&db,5)?["starred"],0);
    assert_eq!(crate::workflows::status(&db,7)?["starred"],1);
    assert!(crate::workflows::status(&db,7)?["favorite_label"].is_null());
    store::action(&db,5,"favorite",&json!(3))?;
    assert_eq!(crate::workflows::status(&db,3)?["favorite_label"],3);
    assert_eq!(crate::workflows::status(&db,4)?["favorite_label"],3);
    Ok(())
}


#[test]
fn recipient_and_calendar_date_filters_match_the_displayed_mail() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let profile = store::Store::open(directory.path())?;
    let db = profile.db()?;
    let sent = store::folder(&db, None, "Gesendet", "sent", None)?;
    let same_instant = ["2026-11-18T23:55:00-04:00", "2026-11-19T05:55:00+02:00"];
    for (index, date) in same_instant.iter().enumerate() {
        db.execute(
            "INSERT INTO messages(folder_id,date,recipient,cc,bcc,source_key)
             VALUES (?,?, 'team@example.test', 'kopie@example.test', 'Gast <Gast@example.test>',?)",
            params![sent, date, format!("stand-{index}")],
        )?;
    }
    db.execute("INSERT INTO messages(folder_id,date,source_key) VALUES(?,'2026-11-22','unbeteiligt')",[sent])?;
    let local_day: String = db.query_row("SELECT date(?,'localtime')", [same_instant[0]], |r| r.get(0))?;
    for address in ["team@example.test", "kopie@example.test", "gast@example.test"] {
        let filter = json!({"folder":sent,"kind":"sent","to":address,"since":local_day,"until":local_day});
        let list = store::list(&db, &filter)?;
        assert_eq!(list.len(), 2, "Empfänger {address}");
        assert_eq!(store::selection_ids(&db, &filter)?.len(), 2);
    }
    Ok(())
}

#[test]
fn search_hides_trashed_hits_for_flat_grouped_saved_and_multiselect_views()->Result<()>{
    let dir=tempfile::tempdir()?;let store=store::Store::open(dir.path())?;let mut db=store.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'mail@example.test')",[])?;
    let inbox=store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
    let bin=store::folder(&db,Some(1),"Gelöscht","trash",Some("Deleted"))?;
    db.execute("UPDATE folders SET delimiter='.' WHERE id=?",[bin])?;
    let child=store::folder(&db,Some(1),"Alt","custom",Some("Deleted.Archived"))?;
    let local=store::folder(&db,None,"Posteingang","inbox",None)?;
    let local_bin=store::folder(&db,None,"Papierkorb","trash",None)?;
    let nested=store::folder(&db,None,"Historisches Archiv","custom",None)?;
    db.execute("UPDATE folders SET trash_root=id WHERE id=?",[nested])?;
    for (id,owner,folder) in [(1,Some(1),inbox),(2,None,local),(3,Some(1),child),(4,None,nested),(5,None,local),(6,None,local_bin)]{
        db.execute("INSERT INTO messages(id,source_key,account_id,folder_id,sender,subject) VALUES(?1,'key-'||?1,?2,?3,'abo@example.test','Suchtreffer November')",params![id,owner,folder])?;
    }
    let general=json!({"kind":"all","query":"Suchtreffer"});
    let mut before=store::selection_ids(&db,&general)?;before.sort();
    assert_eq!(before,vec![1,2,5]);
    let deleted=crate::deletion::apply(&store,&mut db,&json!({"op":"trash","source":"selected","folder":0,"owner":-1,"ids":[1,2]}))?;
    assert_eq!(deleted["count"],2);
    for filters in [general,json!({"kind":"all","from":"abo","search_active":true}),json!({"kind":"all","search_active":true}),
                    json!({"kind":"all","subject":"November","local_only":true})]{
        assert_eq!(store::selection_ids(&db,&filters)?,vec![5]);
        let shown=store::list(&db,&filters)?;assert_eq!(shown.len(),1);assert_eq!(shown[0]["id"],5);
        let mut grouped=filters.clone();grouped["threads"]=true.into();
        grouped["boundaries"]=json!({"tomorrow":9,"today":8,"yesterday":7,"week":6,"last_week":5,"two_weeks":4,"month":3,"last_month":2});
        let groups=store::list_periods(&db,&grouped)?;
        assert_eq!(groups.iter().map(|g|g["total"].as_i64().unwrap()).sum::<i64>(),1);
    }
    assert_eq!(store::list(&db,&json!({"kind":"all","folder":bin,"query":"Suchtreffer"}))?[0]["id"],1);
    store::action(&db,1,"move",&json!(inbox))?;
    drop(db);let db=store.db()?;
    assert_eq!(store::selection_ids(&db,&json!({"kind":"all","query":"Suchtreffer","account":1}))?,vec![1]);
    Ok(())
}

#[test]
fn unread_inbox_includes_the_whole_mailbox_and_keeps_counters_in_step() -> Result<()> {
    let dir=tempfile::tempdir()?;
    let profile=store::Store::open(dir.path())?;
    let mut db=profile.db()?;
    db.execute("INSERT INTO accounts(id,email) VALUES(1,'one@example.test'),(2,'two@example.test')",[])?;
    let first=store::folder(&db,Some(1),"Posteingang","inbox",Some("INBOX"))?;
    let nested=store::folder(&db,Some(1),"INBOX/Arbeit/Schule","custom",Some("INBOX/Arbeit/Schule"))?;
    let project=store::folder(&db,Some(1),"Privat/Familie","custom",None)?;
    let archived=store::folder(&db,Some(1),"Archiv","archive",None)?;
    let other=store::folder(&db,Some(2),"Posteingang","inbox",Some("INBOX"))?;
    let local=store::folder(&db,None,"Alte PST/Briefe","custom",None)?;
    let junk=store::folder(&db,Some(1),"Spam","junk",Some("Spam"))?;
    let excluded=store::folder(&db,Some(1),"Spam/Kind","custom",Some("Spam/Kind"))?;
    let local_trash=store::folder(&db,None,"Alte PST/Gelöscht","custom",None)?;
    db.execute("UPDATE folders SET imported_role='trash' WHERE id=?",[local_trash])?;
    let trash_child=store::folder(&db,None,"Alte PST/Gelöscht/Kind","custom",None)?;
    for (id,folder,account,unread) in [(1,first,Some(1),1),(2,nested,Some(1),1),(3,project,Some(1),1),
        (4,project,Some(1),0),(5,archived,Some(1),1),(6,other,Some(2),1),(7,local,None,1),
        (8,junk,Some(1),1),(9,excluded,Some(1),1),(10,trash_child,None,1),(11,project,Some(1),1)] {
        db.execute("INSERT INTO messages(id,folder_id,account_id,unread,source_key) VALUES(?,?,?,?,?)",
            params![id,folder,account,unread,format!("test-{id}")])?;
    }
    db.execute("INSERT INTO mail_attention(message_id,wake) VALUES(11,unixepoch()+86400)",[])?;
    let query=json!({"kind":"mailbox_unread","account":1,"unread":true});
    let ids=|db:&rusqlite::Connection,q:&Value| -> Result<Vec<i64>> {
        let mut result=store::selection_ids(db,q)?;result.sort_unstable();Ok(result)
    };
    assert_eq!(ids(&db,&query)?,vec![1,2,3,5]);
    assert_eq!(ids(&db,&json!({"folder":project,"unread":true}))?,vec![3]);
    assert_eq!(ids(&db,&json!({"folder":project,"unread":true,"folder_unread_report":true,"threads":true}))?,vec![3,11]);
    db.execute("INSERT INTO thread_members VALUES(1,22,1),(3,22,1)",[])?;
    assert_eq!(ids(&db,&json!({"kind":"mailbox_unread","account":1,"threads":true}))?,vec![1,2,3,5]);
    assert_eq!(ids(&db,&json!({"kind":"mailbox_unread"}))?,vec![1,2,3,5,6,7]);
    assert_eq!(ids(&db,&json!({"kind":"mailbox_unread","local_only":true}))?,vec![7]);
    assert_eq!(ids(&db,&json!({"kind":"inbox","folder":first,"account":1}))?,vec![1]);
    let snapshot_unread=|db:&rusqlite::Connection| -> Result<i64> {
        Ok(store::summary(db)?["folders"].as_array().unwrap().iter()
            .filter(|f|f["account_id"]==1).map(|f|store::n(f,"unread")).sum())
    };
    assert_eq!(snapshot_unread(&db)?,7);
    // Counts include each physical message even with conversations on or the next page still unloaded.
    let every=json!({"kind":"profile_unread","threads":true});
    assert_eq!(store::list(&db,&every)?.len(),10);
    assert_eq!(ids(&db,&every)?.len() as i64,store::summary(&db)?["folders"].as_array().unwrap().iter().map(|f|store::n(f,"unread")).sum::<i64>());
    let move_result=crate::move_rules::file(&mut db,&json!({"ids":[1,2],"folder":project}))?;
    assert_eq!(snapshot_unread(&db)?,7);
    assert!(ids(&db,&json!({"kind":"inbox","folder":first,"account":1}))?.is_empty());
    crate::move_rules::undo(&mut db,&json!({"token":move_result["token"]}))?;
    assert_eq!(ids(&db,&query)?,vec![1,2,3,5]);
    store::action_with_read_origin(&db,2,"read",&json!(true),"selection")?;
    assert_eq!(snapshot_unread(&db)?,6);
    assert_eq!(ids(&db,&query)?,vec![1,3,5]);
    let imported=store::folder(&db,None,"Lokale PST/Eingang","custom",None)?;
    db.execute("UPDATE folders SET imported_inbox=1 WHERE id=?",[imported])?;
    db.execute("INSERT INTO messages(id,folder_id,source_key,unread) VALUES(12,?,'imported-inbox',1)",[imported])?;
    db.execute("INSERT INTO folders(id,account_id,name,kind) VALUES(901,1,'Alte Kopie','inbox')",[])?;
    db.execute("INSERT INTO messages(id,account_id,folder_id,source_key,unread) VALUES(13,1,901,'old-account-copy',1)",[])?;
    let configured=json!({"kind":"account_inboxes","unread":true,"threads":true});
    assert_eq!(ids(&db,&configured)?,vec![1,6]);
    assert_eq!(store::list(&db,&configured)?.len(),2);
    let shown: i64=store::summary(&db)?["folders"].as_array().unwrap().iter().filter(|r|store::on(&r["configured_inbox"])).map(|r|store::n(r,"unread")).sum();
    assert_eq!(shown,2);
    assert!(ids(&db,&every)?.contains(&12) && ids(&db,&every)?.contains(&13));
    Ok(())
}

#[test]
fn advanced_filters_match_unicode_and_keep_punctuation_literal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = store::Store::open(dir.path())?;
    let db = store.db()?;
    let inbox = store::folder(&db, None, "Posteingang", "inbox", None)?;
    db.execute("INSERT INTO messages(folder_id,source_key,sender_name,recipient,bcc,subject,body_text)
        VALUES(?,'search-sample','MÜLLER','François <contact@example.test>','Élodie','Straße_20%','ação; MAÑANA')",[inbox])?;
    for (field, query) in [("from","müll"),("to","FRANÇOIS"),("to","E\u{301}LODIE"),("subject","STRASSE_20%"),("body","AÇÃO; mañana")] {
        let args = json!({"kind":"all",(field):query,"boundaries":{"tomorrow":8,"today":7,"yesterday":6,"week":5,"last_week":4,"two_weeks":3,"month":2,"last_month":1}});
        assert_eq!(store::list(&db,&args)?.len(),1,"{field}: {query}");
        assert_eq!(store::selection_ids(&db,&args)?.len(),1);
        assert_eq!(store::list_periods(&db,&args)?.len(),1);
    }
    assert!(store::list(&db,&json!({"subject":"strasse%20_"}))?.is_empty());
    Ok(())
}
