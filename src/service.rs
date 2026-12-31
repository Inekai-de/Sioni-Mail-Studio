use crate::{
    backup, compose, mime, network, oauth, organizer, profile, rules, shown_pictures,
    store::{self, n, on, rows, s, set, setting, Store},
    transfer,
};
use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::{fs, path::Path, sync::atomic::AtomicBool};
// Both protocols use this path after their incoming and outgoing connections have been verified.
pub(crate) fn commit_verified_account(
    store:&Store,db:&mut rusqlite::Connection,data:&Value,initial:Option<&Value>,c:&AtomicBool,
    progress:&dyn Fn(Value),save_credentials:impl FnOnce(&rusqlite::Transaction<'_>,i64)->Result<()>,
)->Result<Value>{
    let mut candidate=data.clone();
    let tx = db.transaction()?;
    if initial.is_some() {
        ensure!(!c.load(std::sync::atomic::Ordering::Relaxed), "Abgebrochen.");
        ensure!(!tx.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE email=? COLLATE NOCASE)",
            [s(&candidate,"email").trim()],|row|row.get::<_,bool>(0))?,
            "Dieses Postfach ist bereits eingerichtet. Öffne den Import beim vorhandenen Konto.");
    }
    let aid = store::save_account(&tx, &candidate)?;
    save_credentials(&tx,aid)?;
    let mut restored=setting(&tx,"last_restore",Value::Null)?;
    if let Some(pending)=restored["pending_accounts"].as_array_mut() {
        let old=pending.len();
        pending.retain(|a|n(a,"id")!=aid);
        if old!=pending.len(){set(&tx,"last_restore",&restored)?;}
    }
    tx.commit()?;
    candidate["id"] = aid.into();
    if let Some(options) = initial {
        let mut options = options.clone();
        options["targetAccount"] = aid.into();
        progress(json!({"label":"Datenübernahme","phase":"prepare","accountSaved":aid}));
        // Account creation is already committed. Import errors must never prompt a second account setup.
        match transfer::import_request(store, &options, c, progress) {
            Ok(report) => candidate["initialImportResult"] = report,
            Err(error) => candidate["initialImportError"] = format!("{error:#}").into(),
        }
    }
    Ok(candidate)
}
pub fn run(
    store: &Store,
    cmd: &str,
    a: &Value,
    c: &AtomicBool,
    progress: &dyn Fn(Value),
) -> Result<Value> {
    if crate::app_lock::is_command(cmd) {return crate::app_lock::run(store,cmd,a);}
    ensure!(!store.access.status().locked, "Die App ist gesperrt.");
    crate::inbox_focus::guard(store,cmd,a)?;
    if crate::comfort28::diagnostic() && cmd.starts_with("appUpdate") && cmd!="appUpdateStatus"{bail!("Diagnosestart · Updates pausiert.")}
    if cmd.starts_with("appUpdate") { return crate::app_updates::command(store,cmd,a,progress); }
    if cmd == "licenseText" {
        let text = match s(a, "section") {
            "freeware" => include_str!("../LICENSE"),
            "third-party" => include_str!("../THIRD_PARTY_NOTICES.md"),
            _ => bail!("Unbekannter Lizenzbereich."),
        };
        return Ok(Value::from(text));
    }
    let mut db = store.db()?;
    let id = n(a, "id");
    let table = s(a, "table");
    let selected = || -> Vec<i64> {
        a["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_i64)
            .collect()
    };
    Ok(match cmd {
        "daily132" => crate::daily::command(store,&mut db,a,c)?,
        "planning133" => crate::planning133::command(store,&db,a,c)?,
        "graph132" => crate::daily::publish(store,&db,a,c)?,
        "seriesEdit" => crate::series::edit(&mut db,a)?,
        "ruleFileExport" | "ruleFilePreview" | "ruleFileImport" => crate::rule_files::run(&mut db,cmd,a)?,
        "dispatchOptions" => crate::dispatch_rules::options(&db)?,
        "setDispatchOptions" => crate::dispatch_rules::save(&db,a)?,
        "reportPhishing" => crate::dispatch_rules::report(store,&db,a)?,
        "taskBlocks" => crate::task_blocks::command(&mut db,a)?,
        "archiveTools" => crate::archive_tools::command(&mut db,a)?,
        "reportLog" => crate::report_log::query(&db,a)?,
        "eventTemplates" => crate::event_templates::manage(&mut db,a)?,
        "deliveryTips" => crate::delivery_tips::command(store,&db,a,c)?,
        "sentTools" => crate::sent_tools::command(store,&db,a,c)?,
        "linkCards" => crate::link_cards::command(store,&db,a,c)?,
        "ldapBook" => crate::ldap_book::command(&db,a,c)?,
        "carddavShare" => {crate::inbox_focus::require_online(&db)?;crate::dav::share::command(store,a,c)?},
        "orgBook" => crate::org_book::command(store,&db,a,c)?,
        "calendarDelegates" => crate::calendar_delegates::command(store,&db,a,c)?,
        "meetingChat" => crate::meeting_chat::command(store,&db,a,c)?,
        "msTeamsGuests" => crate::ms_calendar::meet::guests(store,&db,a)?,
        "workGraph" => crate::work_graph::command(store,&db,a,c)?,
        "reactions" => crate::reactions::command(store,&mut db,a,c)?,
        "folderPane" => crate::sidebar_order::options(&mut db,a)?,
        "meetingReview" => crate::meeting_extras::review(&mut db,a)?,
        "eventContext" => crate::event_context::related(&db, id)?,
        "profileControl" => crate::profile::control(store, &db, a)?,
        "eventHistory" |
        "calendarDelete" | "calendarBatch" | "calendarUndo" => crate::calendar_actions::command(&mut db,cmd,a)?,
        "setInboxFocus" => crate::inbox_focus::set(&db,a)?,
        "resumeOffline" => crate::inbox_focus::resume(store,c,progress)?,
        "holidayPreview" => crate::holidays::preview(a)?,
        "holidayImport" => crate::holidays::import(&mut db,a)?,
        "outlookPreview" | "outlookRead" | "oftSave" | "oftList" | "oftDelete" | "oftDraft" | "oftExport" => crate::outlook_files::command(store, &db, cmd, a)?,
        "calendarBooks" => crate::calendar_books::catalog(&db)?,
        "teamBooks" => crate::calendar_books::team_books::change(&mut db,a)?,
        "reorderCalendar" => crate::calendar_books::reorder(&mut db,a)?,
        "calendarRemovalInfo" => crate::calendar_moves::removal_info(&db,s(a,"key"))?,
        "removeLocalCalendar" => crate::calendar_moves::remove(&mut db,a)?,
        "moveCalendarEvent" => crate::calendar_moves::move_event(&mut db,a)?,
        "changeCalendar" => crate::calendar_books::change(&mut db,a)?,
        "shareTick" => crate::calendar_transport::tick(store,a,c)?,
        "shareStatus"|"shareWork"|"shareRecords"|"shareInvite"|"shareChange"|"sharePublish"|"shareProblem" => crate::calendar_share::run(store,cmd,a)?,
        "mailboxStorage" => crate::mailboxes::storage(&db)?,
        "selectionIds" => json!(store::selection_ids(&db, a)?),
        "deletionPlan" => crate::deletion::plan(&db, a)?,
        "restoreTrash" => crate::trash_restore::restore(&mut db, a)?,
        "applyDeletion" => crate::deletion::apply(store, &mut db, a)?,
        "recentServerReads" => store::recent_server_reads(&db,id,a)?.into(),
        "restoreServerReads" => store::restore_server_reads(&mut db,id,&a["items"])?.into(),
        "readStatus" => store::read_status(&db, id)?,
        "navigationHistory" | "rememberMail" | "rememberSearch" | "clearHistory" =>
            crate::mail_navigation::run(&mut db,cmd,a)?,
        "markDisplayedRead" => {
            let revision = a["revision"].as_i64().context("Lesestatus der Nachricht fehlt.")?;
            store::record_open(&mut db,id,revision,s(a,"view"))?.into()
        }
        "setImapReadMode" => {
            let mode = match a["mode"].as_str() {
                Some("local") => "local",
                Some("send" | "incoming" | "sync") => "send",
                None if a["local"].is_boolean() => if on(&a["local"]) { "local" } else { "send" },
                _ => anyhow::bail!("Ungültige Auswahl für den IMAP-Lesestatus."),
            };
            let local = mode == "local";
            let _access = crate::protocol_switch::exclusive(store, id, c)?;
            let tx = db.transaction()?;
            ensure!(tx.execute("UPDATE accounts SET local_read_status=?,protect_incoming=1 WHERE id=? AND protocol='imap'", params![local,id])? == 1,
                "Dieses IMAP-Postfach ist nicht mehr verfügbar.");
            if local {
                tx.execute("UPDATE messages SET sync_state='synced' WHERE account_id=?1 AND sync_state='pending'
                    AND id IN (SELECT message_id FROM remote_operations WHERE account_id=?1 AND operation='flag_unread')
                    AND NOT EXISTS(SELECT 1 FROM remote_operations WHERE message_id=messages.id AND operation<>'flag_unread')", [id])?;
                tx.execute("DELETE FROM remote_operations WHERE account_id=? AND operation='flag_unread'", [id])?;
            }
            tx.commit()?;
            Value::Null
        }
        "markFolderRead" => {
            let ids = crate::mailboxes::mark_read(&db, a, c)?;
            json!({"count":ids.len(),"ids":ids})
        }
        "setMailSort" => { crate::mail_sort::save(&db,a)?; Value::Null }
        "favoriteLabel" => crate::favorites::change_label(&mut db, a)?,
        "reorderSidebar" => crate::sidebar_order::move_item(&mut db, a)?,
        "favoriteFolder" => {
            crate::folder_navigation::favorite(&db, a)?;
            Value::Null
        }
        "signatureFor" => {
            ensure!(id > 0, "Ungültiges Postfach.");
            setting(&db, &format!("signature_{id}"), json!({}))?
        }
        "snapshot" => {
            let mut v = if on(&a["withoutSignatures"]) { store::window_summary(&db, false)? } else { store::summary(&db)? };
            v["root"] = store.root.to_string_lossy().as_ref().into();
            if let Some(dir)=profile::portable_directory()? {
                let dir=dir.canonicalize()?;
                v["portable_location"]=if store.root==dir {"root"} else if store.root==dir.join("Daten") {"legacy"} else {"explicit"}.into();
            }
            v["version"] = env!("SIONI_DISPLAY_VERSION").into();
            v["recoveryWarning201"]=(crate::vault20::enabled(&store.root)&&!store.root.join(".dbkey201.json").is_file()).into();
            v
        }
        "reminderStatus" => {
            crate::planning::reminders(&db, chrono::Utc::now().timestamp(), on(&a["claim"]))?
        }
        "calendarPopupItems" => crate::planning::calendar_popup_items(&db, chrono::Utc::now().timestamp())?,
        "presentCalendarReminders" => { crate::planning::acknowledge_popup(&db,a)?; Value::Null }
        "syncReminders" => crate::planning::sync_reminders(&db, a)?.into(),
        "changeReminder" => {
            crate::planning::change_reminder(&db, a)?;
            Value::Null
        }
        "processMeetingReplies" => crate::planning::process_replies(store, &db)?.into(),
        "people18"=>crate::conversations::people18(&db,id)?,
        "watchReply" => {
            crate::conversations::watch18(&db,id,s(a,"due"),&a["people"])?;
            Value::Null
        }
        "conversation" => crate::conversations::members(&db, id, n(a, "offset"))?.into(),
        "indexPage" => {
            let indexed = crate::conversations::backfill(store, &db)?;
            let remaining = mime::review_old_attachments(store,&db,None)?;
            (if remaining { 32 } else { indexed }).into()
        }
        "attention" => crate::productivity::marks(&db, id)?,
        "previewEml" => mime::reading::preview_eml(&db,Path::new(s(a,"path")))?,
        "inspectMail" => mime::reading::inspect(store,&db,id)?,
        "previewAttachment" => crate::attachment_preview::open(store,&db,a)?,
        "desk15" => crate::desk15::run(&mut db,a)?,
        "studio16" => crate::studio16::run(store,&mut db,a)?,
        "attachmentList" => crate::productivity::attachments(&db,a)?.into(),
        "forwardMessages" => crate::forwarded_messages::prepare(store, &db, a)?,
        "selectionAttachments" => crate::attachment_selection::for_messages(store,&db,&selected())?,
        "loadSelectionAttachments" => {
            network::body(store,id,c)?;
            crate::attachment_selection::for_messages(store,&db,&[id])?
        }
        "reuseAttachments" => crate::attachment_selection::for_compose(store,&db,a)?,
        "reuseAttachment" => crate::pdf_search::reuse(store,&db,a)?,
        "pdfIndexNext" => if a["status26"]==true {crate::pdf_search::progress26(&mut db,a)?}else{crate::pdf_search::next(store,&mut db)?},
        "pdfIndexPages" => crate::pdf_search::commit(&mut db,a)?,
        "usualSender" => compose::comfort::usual_sender(&db, a)?.into(),
        "composeDroppedFiles" => compose::comfort::dropped_files(a)?.into(),
        "contactDirectory" => crate::reply_contacts::directory(&db)?.into(),
        "contactLists" => crate::productivity::lists(&db)?.into(),
        "saveContactList" => crate::productivity::save_list(&db, &a["data"])?.into(),
        "contactListTools" if a["merge26"].is_string()=>crate::contact_details::merge26(&mut db,a)?,
        "contactListTools" => crate::productivity::list_tools(&db,a)?,
        "deleteContactList" => {crate::productivity::delete_list(&db,id)?;Value::Null}
        "inboxCleanup" => crate::inbox_cleanup::command(&mut db, a)?,
        "receiptDecision" | "recipientHints" => crate::mail_receipts::command(store, &db, cmd, a)?,
        "mailMerge" | "mailMergeRecipients" => crate::mail_merge::run(store, cmd, a, c, progress)?,
         "inviteRules" | "saveInviteRules" => crate::invite_policy::rules_command(&mut db,cmd,a)?,
        "mailPollRemind" | "mailPollExport" | "mailPollList" | "mailPollCreate" | "mailPollClose" | "mailPollDelete" => crate::mail_polls::run(store,&mut db,cmd,a,c,progress)?,
        "offlineStatus" => crate::offline_mail::inspect(&db,a)?,
        "offlineFetch" => crate::offline_mail::request(store,a,c,progress)?,
        "offlinePolicy" => crate::offline_mail::save_policy(&db,a)?,
        "sharedAccount" => crate::shared_accounts::command(store,&db,a,c)?,
        "mailPolicy" => crate::mail_policy::command(&db,a)?,
        "sharedFolders" | "sharedRights" | "changeSharedRights" | "openSharedFolder" => crate::shared_mail::command(store, &db, cmd, a, c)?,
        "queueSend" => crate::outbox::enqueue(store, a)?,
        "dispatchMail" => crate::outbox::dispatch(store)?,
        "changeDispatch" => {
            crate::outbox::change(&db, id, s(a, "op"), n(a, "due"))?;
            Value::Null
        }
        "mail14"=>store::v14::command(&db,a,selected())?,
        "counts139" => store::views139::counts(&db,a)?,
        "list" => {
            let mut rows = store::views139::query(&db,a,false)?;
            for row in &mut rows{store::v14::info(&db,row,a)?;}
            if on(&a["priority139"]){for row in &mut rows{store::views139::priority(store,&db,row);}}
            crate::contact_photo::attach_senders(store, &db, rows.iter_mut())?;
            rows.into()
        }
        "messageNote" => crate::message_notes::body(&db,id)?.into(),
        "saveMessageNote" => {crate::message_notes::save(&mut db,id,s(a,"before"),s(a,"body"))?; Value::Null}
        "messageNotes" => crate::message_notes::list(&db,s(a,"query"),n(a,"offset"),26)?.into(),
        "workspaceSearch" => store::workspace_search(&db,a)?,
        "inlineRead" => {
            let (text,html,options):(String,String,String)=db.query_row(
                "SELECT body,html,options FROM inline_replies WHERE message=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
            ).optional()?.unwrap_or_else(|| (String::new(),String::new(),"{}".into()));
            if on(&a["options"]) {json!({"text":text,"html":html,"options":serde_json::from_str::<Value>(&options)?})}
            else if on(&a["rich"]) {json!({"text":text,"html":html})} else {text.into()}
        }
        "inlineWrite" => {
            let next=(s(a,"text"),s(a,"html"));
            let before=(s(a,"before"),s(a,"beforeHtml"));
            ensure!(next.0.len()<=2*1024*1024,"Der Antworttext ist zu lang.");
            let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let (body,html,options):(String,String,String)=tx.query_row(
                "SELECT body,html,options FROM inline_replies WHERE message=?",[id],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))
            ).optional()?.unwrap_or_else(|| (String::new(),String::new(),"{}".into()));
            let next_opts=a.get("options").map(Value::to_string).unwrap_or_else(||options.clone());
            ensure!(next_opts.len()<=256*1024 && a.get("options").is_none_or(Value::is_object),"Ungültige Antwortoptionen.");
            let before_opts=a.get("beforeOptions").map(Value::to_string).unwrap_or_else(||options.clone());
            let current=(body.as_str(),html.as_str(),options.as_str());
            ensure!(current==(before.0,before.1,before_opts.as_str()) || current==(next.0,next.1,next_opts.as_str()),
                "Die Antwort wurde in einem anderen Fenster geändert. Öffne die Mail erneut.");
            if next==("","") && next_opts=="{}" {
                tx.execute("DELETE FROM inline_replies WHERE message=?",[id])?;
            } else {
                tx.execute("INSERT INTO inline_replies(message,body,html,options) VALUES(?,?,?,?) ON CONFLICT(message)
                    DO UPDATE SET body=excluded.body,html=excluded.html,options=excluded.options",params![id,next.0,next.1,next_opts])?;
            }
            tx.commit()?; Value::Null
        }
        "automaticBackupStatus" => crate::automatic_backup::status(store)?,
        "configureAutomaticBackup" => crate::automatic_backup::configure(store,a)?,
        "automaticBackup" => crate::automatic_backup::run(store,on(&a["force"]),c,progress)?,
        "listPeriods" => {
            let mut groups = store::views139::query(&db,a,true)?;
            if on(&a["priority139"]){for row in groups.iter_mut().filter_map(|g|g["rows"].as_array_mut()).flatten(){store::views139::priority(store,&db,row);}}
            for row in groups.iter_mut().filter_map(|g|g["rows"].as_array_mut()).flatten(){store::v14::info(&db,row,a)?;}
            let rows = groups.iter_mut().filter_map(|g| g["rows"].as_array_mut()).flatten();
            crate::contact_photo::attach_senders(store, &db, rows)?;
            groups.into()
        }
        "setMailPeriod" => { store::save_period(&mut db, a)?; Value::Null }
        "inspectLinks" => crate::protection::inspect_links(a)?,
        "saveOriginalEml" => {
            transfer::eml::save(store, &db, id, Path::new(s(a,"path")), c)?;
            Value::Null
        }
        #[cfg(windows)]
        "revealOriginalEml" => {
            let path = Path::new(s(a,"path"));
            transfer::eml::validate_name(path)?;
            ensure!(path.is_file(), "Die gerade gespeicherte Maildatei ist nicht mehr verfügbar.");
            crate::security_providers::show_saved_file(path)?;
            Value::Null
        }
        "originalHeaders" => mime::original_headers(store, &db, id, c)?.into(),
        "pgpKeys" => crate::openpgp::keyring(store, &db, n(a, "account"))?,
        "pgpBind" => {
            crate::openpgp::bind(store, &db, a)?;
            Value::Null
        }
        "pgpGenerate" => crate::openpgp::create(store, &db, a)?.into(),
        "pgpImport" => {
            crate::openpgp::import(store, Path::new(s(a, "path")))?;
            Value::Null
        }
        "pgpExport" => {
            crate::openpgp::export(store, a)?;
            Value::Null
        }
        "smimeRead" => { crate::network::body(store,id,c)?; crate::smime::read(store,&db,id)? },
        "smimeKeys"|"smimeBind"|"smimeCertInfo"|"smimeCertSave"|"smimeForget"|"smimeOwnImport" => crate::smime::settings(&db,a,cmd)?,
        "pgpRead" => crate::openpgp::read(store, &db, id)?,

        "exportFreeBusy" => {
            crate::meetings::free_busy(Path::new(s(a, "path")), a)?;
            Value::Null
        }
        "availabilityData" => crate::calendar_share::availability(&db,a)?,
        "savePlannedMeeting" => crate::meetings::save_planned(&mut db,a)?.into(),
        "meetingAudience" => crate::meetings::targeted::preview(&db,a)?,
        "queueMeetingAudience" => crate::meetings::targeted::queue(store,&mut db,a)?,
        "meetingDetails" => crate::meetings::details(&db, id)?,
        "applyMeeting" => crate::meetings::apply(
            store,
            &db,
            crate::invitations::CalendarFile::from_args(a, "id"),
            s(a, "op"),
        )?
        .into(),
        "followInvitation" => crate::invite_policy::follow(store,&db,a)?,
        "invitation" => crate::invitations::preview(
            store,
            &db,
            crate::invitations::CalendarFile::from_args(a, "id"),
        )?,
        "importInvitation" => crate::invitations::import(
            store,
            &db,
            crate::invitations::CalendarFile::from_args(a, "id"),
        )?
        .into(),
        "message" => mime::details(store, &db, id)?,
        "followupDay" => crate::workflows::day(&db, n(a, "account"))?.into(),
        "mailMarks" => crate::workflows::status(&db, id)?,
        "comfort28"=>crate::comfort28::run(&db,a)?,
        "eml28"=>transfer::eml::copy28(store,&db,a,c)?,
        "quickSteps" => crate::workflows::steps(&db)?.into(),
        "saveQuickStep" => crate::workflows::save_step(&db, &a["data"])?.into(),
        "deleteQuickStep" => {
            crate::workflows::delete_step(&db, id)?;
            Value::Null
        }
        "preview14"=>crate::workflows::simulate14(&mut db,id,selected())?,
        "applyQuickStep" => crate::workflows::run_step(&mut db, id, selected())?.into(),
        "body" => {
            network::body(store, id, c)?;
            mime::details(store, &db, id)?
        }
        "images" => shown_pictures::load(store, &db, a)?,
        "shownPictures" => shown_pictures::get(store, &db, a)?,
        "imageChunk" => shown_pictures::chunk(store, &db, a)?,
        "trust" => {
            let addr = s(a, "email").trim().to_lowercase();
            ensure!(
                store::valid_email(&addr),
                "Bitte die genaue Absenderadresse angeben."
            );
            let tx = db.transaction()?;
            let mut list = setting(&tx, "mail_image_senders", json!([]))?
                .as_array()
                .cloned()
                .unwrap_or_default();
            list.retain(|v| v.as_str().is_none_or(|v| !v.eq_ignore_ascii_case(&addr)));
            if !on(&a["remove"]) {
                list.push(addr.into());
            }
            let v = json!(list);
            set(&tx, "mail_image_senders", &v)?;
            tx.commit()?;
            v
        }
        "restoreNoticeSeen" => { db.execute("DELETE FROM settings WHERE key='restore_notice'", [])?; Value::Null }
        "setting" => {
            let k = s(a, "key");
            if matches!(k, "keep_declined_meetings" | "archive_answered_invites" | "auto_decline_invites") {
                return crate::invite_policy::setting(&mut db,k,&a["value"]);
            }
            let allowed = matches!(
                k,
                "options134" | "manual_backup_password_protected" | "calendar_mini_months" | "month_kw27" | "week_start27" | "calendar_mini_weeks" | "desktop_options" | "settings_layout" | "ui_theme" | "mail_image_mode"
                    | "planner_tasks_visible" | "support_contact" | "swipe_actions" | "online_rooms" | "event_view222" | "planner_grid" | "work_offline" | "focused_inbox"
                    | "mail_search" | "writing_assist" | "reading_pane_enabled" | "mail_preview_text" | "reading_zoom"
                    | "read_mark_mode"
                    | "default_sender"
                    | "favorite_subject_color" | "favorite_row_stripe"
                    | "my_day"
                    | "conversation_view"
                    | "mail_sort"
                    | "mail_date_groups"
                    | "auto_page_mail" | "mail_column_layout"
                    | "undo_seconds"
                    | "spam_level"
                    | "category_colors"
                    | "folder_colors" | "pinned_categories" | "contact_labels" | "row_styles"
                    | "compose_style" | "compose_format"
                    | "auto_reply_contacts"
                    | "bd_pop3_mode"
                    | "attachment_reminder"
                    | "birthday_reminders"
                    | "reminders_enabled"
                    | "reminder_sound"
                    | "auto_meeting_replies"
                    | "sync_enabled"
                    | "sync_minutes"
                    | "inline_reply" | "inline_reply_height" | "reading_pane_list_width"
                    | "offline_bodies"
                    | "guard_windows"
                    | "guard_attachments"
                    | "guard_links"
                    | "guard_sort"
                    | "spam_enabled"
                    | "notes"
                    | "saved_searches" | "views139"
                    | "categories"
                    | "collapsed_folders"
            ) || k
                .strip_prefix("signature_")
                .is_some_and(|v| v.parse::<i64>().is_ok());
            if k == "ui_language" { return crate::language::Language::save(&db, &a["value"]); }
            ensure!(allowed, "Unbekannte Einstellung.");
            if k == "reading_zoom" { ensure!(matches!(a["value"].as_u64(),Some(60..=200)), "Ungültige Größe."); }
            if k == "manual_backup_password_protected" { ensure!(a["value"].is_boolean(),"Ungültige Auswahl."); }
            if k == "event_view222" {ensure!(matches!(s(a,"value"),"default"|"compact"|"expanded"),"Ungültige Terminansicht.");}
            if k == "settings_layout" { ensure!(matches!(s(a,"value"), "A" | "B" | "C" | "D"), "Ungültige Auswahl."); }
            if k == "ui_theme" {
                serde_json::from_value::<store::UiTheme>(a["value"].clone()).context("Unbekanntes Farbschema.")?;
            }
            if k == "read_mark_mode" {
                ensure!(matches!(s(a,"value"), "open" | "manual"), "Ungültige Auswahl für den Lesestatus.");
            }
            if k == "compose_format" { ensure!(matches!(s(a,"value"),"plain"|"html"),"Ungültiges Nachrichtenformat."); }
            if k == "mail_search" {
                let v=&a["value"];
                ensure!(v.as_object().is_some_and(|o|o.len()==4) &&
                    matches!(s(v,"scope"),"account"|"folder"|"all") &&
                    ["trash","top","files"].iter().all(|&key|v[key].is_boolean()),"Ungültige Auswahl.");
            }
            if k == "writing_assist" {
                let v=&a["value"];
                ensure!(v.as_object().is_some_and(|o|o.len()==4 || (o.len()==5 && v["complete"].is_boolean())) &&
                    ["spell","correct","capital"].iter().all(|&key|v[key].is_boolean()) &&
                    v["pairs"].as_str().is_some_and(|pairs|pairs.encode_utf16().count()<=4096 &&
                        pairs.lines().all(|line|line.trim().is_empty() || line.split_once('=').is_some_and(|(key,text)|
                            !key.trim().is_empty() && key.trim().chars().all(char::is_alphabetic) && !text.trim().is_empty()))),
                    "Ungültige Auswahl.");
            }
            if k == "compose_style" {
                let style=&a["value"];
                let color=s(style,"color");
                ensure!(matches!(s(style,"family"),"Segoe UI"|"Arial"|"Calibri"|"Verdana"|"Georgia"|"Times New Roman"|"Courier New")
                    && matches!(n(style,"points"),8|10|12|14|18|24|36) && color.len()==7 && color.starts_with('#') && color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit),"Ungültige Standardschrift.");
            }
            if matches!(k,"inline_reply_height"|"reading_pane_list_width") {
                ensure!(matches!(a["value"].as_u64(),Some(1..=16384)), "Ungültige Größe.");
            }
            if k=="planner_tasks_visible" {ensure!(a["value"].is_boolean(),"Ungültige Auswahl.");}
            if k=="support_contact" {
                ensure!(a["value"].as_str().is_some_and(|v|v.is_empty() || crate::store::valid_email(v)), "Bitte eine gültige E-Mail-Adresse eingeben.");
            }
            if k=="swipe_actions" {
                let v=&a["value"];
                ensure!(v.as_object().is_some_and(|o|o.len()==2) &&
                    ["left","right"].iter().all(|side|matches!(s(v,side),"off"|"archive"|"read"|"trash")),
                    "Ungültige Auswahl.");
            }
            if k=="online_rooms" {crate::meeting_extras::validate_rooms(&a["value"])?;}
            if k=="planner_grid" {
                let v=&a["value"];
                crate::time_buffers::validate_week(v)?;
                crate::organizer::validate_format(v)?;
                let days=v["days"].as_array().context("Ungültige Arbeitswoche.")?;
                let valid=|text:&str| text.len()==5 && chrono::NaiveTime::parse_from_str(text,"%H:%M").is_ok();
                ensure!(matches!(v["step"].as_u64(),Some(5|10|15|30|60))
                    && matches!(v["breaks"].as_u64(),Some(0|5|10|15))
                    && (v["long22"].is_null()||matches!(v["long22"].as_u64(),Some(0|5|10|15)))
                    && (v["late22"].is_null()||v["late22"].is_boolean())
                    && days.len()==7 && days.iter().any(|d| d["active"]==true)
                    && days.iter().all(|d| {
                        let start=d["start"].as_str().unwrap_or("");
                        let end=d["end"].as_str().unwrap_or("");
                        d["active"].is_boolean() && valid(start) && valid(end) && (d["active"]==false || start<end)
                    }),"Wähle mindestens einen Arbeitstag und prüfe die Arbeitszeiten.");
            }
            if k=="calendar_mini_months" {ensure!(matches!(a["value"].as_u64(),Some(0..=2)),"Ungültige Monatsansicht.");}
            if k=="week_start27"{ensure!(a["value"].as_u64().is_some_and(|x|x<7),"Ungültiger Wochenstart.");}
            if k=="calendar_mini_weeks" || k=="month_kw27" {ensure!(a["value"].is_boolean(),"Ungültige Monatsansicht.");}
            if k=="desktop_options" { crate::desktop_settings::Options::from_value(&a["value"])?; }
            if k=="spam_level"{ensure!(matches!(s(a,"value"),"low"|"normal"|"high"),"Unbekannte Filterstufe.");}
            if matches!(k,"folder_colors"|"pinned_categories"|"contact_labels"|"row_styles") {
                ensure!(store::organization::valid(k,&a["value"]), "Ungültige Auswahl.");
            }
            if k=="category_colors"{let colors=a["value"].as_object().context("Ungültige Kategoriefarben.")?;ensure!(colors.len()<=512 && colors.values().all(|v|v.as_str().is_some_and(|s|s.len()==7 && s.starts_with('#') && s.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit))),"Ungültige Kategoriefarbe.");}
            if k == "bd_pop3_mode" { ensure!(matches!(s(a,"value"),"auto"|"on"|"off"), "Ungültige Spamfilter-Einstellung."); }
            if k=="default_sender"{
                let account=a["value"].as_i64().context("Ungültiges Standardpostfach.")?;
                ensure!(account==0 || db.query_row("SELECT EXISTS(SELECT 1 FROM accounts WHERE id=? AND enabled<>0)",[account],|r|r.get::<_,bool>(0))?,"Bitte ein aktives Postfach wählen.");
                if account>0 && crate::shared_accounts::linked(&db,account)? {
                    crate::shared_accounts::parent(&db,&store::account(&db,account)?)?.context("Bitte ein aktives Postfach wählen.")?;
                    ensure!(db.query_row("SELECT send_mode<>'none' FROM shared_accounts WHERE account=?",[account],|r|r.get::<_,bool>(0))?,"Bitte ein aktives Postfach wählen.");
                }
            }
            if k=="views139"{ensure!(a["value"].is_object()&&a["value"].to_string().len()<=8_388_608,"Ungültige Ansicht.");}
            if k == "mail_column_layout" {
                let value = &a["value"];
                let columns = ["star","attachment","from","subject","category","date","size"];
                let order = value["order"].as_array().context("Ungültige Spaltenanordnung.")?;
                ensure!(order.len()==columns.len() && columns.iter().all(|id| order.iter().any(|v| v.as_str()==Some(*id))), "Ungültige Spaltenanordnung.");
                let widths = value["widths"].as_object().context("Ungültige Spaltenbreiten.")?;
                ensure!(widths.iter().all(|(mode, values)| {
                    matches!(mode.as_str(), "table" | "compact") && values.as_object().is_some_and(|w| w.iter().all(|(id, size)| {
                        columns.contains(&id.as_str()) && (mode=="table" || matches!(id.as_str(), "from" | "subject"))
                            && size.as_f64().is_some_and(|n| n>0.0 && n<=32768.0)
                    }))
                }), "Ungültige Spaltenbreiten.");
            }
            if matches!(k,"mail_preview_text"|"inline_reply") { ensure!(a["value"].is_boolean(), "Ungültige Vorschaueinstellung."); }
            if k=="birthday_reminders"{ensure!(a["value"].is_boolean(),"Ungültige Geburtstagseinstellung.");}
            if matches!(k, "favorite_subject_color" | "favorite_row_stripe") { ensure!(a["value"].is_boolean(), "Ungültige Favoritenanzeige."); }
            if k == "auto_reply_contacts" { ensure!(a["value"].is_boolean(), "Ungültige Kontakteinstellung."); }
            if k == "mail_image_mode" {
                ensure!(
                    matches!(s(a, "value"), "always" | "trusted" | "never"),
                    "Unbekannte Bildeinstellung."
                )
            }
            if k=="offline_bodies" && !on(&a["value"]) {
                let tx=db.unchecked_transaction()?;
                set(&tx,k,&a["value"])?;
                tx.execute("DELETE FROM offline_mail_images",[])?;
                tx.commit()?;
            } else { set(&db, k, &a["value"])?; }
            a["value"].clone()
        }
        "markSelectionRead" => {
            let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let changed=store::mark_batch_read(&tx,&selected(),"selection",c)?;
            tx.commit()?;
            json!({"count":changed.len()})
        }
        "action" => {
            let ids = selected();
            let tx = db.transaction()?;
            let saved14=if ids.len()>1 && matches!(s(a,"op"),"move"|"archive"|"inbox"|"read"|"category"|"followup"){Some((ids.clone(),store::v14::before(&tx,&ids)?))}else{None};
            let reading=s(a,"op")=="read" && on(&a["value"]);
            let unopened=if reading {tx.query_row("SELECT count(*) FROM messages m
                WHERE m.id IN (SELECT value FROM json_each(?)) AND m.unread=1 AND m.opened_at IS NULL", [serde_json::to_string(&ids)?],|r|r.get::<_,usize>(0))?} else {0};
            let mut files = vec![];
            for id in ids {
                if s(a, "op") == "purge" {
                    files.extend(mime::file_references(&tx, id)?);
                }
                store::action(&tx, id, s(a, "op"), &a["value"])?;
            }
            if let Some((ids,old))=saved14{store::v14::remember(&tx,&ids,old)?;}
            tx.commit()?;
            if !files.is_empty() {
                mime::remove_unreferenced(store, &db, &files)?;
            }
            if reading {json!({"unopened":unopened})} else {Value::Null}
        }
        "folder" => crate::mailboxes::create(&db, a)?.into(),
        "changeFolder" => {
            crate::mailboxes::change(&db, a)?;
            Value::Null
        }
        "syncFolders" => {
            let _use=crate::protocol_switch::using(store,id)?;
            let account = store::account(&db, id)?;
            if s(&account,"protocol")=="pop3" {return Ok(json!({"issues":[]}));}
            ensure!(
                on(&account["enabled"]) && !on(&setting(&db, "demo_mode", json!(false))?),
                "Das Postfach ist offline."
            );
            let mut conn = network::connect_saved(store,&account)?;
            let mut issues = vec![];
            crate::mailboxes::flush(&db, &mut conn, id, c, &mut issues)?;
            let _ = conn.logout();
            json!({"issues":issues})
        }
        "contactPhoto" => crate::contact_photo::picture(&db,id,s(a,"key"))?,
        "eventById" => organizer::event_by_id(&db,id)?,
        "organizer" if table=="contacts" && on(&a["summary"]) => organizer::contact_cards(&db)?.into(),
        "organizer" => organizer::list(&db, table)?.into(),
        "feeds" => crate::feeds::list(&db)?.into(),
        "feedItems" => crate::feeds::items(&db, a)?.into(),
        "feedItem" => store::one(&db, "SELECT * FROM feed_items WHERE id=?", [id])?,
        "saveFeed" => crate::feeds::add(&db, a)?.into(),
        "removeFeed" => {
            db.execute("DELETE FROM feeds WHERE id=?", [id])?;
            Value::Null
        }
        "markFeedItem" => {
            let col = if s(a, "flag") == "star" {
                "starred"
            } else {
                "unread"
            };
            db.execute(
                &format!("UPDATE feed_items SET {col}=? WHERE id=?"),
                params![on(&a["value"]), id],
            )?;
            Value::Null
        }
        "syncFeed" => crate::feeds::sync(&db, id, c)?,
        "feedOpml" => crate::feeds::opml(&db, Path::new(s(a, "path")), on(&a["import"]))?.into(),
        "msTeamsDefault" => crate::ms_calendar::teams_default(&db,a)?,
        "msCalendarLogin" => crate::ms_calendar::login(store,a,c)?,
        "msCalendarInstall" => crate::ms_calendar::install(store,a)?,
        "msCalendarRange" => crate::ms_calendar::range(store,a,&std::sync::atomic::AtomicBool::new(false))?,
        "msScheduleAccounts" => crate::ms_calendar::schedule::accounts(store,&db)?,
        "msGetSchedule" => crate::ms_calendar::schedule::lookup(store,a)?,
        "calendarQueue" => crate::dav::offline::list(&db)?,
        "resumeCalendar" => crate::dav::offline::resume(store,c,a)?,
        "cancelCalendarChange" => crate::dav::offline::cancel(&db,a)?,
        "davSources" => crate::dav::sources(&db)?.into(),
        "saveDav" => crate::dav::save_source(store, &a["data"])?.into(),
        "disconnectDav" => {
            crate::dav::disconnect(store, id)?;
            Value::Null
        }
        "syncDav" => crate::dav::sync(store, id, c, progress)?,
        "saveItem" if matches!(table, "contacts" | "events" | "tasks") => {
            let reminder = if table == "events" {
                crate::calendar_books::validate_assignment(&db,&a["data"])?;
                let data=&a["data"];
                if let Some(value)=data.get("second_minutes").filter(|v| !v.is_null()){
                    let minutes=value.as_i64().context("Bitte die zweite Erinnerung prüfen.")?;
                    ensure!((0..=10080).contains(&minutes) && Some(minutes)!=data["reminder_minutes"].as_i64(),"Bitte zwei verschiedene Erinnerungszeiten wählen.");
                }
                crate::planning::event_minutes(data)?
            } else {
                None
            };
            let saved = crate::dav::save_item(store, table, &a["data"])?;
            if table == "events" && a["data"].get("reminder_minutes").is_some() {
                let remote:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM dav_links l JOIN dav_objects o ON o.id=l.object JOIN ms_calendars m ON m.source=o.source WHERE l.kind='events' AND l.item=? AND NOT EXISTS (SELECT 1 FROM offline_calendar q WHERE q.object=l.object))",[saved],|r|r.get(0))?;
                crate::planning::save_event_reminder(&db,saved,if remote {None}else{reminder})?;
            }
            if table == "events" {
                let data=&a["data"];
                if data.get("second_minutes").is_some() || data.get("source_message").is_some() {
                    let tx=db.unchecked_transaction()?;
                    tx.execute("INSERT OR IGNORE INTO event_details(event) VALUES(?)",[saved])?;
                    if data.get("source_message").is_some() {
                        tx.execute("UPDATE event_details SET source_message=(SELECT id FROM messages WHERE id=?) WHERE event=?",params![data["source_message"].as_i64(),saved])?;
                    }
                    if data.get("second_minutes").is_some() {
                        let changed=tx.execute("UPDATE event_details SET second_minutes=?1 WHERE event=?2 AND second_minutes IS NOT ?1",params![data["second_minutes"].as_i64(),saved])?;
                        if changed>0 {tx.execute("UPDATE calendar_revision SET version=version+1 WHERE id=1",[])?;}
                    }
                    tx.commit()?;
                }
            }
            saved.into()
        }
        "deleteItem" if matches!(table, "contacts" | "events" | "tasks") => {
            crate::dav::delete_when(store, table, id, s(a, "dav_etag"),on(&a["offline_calendar"]))?;
            Value::Null
        }
        "saveItem" if table=="rules" && n(a,"moveMessage")>0 =>
            rules::save_with_filing(&mut db, &a["data"], n(a,"moveMessage"))?,
        "saveItem" if table == "rules" => {
            let tx=db.unchecked_transaction()?;
            let saved=organizer::save(&tx,table,&a["data"])?;
            tx.commit()?;
            saved.into()
        }
        "saveItem" => organizer::save(&db, table, &a["data"])?.into(),
        "deleteItem" => {
            organizer::delete(&db, table, id)?;
            Value::Null
        }
        "learnWanted" => rules::learn_wanted(&mut db,&selected())?,
        "train" => {
            rules::mark(&db, &[id], on(&a["spam"]), false)?;
            Value::Null
        }
        "syncMarked" => {
            ensure!(
                !on(&setting(&db, "demo_mode", json!(false))?),
                "Demoprofil ist offline."
            );
            network::sync_marked(store, &selected(), c, progress)?
        }
        "correctSpam" if on(&a["selected_only"]) => rules::correct_spam_scope(&mut db,&selected(),s(a,"destination"),true)?,
        "correctSpam" => rules::correct_spam(&mut db,&selected(),s(a,"destination"))?,
        "similarSpam" => crate::spam_similarity::page(&db,&selected(),a)?,
        "applySimilarSpam" => crate::spam_similarity::apply(&mut db,&selected(),a)?,
        "spamPlan" | "spamCorrectionPlan" => rules::spam_plan(&db,&selected(),cmd=="spamPlan")?,
        "applySpamPlan" | "applySpamCorrection" => rules::apply_spam_plan(&mut db,a,cmd=="applySpamPlan")?,
        "markSpam" => rules::mark(&db, &selected(), on(&a["spam"]), true)?,
        "spamSender" => {
            let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            rules::sender_rule(&tx, n(a, "owner"), s(a, "address"), a["blocked"].as_bool())?;
            tx.commit()?;
            Value::Null
        }
        "senderDirectory" => crate::sender_directory::page(&mut db,a)?,
        "allowSpamSender" => crate::safe_senders::allow_spam_sender(&mut db,n(a,"id"))?,
        "safeSources" => crate::safe_senders::for_message(&db, n(a,"id"))?,
        "setSafeSource" => crate::safe_senders::change(&mut db, a)?,
        "mailContentPolicy" => crate::images::content_policy(&db,n(a,"id"))?,
        "spamInfo" => {
            let model = setting(&db, "spam_model", json!({}))?;
            let patterns: i64=db.query_row("SELECT count(*) FROM learned_patterns WHERE spam=1",[],|r|r.get(0))?;
            let mut info = json!({"spam":n(&model,"spam_docs"),"ham":n(&model,"ham_docs"),"patterns":patterns});
            if !on(&a["summary"]) {
                info["senders"]=json!(rows(&db,"SELECT owner,address,blocked FROM spam_senders UNION ALL SELECT -1,source,1 FROM global_sender_rules WHERE kind='address' AND blocked=1 ORDER BY owner,address",[])?);
                info["safe_sources"]=json!(rows(&db,"SELECT owner,kind,source FROM mail_trusted_sources ORDER BY owner,kind,source",[])?);
            }
            info
        }
        "mailboxColor" => crate::mail_comfort::color(&db,a)?,
        "contactHistory" => crate::mail_comfort::history(&db,a)?,
        "activityStatus" => crate::mail_comfort::activities(&db)?,
        "fileMail" => crate::move_rules::file(&mut db,a)?,
        "undoFiling" => crate::move_rules::undo(&mut db,a)?,
        "moveRuleSeed" => crate::move_rules::seed(&db,a)?,
        "moveRulePreview" => crate::move_rules::preview(&db,a)?,
        "applyMoveRule" => crate::move_rules::apply(&mut db,a)?,
        "ruleOrder" => { rules::reorder(&db, id, s(a, "direction"))?; Value::Null }
        "ruleRun" => {
            let r = rules::list(&db)?
                .into_iter()
                .find(|v| n(v, "id") == id)
                .context("Regel fehlt")?;
            rules::run(&db,&r,on(&a["apply"]))?
        }
        "discover" => {
            let mut config = network::discovery(s(a, "email"), s(a, "provider"));
            if let Some(provider) = oauth::provider(&config) {
                config["oauthConfigured"] = oauth::registration_ready(store, provider)?.into();
            }
            config
        }
        "switchDefaults" => crate::switch_access::defaults(store,n(a,"account"))?.into(),
        "imapSwitchPreview" | "imapSwitch" => match crate::imap_switch::run(store,a,c,progress,cmd=="imapSwitchPreview") {
            Err(_) if c.load(std::sync::atomic::Ordering::Acquire) => json!({"cancelled":true}),
            result => result?,
        },
        "popSwitchPreview" => crate::protocol_switch::preview(&db,n(a,"account"))?,
        "popSwitch" => match crate::protocol_switch::run(store,a,c,progress) {
            Err(_) if c.load(std::sync::atomic::Ordering::Acquire) => json!({"cancelled":true}),
            result=>result?,
        },
        "account" => {
            let candidate = a["data"].clone();
            let previous = n(&candidate, "id");
            let known=if previous>0 {previous} else {use rusqlite::OptionalExtension; db.query_row("SELECT id FROM accounts WHERE email=? COLLATE NOCASE",[s(&candidate,"email").trim()],|r|r.get(0)).optional()?.unwrap_or(0)};
            let _use=crate::protocol_switch::using(store,known)?;
            crate::shared_accounts::check_edit(&db,known,&candidate)?;
            let initial = a.get("initialImport").filter(|value| !value.is_null());
            if let Some(options) = initial {
                ensure!(options.is_object(), "Ungültige Zielpostfachauswahl.");
                ensure!(known == 0, "Dieses Postfach ist bereits eingerichtet. Öffne den Import beim vorhandenen Konto.");
            }
            let password = s(a, "password");
            let is_oauth = s(&candidate, "auth_type") == "oauth2";

            let mut grant = None;
            let saved = if previous > 0 {
                Some(store::account(&db, previous)?)
            } else {
                None
            };
            let split=saved.as_ref().filter(|old|!s(old,"pop_secret_key").is_empty() || !s(old,"imap_secret_key").is_empty());
            ensure!(s(&candidate,"protocol")!="pop3" || !is_oauth || split.is_some(),"Für POP3 ein Passwort oder App-Passwort verwenden.");
            if let Some(old)=split {
                ensure!(["imap_host","imap_port","imap_security"].iter().all(|k|old[*k]==candidate[*k]),"Die Empfangsdaten haben sich geändert. Bitte die Kontoeinstellungen erneut öffnen.");
            }
            let same_server = saved.as_ref().is_some_and(|old| {
                ["imap_host", "smtp_host", "username", "email", "auth_type"]
                    .iter()
                    .all(|k| s(old, k).eq_ignore_ascii_case(s(&candidate, k)))
            });
            if is_oauth && (on(&a["authorize"]) || !same_server) {
                let value = oauth::authorize(store, &candidate, &a["registration"], c)?;
                grant = Some(value);
            }
            let new_secret = if let Some(g) = &grant {
                s(g, "access_token").to_owned()
            } else if is_oauth && same_server {
                oauth::access(store, saved.as_ref().unwrap())?
            } else if !password.is_empty() {
                password.to_owned()
            } else if same_server {
                network::credential(store, saved.as_ref().unwrap())?
            } else {
                bail!("Für diesen Server bitte das Passwort neu eingeben.")
            };
            let mut incoming_key = None;
            let mut incoming_secret = None;
            if let Some(old)=split {
                let id = n(old,"id").to_string();
                let key=crate::switch_access::receive_key(old);
                let typed=a["receivePassword"].as_str().filter(|v|!v.is_empty()).unwrap_or(s(a,"imapPassword"));
                let saved=profile::secret(&store.root,&key)?.map(zeroize::Zeroizing::new);
                let base=profile::secret(&store.root,&id)?.map(zeroize::Zeroizing::new);
                let follows_primary=key==id || (!is_oauth && crate::switch_access::common_identity(old) &&
                    (saved.is_none() || saved.as_deref()==base.as_deref()));
                let receive=if !typed.is_empty() {typed} else if follows_primary && !is_oauth {&new_secret}
                    else {saved.as_ref().map(|v|v.as_str()).context("Für dieses Postfach fehlt eine gespeicherte Anmeldung.")?};
                if s(old,"protocol")=="pop3" {crate::pop3::verify(old,receive)?;}
                else {network::connect(old,receive)?.logout()?;}
                ensure!(network::smtp(&candidate,&new_secret)?.test_connection()?,"SMTP-Verbindung fehlgeschlagen.");
                if !is_oauth && receive==new_secret && (follows_primary || !typed.is_empty()) {
                    incoming_key=Some(id);
                } else if !typed.is_empty() {
                    incoming_key=Some(format!("{}:{}:{}",s(old,"protocol"),previous,uuid::Uuid::new_v4()));
                    incoming_secret=Some(zeroize::Zeroizing::new(typed.to_owned()));
                }
            } else {network::verify(&candidate, &new_secret)?;}
            commit_verified_account(store,&mut db,&candidate,initial,c,progress,|tx,aid| {
                let primary=aid.to_string();
                let oauth_key=format!("oauth:{aid}");
                let oauth_data=grant.map(|g|zeroize::Zeroizing::new(g.to_string()));
                let mut updates=Vec::new();
                if let Some(g)=&oauth_data {updates.push((oauth_key.as_str(),Some(g.as_str())));}
                else if !is_oauth && !password.is_empty() {updates.push((primary.as_str(),Some(password)));}
                if let Some(key)=incoming_key.as_deref() {
                    if let Some(receive)=incoming_secret.as_ref(){updates.push((key,Some(receive.as_str())));}
                    let column=if s(&candidate,"protocol")=="pop3" {"pop_secret_key"} else {"imap_secret_key"};
                    tx.execute(&format!("UPDATE accounts SET {column}=? WHERE id=?"),params![key,aid])?;
                    crate::switch_access::remember(tx,&store::account(tx,aid)?)?;
                }
                if !updates.is_empty(){profile::save_secrets(&store.root,&updates)?;}
                Ok(())
            })?
        }
        "deleteAccount" => {
            let _use=crate::protocol_switch::using(store,id)?;
            crate::shared_accounts::check_detach(&db,id)?;
            let keys=rows(&db,"SELECT secret_key AS k FROM protocol_endpoints WHERE account=?1 UNION SELECT pop_secret_key FROM accounts WHERE id=?1 UNION SELECT imap_secret_key FROM accounts WHERE id=?1",[id])?;
            let tx = db.transaction()?;
            tx.execute("DELETE FROM remote_operations WHERE account_id=?", [id])?;
            tx.execute("DELETE FROM settings WHERE key='default_sender' AND value=?",[id.to_string()])?;
            tx.execute(
                "DELETE FROM settings WHERE key=?",
                [format!("signature_{id}")],
            )?;
            tx.execute("DELETE FROM settings WHERE key IN(SELECT 'draft_extra_'||id FROM messages WHERE account_id=?)",[id])?;
            tx.execute("DELETE FROM accounts WHERE id=?", [id])?;
            tx.commit()?;
            profile::save_secret(&store.root, &id.to_string(), None)?;
            profile::save_secret(&store.root, &format!("oauth:{id}"), None)?;
            crate::work_graph::remove_account(store,id)?;
            for key in keys { if !s(&key,"k").is_empty(){profile::save_secret(&store.root,s(&key,"k"),None)?;} }
            Value::Null
        }
        "sync" => {
            ensure!(
                !on(&setting(&db, "demo_mode", json!(false))?),
                "Demoprofil ist offline."
            );
            let accounts = crate::shared_accounts::sync_accounts(&db,id,on(&a["automatic"]))?;
            let attempted=accounts.len();
            let mut failed=0usize;
            let mut issues = Vec::new();
            let mut count = 0;
            let mut matched = 0;
            let mut arrivals = crate::desktop_settings::Arrival::default();
            for a in accounts {
                if c.load(std::sync::atomic::Ordering::Relaxed) {
                    break;
                }
                let account=n(&a,"id");
                let report=|mut event:Value|{
                    event["activity"]=if event["importUploadAccount"].is_number(){"upload"}else{"receive"}.into();
                    event["account"]=account.into();
                    progress(event);
                };
                if db.execute("INSERT INTO mail_activity(account,started) SELECT id,? FROM accounts WHERE id=?
                    ON CONFLICT(account) DO UPDATE SET started=excluded.started",params![store::now(),account])?==0 {continue;}
                report(json!({"label":format!("Verbinde mit {}",s(&a,"email"))}));
                let result=network::sync(store, &a, c, &report);
                let notices=|v:&Value|v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(" · ");
                let (received,detail,upload_detail)=match &result{
                    Ok(value)=>(n(value,"imported"),notices(value.get("receive_issues").unwrap_or(&value["issues"])),notices(&value["upload_issues"])),
                    Err(error)=>(0,error.to_string(),String::new()),
                };
                let cancelled=c.load(std::sync::atomic::Ordering::Relaxed);
                db.execute("INSERT INTO mail_activity(account,received,detail,finished,cancelled,upload_detail)
                    SELECT id,?,?,?,?,? FROM accounts WHERE id=? ON CONFLICT(account) DO UPDATE SET
                    received=excluded.received,detail=excluded.detail,finished=excluded.finished,cancelled=excluded.cancelled,upload_detail=excluded.upload_detail,started=''",
                    params![received,detail,store::now(),cancelled,upload_detail,account])?;
                progress(json!({"account":account,"activity":"finished","received":received,"detail":detail,"cancelled":cancelled}));
                match result {
                    Ok(r) => {
                        count += n(&r, "imported");
                        matched += n(&r, "matched");
                        if let Some(summary) = r.get("arrivals") { arrivals.merge(serde_json::from_value(summary.clone())?); }
                        issues.extend(r["issues"].as_array().into_iter().flatten().cloned());
                    }
                    Err(e) => {failed+=1;issues.push(format!("{}: {e:#}", s(&a, "email")).into());}
                }
            }
            if arrivals.count>0 { progress(json!({"desktopMail":arrivals})); }
            json!({"count":count,"matched":matched,"attempted":attempted,"failed":failed,"issues":issues,"cancelled":c.load(std::sync::atomic::Ordering::Relaxed)})
        }
        "send" if a["calendar"].is_object() => {
            let mut form = a.clone();
            form["due"] = chrono::Utc::now().timestamp().into();
            if !form["token"].is_string() {
                form["token"] = uuid::Uuid::new_v4().to_string().into();
            }
            crate::outbox::enqueue(store, &form)?
        }
        "send" => crate::dispatch_rules::direct(store,&db,a)?,
        "draft" => compose::deliver(store,a,true)?,
        "guardLink" => crate::protection::link(&db,a,true)?,
        "configureAuthService" => {crate::sender_identity::configure(&db,a)?;Value::Null}
        "securityProviders" => json!({"authServices":store::rows(&db,"SELECT owner,host FROM mailbox_auth_services WHERE endpoint=(SELECT imap_host FROM accounts WHERE id=owner)",[])?,"windows":crate::security_providers::inventory(),"amsi":crate::security_providers::amsi_status(),"scanner":crate::mail_scanner::status(&db)?}),
        "configureLocalScanner" => {crate::mail_scanner::configure(&db,a)?;Value::Null}
        "securityTick" => crate::mail_scanner::tick(store,&db)?.into(),
        "link" => {
            profile::external(s(a, "url"))?;
            Value::Null
        }
        "saveAttachment" | "saveProtectedAttachment" | "saveMailFileCopy" => {
            let batch = cmd == "saveMailFileCopy";
            let private = cmd == "saveProtectedAttachment" || (batch && a["part"].is_i64());
            if batch {
                let allowed: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM messages m WHERE m.id=?
                    AND m.body_state='full' AND NOT EXISTS(SELECT 1 FROM mail_file_notices w WHERE w.message=m.id
                    AND w.filename='' AND w.reason='Vom Virenschutz gesperrt'))",[n(a,"message")],|row|row.get(0))?;
                ensure!(allowed,"Der Inhalt dieser Mail ist nicht verfügbar.");
            }
            let (name, bytes) = if private {
                anyhow::ensure!(!batch || id == n(a,"message"), "Anhang gehört zu einer anderen Nachricht.");
                let (name, bytes) = crate::openpgp::attachment(store, &db, id, n(a,"part"))?;
                crate::attachment_guard::private_action(&db,id,&name,&bytes)?;
                (name, bytes)
            } else {
                let (name, source) = mime::attach_path(store, &db, id)?;
                let owner:i64=db.query_row("SELECT message_id FROM attachments WHERE id=?",[id],|row|row.get(0))?;
                anyhow::ensure!(!batch || owner == n(a,"message"), "Anhang gehört zu einer anderen Nachricht.");
                let bytes=crate::attachment_guard::read_file(&source)?;
                crate::attachment_guard::for_action(&db,owner,&name,&bytes)?;
                (name, bytes)
            };
            let path = Path::new(s(a,"path"));
            if batch {
                let prefix=s(a,"prefix24");
                anyhow::ensure!(prefix.len()<=80 && prefix.bytes().all(|c|c.is_ascii_alphanumeric()||b"@._ -".contains(&c)),"Namensmuster prüfen.");
                let target=if prefix.is_empty(){name}else{format!("{prefix} - {name}")};
                crate::security_providers::save_attachment_copy(path,&target,bytes.as_slice())?.into()
            }
            else {crate::security_providers::save_attachment(path,&name,bytes.as_slice())?; Value::Null}
        }
        "importFindings" => store::rows(&db,"SELECT seq,kind,folder,subject,reason FROM import_findings WHERE run=? AND seq>? ORDER BY seq LIMIT 50",params![s(a,"run"),n(a,"after")])?.into(),
        "import" => transfer::import_request(store,a,c,progress)?,
        "copyPopArchive" => transfer::copy_request(store,a,c,progress)?,
        "exportMailboxes" if !a["format"].is_null() && a["format"]!="zip" => transfer::interchange(store,a,c,progress)?,
        "exportMailboxes" => transfer::export_boxes(store,a,c,progress)?,
        "mailboxReviewAccounts" => transfer::review_accounts(&mut db)?,
        "popImportReview" => crate::pop_import::review(&mut db,n(a,"account"),c)?,
        "popImportRepair" => crate::pop_import::repair(store,&mut db,a,c)?,
        "mailboxFolderReview" => transfer::review(&mut db,a)?,
        "restoreOutlookFolder" => transfer::unhide(&db,a)?,
        "mailboxMergePreview" => transfer::account_preview(&mut db,n(a,"account"),on(&a["outerArchive"]))?,
        "mergeMailboxFolders" => transfer::merge_account(store,a,c,progress)?,
        "importUploadStatus" => crate::import_sync::status(&db)?,
        "changeImportUpload" => crate::import_sync::change(&mut db,a)?,
        "localImportArchives" => transfer::archives(&db)?.into(),
        "localImportPreview" => transfer::assignment_preview(&db,n(a,"root"))?,
        "assignLocalArchive" => transfer::assign(store,a,c,progress)?,
        "mailImportTargets" => transfer::suggestions(&db,&a["sources"])?,
        "mailImportSources" if a["paths"].is_array() => json!({"mailboxes":transfer::multiple_files(&a["paths"])?}),
        "mailImportSources" => transfer::import_sources_request(Path::new(s(a,"path")),s(a,"backupPassword"),c)?,
        "pstExportInfo" => transfer::pst_export_info(&db)?,
        "mailboxList" => transfer::mailbox_list(&db,on(&a["pop"]))?,
        "outlookChoices" => transfer::outlook_choices()?,
        "outlookContactFolders" => crate::outlook::contact_folders(c,progress)?,
        "importContacts" => transfer::contact_import::import(store,a,c,progress)?,
        "outlookStores" => crate::outlook::stores()?,
        "export" => transfer::export(
            store,
            s(a, "format"),
            &selected(),
            Path::new(s(a, "path")),
            c,
            progress,
        )?,
        "backupProtection" => json!(backup::encrypted(Path::new(s(a,"path"))).map_err(backup::import_error)?),
        "backupInfo" => backup::preview_with_progress(store, Path::new(s(a, "path")), s(a, "password"), c, progress).map_err(backup::import_error)?,
        "exportProfile" if on(&a["years22"]) => {
            ensure!(!on(&a["configuration"]),"Vollsicherung erforderlich");
            backup::with_years22(store,Path::new(s(a,"path")),s(a,"password"),c,progress)?
        },
        "exportProfile" => backup::export_profile(
            store,
            Path::new(s(a, "path")),
            s(a, "password"),
            on(&a["configuration"]),
            c,
            progress,
        )?,
        "backup" => backup::backup(
            store,
            Path::new(s(a, "path")),
            s(a, "password"),
            c,
            progress,
        )?,
        "restore" => backup::stage_with_progress(store, Path::new(s(a, "path")), s(a, "password"), c, progress).map_err(backup::import_error)?,
        "moveData" => {
            ensure!(
                profile::portable_directory()?.is_none() && !on(&setting(&db,"demo_mode",json!(false))?),
                "Ein portables Profil wird mit seinem Programmordner verschoben."
            );
            let dest = Path::new(s(a, "path"));
            fs::create_dir_all(dest)?;
            let dest = dest.canonicalize()?;
            crate::profile::ensure_main_move(store, &dest)?;
            ensure!(
                !dest.starts_with(&store.root)
                    && !store.root.starts_with(&dest)
                    && dest.read_dir()?.next().is_none(),
                "Bitte einen separaten leeren Zielordner wählen."
            );
            let pref = profile::preferences_path()?;
            let mut v = profile::read_json(&pref)?;
            v["pending_move"] = json!({"source":store.root,"destination":dest,"token":uuid::Uuid::new_v4().to_string()});
            profile::write_json(&pref, &v)?;
            json!({"restart":true})
        }
        "locations" => {
            let base = dirs::config_dir()
                .context("Benutzerprofil fehlt")?
                .join("Thunderbird/Profiles");
            let mut paths = vec![];
            if let Ok(dirs) = fs::read_dir(base) {
                for p in dirs.flatten() {
                    if p.path().is_dir() {
                        paths.push(p.path())
                    }
                }
            }
            json!(paths)
        }
        _ => bail!("Unbekannte Aktion: {cmd}"),
    })
}

