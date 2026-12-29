//! File hand-off for Windows. Never publish a profile path through Explorer.
use crate::{
    attachment_guard, mime, security_providers,
    store::{n, Store},
};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(crate) struct Export {
    pub(crate) path: PathBuf,
    // Keep the staging area while a receiving composer can still reference its file.
    _folder: tempfile::TempDir,
}

pub(crate) fn stage(store: &Store, arg: &Value) -> Result<Export> {
    let db = store.db()?;
    ensure!(
        arg.get("secure_message").is_none() && arg.get("part").is_none(),
        "Bitte geschützte Anhänge zuerst explizit speichern."
    );
    let (name, data) = if let Some(path) = arg.get("path").and_then(Value::as_str) {
        // Only entered after the desktop has matched the path against this
        // composer's native picker / drop history. Check it again before copying.
        let path = Path::new(path);
        ensure!(
            path.is_absolute() && path.is_file(),
            "Die Datei ist nicht mehr verfügbar."
        );
        let name = mime::clean_name(
            path.file_name()
                .and_then(|v| v.to_str())
                .context("Ungültiger Dateiname.")?,
        );
        let data = attachment_guard::read_file(path)?;
        if attachment_guard::enabled(&db)? {
            ensure!(
                attachment_guard::inspect(&name, &data) != attachment_guard::Verdict::Blocked,
                "Vom Virenschutz gesperrt"
            );
        }
        (name, data)
    } else {
        let id = n(arg, "id");
        let owner: i64 = db
            .query_row(
                &format!(
                    "SELECT m.id FROM attachments a JOIN messages m ON m.id=a.message_id
             JOIN folders f ON m.folder_id=f.id WHERE a.id=? AND a.is_attachment=1 AND {}",
                    crate::pdf_search::VISIBLE
                ),
                [id],
                |r| r.get(0),
            )
            .context("Dieser Anhang ist nicht mehr verfügbar.")?;
        let (name, path) = mime::attach_path(store, &db, id)?;
        let data = attachment_guard::read_file(&path)?;
        attachment_guard::for_action(&db, owner, &name, &data)?;
        (name, data)
    };
    // Same Attachment Services policy (including the Internet zone) as Save As.
    let folder = tempfile::Builder::new().prefix("Sioni-Drop-").tempdir()?;
    let leaf = security_providers::save_attachment_copy(folder.path(), &name, data.as_slice())?;
    Ok(Export {
        path: folder.path().join(leaf),
        _folder: folder,
    })
}

#[cfg(windows)]
pub(crate) fn begin(window: &tao::window::Window, item: &Export) -> Result<bool> {
    use tao::platform::windows::WindowExtWindows;
    use windows::core::HSTRING;
    use windows::Win32::{
        Foundation::HWND,
        System::{Com::IDataObject, Ole::DROPEFFECT_COPY},
        UI::Shell::{BHID_DataObject, IShellItem, SHCreateItemFromParsingName, SHDoDragDrop},
    };
    use windows_sys::Win32::UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON},
        WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON},
    };
    // Tao initializes OLE on the UI thread. A generic Shell drop source gives us
    // normal copy cursors, Escape cancellation and CF_HDROP for Explorer and Wry.
    unsafe {
        let primary = if GetSystemMetrics(SM_SWAPBUTTON) != 0 {
            VK_RBUTTON
        } else {
            VK_LBUTTON
        };
        if GetAsyncKeyState(primary.into()) >= 0 {
            return Ok(false);
        }
        let shell: IShellItem =
            SHCreateItemFromParsingName(&HSTRING::from(item.path.as_os_str()), None)?;
        let data: IDataObject = shell.BindToHandler(None, &BHID_DataObject)?;
        let effect = SHDoDragDrop(Some(HWND(window.hwnd() as _)), &data, None, DROPEFFECT_COPY)?;
        Ok(effect == DROPEFFECT_COPY)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{compose, store};
    use serde_json::json;

    #[test]
    fn drag_preserves_name_and_bytes_across_accounts_and_cleans_up() -> Result<()> {
        let root = tempfile::tempdir()?;
        let store = Store::open(root.path())?;
        let db = store.db()?;
        store::set(&db, "guard_attachments", &json!(false))?;
        db.execute_batch("INSERT INTO accounts(id,email) VALUES(1,'first@example.test'),(2,'second@example.test')")?;
        let inbox = store::folder(&db, Some(1), "Inbox", "inbox", None)?;
        let raw=b"From: sender@example.test\r\nSubject: Drag\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nHello\r\n--b\r\nContent-Type: image/gif\r\nContent-Disposition: attachment; filename=Article.gif\r\nContent-Transfer-Encoding: base64\r\n\r\nR0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==\r\n--b--\r\n";
        let mail = mime::store_raw(&store, &db, raw, inbox, Some(1), None, None)?;
        let id: i64 = db.query_row(
            "SELECT id FROM attachments WHERE message_id=?",
            [mail],
            |r| r.get(0),
        )?;
        let (_, original) = mime::attach_path(&store, &db, id)?;
        let data = std::fs::read(&original)?;
        let item = stage(&store, &json!({"id":id}))?;
        let path = item.path.clone();
        assert!(!path.starts_with(root.path()));
        assert_eq!(path.file_name().unwrap(), "Article.gif");
        assert_eq!(std::fs::read(&path)?, data);
        let incoming = compose::comfort::dropped_files(&json!({"paths":[path]}))?;
        let draft = compose::deliver(
            &store,
            &json!({"account_id":2,"subject":"Copy","text":"Test","files":[{"path":incoming[0]}]}),
            true,
        )?;
        let new_id = n(&draft["file_refs"][0], "id");
        assert_ne!(id, new_id);
        drop(item);
        assert!(!path.exists());
        assert_eq!(std::fs::read(original)?, data);
        let copy = stage(&store, &json!({"id":new_id}))?;
        assert_eq!(std::fs::read(&copy.path)?, data);
        assert_eq!(db.query_row("SELECT m.account_id FROM attachments a JOIN messages m ON m.id=a.message_id WHERE a.id=?",[new_id],|r|r.get::<_,i64>(0))?,2);
        db.execute(
            "INSERT INTO mail_file_notices VALUES(?,'Article.gif','Vom Virenschutz gesperrt')",
            [mail],
        )?;
        assert!(stage(&store, &json!({"id":id})).is_err());
        assert!(stage(&store, &json!({"id":new_id,"part":0})).is_err());
        assert!(stage(&store, &json!({"path":"missing.gif"})).is_err());
        let local = stage(&store, &json!({"path":copy.path}))?;
        assert_ne!(local.path, copy.path);
        assert_eq!(std::fs::read(&local.path)?, data);
        Ok(())
    }
}
