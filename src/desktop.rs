#[path = "birthday_notice.rs"] mod birthday;
#[path = "main_window.rs"] mod main_window;
#[path = "desktop_notice.rs"] mod desktop_notice;
use crate::desktop_settings::{Arrival, CloseMode, Options as DesktopOptions};
use crate::{
    profile::ProfileLock,
    service,
    store::{n, s, Store, UiTheme},
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
        Arc, Mutex,
    },
    thread,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    window::{Window, WindowBuilder, WindowId},
};
use wry::{
    http::{Request, Response},
    NewWindowResponse, WebContext, WebView, WebViewBuilder,
};
#[path="desktop_pdf.rs"] mod pdf;
const ORIGIN: &str = "http://sioni.localhost";
type Id = WindowId;
enum Ui {
    Request(Id, Value),
    ComposeDrop(Id, u64, Value),
    ComposePicked(Id, u64, Value),
    DragReady(Id, u64, i64, crate::file_drag::Export),
    Result(Id, i64, Value),
    DraftSaved(Id, i64),
    Progress(Value),
    Changed,
    MailNoteChanged(i64),
    ThemeChanged(UiTheme),
    LanguageChanged(crate::language::Language),
    AccessChanged,
    DesktopChanged(DesktopOptions),
    OpenArrivals(u64, Vec<i64>),
    Quit(Value),
    FinishQuit(Value, Option<String>),
    ReminderTick,
    CalendarPopupDue,
    PdfReady(Id,i64),
    PdfDone(Id,i64,bool),
}
struct View {
    speech: crate::speech::Voice,
    language: crate::language::Language,
    reader_message: Option<i64>,
    print_view:bool,
    composer:bool,
    drag_paths: std::collections::HashSet<String>,
    draft_ids: std::collections::HashSet<i64>,
    reminder_popup:bool,
    import_progress:bool,
    before_lock:Option<(String,bool)>,
    last_placement: Option<main_window::Placement>,
    web: WebView,
    window: Window,
}
impl View {
    fn remember_placement(&mut self, session: &mut main_window::Session, options: &DesktopOptions) -> bool {
        let preferred = if self.reader_message.is_some() && options.remember_reader {
            &mut session.reader_placement
        } else if self.composer && options.remember_composer {
            &mut session.composer_placement
        } else {
            return false;
        };
        if self.before_lock.is_some() || !self.window.is_visible() || self.window.is_minimized() { return false; }
        main_window::Placement::for_message_window(&self.window)
            .is_some_and(|current| current.remember(&mut self.last_placement, preferred))
    }
}
struct Task {
    epoch:u64,
    wid: Id,
    ticket: i64,
    cmd: String,
    args: Value,
}
fn dialog(a: &Value) -> Result<Value> {
    let mut picker = rfd::FileDialog::new().set_title(s(a, "title"));
    if let Some(file) = a["name"].as_str() {
        picker = picker.set_file_name(file)
    }
    if let Some(ext) = a["extensions"].as_array() {
        let exts: Vec<_> = ext.iter().filter_map(Value::as_str).collect();
        if !exts.is_empty() {
            picker = picker.add_filter("Dateien", &exts);
        }
    }
    if let Some(label) = a["allFilesLabel"].as_str() {
        picker = picker.add_filter(label, &["*"]);
    }
    Ok(match s(a, "mode") {
        "save" => json!(picker.save_file()),
        "directory" => json!(picker.pick_folder()),
        "files" => json!(picker.pick_files()),
        _ => json!(picker.pick_file()),
    })
}
fn spawn_worker(
    store: Store,
    proxy: EventLoopProxy<Ui>,
    long: bool,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    latest: Arc<Mutex<HashMap<Id, i64>>>,
) -> SyncSender<Task> {
    let (tx, rx) = mpsc::sync_channel::<Task>(24);
    thread::spawn(move || {
        if long {
            unsafe {
                use windows_sys::Win32::System::Threading::*;
                SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN as i32);
            }
        }
        for job in rx {
            let Task {
                epoch,
                wid,
                ticket,
                cmd,
                args,
            } = job;
            let outdated = if matches!(cmd.as_str(), "images" | "body" | "markDisplayedRead") {
                let displayed=latest.lock().unwrap().get(&wid).copied();
                (cmd=="markDisplayedRead" && displayed.is_none()) || displayed.is_some_and(|mid|mid!=n(&args,"id"))
            } else {false};
            let no_cancel = AtomicBool::new(false);
            let current=store.access.status();
            let result = if (!crate::app_lock::allowed_locked(&cmd) && current.locked) || epoch!=current.epoch {
                Err(anyhow::anyhow!("Die App wurde inzwischen gesperrt oder die Anmeldung geändert."))
            } else if outdated {
                Ok(Value::Null)
            } else if cmd == "dragAttachment" {
                match crate::file_drag::stage(&store, &args) {
                    Ok(item) => {
                        let _ = proxy.send_event(Ui::DragReady(wid, epoch, ticket, item));
                        continue;
                    }
                    Err(e) => Err(e),
                }
            } else if cmd == "pick" {
                let picked = dialog(&args);
                if s(&args, "mode") == "files" {
                    if let Ok(files) = &picked {
                        let _ = proxy.send_event(Ui::ComposePicked(wid, epoch, files.clone()));
                    }
                }
                picked
            } else {
                service::run(
                    &store,
                    &cmd,
                    &args,
                    if long { &stop } else { &no_cancel },
                    &|mut v| {
                        if matches!(cmd.as_str(),"import"|"copyPopArchive"|"backupInfo"|"restore") || cmd=="account" && args["initialImport"].is_object() || cmd=="exportMailboxes" && args["perMailbox"]==true {
                            v["importOperation"]=true.into();
                        }
                        if matches!(cmd.as_str(),"automaticBackup"|"backup"|"exportProfile"){v["backupOperation"]=true.into();}
                        let _ = proxy.send_event(Ui::Progress(v));
                    },
                )
            };
            let changed = result.is_ok() && (cmd!="comfort28"||matches!(s(&args,"op"),"title"|"shift")) && cmd!="preview14" && (cmd!="mail14"||matches!(s(&args,"op"),"tag"|"undo"|"clean")) && (cmd!="mailPolicy" || s(&args,"op")=="save") && (cmd != "contactListTools" || s(&args,"op")=="apply") && !cmd.starts_with("appUpdate") && !crate::app_lock::is_command(&cmd)
                && (cmd != "reactions" || s(&args,"op")=="queue")
                && (cmd != "restoreTrash" || result.as_ref().is_ok_and(|v| v["ids"].as_array().is_some_and(|ids| !ids.is_empty())))
                && (cmd != "forwardMessages" || result.as_ref().is_ok_and(|value| value["draft"].is_i64()))
                && (cmd != "markDisplayedRead" || result.as_ref().is_ok_and(|value| *value == true))
                && !matches!(
                    cmd.as_str(),
                    "snapshot" | "signatureFor" | "licenseText"
                        | "navigationHistory" | "rememberMail" | "rememberSearch" | "clearHistory"
                        | "shareStatus" | "shareRecords" | "shareWork" | "shareTick" | "sharePublish" | "shareProblem"
                        | "backupInfo" | "backupProtection" | "backup" | "exportProfile" | "automaticBackup" | "configureAutomaticBackup" | "automaticBackupStatus" | "inlineRead" | "inlineWrite" | "workspaceSearch"
                        | "messageNote" | "messageNotes" | "saveMessageNote" | "saveMailFileCopy"
                        | "pdfIndexNext" | "pdfIndexPages" | "reuseAttachment" | "reuseAttachments" | "selectionAttachments" | "loadSelectionAttachments"
                        | "holidayPreview" | "ruleFileExport" | "ruleFilePreview" | "outlookPreview" | "oftList"
                        | "daily132" | "planning133" | "graph132" | "meetingChat" | "calendarDelegates" | "workGraph" | "sentTools" | "linkCards" | "orgBook" | "deliveryTips"
                        | "reportLog" | "dispatchOptions"
                        | "eventContext"
                        | "mailPollList" | "mailMergeRecipients" | "calendarQueue" | "offlineStatus" | "sharedFolders" | "sharedRights"
                        | "mailboxStorage" | "popSwitchPreview" | "switchDefaults" | "imapSwitchPreview"
                        | "list"
                        | "listPeriods" | "counts139" | "setMailPeriod" | "reorderSidebar" | "moveRulePreview" | "moveRuleSeed" | "contactHistory" | "activityStatus" | "mailImportSources" | "mailImportTargets" | "importUploadStatus" | "mailboxMergePreview" | "mailboxReviewAccounts" | "mailboxFolderReview" | "localImportArchives" | "localImportPreview" | "mailboxList" | "pstExportInfo" | "outlookChoices" | "outlookStores" | "outlookContactFolders" | "calendarBooks" | "deletionPlan" | "selectionIds"
                        | "message"
                        | "images" | "shownPictures" | "imageChunk"
                        | "feeds"
                        | "feedItem"
                        | "feedItems"
                        | "contactPhoto" | "originalHeaders" | "inspectLinks" | "saveOriginalEml" | "revealOriginalEml"
                        | "pgpKeys"
                        | "pgpRead"
                        | "pgpExport"
                        | "saveProtectedAttachment"
                        | "exportFreeBusy"
                        | "meetingAudience" | "meetingDetails" | "availabilityData" | "spamPlan" | "spamCorrectionPlan"
                        | "reminderStatus" | "calendarPopupItems" | "presentCalendarReminders"
                        | "syncReminders"
                        | "processMeetingReplies"
                        | "invitation"
                        | "conversation"
                        | "indexPage"
                        | "attention"
                        | "msCalendarRange" | "msCalendarLogin" | "msScheduleAccounts" | "msGetSchedule" | "davSources"
                        | "contactLists" | "ldapBook" | "carddavShare"
                        | "contactDirectory" | "usualSender" | "recipientHints" | "composeDroppedFiles"
                        | "people18" | "studio16" | "desk15" | "attachmentList" | "previewAttachment" | "previewEml" | "inspectMail"
                        | "quickSteps"
                        | "followupDay"
                        | "mailMarks" | "readStatus" | "recentServerReads"
                        | "organizer" | "eventById"
                        | "pick"
                        | "locations"
                        | "discover"
                        | "link"
                        | "securityProviders" | "guardLink" | "securityTick"
                        | "spamInfo" | "senderDirectory" | "safeSources" | "mailContentPolicy"
                        | "saveAttachment"
                        | "export" | "exportMailboxes"
                );
            if long {
                active.store(false, Ordering::Release);
            }
            if result.is_ok() && matches!(cmd.as_str(),"appUnlock"|"appLockConfigure") {
                let _=proxy.send_event(Ui::AccessChanged);
            }
            if cmd=="saveMessageNote" && result.is_ok() {let _=proxy.send_event(Ui::MailNoteChanged(n(&args,"id")));}
            if cmd=="reminderStatus" && result.as_ref().is_ok_and(|v|v["calendarPopupDue"]==true) {
                let _=proxy.send_event(Ui::CalendarPopupDue);
            }
            if cmd=="changeReminder" && result.is_ok() {let _=proxy.send_event(Ui::ReminderTick);}
            if cmd == "draft" {
                if let Ok(saved) = &result {
                    if let Some(id) = saved["id"].as_i64() {
                        let _ = proxy.send_event(Ui::DraftSaved(wid, id));
                    }
                }
            }
            let response = match result {
                Ok(v) => Value::Object(serde_json::Map::from_iter([("value".to_owned(),v)])),
                Err(e) => json!({"error":format!("{e:#}")}),
            };
            let changed = changed
                || (matches!(cmd.as_str(),"processMeetingReplies"|"securityTick")
                    && response["value"].as_u64().is_some_and(|n| n > 0));
            // The final in-flight preference change must take effect before an exit can drain.
            if changed && cmd=="setting" && s(&args,"key")=="desktop_options" {
                if let Ok(options)=DesktopOptions::from_value(&args["value"]) { let _=proxy.send_event(Ui::DesktopChanged(options)); }
                let _=proxy.send_event(Ui::Result(wid,ticket,response));
                continue;
            }
            let _ = proxy.send_event(Ui::Result(wid, ticket, response));
            if changed && cmd == "setting" && s(&args, "key") == "ui_theme" {
                if let Ok(theme) = serde_json::from_value(args["value"].clone()) {
                    let _ = proxy.send_event(Ui::ThemeChanged(theme));
                }
            } else if changed && cmd == "setting" && s(&args, "key") == "ui_language" {
                if let Ok(language) = serde_json::from_value(args["value"].clone()) {
                    let _ = proxy.send_event(Ui::LanguageChanged(language));
                }
            } else if changed {
                let _ = proxy.send_event(Ui::Changed);
            }
        }
    });
    tx
}
include!(concat!(env!("OUT_DIR"),"/pdf_assets.rs"));
fn resource(path: &str) -> Option<(&'static str, &'static [u8])> {
    Some(match path {
        "/" | "/index.html" => (
            "text/html; charset=utf-8",
            include_bytes!("../ui/index.html"),
        ),
        "/settings-choice.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/settings-choice.js")),
        "/language-flags.png" => ("image/png", include_bytes!("../ui/language-flags.png")),
        "/language.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/language.js")),
        "/desktop-options.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/desktop-options.js")),
        "/app-updates.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/app-updates.js")),
        "/appearance.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/appearance.js")),
        "/studio-extras.js" => ("application/javascript; charset=utf-8",include_bytes!("../ui/studio-extras.js")),
        "/studio-extras.css" => ("text/css; charset=utf-8",include_bytes!("../ui/studio-extras.css")),
        "/themes.css" => ("text/css; charset=utf-8", include_bytes!("../ui/themes.css")),
        "/authenticator-qr.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/authenticator-qr.js")),
        "/passwort.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/passwort.js")),
        "/app-lock.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/app-lock.js")),
        "/deletion.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/deletion.js")),
        "/mail-columns.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-columns.js")),
        "/mail-navigation.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-navigation.js")),
        "/mail-list.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-list.js")),
        "/sender-directory.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/sender-directory.js")),
        "/mail-pictures.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-pictures.js")),
        "/mail-guard.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-guard.js")),
        "/help.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/help.js")),
        "/app.css" => ("text/css; charset=utf-8", include_bytes!("../ui/app.css")),
        "/desk15.css" => ("text/css; charset=utf-8",include_bytes!("../ui/desk15.css")),
        "/desk15.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/desk15.js")),
        "/work19.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/work19.js")),
        "/comfort18.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/comfort18.js")),
        "/studio16.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/studio16.js")),
        "/studio16.css" => ("text/css; charset=utf-8",include_bytes!("../ui/studio16.css")),
        "/notes15.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/notes15.js")),
        "/inbox-cleanup.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/inbox-cleanup.js")),
        "/speech.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/speech.js")),
        "/mail-merge.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-merge.js")),
        "/writing.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/writing.js")),
        "/shared-mail.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/shared-mail.js")),
        "/series.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/series.js")),
        "/rule-files.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/rule-files.js")),
        "/calendar-output.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/calendar-output.js")),
        "/mail-focus.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-focus.js")),
        "/calendar-actions.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/calendar-actions.js")),
        "/holidays.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/holidays.js")),
        "/outlook-files.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/outlook-files.js")),
        "/offline-policy.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/offline-policy.js")),
        "/search-profiles.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/search-profiles.js")),
        "/search-options.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/search-options.js")),
        "/dispatch-rules.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/dispatch-rules.js")),
        "/planner-extras.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/planner-extras.js")),
        "/profiles.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/profiles.js")),
        "/reading-aids.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/reading-aids.js")),
        "/writing-tools.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/writing-tools.js")),
        "/writing-tools.css" => ("text/css; charset=utf-8",include_bytes!("../ui/writing-tools.css")),
        "/ink.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/ink.js")),
        "/ink.css" => ("text/css; charset=utf-8",include_bytes!("../ui/ink.css")),
        "/team-books.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/team-books.js")),
        "/mail-polls.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-polls.js")),
        "/mail-polls.css" => ("text/css; charset=utf-8",include_bytes!("../ui/mail-polls.css")),
        "/meeting-extras.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/meeting-extras.js")),
        "/meeting-extras.css" => ("text/css; charset=utf-8",include_bytes!("../ui/meeting-extras.css")),
        "/productivity125.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/productivity125.js")),
        "/productivity125.css" => ("text/css; charset=utf-8",include_bytes!("../ui/productivity125.css")),
        "/time-buffers.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/time-buffers.js")),
        "/time-buffers.css" => ("text/css; charset=utf-8",include_bytes!("../ui/time-buffers.css")),
        "/event-history.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/event-history.js")),
        "/event-history.css" => ("text/css; charset=utf-8",include_bytes!("../ui/event-history.css")),
        "/task-blocks.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/task-blocks.js")),
        "/task-blocks.css" => ("text/css; charset=utf-8",include_bytes!("../ui/task-blocks.css")),
        "/reply-check.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/reply-check.js")),
        "/report-log.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/report-log.js")),
        "/report-log.css" => ("text/css; charset=utf-8",include_bytes!("../ui/report-log.css")),
        "/archive-tools.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/archive-tools.js")),
        "/archive-tools.css" => ("text/css; charset=utf-8",include_bytes!("../ui/archive-tools.css")),
        "/event-templates.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/event-templates.js")),
        "/event-templates.css" => ("text/css; charset=utf-8",include_bytes!("../ui/event-templates.css")),
        "/sent-tools.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/sent-tools.js")),
        "/sent-tools.css" => ("text/css; charset=utf-8",include_bytes!("../ui/sent-tools.css")),
        "/link-cards.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/link-cards.js")),
        "/link-cards.css" => ("text/css; charset=utf-8",include_bytes!("../ui/link-cards.css")),
        "/org-book.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/org-book.js")),
        "/org-book.css" => ("text/css; charset=utf-8",include_bytes!("../ui/org-book.css")),
        "/reactions.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/reactions.js")),
        "/reactions.css" => ("text/css; charset=utf-8",include_bytes!("../ui/reactions.css")),
        "/ms-meet.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/ms-meet.js")),
        "/ms-meet.css" => ("text/css; charset=utf-8",include_bytes!("../ui/ms-meet.css")),
        "/planning133.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/planning133.js")),
        "/daily132.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/daily132.js")),
        "/work-graph.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/work-graph.js")),
        "/work-graph.css" => ("text/css; charset=utf-8",include_bytes!("../ui/work-graph.css")),
        "/delivery-tips.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/delivery-tips.js")),
        "/delivery-tips.css" => ("text/css; charset=utf-8",include_bytes!("../ui/delivery-tips.css")),
        "/calendar-delegates.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/calendar-delegates.js")),
        "/calendar-delegates.css" => ("text/css; charset=utf-8",include_bytes!("../ui/calendar-delegates.css")),
        "/meeting-chat.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/meeting-chat.js")),
        "/ms-group-edit.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/ms-group-edit.js")),
        "/ldap-book.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/ldap-book.js")),
        "/carddav-share.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/carddav-share.js")),
        "/organize.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/organize.js")),
        "/compose-tools.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/compose-tools.js")),
        "/comfort28.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/comfort28.js")),
        "/mail-receipts.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-receipts.js")),
        "/app.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/app.js"),
        ),
        "/feeds.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/feeds.js"),
        ),
        "/availability.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/availability.js")),
        "/calendar-share.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/calendar-share.js")),
        "/mini-calendar.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mini-calendar.js")),
        "/ms-calendar.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/ms-calendar.js")),
        "/calendar-books.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/calendar-books.js")),
        "/calendar-books.css" => ("text/css; charset=utf-8",include_bytes!("../ui/calendar-books.css")),
        "/event-editor.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/event-editor.js")),
        "/calendar.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/calendar.js"),
        ),
        "/calendar-worker.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/calendar-worker.js"),
        ),
        "/ical.min.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/ical.min.js"),
        ),
        "/productivity.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/productivity.js"),
        ),
        "/security.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/security.js"),
        ),
        "/sidebar-order.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/sidebar-order.js")),
        "/folders.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/folders.js"),
        ),
        "/favorites.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/favorites.js")),
        "/smileys.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/smileys.js")),
        "/smiley-codes.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/smiley-codes.js")),
        "/editor.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/editor.js")),
        "/recipients.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/recipients.js")),
        "/contact-import.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/contact-import.js")),
        "/mail-comfort.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-comfort.js")),
        "/mail-comfort.css" => ("text/css; charset=utf-8",include_bytes!("../ui/mail-comfort.css")),
        "/contacts.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/contacts.js")),
        "/address-book.css" => ("text/css; charset=utf-8",include_bytes!("../ui/address-book.css")),
        "/contact-pictures.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/contact-pictures.js")),
        "/protocol-wizard.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/protocol-wizard.js")),
        "/pop-switch.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/pop-switch.js")),
        "/import-progress.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/import-progress.js")),
        "/account-import.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/account-import.js")),
        "/import-routing.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/import-routing.js")),
        "/mail-policy.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-policy.js")),
        "/shared-accounts.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/shared-accounts.js")),
        "/shared-send.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/shared-send.js")),
        "/forms.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/forms.js"),
        ),
        "/workflows.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/workflows.js"),
        ),
        "/planning.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/planning.js"),
        ),
        "/reader.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/reader.js"),
        ),
        "/reader-tools.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/reader-tools.js")),
        "/mail-documents.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/mail-documents.js")),
        "/attachment-preview.js" => ("text/javascript; charset=utf-8",include_bytes!("../ui/attachment-preview.js")),
        "/attachment-preview.css" => ("text/css; charset=utf-8",include_bytes!("../ui/attachment-preview.css")),
        "/about.js" => ("text/javascript; charset=utf-8", include_bytes!("../ui/about.js")),
        "/about.css" => ("text/css; charset=utf-8", include_bytes!("../ui/about.css")),
        "/icons.js" => (
            "text/javascript; charset=utf-8",
            include_bytes!("../ui/icons.js"),
        ),
        "/logo.png" => ("image/png", include_bytes!("../assets/logo.png")),
        _ => return pdf_asset(path),
    })
}
fn lock_shortcut(web:&WebView, session:Arc<crate::app_lock::Session>, proxy:EventLoopProxy<Ui>, id:Id) -> Result<()> {
    use webview2_com::{AcceleratorKeyPressedEventHandler,Microsoft::Web::WebView2::Win32::COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState,VK_CONTROL,VK_SHIFT,VK_MENU};
    use wry::WebViewExtWindows;
    let handler=AcceleratorKeyPressedEventHandler::create(Box::new(move |_,args| {
        let Some(args)=args else {return Ok(());};
        let mut key=0;
        let mut kind=Default::default();
        unsafe {
            args.VirtualKey(&mut key)?;
            args.KeyEventKind(&mut kind)?;
            if key!=u32::from(b'L') || kind!=COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN || GetKeyState(VK_CONTROL.into())>=0
                || GetKeyState(VK_SHIFT.into())>=0 || GetKeyState(VK_MENU.into())<0 {return Ok(());}
            let state=session.status();
            if state.enabled {
                args.SetHandled(true)?;
                let mut physical=Default::default();
                args.PhysicalKeyStatus(&mut physical)?;
                if !state.locked && !physical.WasKeyDown.as_bool() {
                    let _=proxy.send_event(Ui::Request(id,json!({"cmd":"appLockNow","ticket":0})));
                }
            }
        }
        Ok(())
    }));
    let mut token=0;
    unsafe {web.controller().add_AcceleratorKeyPressed(&handler,&mut token)?;}
    Ok(())
}
fn window_colors(theme: UiTheme) -> (tao::window::Theme, wry::RGBA) {
    use tao::window::Theme::{Dark, Light};
    match theme {
        UiTheme::Graphite => (Dark, (68, 69, 71, 255)),
        UiTheme::Midnight => (Dark, (22, 37, 52, 255)),
        UiTheme::Sage => (Dark, (38, 45, 42, 255)),
        UiTheme::Dark => (Dark, (21, 30, 41, 255)),
        UiTheme::Amber => (Dark, (30, 30, 30, 255)),
        UiTheme::Ultrablack => (Dark, (0, 0, 0, 255)),
        UiTheme::Silver => (Light, (217, 224, 228, 255)),
        UiTheme::Emerald => (Dark, (16,62,52, 255)),
        UiTheme::Copper => (Dark, (34,34,35, 255)),
        UiTheme::Ocean => (Dark, (17,33,56, 255)),
        UiTheme::Arctic => (Light, (237,244,255, 255)),
        UiTheme::Porcelain => (Light, (244,245,246,255)),
        UiTheme::Stone => (Light, (199, 199, 193, 255)),
    }
}
fn reminder_window_builder(builder: WindowBuilder) -> WindowBuilder {
    builder.with_visible(false).with_focused(false).with_always_on_top(true)
}
fn present_reminder_window(window: &Window, fresh: bool) {
    if !window.is_visible() {window.set_visible(true);}
    if fresh && window.is_minimized() {window.set_minimized(false);}
}
fn window(
    target: &EventLoopWindowTarget<Ui>,
    proxy: EventLoopProxy<Ui>,
    ctx: &mut WebContext,
    access: Arc<crate::app_lock::Session>,
    theme: UiTheme,
    language: crate::language::Language,
    mode: &str,
    seed: &Value,
    startup: Option<main_window::Startup<'_>>,
) -> Result<(Id, View)> {
    let (title, w, h): (&str, f64, f64) = match mode {
        "reminders" => ("Terminerinnerungen", 530., 340.),
        "import-progress" => ("Datenübernahme", 510., 290.),
        "print" => ("Druckansicht", 900., 800.),
        "reader" => ("Nachricht", 1080., 780.),
        "compose" => ("Nachricht schreiben", 1100., 780.),
        _ => (concat!("Sioni Mail Studio · ", env!("SIONI_DISPLAY_VERSION")), 1600., 900.),
    };
    let (native_theme, surface) = window_colors(theme);
    let reminder_popup = mode == "reminders";
    let (min_w, min_h) = if reminder_popup || mode=="import-progress" { (350., 225.) } else { (640., 440.) };
    let mut builder = WindowBuilder::new()
        .with_theme(Some(native_theme))
        .with_background_color(surface)
        .with_title(language.label(title))
        .with_min_inner_size(LogicalSize::new(min_w, min_h));
    if startup.as_ref().is_some_and(main_window::Startup::custom) {builder=builder.with_visible(false).with_focused(false);}
    if reminder_popup {
        builder=reminder_window_builder(builder);
    }
    if let Some(screen) = target.primary_monitor() {
        let area = screen.size().to_logical::<f64>(screen.scale_factor());
        builder = builder.with_inner_size(LogicalSize::new(
            w.min((area.width - 40.).max(min_w)),
            h.min((area.height - 80.).max(min_h)),
        ));
    } else {
        builder = builder.with_inner_size(LogicalSize::new(w, h));
    }
    use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows};
    if let Ok(icon) = tao::window::Icon::from_resource(1, None) {
        builder = builder
            .with_window_icon(Some(icon.clone()))
            .with_taskbar_icon(Some(icon));
    }
    let native = builder.build(target)?;
    if matches!(mode,"main"|"compose"|"reader") {main_window::track(&native);}
    let id = native.id();
    let init = format!(
        "Object.defineProperty(window,'SIONI',{{value:{{mode:{},nativeImportProgress:true,seed:{},theme:{},languagePack:{}}}}});",
        json!(mode), seed, json!(theme), language.window_bundle()
    );
    let print_view=mode=="print";
    let key_proxy=proxy.clone();
    let mut builder = WebViewBuilder::new_with_web_context(ctx);
    // Wry replaces WebView2's native drop target. Leave the mail list's HTML drag-and-drop alone.
    if mode == "compose" {
        let drop_proxy = proxy.clone();
        let drop_access = access.clone();
        builder = builder.with_drag_drop_handler(move |event| {
            let status = drop_access.status();
            if status.locked { return true; }
            let payload = match event {
                wry::DragDropEvent::Enter { .. } => json!("enter"),
                wry::DragDropEvent::Leave => json!("leave"),
                wry::DragDropEvent::Drop { paths, .. } =>
                    serde_json::to_value(paths).unwrap_or(Value::Null),
                _ => return true,
            };
            let _ = drop_proxy.send_event(Ui::ComposeDrop(id, status.epoch, payload));
            true
        });
    }
    let frames=std::cell::RefCell::new(crate::mail_ipc::RequestFrames::default());
    let transport_access=access.clone();
    let web=builder.with_custom_protocol("sioni".into(),|_,request|{
        let path=request.uri().path();let mut b=Response::builder().header("X-Content-Type-Options","nosniff").header("Referrer-Policy","no-referrer");
        if let Some((mime,bytes))=resource(path){b=b.header("Content-Type",mime);
            if mime.starts_with("text/html"){b=b.header("Content-Security-Policy","default-src 'none'; script-src 'self'; worker-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; frame-src 'self' about:; connect-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'");}
            if path == "/pdfjs/pdf.worker.min.mjs" {
                b = b.header("Content-Security-Policy","default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; connect-src 'self'");
            }
            b.body(Cow::Borrowed(bytes)).unwrap()
        }else{b.status(404).body(Cow::Borrowed(&b""[..])).unwrap()}
    }).with_background_color(surface).with_initialization_script_for_main_only(init,true)
    .with_navigation_handler(|uri|uri==format!("{ORIGIN}/")||uri==format!("{ORIGIN}/index.html")||uri=="about:srcdoc"||uri=="about:blank")
    .with_new_window_req_handler(|_,_|NewWindowResponse::Deny).with_download_started_handler(|_,_|false)
    .with_devtools(false).with_ipc_handler(move|req:Request<String>|{
        // WebView2 associates each message with its source document URI.
        if req.uri().scheme_str()!=Some("http")||req.uri().host()!=Some("sioni.localhost")||!matches!(req.uri().path(),"/"|"/index.html"){return}
        match frames.borrow_mut().push(req.body(),transport_access.status().epoch) {
            Ok(Some(value))=>{let _=proxy.send_event(Ui::Request(id,value));},
            Ok(None)=>{},
            Err(ticket)=>{let _=proxy.send_event(Ui::Result(id,ticket,json!({"error":"Übertragung unterbrochen. Bitte erneut versuchen."})));},
        }
    }).with_url(format!("{ORIGIN}/index.html")).build(&native)?;
    lock_shortcut(&web,access,key_proxy,id)?;
    if let Some(s)=startup.filter(main_window::Startup::custom) {
        s.show(&native);
        if mode=="reader" { native.set_focus(); }
    }
    let last_placement = if matches!(mode, "reader" | "compose") {
        main_window::Placement::for_message_window(&native)
    } else { None };
    Ok((
        id,
        View {
            speech: Default::default(),
            language,
            reader_message: (mode=="reader").then(||n(seed,"id")),
            print_view,
            composer:mode=="compose",
            drag_paths: Default::default(),
            draft_ids: seed["id"].as_i64().filter(|id| mode == "compose" && seed["type"] == "draft" && *id > 0)
                .into_iter().collect(),
            reminder_popup,
            import_progress:mode=="import-progress",
            before_lock:None,
            last_placement,
            web,
            window: native,
        },
    ))
}
fn js(v: &View, fn_name: &str, data: Value) {
    let encoded = data.to_string();
    if fn_name == "sioniResult" && encoded.len()>512*1024 {
        let mut start=0;
        while start < encoded.len() {
            let mut end=encoded.len().min(start+256*1024);
            while !encoded.is_char_boundary(end){end-=1;}
            let chunk=serde_json::to_string(&encoded[start..end]).expect("string");
            let code=format!("window.sioniFrame?.({},{},{})", start==0,end==encoded.len(),chunk);
            if v.web.evaluate_script(&code).is_err(){break;}
            start=end;
        }
    } else {
        let _=v.web.evaluate_script(&format!("window.{fn_name}?.({encoded})"));
    }
}
fn show_access(views:&mut HashMap<Id,View>, main:Id, status:crate::app_lock::Status) {
    for (&id,v) in views.iter_mut() {
        if status.locked {
            v.speech.stop();
            if v.before_lock.is_none() {v.before_lock=Some((v.window.title(),v.window.is_visible()));}
            if id!=main {v.window.set_visible(false);} else {let _=v.web.set_visible(false);}
            v.window.set_title(&format!("Sioni Mail Studio · {}", v.language.label("Gesperrt")));
        }
        js(v,"sioniAccess",json!(status));
        if !status.locked {
            if let Some((title,visible))=v.before_lock.take() {
                v.window.set_title(&title);
                let _=v.web.set_visible(true);
                if id!=main && !v.reminder_popup {v.window.set_visible(visible);}
            }
        }
    }
    if status.locked {if let Some(v)=views.get(&main){main_window::reveal(&v.window);}}
}
pub fn run(store: Store, lock: ProfileLock) -> Result<()> {
    let event_loop = EventLoopBuilder::<Ui>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let cache=Some(crate::profile::cache_directory(&store.root)?);
    let mut context = WebContext::new(cache);
    let mut theme = crate::store::ui_theme(&store.db()?)?;
    let mut language = crate::language::Language::saved(&store.db()?)?;
    let mut options=DesktopOptions::load(&store.db()?);
    let mut session=if crate::comfort28::diagnostic(){main_window::Session::default()}else{main_window::Session::read(&store.root)};
    let mut before_prompt:Option<main_window::Placement>=None;
    let arrival_proxy=proxy.clone();
    let arrival_access=store.access.clone();
    let mut notice=desktop_notice::Notice::new(move |ids| {
        let status=arrival_access.status();
        if !status.locked {let _=arrival_proxy.send_event(Ui::OpenArrivals(status.epoch,ids));}
    });
    let mut active_view=main_window::Session::allowed_view(&session.view).unwrap_or(Value::Null);
    let mut save_due:Option<std::time::Instant>=None;
    let (main, first) = window(
        &event_loop,
        proxy.clone(),
        &mut context,
        store.access.clone(),
        theme,
        language,
        "main",
        if options.remember_view { &session.view } else { &Value::Null },
        Some(main_window::Startup{saved:session.placement.as_ref().filter(|_|options.remember_window),
            mode:if options.remember_window {Default::default()} else {options.start_mode}}),
    )?;
    let mut views = HashMap::from([(main, first)]);
    let stop = Arc::new(AtomicBool::new(false));
    let active = Arc::new(AtomicBool::new(false));
    let latest = Arc::new(Mutex::new(HashMap::new()));
    let worker = |long| {
        spawn_worker(
            store.clone(),
            proxy.clone(),
            long,
            stop.clone(),
            active.clone(),
            latest.clone(),
        )
    };
    let credentials = worker(false);
    let quick = worker(false);
    let updates231 = worker(false);
    let mail_lists139 = worker(false);
    let counters139 = worker(false);
    let reader = worker(false);
    let pictures = worker(false);
    let document_index = worker(false);
    let interactive = worker(false);
    let network = worker(true);
    let backup_stop = Arc::new(AtomicBool::new(false));
    let backup_active = Arc::new(AtomicBool::new(false));
    let backup_worker=spawn_worker(store.clone(),proxy.clone(),true,backup_stop.clone(),backup_active.clone(),latest.clone());
    let outbound = worker(false);
    let share_transport = worker(false);
    let dav = worker(false);
    let screening = worker(false);
    let indexing = worker(false);
    let dialogs = worker(false);
    let mut requests=HashMap::<(Id,i64),(u64,bool)>::new();
    let mut exports=HashMap::<(Id,i64),pdf::Export>::new();
    let mut drag_files:Vec<(std::time::Instant,Id,crate::file_drag::Export)> = Vec::new();
    let mut last_import=Value::Null;
    let mut birthday_until: Option<std::time::Instant>=None;
    let mut closing = std::collections::HashSet::new();
    let mut message_placement_dirty = false;
    let mut exit_round=0u64;
    let mut preparing:Option<(Value,std::collections::HashSet<Id>)>=None;
    let mut pending_exit:Option<Value>=None;
    let mut cleaning=false;
    let timer_proxy = proxy.clone();
    let reminder_store = store.clone();
    thread::spawn(move || loop {
        thread::sleep(std::time::Duration::from_secs(30));
        // The WebView timer can be throttled while the main window is minimized.
        if !reminder_store.access.status().locked &&
            reminder_store.db().and_then(|db|crate::planning::calendar_popup_pending(&db,chrono::Utc::now().timestamp())).unwrap_or(false) {
            if timer_proxy.send_event(Ui::CalendarPopupDue).is_err() { break; }
        }
        if timer_proxy.send_event(Ui::ReminderTick).is_err() {
            break;
        }
    });
    event_loop.run(move |event, target, flow| {
        let _hold = &lock;
        if save_due.is_some_and(|t|t<=std::time::Instant::now()) {
            save_due=None;
            if message_placement_dirty && session.save(&store.root).is_ok() {message_placement_dirty=false;}
            if before_prompt.is_none() {
                if let Some(v)=views.get(&main){session.checkpoint(&store.root,&options,&v.window,None,&active_view);}
            }
        }
        *flow=save_due.map_or(ControlFlow::Wait,ControlFlow::WaitUntil);
        let schedule_save=|due:&mut Option<std::time::Instant>,flow:&mut ControlFlow|{
            let time=std::time::Instant::now()+std::time::Duration::from_millis(600);
            *due=Some(time);*flow=ControlFlow::WaitUntil(time);
        };
        match event {
            Event::WindowEvent{event:WindowEvent::Moved(_)|WindowEvent::Resized(_)
                |WindowEvent::ScaleFactorChanged{..}|WindowEvent::Focused(false),window_id,..} if window_id!=main => {
                if views.get_mut(&window_id).is_some_and(|v| v.remember_placement(&mut session, &options)) {
                    message_placement_dirty = true;
                    schedule_save(&mut save_due,flow);
                }
            }
            Event::WindowEvent{event:WindowEvent::Moved(_)|WindowEvent::Resized(_)|WindowEvent::Focused(false),window_id,..}
                if window_id==main && before_prompt.is_none() && options.remember_window=>schedule_save(&mut save_due,flow),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } => {
                if !closing.contains(&window_id) && !(window_id==main && preparing.is_some()) {
                    if let Some(v) = views.get(&window_id) {
                        if window_id==main {
                            js(v,"sioniClose",json!({"close_mode":options.close_mode}));
                        } else { js(v, "sioniClose", Value::Null); }
                    }
                }
            }
            Event::UserEvent(Ui::AccessChanged)=>{
                let status=store.access.status();
                if status.locked && birthday_until.take().is_some(){if let Some(v)=views.get(&main){birthday::clear(&v.window);}}
                if status.locked {notice.hide();}
                show_access(&mut views,main,status);
                if !store.access.status().locked {
                    if let Some(v)=views.get(&main){js(v,"sioniReminderTick",Value::Null);}
                    if let Some(v)=views.values().find(|v|v.reminder_popup){js(v,"sioniCalendarPopup",Value::Null);}
                }
            },
            Event::UserEvent(Ui::CalendarPopupDue | Ui::ReminderTick | Ui::Changed)
                if pending_exit.is_some() || cleaning => {},
            Event::UserEvent(Ui::CalendarPopupDue)=>{
                if store.access.status().locked {return;}
                if let Some(v)=views.values().find(|v|v.reminder_popup) {
                    js(v,"sioniCalendarPopup",Value::Null);
                } else {
                    match window(target,proxy.clone(),&mut context,store.access.clone(),theme,language,"reminders",&Value::Null,None) {
                        Ok((wid,v))=>{views.insert(wid,v);}
                        Err(error)=>{if let Some(main_view)=views.get(&main){js(main_view,"sioniReminderError",json!(error.to_string()));}}
                    }
                }
            },
            Event::UserEvent(Ui::ReminderTick)=>{
                // Explorer can copy asynchronously. A dropped draft needs its source
                // until the receiving window is saved or closed.
                drag_files.retain(|(at,_,item)| at.elapsed().as_secs() < 300 ||
                    item.path.to_str().is_some_and(|p| views.values().any(|v|v.drag_paths.contains(p))));
                if let Some(v)=views.get(&main){
                if birthday_until.is_some_and(|time|std::time::Instant::now()>=time){birthday::clear(&v.window);birthday_until=None;}
                if !store.access.status().locked {
                    js(v,"sioniReminderTick",Value::Null);
                    js(v,"sioniBackgroundTick",Value::Null);
                    if let Some(popup)=views.values().find(|v|v.reminder_popup){js(popup,"sioniCalendarPopup",Value::Null);}
                }
            }},
            Event::UserEvent(Ui::ComposePicked(id, epoch, data)) => {
                let access = store.access.status();
                if !access.locked && access.epoch == epoch {
                    if let Some(v) = views.get_mut(&id).filter(|v|v.composer) {
                        v.drag_paths.extend(data.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
                    }
                }
            }
            Event::UserEvent(Ui::DragReady(id,epoch,ticket,item)) => {
                let expected=requests.remove(&(id,ticket));
                let access=store.access.status();
                if let Some(view)=views.get(&id) {
                    let result=if access.locked || epoch!=access.epoch || expected!=Some((epoch,false))
                        || pending_exit.is_some() || closing.contains(&id) {
                        json!({"value":false})
                    } else {
                        match crate::file_drag::begin(&view.window,&item) {
                            Ok(ok)=>{
                                if ok { drag_files.push((std::time::Instant::now(),id,item)); }
                                json!({"value":ok})
                            }
                            Err(e)=>json!({"error":e.to_string()}),
                        }
                    };
                    js(view,"sioniResult",json!([ticket,result]));
                }
            }
            Event::UserEvent(Ui::ComposeDrop(id, epoch, data)) => {
                let access = store.access.status();
                if access.locked || epoch != access.epoch || closing.contains(&id) || pending_exit.is_some() { return; }
                if let Some(view) = views.get_mut(&id).filter(|v| v.composer) {
                    // Releasing over the source window must not duplicate the file.
                    if let Some([one])=data.as_array().map(Vec::as_slice) {
                        if one.as_str().is_some_and(|p|drag_files.iter().any(|(_,source,item)|
                            *source==id && item.path==std::path::Path::new(p))) {
                            js(view,"sioniComposeDrop",json!("leave"));
                            return;
                        }
                    }
                    view.drag_paths.extend(data.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
                    js(view, "sioniComposeDrop", data);
                }
            }
            Event::UserEvent(Ui::Request(id, mut r)) => {
                let Some(view) = views.get(&id) else { return };
                let command = s(&r,"cmd").to_owned();
                let cmd = command.as_str();
                let a = &r["args"];
                let ticket = n(&r, "ticket");
                let answer = |v: Value| js(view, "sioniResult", json!([ticket, v]));
                let access=store.access.status();
                if id!=main && (matches!(cmd, "sharedAccount" | "offlinePolicy") ||
                    (cmd=="mailPolicy" && s(a,"op")=="save")) {
                    answer(json!({"error":"Bitte verwende das Hauptfenster für diese Einstellung."}));return;
                }
                if id!=main && (matches!(cmd, "carddavShare"|"ldapBook") ||
                    (cmd=="orgBook" && !matches!(s(a,"op"),"people"|"groups"|"members"|"owners"|"inspect"))) {
                    answer(json!({"error":"Bitte öffne das Firmenverzeichnis im Hauptfenster."}));return;
                }
                if cmd.starts_with("appUpdate") && id!=main {
                    answer(json!({"error":"Öffne die Updates im Hauptfenster."}));return;
                }
                if cmd=="appUpdatePause" {crate::app_updates::pause25();answer(json!({"value":true}));return;}
                if cmd=="appUpdateInstall" && (active.load(Ordering::Acquire) ||
                    backup_active.load(Ordering::Acquire) || views.values().any(|v|v.composer)) {
                    answer(json!({"error":"Schließe offene Entwürfe und warte, bis laufende Aufgaben beendet sind."}));return;
                }
                if (pending_exit.is_some() || cleaning)
                    && !matches!(cmd, "appLockScreenReady" | "desktopViewChanged") {
                    answer(json!({"error":"Sioni Mail Studio wird beendet."}));
                    return;
                }
                if cmd=="appLockScreenReady" {
                    if id==main && access.locked {let _=view.web.set_visible(true);}
                    answer(json!({"value":true}));return;
                }
                if access.locked && !crate::app_lock::allowed_locked(cmd) {answer(json!({"error":"Die App ist gesperrt."}));return;}
                if matches!(cmd, "startDictation" | "speechRead" | "speechPlaying" | "speechStop") {
                    if closing.contains(&id) || !(id == main || view.reader_message.is_some() || view.composer) {
                        answer(json!({"error":"Sprachfunktion nicht verfügbar."}));
                        return;
                    }
                    answer(match view.speech.command(&view.window, cmd, a) {
                        Ok(value) => json!({"value":value}),
                        Err(e) => json!({"error":e.to_string()}),
                    });
                    return;
                }
                if cmd=="dragAttachment" && (view.print_view || view.import_progress || view.reminder_popup
                    || a.get("path").is_some() && (!view.composer || !view.drag_paths.contains(s(a,"path")))) {
                    answer(json!({"error":"Dieser Anhang ist nicht mehr verfügbar."}));
                    return;
                }
                if cmd=="appLockNow" {
                    match store.access.lock() {
                        Ok(status)=>{
                            backup_stop.store(true,Ordering::Release);
                            answer(json!({"value":status}));
                            for key in exports.keys() { requests.remove(key); }
                            exports.clear();
                            notice.hide();
                            show_access(&mut views,main,status);
                        }
                        Err(e)=>answer(json!({"error":e.to_string()})),
                    }
                    return;
                }
                if cmd=="markDisplayedRead" && (view.reader_message!=Some(n(a,"id")) || s(a,"view")!="reader") {
                    answer(json!({"value":false}));
                    return;
                }
                match cmd {
                    "desktopViewChanged" if id==main => {
                        if let Some(v)=main_window::Session::allowed_view(a) {
                            if v!=active_view {
                                active_view=v;
                                if options.remember_view {schedule_save(&mut save_due,flow);}
                            }
                        }
                        answer(json!({"value":true}));return;
                    }
                    "desktopDraftReady" if view.composer => {
                        if a["round"].as_u64()!=Some(exit_round) {return;}
                        let Some((_,waiting))=&mut preparing else{return;};
                        if !waiting.remove(&id){return;}
                        let ready=a["ready"]==true;
                        answer(json!({"value":true}));
                        if !ready {
                            preparing = None;
                            closing.remove(&main);
                            before_prompt=None;
                            for composer in views.values().filter(|v|v.composer){js(composer,"sioniResumeEditing",Value::Null);}
                            if let Some(v)=views.get(&main){
                                main_window::reveal(&v.window);
                                let error = "Bitte den offenen Entwurf speichern oder verwerfen und erneut beenden.";
                                js(v,"sioniExitFailed",json!(error));
                            }
                        } else if waiting.is_empty(){
                            let (args,_)=preparing.take().unwrap();let _=proxy.send_event(Ui::Quit(args));
                        }
                        return;
                    }
                    "desktopClosePrompt" | "desktopCancel" | "desktopMinimize" if id==main => {
                        let win=&view.window;
                        match cmd {
                            "desktopClosePrompt" if win.is_minimized() && before_prompt.is_none()=>{
                                before_prompt=main_window::Placement::capture(win);
                                main_window::reveal(win);
                            }
                            "desktopMinimize"=>{
                                if a["remember"]==true && !access.locked {
                                    let saved=DesktopOptions{close_mode:CloseMode::Minimize,..options.clone()};
                                    if let Err(e)=store.db().and_then(|db|crate::store::set(&db,"desktop_options",&json!(saved))) {
                        cleaning=false;
                                        answer(json!({"error":e.to_string()}));return;
                                    }
                                    options=saved;
                                }
                                if let Some(v)=main_window::Session::allowed_view(&a["view"]){active_view=v;}
                                win.set_minimized(true);before_prompt=None;
                                session.checkpoint(&store.root,&options,win,None,&active_view);
                            }
                            "desktopCancel" if before_prompt.take().is_some()=>win.set_minimized(true),
                            _=>{}
                        }
                        answer(json!({"value":true}));return;
                    }
                    "desktopMailPreview" if id==main => {
                        let sample=Arrival{count:1,sender:"Sioni Mail Studio".into(),
                            subject:language.label("So sieht eine neue E-Mail auf deinem Desktop aus.").into(),..Default::default()};
                        let shown=notice.show(&view.window,&sample,&options,theme,language,true);
                        answer(if shown{json!({"value":true})}else{json!({"error":"Die Vorschau konnte nicht angezeigt werden."})});
                        return;
                    }
                    "close" => {
                        if id == main {
                            if a.get("switchProfile").is_some() && access.locked {
                                answer(json!({"error":"Die App ist gesperrt."}));return;
                            }
                            if a["restartRestore"] == true && (access.locked || !store.root.join("pending_restore").is_dir()) {
                                answer(json!({"error":"Keine importierte Sicherung zum Öffnen vorhanden."}));
                                return;
                            }
                            if !closing.insert(main) {
                                answer(json!({"error":"Sioni Mail Studio wird beendet."}));
                                return;
                            }
                            let reason = a.clone();
                            let waiting:std::collections::HashSet<_>=views.iter().filter(|(_,v)|v.composer).map(|(&id,_)|id).collect();
                            if waiting.is_empty(){let _=proxy.send_event(Ui::Quit(reason));}
                            else {
                                exit_round=exit_round.wrapping_add(1);
                                for wid in &waiting {
                                    let script=format!("window.sioniExitRound={exit_round};window.sioniPrepareExit?.({exit_round});");
                                    let _=views[wid].web.evaluate_script(&script);
                                }
                                preparing=Some((reason,waiting));
                            }
                        } else {
                            closing.insert(id);
                            // Native writes can finish after their window closes. A canceled PDF has no worker reply.
                            for key in exports.keys().filter(|(wid,_)| *wid==id) { requests.remove(key); }
                            exports.retain(|(wid,_),_|*wid!=id);
                            if let Some(mut closed) = views.remove(&id) {
                                message_placement_dirty |= closed.remember_placement(&mut session, &options);
                            }
                            if message_placement_dirty && session.save(&store.root).is_ok() {
                                message_placement_dirty = false;
                            }
                            if let Some((_,waiting))=&mut preparing {waiting.remove(&id);}
                            if preparing.as_ref().is_some_and(|(_,w)|w.is_empty()){
                                let (args,_)=preparing.take().unwrap();let _=proxy.send_event(Ui::Quit(args));
                            }
                            latest.lock().unwrap().remove(&id);
                        }
                        return;
                    }
                    "pdfExport" => {
                        if exports.keys().any(|(wid,_)| *wid==id){answer(json!({"error":"Ein PDF-Export läuft bereits."}));return;}
                        match pdf::Export::new(view,id,ticket,s(a,"html"),std::path::Path::new(s(a,"path")),proxy.clone()) {
                            Ok(task)=>{exports.insert((id,ticket),task);requests.insert((id,ticket),(access.epoch,false));}, Err(e)=>answer(json!({"error":format!("{e:#}")})),
                        }
                        return;
                    }
                    "importProgressState" if view.import_progress || id==main => {
                        answer(json!({"value":last_import}));return;
                    }
                    "importProgressPublish" if id==main => {
                        last_import=a.clone();
                        if let Some(panel)=views.values().find(|v|v.import_progress){
                            js(panel,"sioniImportProgress",last_import.clone());
                        }
                        answer(json!({"value":true}));return;
                    }
                    "importProgressAction" if view.import_progress => {
                        if a["job"]==last_import["job"] && matches!(s(a,"action"),"cancel"|"report"){
                            if let Some(owner)=views.get(&main){
                                if s(a,"action")=="report" {main_window::reveal(&owner.window);}
                                js(owner,"sioniImportAction",a.clone());
                            }
                        }
                        answer(json!({"value":true}));return;
                    }
                    "openCalendarDay" => {
                        let date=s(a,"date");
                        if (id!=main && view.reader_message.is_none()) || date.len()!=10 ||
                            chrono::NaiveDate::parse_from_str(date,"%Y-%m-%d").is_err() {
                            answer(json!({"error":"Ungültiger Kalendertag."}));return;
                        }
                        if let Some(target)=views.get(&main) {
                            main_window::reveal(&target.window);
                            js(target,"sioniCalendarDay",json!({"date":date}));
                        }
                        answer(json!({"value":true}));return;
                    }
                    "openSenderDirectory" => {
                        if let Some(target) = views.get(&main) {
                            target.window.set_minimized(false);
                            target.window.set_visible(true);
                            target.window.set_focus();
                            js(target,"sioniSenderDirectory",json!({"search":s(a,"search"),"list":s(a,"list")}));
                        }
                        answer(json!({"value":true}));
                        return;
                    }
                    "window" => {
                        if preparing.is_some() || closing.contains(&main){answer(json!({"error":"Sioni Mail Studio wird beendet."}));return;}
                        let mode = s(a, "mode");
                        if mode == "compose" && a["seed"]["type"] == "draft" {
                            let draft = n(&a["seed"], "id");
                            if let Some(editor) = views.values().find(|v| v.draft_ids.contains(&draft)) {
                                main_window::reveal(&editor.window);
                                answer(json!({"value":true}));
                                return;
                            }
                        }
                        if mode=="import-progress" {
                            if id!=main || last_import.is_null(){answer(json!({"value":false}));return;}
                            if let Some(panel)=views.values().find(|v|v.import_progress){
                                main_window::reveal(&panel.window);
                                js(panel,"sioniImportProgress",last_import.clone());
                                answer(json!({"value":true}));return;
                            }
                        }
                        if !matches!(mode, "reader" | "compose" | "print" | "import-progress") {
                            return;
                        }
                        let saved = match mode {
                            "reader" if options.remember_reader => session.reader_placement.as_ref(),
                            "compose" if options.remember_composer => session.composer_placement.as_ref(),
                            _ => None,
                        };
                        let startup = saved.map(|placement| main_window::Startup {
                            saved: Some(placement), mode: Default::default(),
                        });
                        match window(target, proxy.clone(), &mut context, store.access.clone(), theme, language, mode, if mode=="import-progress"{&last_import}else{&a["seed"]}, startup) {
                            Ok((wid, mut v)) => {
                                if v.remember_placement(&mut session, &options) {
                                    message_placement_dirty = true;
                                    schedule_save(&mut save_due, flow);
                                }
                                views.insert(wid, v);
                            }
                            Err(e) => {
                                let _ = proxy.send_event(Ui::Result(
                                    id,
                                    ticket,
                                    json!({"error":e.to_string()}),
                                ));
                                return;
                            }
                        }
                        let _ = proxy.send_event(Ui::Result(id, ticket, json!({"value":true})));
                        return;
                    }
                    "presentCalendarReminders"=>{
                        if !view.reminder_popup {answer(json!({"error":"Unbekannter Befehl."}));return;}
                        present_reminder_window(&view.window,a["items"].as_array().is_some_and(|items|!items.is_empty()));
                        // The worker records the displayed occurrences only after this native window is visible.
                    }
                    "reminderNotify"=>{
                        if id==main {
                            if !view.window.is_focused() && !s(&a,"birthday").is_empty() && birthday::show(&view.window,s(&a,"birthday"),&format!("Sioni Mail Studio · {}",language.label("Geburtstage"))){
                                birthday_until=Some(std::time::Instant::now()+std::time::Duration::from_secs(35));
                            }
                            view.window.request_user_attention(Some(tao::window::UserAttentionType::Informational));
                            if crate::store::on(&a["sound"]){unsafe{windows_sys::Win32::System::Diagnostics::Debug::MessageBeep(windows_sys::Win32::UI::WindowsAndMessaging::MB_ICONINFORMATION);}}
                        }
                        answer(json!({"value":true}));return;
                    }
                    "title" => {
                        view.window.set_title(s(a, "title"));
                        answer(json!({"value":true}));
                        return;
                    }
                    "cancel" => {
                        stop.store(true, Ordering::Release);
                        answer(json!({"value":true}));
                        return;
                    }
                    _ => (),
                }
                if cmd == "message" {
                    latest.lock().unwrap().insert(id, n(a, "id"));
                }
                let saving=matches!(cmd,"backup"|"automaticBackup"|"exportProfile");
                if matches!(cmd,"moveData"|"restore") && backup_active.load(Ordering::Acquire){answer(json!({"error":"Bitte das Ende der laufenden Sicherung abwarten."}));return;}
                let collaboration_login=cmd=="workGraph" && s(a,"op")=="connect";
                let long = collaboration_login || (cmd == "account" && !a["initialImport"].is_null()) || matches!(
                    cmd,
                    "sync"
                        | "resumeOffline" | "offlineFetch" | "mailMerge" | "mailPollCreate" | "mailPollRemind"
                        | "syncDav" | "msCalendarLogin"
                        | "syncFeed"
                        | "syncFolders" | "popSwitch" | "imapSwitchPreview" | "imapSwitch"
                        | "syncMarked"
                        | "assignLocalArchive" | "copyPopArchive" | "import" | "importContacts" | "outlookContactFolders"
                        | "export" | "exportMailboxes"
                        | "backup"
                        | "backupInfo"
                        | "automaticBackup"
                        | "exportProfile"
                        | "restore"
                        | "moveData"
                        | "ruleRun"
                );
                let tx = if cmd.starts_with("appUpdate") { &updates231 } else if crate::app_lock::is_command(cmd) { &credentials } else if saving {
                    if backup_active.swap(true,Ordering::AcqRel) {answer(json!({"error":"Eine Sicherung läuft bereits."}));return;}
                    backup_stop.store(false,Ordering::Release);
                    &backup_worker
                } else if long {
                    if active
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        answer(json!({"error":"Eine Hintergrundaufgabe läuft bereits."}));
                        return;
                    }
                    stop.store(false, Ordering::Release);
                    &network
                } else if (cmd=="daily132" && (s(a,"op")=="keep" || s(a,"op").starts_with("pst"))) || matches!(cmd, "ldapBook" | "carddavShare" | "saveDav" | "disconnectDav" | "resumeCalendar" | "cancelCalendarChange" | "msCalendarInstall" | "msCalendarRange" | "msGetSchedule" | "planning133" | "graph132" | "workGraph" | "sentTools" | "orgBook" | "linkCards" | "deliveryTips" | "meetingChat" | "calendarDelegates" | "msTeamsGuests" | "msScheduleAccounts")
                    || (matches!(cmd, "saveItem" | "deleteItem")
                        && matches!(s(a, "table"), "events" | "contacts" | "tasks"))
                {
                    &dav
                } else if cmd=="counts139" { &counters139 } else if matches!(cmd,"list"|"listPeriods") {
                    &mail_lists139
                } else if cmd == "shareTick" {
                    &share_transport
                } else if cmd == "dispatchMail" {
                    &outbound
                } else if matches!(cmd,"applyDeletion"|"restoreTrash"|"indexPage"|"processMeetingReplies"|"syncReminders") {
                    &indexing
                } else if matches!(cmd,"pdfIndexNext"|"pdfIndexPages") {
                    &document_index
                } else if matches!(cmd,"body"|"loadSelectionAttachments") {
                    &reader
                } else if matches!(cmd,"securityTick"|"securityProviders"|"configureLocalScanner") {
                    &screening
                } else if matches!(cmd, "images" | "shownPictures" | "imageChunk") || (cmd == "previewAttachment" && a.get("part").is_none()) {
                    &pictures
                } else if cmd == "originalHeaders" || cmd == "previewEml" || cmd == "inspectMail" || cmd.starts_with("pgp") || cmd.starts_with("smime")
                    || matches!(
                        cmd,
                        "usualSender" | "composeDroppedFiles" | "dragAttachment" | "inspectLinks" | "saveOriginalEml" | "revealOriginalEml" | "saveProtectedAttachment" | "saveMailFileCopy" | "previewAttachment" | "reuseAttachment" | "reuseAttachments" | "forwardMessages" | "selectionAttachments"
                            | "send"
                            | "draft"
                            | "outlookPreview" | "outlookRead" | "oftSave" | "oftList" | "oftDelete" | "oftDraft" | "oftExport"
                            | "ruleFileExport" | "ruleFilePreview" | "ruleFileImport" | "holidayPreview" | "holidayImport"
                            | "queueSend" | "sharedAccount" | "sharedFolders" | "sharedRights" | "changeSharedRights" | "openSharedFolder"
                            | "account"
                            | "setImapReadMode"
                            | "discover"
                    )
                {
                    &interactive
                } else if cmd == "pick" {
                    &dialogs
                } else {
                    &quick
                };
                if matches!(cmd,"list"|"listPeriods") && id==main && a["interactive139"]==true {
                    r["args"]["lane139"]=json!(crate::store::views139::next());
                }
                if tx
                    .try_send(Task {
                        wid: id,
                        epoch:access.epoch,
                        ticket,
                        cmd: cmd.into(),
                        args: r["args"].take(),
                    })
                    .is_err()
                {
                    if saving {backup_active.store(false,Ordering::Release);} else if long {
                        active.store(false, Ordering::Release)
                    }
                    answer(json!({"error":"Arbeitswarteschlange belegt. Bitte erneut versuchen."}));
                } else {
                    requests.insert((id,ticket),(access.epoch,matches!(cmd,"appUnlock"|"appLockStatus"|"appLockConfigure")));
                }
            }
            Event::UserEvent(Ui::PdfReady(id,ticket))=>{
                if let Some(task)=exports.get(&(id,ticket)){
                    if let Err(e)=task.print(id,ticket,proxy.clone()){exports.remove(&(id,ticket));let _=proxy.send_event(Ui::Result(id,ticket,json!({"error":format!("{e:#}")})));}
                }
            }
            Event::UserEvent(Ui::PdfDone(id,ticket,ok))=>{
                if let Some(task)=exports.remove(&(id,ticket)){
                    let result=if ok{task.finish()}else{Err(anyhow::anyhow!("WebView2 konnte die PDF-Datei nicht schreiben."))};
                    let msg=match result{Ok(())=>json!({"value":true}),Err(e)=>json!({"error":format!("{e:#}")})};
                    let _=proxy.send_event(Ui::Result(id,ticket,msg));
                }
            }
            Event::UserEvent(Ui::DraftSaved(wid, draft)) => {
                if let Some(editor) = views.get_mut(&wid).filter(|v| v.composer) {
                    // A still-visible list can refer to the previous row until its refresh completes.
                    editor.draft_ids.insert(draft);
                }
            }
            Event::UserEvent(Ui::Result(id, ticket, result)) => {
                let request = requests.remove(&(id,ticket));
                if let Some(v) = views.get(&id) {
                    let state=store.access.status();
                    let deliver=match request {
                        Some((_,true))=>true,
                        Some((epoch,false))=>!state.locked && epoch==state.epoch,
                        None=>!state.locked,
                    };
                    let result=if deliver {result} else {json!({"error":"Die App wurde inzwischen gesperrt."})};
                    js(v, "sioniResult", Value::Array(vec![ticket.into(),result]));
                }
            }
            Event::UserEvent(Ui::Quit(reason))=>{
                stop.store(true, Ordering::Release);
                backup_stop.store(true,Ordering::Release);
                pending_exit=Some(reason);
            }
            Event::UserEvent(Ui::FinishQuit(a,problem))=>{
                let Some(view)=views.get(&main) else{return;};
                if let Some(error)=problem {
                    cleaning=false;
                    closing.remove(&main);
                    before_prompt=None;
                    for v in views.values().filter(|v|v.composer){js(v,"sioniResumeEditing",Value::Null);}
                    main_window::reveal(&view.window);
                    js(view,"sioniExitFailed",json!(error));return;
                }
                if a["remember"]==true && !store.access.status().locked {
                    let saved=DesktopOptions{close_mode:CloseMode::Quit,..options.clone()};
                    if let Err(e)=store.db().and_then(|db|crate::store::set(&db,"desktop_options",&json!(saved))) {
                        cleaning=false;
                        for v in views.values().filter(|v|v.composer){js(v,"sioniResumeEditing",Value::Null);}
                        closing.remove(&main);js(view,"sioniExitFailed",json!(e.to_string()));return;
                    }
                    options=saved;
                }
                if let Some(v)=main_window::Session::allowed_view(&a["view"]){active_view=v;}
                for child in views.values_mut() {
                    message_placement_dirty |= child.remember_placement(&mut session, &options);
                }
                session.checkpoint(&store.root,&options,&views[&main].window,before_prompt.as_ref(),&active_view);
                if message_placement_dirty {let _=session.save(&store.root);}
                notice.hide();
                stop.store(true, Ordering::Release);
                backup_stop.store(true,Ordering::Release);
                drag_files.clear();
                *flow = ControlFlow::Exit
            }
            Event::UserEvent(Ui::OpenArrivals(epoch,ids))=>{
                let access=store.access.status();
                if !access.locked && access.epoch==epoch && preparing.is_none() {
                    if let Some(view)=views.get(&main) {
                        main_window::reveal(&view.window);
                        js(view,"sioniOpenArrivals",json!(ids));
                    }
                }
            }
            Event::UserEvent(Ui::DesktopChanged(next))=>{
                options=next;notice.hide();
                schedule_save(&mut save_due,flow);
            }
            Event::UserEvent(Ui::Progress(data)) => {
                if let Some(value)=data.get("desktopMail") {
                    if !store.access.status().locked && options.notify {
                        if let (Some(main),Ok(summary))=(views.get(&main),serde_json::from_value::<Arrival>(value.clone())) {
                            notice.show(&main.window,&summary,&options,theme,language,false);
                        }
                    }
                    return;
                }
                if store.access.status().locked {return;}
                if let Some(v) = views.get(&main) {
                    js(v, "sioniProgress", data)
                }
            }
            Event::UserEvent(Ui::LanguageChanged(next)) => {
                language = next;
                if let Some(view) = views.get_mut(&main) { view.language = next; }
            }
            Event::UserEvent(Ui::ThemeChanged(next)) => {
                theme = next;
                let (native, surface) = window_colors(theme);
                let script = format!("if(window.SIONI){{window.SIONI.theme={};window.sioniTheme?.(window.SIONI.theme)}}", json!(theme));
                for view in views.values() {
                    view.window.set_theme(Some(native));
                    view.window.set_background_color(Some(surface));
                    let _ = view.web.set_background_color(surface);
                    let _ = view.web.evaluate_script(&script);
                }
            }
            Event::UserEvent(Ui::MailNoteChanged(id)) => {
                if !store.access.status().locked {
                    for view in views.values() {js(view,"sioniMailNoteChanged",id.into());}
                }
            }
            Event::UserEvent(Ui::Changed) => {
                if store.access.status().locked {return;}
                for v in views.values() {
                    js(v, "sioniChanged", Value::Null);
                }
            }
            _ => (),
        }
        // Drain accepted sends, exports and writes before final folder cleanup and exit.
        if requests.is_empty() && exports.is_empty() {
            match pending_exit.take() {
                Some(args) => {
                    cleaning=true;
                    if let Some(profile_id)=args["switchProfile"].as_str() {
                        let problem=crate::profile::restart(&store,profile_id).err().map(|e|format!("{e:#}"));
                        let _=proxy.send_event(Ui::FinishQuit(args,problem));
                    } else if args["restartRestore"] == true {
                        let data = store.clone();
                        let events = proxy.clone();
                        thread::spawn(move || {
                            // The new process waits for this process and its profile lock.
                            // A failed launch leaves the current profile and the staged import intact.
                            let handoff = crate::backup::ready_to_open(&data).and_then(|manifest| {
                                std::process::Command::new(std::env::current_exe()?)
                                    .arg("--resume-after-restore").arg(std::process::id().to_string())
                                    .arg("--data-dir").arg(&data.root).spawn()?;
                                // After the successor is started it owns crash recovery. The journal
                                // also covers AV/file locks encountered halfway through a directory swap.
                                if let Err(err) = crate::backup::install_verified(&data.root, &manifest) {
                                    eprintln!("Wiederherstellung wird beim Start fortgesetzt: {err:#}");
                                }
                                Ok(())
                            });
                            let problem = handoff.err().map(|err| format!("{err:#}"));
                            let _ = events.send_event(Ui::FinishQuit(args, problem));
                        });
                    } else if options.cleanup_on_exit() {
                        let worker_store=store.clone();
                        let settings=options.clone();
                        let events=proxy.clone();
                        thread::spawn(move || {
                            let problem=crate::deletion::clean_on_exit(&worker_store,&settings).err().map(|e|e.to_string());
                            let _=events.send_event(Ui::FinishQuit(args,problem));
                        });
                    } else {
                        let _=proxy.send_event(Ui::FinishQuit(args,None));
                    }
                }
                None => {}
            }
        }
    })
}

