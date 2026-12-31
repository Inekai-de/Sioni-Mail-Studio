#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]
mod note134;
mod pst134;
mod planning133;
mod daily;
mod app_lock;
mod app_updates;
mod desktop_settings;
mod attachment_preview;
mod attachment_selection;
mod pdf_search;
mod desk15;
mod studio16;
#[cfg(test)]
mod document_workflow_tests;
mod attachment_guard;
mod sender_identity;
mod spam_similarity;
#[cfg(test)]
mod spam_learning_tests;
mod backup;
mod automatic_backup;
mod compose;
mod forwarded_messages;
mod contact_details;
mod contact_photo;
#[cfg(test)]
mod contact_photo_tests;
#[cfg(test)]
mod archive_contact_tests;
#[cfg(test)]
mod import_routing_tests;
#[cfg(test)]
mod import_sync_tests;
mod calendar_share;
mod calendar_books;
mod calendar_moves;
#[cfg(test)]
mod calendar_moves_tests;
#[cfg(test)]
mod calendar_event_tests;
#[cfg(test)]
mod calendar_share_tests;
mod calendar_transport;
mod reply_contacts;
mod conversations;
mod dav;
#[cfg(windows)]
mod desktop;
mod feeds;
mod favorites;
mod favorite_transfer;
#[cfg(test)]
mod favorite_transfer_tests;
mod mail_sort;
mod mail_navigation;
mod folder_navigation;
mod sidebar_order;
mod images;
mod shown_pictures;
mod language;
mod invitations;
#[cfg(test)]
mod mailbox_tests;
mod mailboxes;
#[cfg(test)]
mod mail_list_tests;
mod protection;
#[cfg(test)]
mod protection_tests;
#[cfg(test)]
mod security_upgrade_tests;
mod mail_scanner;
mod security_providers;
mod meetings;
#[cfg(test)]
mod migration_tests;
mod mime;
mod network;
mod import_sync;
mod oauth;
mod ms_calendar;
mod openpgp;
mod organizer;
mod inbox_cleanup;
mod mail_policy;
mod shared_accounts;
mod shared_send;
mod shared_mail;
mod series;
mod rule_files;
mod calendar_actions;
mod inbox_focus;
mod holidays;
mod outlook_files;
mod dispatch_rules;
mod meeting_extras;
mod event_context;
mod invite_policy;
mod time_buffers;
mod task_blocks;
mod archive_tools;
mod report_log;
mod event_templates;
mod delivery_tips;
mod sent_tools;
mod link_cards;
mod ldap_book;
mod org_book;
mod calendar_delegates;
mod meeting_chat;
mod work_graph;
mod reactions;
mod mail_receipts;
mod mail_merge;
mod mail_polls;
mod offline_mail;
#[cfg(windows)]
mod speech;
#[cfg(any(windows, test))]
mod file_drag;
#[cfg(any(windows, test))]
mod mail_ipc;
#[cfg(test)]
mod smtp_roundtrip_tests;
mod outbox;
mod comfort28;
mod outlook;
mod smime;
mod planning;
mod pop3;
mod pop_import;
mod protocol_switch;
mod imap_switch;
mod switch_access;
mod switch_file;
#[cfg(test)]
mod pop_import_tests;
mod productivity;
#[cfg(test)]
mod productivity_tests;
mod profile;
mod rules;
mod rule_forward;
#[cfg(test)]
mod rule_forward_tests;
mod safe_senders;
mod sender_directory;
mod move_rules;
mod message_notes;
mod mail_comfort;
#[cfg(test)]
mod comfort_tests;
#[cfg(test)]
mod archive_rule_tests;
mod service;
mod store;
mod vault20;
mod deletion;
mod trash_restore;
mod task_format;
#[cfg(test)]
mod task_sync_tests;
#[cfg(test)]
mod tests;
mod transfer;
#[cfg(test)]
mod workflow_tests;
mod workflows;
#[cfg(windows)]
mod webview_runtime;

#[cfg(windows)]
fn main() {
    if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--verify-device201")){std::process::exit(match vault20::device_test(){Ok(_)=>0,Err(e)=>{eprintln!("{e:#}");3}});}
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--verify-storage20")){std::process::exit(if vault20::self_test().is_ok(){0}else{2});}
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--verify-update-root")) {
        std::process::exit(if app_updates::verify_embedded_root().is_ok() { 0 } else { 1 });
    }
    if let Err(e) = start() {
        let msg = format!("{e:#}");
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Sioni Mail Studio")
            .set_description(msg)
            .show();
    }
}
#[cfg(windows)]
fn start() -> anyhow::Result<()> {
    comfort28::init();
    if let Some(pid) = std::env::args_os().skip_while(|a| a != "--resume-after-restore" && a != "--resume-after-profile")
        .nth(1).and_then(|a| a.to_str()?.parse::<u32>().ok()) {
        profile::wait_for_previous(pid)?;
    }
    let (standard, demo) = profile::location()?;
    let explicit = std::env::args_os().any(|a| a == "--data-dir");
    let Some(mut root) = (if demo || explicit { Some(standard.clone()) } else {
        profile::choose(&standard)?
    }) else { return Ok(()); };
    let portable_dir = profile::portable_directory()?;
    if !webview_runtime::ensure_available(&root)? {
        return Ok(());
    }
    let mut lock = profile::ProfileLock::acquire(&root)?;
    vault20::startup(&root)?;
    let portable = portable_dir.is_some();
    if !demo && !portable && !explicit && root == standard {
        let pref = profile::read_json(&profile::preferences_path()?)?;
        if let Some(dest) = pref["pending_move"]["destination"].as_str() {
            let src = pref["pending_move"]["source"].as_str().unwrap_or("");
            anyhow::ensure!(
                std::path::Path::new(src).canonicalize()? == root.canonicalize()?,
                "Vorgemerkter Datenpfad gehört zu einem anderen Profil."
            );
            let source = store::Store {
                root: root.canonicalize()?,
                access: Default::default(),
                ready_restore: Default::default(),
                sender_photos: Default::default(),
                shown_pictures: Default::default(),
            };
            let path = std::path::Path::new(dest);
            profile::ensure_main_move(&source, path)?;
            backup::copy_profile(&source, path)?;
            let next = profile::ProfileLock::acquire(path)?;
            lock = next;
            root = path.to_owned();
        }
    }
    backup::at_start(&root)?;
    let existing = root.join("mail.sqlite3").is_file();
    let store = store::Store::open(&root)?;
    let db = store.db()?;
    profile::mark_version(&db, existing && !demo)?;
    let _=profile::prune_pop_credentials(&store.root,&db);
    store::set(&db, "demo_mode", &serde_json::json!(demo))?;
    if demo {
        organizer::demo(&db, &store)?;
    }
    drop(db);
    desktop::run(store, lock)
}
#[cfg(not(windows))]
fn main() {
    #[cfg(windows)]
    if std::env::args_os().nth(1).as_deref()==Some(std::ffi::OsStr::new("--verify-storage20")){std::process::exit(if vault20::self_test().is_ok(){0}else{2});}
    eprintln!("Die Desktopanwendung ist für Windows x64 bestimmt.");
}
