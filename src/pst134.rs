use crate::{
    mime,
    store::{self, n, s, Store},
};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use outlook_pst::{
    ltp::prop_context::PropertyValue as Prop,
    messaging::{
        attachment::{Attachment, AttachmentData, UnicodeAttachment},
        message::{Message, UnicodeMessage},
        store::{Store as PStore, UnicodeStore},
    },
    ndb::node_id::NodeId,
    UnicodePstFile,
};
use rusqlite::Connection;
use serde_json::{json, Value};
use std::{fs::File, path::Path, rc::Rc, sync::atomic::AtomicBool};

fn string(v: Option<&Prop>) -> String {
    let x = match v {
        Some(Prop::Unicode(t)) => String::from_utf16_lossy(t.buffer()),
        Some(Prop::String8(t)) => String::from_utf8_lossy(t.buffer()).into_owned(),
        _ => String::new(),
    };
    x.chars()
        .skip(if x.starts_with('\u{1}') { 2 } else { 0 })
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}
fn open(path: &str) -> Result<(Rc<UnicodeStore>, String)> {
    let path = Path::new(path);
    ensure!(
        path.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("pst")),
        "PST-Datei auswählen."
    );
    let f = File::open(path)?;
    let meta = f.metadata()?;
    ensure!(meta.is_file(), "Keine reguläre Datei.");
    let stamp = format!("{}-{:?}", meta.len(), meta.modified()?);
    let file = UnicodePstFile::read_from(Box::new(f))
        .context("Kein unterstütztes Unicode-PST oder Datei beschädigt")?;
    Ok((UnicodeStore::read(Rc::new(file))?, stamp))
}
fn message(st: &Rc<UnicodeStore>, id: u32, full: bool) -> Result<(Value, Vec<(String, Vec<u8>)>)> {
    let entry = st.properties().make_entry_id(NodeId::from(id))?;
    let fields = [
        0x37, 0x0c1a, 0x5d01, 0x0c1f, 0x0e04, 0x0e03, 0x0e06, 0x0e07, 0x1000, 0x1035,
    ];
    let m = UnicodeMessage::read(st.clone(), &entry, if full { None } else { Some(&fields) })?;
    let p = m.properties();
    let get = |k| string(p.get(k));
    let date = match p.get(0xe06) {
        Some(Prop::Time(t)) => chrono::DateTime::from_timestamp(t / 10000000 - 11644473600, 0)
            .map(|d| d.to_rfc3339())
            .unwrap_or_default(),
        _ => String::new(),
    };
    let mut files = vec![];
    if full {
        if let Some(t) = m.attachment_table() {
            for row in t.rows_matrix() {
                let att =
                    UnicodeAttachment::read(m.clone(), NodeId::from(u32::from(row.id())), None)?;
                let mut name = string(att.properties().get(0x3707));
                if name.is_empty() {
                    name = string(att.properties().get(0x3704));
                }
                if let Some(AttachmentData::Binary(b)) = att.data() {
                    files.push((mime::clean_name(&name), b.buffer().to_vec()));
                } else {
                    anyhow::bail!("Eingebettetes Outlook-Objekt kann nicht verlustfrei übernommen werden. Bitte Outlook-Import verwenden.")
                }
            }
        }
    }
    let mut address = get(0x5d01);
    if address.is_empty() {
        address = get(0xc1f)
    }
    Ok((
        json!({"id":id,"subject":get(0x37),"sender":get(0xc1a),"email":address,"to":get(0xe04),"cc":get(0xe03),"date":date,"text":get(0x1000),"mid":get(0x1035),"unread":p.message_flags().unwrap_or(1)&1==0,"files":files.iter().map(|(k,_)|k).collect::<Vec<_>>()}),
        files,
    ))
}
fn eml(v: &Value, files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let enc = |x: &str| format!("=?utf-8?B?{}?=", B64.encode(x));
    let safe = |k| s(v, k).replace(['\r', '\n'], " ");
    let mut body = format!(
        "Subject: {}\r\nFrom: {} <{}>\r\nTo: {}\r\nCc: {}\r\n",
        enc(s(v, "subject")),
        enc(s(v, "sender")),
        safe("email"),
        safe("to"),
        safe("cc")
    );
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(s(v, "date")) {
        body += &format!("Date: {}\r\n", d.to_rfc2822())
    }
    if mime::valid_message_id(s(v, "mid")) {
        body += &format!("Message-ID: {}\r\n", safe("mid"))
    }
    body+="MIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=Sioni_PST134\r\n\r\n--Sioni_PST134\r\nContent-Type: text/plain; charset=utf-8\r\n";
    let add = |out: &mut String, b: &[u8]| {
        out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        for line in B64.encode(b).as_bytes().chunks(76) {
            out.push_str(std::str::from_utf8(line).unwrap());
            out.push_str("\r\n")
        }
    };
    add(&mut body, s(v, "text").as_bytes());
    for (name, data) in files {
        body+=&format!("--Sioni_PST134\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=\"{}\"\r\n",enc(name));
        add(&mut body, data);
    }
    body += "--Sioni_PST134--\r\n";
    body.into_bytes()
}
pub fn run(store: &Store, db: &Connection, a: &Value, c: &AtomicBool) -> Result<Value> {
    let path = s(a, "path");
    let op = s(a, "op");
    let mut list = store::setting(db, "pst134", json!([]))?;
    if op == "pstList" {
        return Ok(list);
    }
    if op == "pstRemove" {
        list.as_array_mut()
            .context("Archivliste")?
            .retain(|v| s(v, "path") != path);
        store::set(db, "pst134", &list)?;
        return Ok(list);
    }
    let (st, stamp) = open(path)?;
    if op == "pstMount" {
        let root = st.properties().ipm_sub_tree_entry_id()?;
        let folder = st.open_folder(&root)?;
        let mut pending = vec![(folder, 0)];
        let mut tree = vec![];
        let mut seen = std::collections::HashSet::new();
        while let Some((f, depth)) = pending.pop() {
            crate::transfer::check(c)?;
            let id = u32::from(f.properties().node_id());
            ensure!(
                depth < 100 && seen.insert(id) && seen.len() < 50000,
                "Ungültige PST-Hierarchie"
            );
            tree.push(json!({"id":id,"name":f.properties().display_name().unwrap_or_default(),"depth":depth,"count":f.properties().content_count().unwrap_or_default()}));
            if let Some(t) = f.hierarchy_table() {
                for r in t.rows_matrix() {
                    let e = st
                        .properties()
                        .make_entry_id(NodeId::from(u32::from(r.id())))?;
                    pending.push((st.open_folder(&e)?, depth + 1));
                }
            }
        }
        let items = list.as_array_mut().context("Archivliste")?;
        items.retain(|v| s(v, "path") != path && s(v, "path") != s(a, "replace"));
        items.push(json!({"path":path}));
        store::set(db, "pst134", &list)?;
        return Ok(json!({"tree":tree,"stamp":stamp}));
    }
    ensure!(
        stamp == s(a, "stamp")
            && list
                .as_array()
                .is_some_and(|v| v.iter().any(|x| s(x, "path") == path)),
        "Archiv erneut öffnen."
    );
    if op == "pstRows" {
        let folder = st.open_folder(
            &st.properties()
                .make_entry_id(NodeId::from(u32::try_from(n(a, "folder"))?))?,
        )?;
        let mut out = vec![];
        let mut errors = 0;
        let mut next = 0;
        if let Some(t) = folder.contents_table() {
            for (i, r) in t
                .rows_matrix()
                .enumerate()
                .skip(usize::try_from(n(a, "offset"))?)
            {
                crate::transfer::check(c)?;
                if out.len() >= 80 {
                    next = i;
                    break;
                }
                if let Ok((mut v, _)) = message(&st, u32::from(r.id()), false) {
                    let date = s(&v, "date").get(..10).unwrap_or("");
                    if date < s(a, "from") || (!s(a, "until").is_empty() && date > s(a, "until")) {
                        continue;
                    }
                    if !["sender", "email", "to", "cc", "subject", "text"]
                        .iter()
                        .any(|k| {
                            s(&v, k)
                                .to_lowercase()
                                .contains(&s(a, "query").to_lowercase())
                        })
                    {
                        continue;
                    }
                    v["text"] = Value::Null;
                    out.push(v)
                } else {
                    errors += 1
                }
            }
        }
        return Ok(json!({"items":out,"next":next,"errors":errors}));
    }
    let (v, files) = message(&st, u32::try_from(n(a, "id"))?, true)?;
    if op == "pstPreview" {
        let (name, b) = files
            .get(usize::try_from(n(a, "index"))?)
            .context("Anhang")?;
        ensure!(b.len() <= 8 * 1024 * 1024, "Für die Vorschau zu groß.");
        ensure!(
            !matches!(
                crate::security_providers::scan_attachment(b, name),
                crate::security_providers::Scan::Blocked
            ),
            "Vom Virenschutz gesperrt."
        );
        if let Some(uri) = crate::images::data_image(b) {
            return Ok(json!({"image":uri}));
        }
        ensure!(
            ["txt", "csv", "md", "log"].contains(
                &name
                    .rsplit('.')
                    .next()
                    .unwrap_or("")
                    .to_ascii_lowercase()
                    .as_str()
            ),
            "Für diesen Dateityp bitte Speichern wählen."
        );
        return Ok(json!({"text":String::from_utf8_lossy(b)}));
    }
    if op == "pstSave" {
        let (name, b) = files
            .get(usize::try_from(n(a, "index"))?)
            .context("Anhang")?;
        crate::security_providers::save_attachment(Path::new(s(a, "target")), name, &b[..])?;
        return Ok(json!(true));
    }
    if op == "pstCopy" {
        let dest = n(a, "dest");
        ensure!(a["confirmed"]==true&&db.query_row("SELECT EXISTS(SELECT 1 FROM folders WHERE id=? AND kind IN ('inbox','archive','custom') AND trash_root IS NULL)",[dest],|r|r.get::<_,bool>(0))?,"Lokalen Zielordner wählen.");
        ensure!(
            !s(&v, "text").is_empty() || !files.is_empty(),
            "Kein lesbarer Nachrichtentext. Bitte Outlook-Import verwenden."
        );
        let result = mime::import_raw(
            store,
            db,
            &eml(&v, &files),
            dest,
            None,
            &mime::ImportMetadata {
                publish: db
                    .query_row("SELECT account_id FROM folders WHERE id=?", [dest], |r| {
                        r.get::<_, Option<i64>>(0)
                    })?
                    .map(|id| crate::import_sync::generation(db, id))
                    .transpose()?,
                policy: mime::DuplicatePolicy::Skip,
                flags: (v["unread"].as_bool(), None),
                date: None,
                category: None,
                opened_at: None,
                read_by_selection: false,
                favorite: None,
            },
        )?;
        return Ok(json!(matches!(result, mime::MailWrite::Added)));
    }
    Ok(v)
}
#[test]
#[ignore = "SIONI_TEST_PST points at Apache Tika testPST.pst"]
fn external_pst134() -> Result<()> {
    let path = std::env::var("SIONI_TEST_PST")?;
    let before = mime::digest(&std::fs::read(&path)?);
    let dir = tempfile::tempdir()?;
    let app = Store::open(dir.path())?;
    let db = app.db()?;
    let ask = |mut v: Value| {
        v["path"] = json!(path);
        run(&app, &db, &v, &AtomicBool::new(false))
    };
    let mounted = ask(json!({"op":"pstMount"}))?;
    let mut total = 0;
    let mut files = 0;
    let mut copies = 0;
    let dest: i64 = db.query_row(
        "SELECT id FROM folders WHERE account_id IS NULL AND kind='inbox' LIMIT 1",
        [],
        |r| r.get(0),
    )?;
    for f in mounted["tree"].as_array().unwrap() {
        let rows = ask(json!({"op":"pstRows","stamp":mounted["stamp"],"folder":f["id"]}))?;
        for row in rows["items"].as_array().unwrap() {
            total += 1;
            let mut v = json!({"op":"pstRead","stamp":mounted["stamp"],"id":row["id"]});
            match ask(v.clone()) {
                Ok(m) => {
                    if files == 0 && !m["files"].as_array().unwrap().is_empty() {
                        let mut q = v.clone();
                        q["op"] = json!("pstSave");
                        q["index"] = json!(0);
                        let dest = dir.path().join(s(&json!({"f":m["files"][0]}), "f"));
                        q["target"] = json!(dest);
                        ask(q)?;
                        assert!(dest.metadata()?.len() > 0);
                    }
                    files += m["files"].as_array().unwrap().len();
                    if !s(&m, "text").is_empty() {
                        v["op"] = json!("pstCopy");
                        v["dest"] = dest.into();
                        v["confirmed"] = true.into();
                        if ask(v.clone())? == true {
                            copies += 1;
                            assert_eq!(ask(v)?, false);
                        }
                    }
                }
                Err(e) => eprintln!("{e}"),
            }
        }
    }
    eprintln!("rows {total}, attachments {files}, copies {copies}");
    assert!(total > 0 && copies > 0);
    ask(json!({"op":"pstRemove"}))?;
    assert_eq!(before, mime::digest(&std::fs::read(path)?));
    Ok(())
}