#[cfg(test)]
mod reminder_window_tests {
    use super::*;
    use tao::platform::windows::{EventLoopBuilderExtWindows, WindowExtWindows};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_EXSTYLE, WS_EX_TOPMOST};
    #[test]
    #[ignore = "Erfordert eine interaktive Windows-Sitzung"]
    fn popup_is_visible_above_a_minimized_main_window() -> Result<()> {
        let mut builder=EventLoopBuilder::<()>::with_user_event();
        builder.with_any_thread(true);
        let events=builder.build();
        let main=WindowBuilder::new().with_title("Sioni QA").build(&events)?;
        main.set_minimized(true);
        assert!(main.is_minimized());
        let popup=reminder_window_builder(WindowBuilder::new()).build(&events)?;
        assert!(!popup.is_visible());
        present_reminder_window(&popup,true);
        assert!(popup.is_visible() && !popup.is_minimized() && main.is_minimized());
        let style=unsafe {GetWindowLongPtrW(popup.hwnd() as _,GWL_EXSTYLE)};
        assert_ne!(style & WS_EX_TOPMOST as isize,0);
        popup.set_minimized(true);
        present_reminder_window(&popup,false);
        assert!(popup.is_minimized());
        present_reminder_window(&popup,true);
        assert!(!popup.is_minimized() && main.is_minimized());
        Ok(())
    }
}