#[cfg(test)]
mod personal_workspace_tests {
    use super::*;
    #[test]
    fn updating_an_inline_reply_keeps_the_existing_plain_draft() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let store=Store::open(dir.path())?;
        let db=store.db()?;
        let folder=store::folder(&db,None,"Posteingang","inbox",None)?;
        let id=mime::store_raw(&store,&db,b"From: team@example.test\r\nSubject: Test\r\n\r\nTermin",folder,None,None,None)?;
        db.execute_batch("ALTER TABLE inline_replies DROP COLUMN html")?;
        db.execute("INSERT INTO inline_replies(message,body) VALUES(?,?)",params![id,"Grüße\nChris"])?;
        drop(db);
        let updated=Store::open(dir.path())?;
        let draft=super::run(&updated,"inlineRead",&json!({"id":id,"rich":true}),&AtomicBool::new(false),&|_|{})?;
        assert_eq!(draft,json!({"text":"Grüße\nChris","html":""}));
        Ok(())
    }
    #[test]
    fn reply_edits_event_source_and_workspace_search() -> Result<()> {
        let dir=tempfile::tempdir()?;let store=Store::open(dir.path())?;let db=store.db()?;
        let folder=store::folder(&db,None,"Posteingang","inbox",None)?;
        let id=mime::store_raw(&store,&db,b"From: team@example.test\r\nSubject: Schulprojekt\r\n\r\nTermin",folder,None,None,None)?;
        let run=|cmd:&str,args:Value|super::run(&store,cmd,&args,&AtomicBool::new(false),&|_|{});
        run("setting",json!({"key":"inline_reply","value":false}))?;
        assert_eq!(run("snapshot",json!({}))?["prefs"]["inline_reply"],false);
        run("inlineWrite",json!({"id":id,"before":"","text":"Danke!"}))?;
        assert!(run("inlineWrite",json!({"id":id,"before":"alt","text":"überschreiben"})).is_err());
        assert_eq!(run("inlineRead",json!({"id":id}))?,"Danke!");
        let html="<b>Danke!</b>";
        let rich=json!({"id":id,"before":"Danke!","text":"Danke!","html":html});
        run("inlineWrite",rich.clone())?;
        run("inlineWrite",rich)?;
        assert_eq!(run("inlineRead",json!({"id":id,"rich":true}))?,json!({"text":"Danke!","html":html}));
        assert!(run("inlineWrite",json!({"id":id,"before":"Danke!","text":"Danke!","html":"<i>Danke!</i>"})).is_err());
        run("setting",json!({"key":"inline_reply_height","value":336}))?;
        run("setting",json!({"key":"reading_pane_list_width","value":360}))?;
        let prefs=run("snapshot",json!({}))?["prefs"].clone();
        assert_eq!(prefs["inline_reply_height"],336);
        assert_eq!(prefs["reading_pane_list_width"],360);
        let data=json!({"title":"Schulprojekt","start":"2026-11-30T14:00","end":"2026-11-30T14:30","reminder_minutes":15,"second_minutes":1440,"source_message":id});
        let event=run("saveItem",json!({"table":"events","data":data}))?;
        assert!(event.as_i64().is_some());
        let copy=run("organizer",json!({"table":"events"}))?.as_array().unwrap().iter().find(|r|r["id"]==event).unwrap().clone();
        assert_eq!((copy["second_minutes"].as_i64(),copy["source_message"].as_i64()),(Some(1440),Some(id)));
        db.execute("INSERT INTO tasks(title) VALUES('Schulprojekt')",[])?;
        db.execute("INSERT INTO contacts(name,email) VALUES('Schulprojekt','team@example.test')",[])?;
        let groups=run("workspaceSearch",json!({"query":"Schulprojekt"}))?;
        for group in ["mail","events","tasks","contacts"]{assert_eq!(groups[group].as_array().unwrap().len(),1,"{group}");}
        let mut invalid=copy.clone();invalid["second_minutes"]=15.into();
        assert!(run("saveItem",json!({"table":"events","data":invalid})).is_err());
        let bin=store::folder(&db,None,"Papierkorb","trash",None)?;
        db.execute("UPDATE messages SET folder_id=? WHERE id=?",params![bin,id])?;
        assert!(run("workspaceSearch",json!({"query":"Schulprojekt","group":"mail"}))?["mail"].as_array().unwrap().is_empty());
        db.execute("DELETE FROM messages WHERE id=?",[id])?;
        assert!(run("organizer",json!({"table":"events"}))?[0]["source_message"].is_null());
        assert_eq!(run("inlineRead",json!({"id":id}))?,"");Ok(())
    }
}

