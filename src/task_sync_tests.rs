use crate::{
    dav, planning, service,
    store::{n, s, Store},
    task_format, transfer,
};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};

fn run(store: &Store, cmd: &str, args: Value) -> Result<Value> {
    service::run(store, cmd, &args, &AtomicBool::new(false), &|_| {})
}
fn tasks(store: &Store) -> Result<Vec<Value>> {
    planning::tasks(&store.db()?)
}
type Objects = Arc<Mutex<BTreeMap<String, (usize, String)>>>;
struct Server {
    address: SocketAddr,
    objects: Objects,
    stop: Arc<AtomicBool>,
    fail: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Server {
    fn new() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let address = listener.local_addr()?;
        let objects = Objects::default();
        let stop = Arc::new(AtomicBool::new(false));
        let fail = Arc::new(AtomicBool::new(false));
        let (all, done, errors) = (objects.clone(), stop.clone(), fail.clone());
        let worker = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                if done.load(Ordering::Relaxed) {
                    break;
                }
                stream
                    .set_read_timeout(Some(std::time::Duration::from_secs(10)))
                    .unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let parts: Vec<_> = first.split_whitespace().collect();
                let (method, path) = (parts[0], parts[1]);
                let mut headers = BTreeMap::new();
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = h.split_once(':') {
                        headers.insert(k.to_lowercase(), v.trim().to_owned());
                    }
                }
                let len = headers
                    .get("content-length")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(0);
                let mut body = vec![0; len];
                reader.read_exact(&mut body).unwrap();
                let mut objs = all.lock().unwrap();
                let mut tag = String::new();
                let (code, response) = match method {
                    "PROPFIND" => {
                        let components = if path == "/events-only/" {
                            "<C:comp name=\"VEVENT\"/>"
                        } else {
                            "<C:comp name=\"VEVENT\"/><C:comp name=\"VTODO\"/>"
                        };
                        let mut xml=format!("<D:multistatus xmlns:D=\"DAV:\" xmlns:C=\"urn:ietf:params:xml:ns:caldav\"><D:response><D:href>{path}</D:href><D:propstat><D:prop><D:resourcetype><D:collection/><C:calendar/></D:resourcetype><C:supported-calendar-component-set>{components}</C:supported-calendar-component-set></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>");
                        for (p, (version, _)) in objs.iter().filter(|(p, _)| p.starts_with(path)) {
                            xml.push_str(&format!("<D:response><D:href>{p}</D:href><D:propstat><D:prop><D:getetag>&quot;{version}&quot;</D:getetag></D:prop><D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"));
                        }
                        (207, xml + "</D:multistatus>")
                    }
                    "GET" => {
                        if let Some((version, data)) = objs.get(path) {
                            tag = format!("ETag: \"{version}\"\r\n");
                            (200, data.clone())
                        } else {
                            (404, String::new())
                        }
                    }
                    "PUT" | "DELETE" => {
                        let old = objs.get(path).map(|v| v.0);
                        if errors.load(Ordering::Relaxed) {
                            (503, String::new())
                        } else if old
                            .map(|v| headers.get("if-match") == Some(&format!("\"{v}\"")))
                            .unwrap_or(headers.get("if-none-match").is_some_and(|v| v == "*"))
                        {
                            if method == "DELETE" {
                                objs.remove(path);
                                (204, String::new())
                            } else {
                                let v = old.unwrap_or(0) + 1;
                                objs.insert(path.into(), (v, String::from_utf8(body).unwrap()));
                                tag = format!("ETag: \"{v}\"\r\n");
                                (201, String::new())
                            }
                        } else {
                            (412, String::new())
                        }
                    }
                    _ => (405, String::new()),
                };
                write!(stream,"HTTP/1.1 {code} Response\r\nConnection: close\r\n{tag}Content-Length: {}\r\n\r\n{response}",response.len()).unwrap();
            }
        });
        Ok(Self {
            address,
            objects,
            stop,
            fail,
            worker: Some(worker),
        })
    }
    fn connect(&self, store: &Store, name: &str, path: &str) -> Result<i64> {
        dav::save_source(
            store,
            &json!({"name":name,"kind":"tasks","url":format!("http://{}{path}",self.address)}),
        )
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
        if let Some(w) = self.worker.take() {
            w.join().unwrap();
        }
    }
}
fn cal(body: &str) -> String {
    format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{body}END:VCALENDAR\r\n")
}
fn sync(store: &Store, id: i64) -> Result<Value> {
    dav::sync(store, id, &AtomicBool::new(false), &|_| {})
}

#[test]
fn caldav_tasks_two_devices_conflicts_capabilities_and_mixed_calendars() -> Result<()> {
    let server = Server::new()?;
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    let a = Store::open(first.path())?;
    let b = Store::open(second.path())?;
    let todo="BEGIN:VTODO\r\nUID:one@example.test\r\nDTSTAMP:20300101T000000Z\r\nSUMMARY:Einkauf\r\nDESCRIPTION:Notiz vom Telefon\r\nDUE;VALUE=DATE:20321231\r\nPRIORITY:2\r\nX-OTHER:erhalten\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER;VALUE=DATE-TIME:20321230T080000Z\r\nDESCRIPTION:Frist\r\nEND:VALARM\r\nEND:VTODO\r\n";
    {
        let mut o = server.objects.lock().unwrap();
        o.insert("/tasks/one.ics".into(), (1, cal(todo)));
        o.insert(
            "/tasks/series.ics".into(),
            (
                1,
                cal(&todo
                    .replace("one@example.test", "series@example.test")
                    .replace("SUMMARY:Einkauf", "SUMMARY:Serie\r\nRRULE:FREQ=WEEKLY")),
            ),
        );
        o.insert("/tasks/event.ics".into(),(1,cal("BEGIN:VEVENT\r\nUID:meeting@example.test\r\nSUMMARY:Termin\r\nDTSTART:20321231T090000Z\r\nEND:VEVENT\r\n")));
    }
    assert!(server
        .connect(&a, "Ohne Aufgaben", "/events-only/")
        .is_err());
    assert!(dav::sources(&a.db()?)?.is_empty());
    let aid = server.connect(&a, "Privat", "/tasks/")?;
    let bid = server.connect(&b, "Unterwegs", "/tasks/")?;
    assert_eq!(sync(&a, aid)?["issues"], json!([]));
    assert_eq!(sync(&b, bid)?["issues"], json!([]));
    assert_eq!(tasks(&a)?.len(), 2);
    assert_eq!(sync(&a, aid)?["count"], 0);
    let mut original = tasks(&a)?
        .into_iter()
        .find(|v| s(v, "title") == "Einkauf")
        .unwrap();
    let id = n(&original, "id");
    assert_eq!(original["priority"], 2);
    assert!(n(&original, "remind_at") > 0);
    let series = tasks(&a)?
        .into_iter()
        .find(|v| s(v, "title") == "Serie")
        .unwrap();
    assert!(!s(&series, "task_readonly").is_empty());
    let mut bad = series.clone();
    bad["title"] = "Nicht hochladen".into();
    assert!(dav::save_item(&a, "tasks", &bad).is_err());
    original["notes"] = "Auf dem PC geändert\nZweite Zeile".into();
    original["steps"] = json!([{"text":"Kaffee & Milch","done":true},{"text":"Brot","done":false}]);
    dav::save_item(&a, "tasks", &original)?;
    assert!(server.objects.lock().unwrap()["/tasks/one.ics"]
        .1
        .contains("X-OTHER:erhalten"));
    sync(&b, bid)?;
    let current = tasks(&b)?
        .into_iter()
        .find(|v| s(v, "title") == "Einkauf")
        .unwrap();
    assert_eq!(current["notes"], original["notes"]);
    assert_eq!(current["steps"], original["steps"]);
    run(
        &b,
        "saveItem",
        json!({"table":"tasks","data":{"id":current["id"],"dav_etag":current["dav_etag"],"done":true}}),
    )?;
    assert!(dav::save_item(&a, "tasks", &original).is_err());
    assert!(dav::delete_item(&a, "tasks", id, s(&original, "dav_etag")).is_err());
    sync(&a, aid)?;
    let updated = tasks(&a)?.into_iter().find(|v| n(v, "id") == id).unwrap();
    assert_eq!(updated["done"], 1);
    assert_eq!(updated["notes"], original["notes"]);
    assert_eq!(
        a.db()?.query_row(
            "SELECT count(*) FROM reminder_entries WHERE kind='tasks' AND item=?",
            [id],
            |r| r.get::<_, i64>(0)
        )?,
        0
    );
    server.fail.store(true, Ordering::Relaxed);
    let mut fail = updated.clone();
    fail["title"] = "Nicht gespeichert".into();
    assert!(dav::save_item(&a, "tasks", &fail).is_err());
    assert_eq!(
        tasks(&a)?.into_iter().find(|v| n(v, "id") == id).unwrap()["title"],
        "Einkauf"
    );
    server.fail.store(false, Ordering::Relaxed);
    let new = run(
        &a,
        "saveItem",
        json!({"table":"tasks","data":{"dav_source":aid,"resource_token":uuid::Uuid::new_v4().to_string(),"title":"Neue gemeinsame Aufgabe","due":"2033-01-04","priority":0,"notes":"Neu","steps":[],"remind_at":0}}),
    )?;
    sync(&b, bid)?;
    assert!(tasks(&b)?
        .iter()
        .any(|v| s(v, "title") == "Neue gemeinsame Aufgabe"));
    let new = tasks(&a)?.into_iter().find(|v| v["id"] == new).unwrap();
    dav::delete_item(&a, "tasks", n(&new, "id"), s(&new, "dav_etag"))?;
    sync(&b, bid)?;
    assert!(!tasks(&b)?
        .iter()
        .any(|v| s(v, "title") == "Neue gemeinsame Aufgabe"));
    let local = planning::save_task(&a.db()?, &json!({"title":"Nur lokal"}))?;
    dav::disconnect(&a, aid)?;
    assert_eq!(tasks(&a)?.len(), 1);
    assert_eq!(tasks(&a)?[0]["id"], local);
    assert!(server
        .objects
        .lock()
        .unwrap()
        .contains_key("/tasks/one.ics"));
    Ok(())
}

#[test]
fn complete_task_ics_round_trip_stable_identity_and_original_fields() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let store = Store::open(&dir.path().join("source"))?;
    let original = json!({"title":"Monatliche Prüfung äöü ".repeat(8),"due":"2032-01-31","repeat":"monthly","priority":2,"notes":"Zeile eins; Komma, Backslash \\ und\nZeile zwei","remind_at":1959062400i64,"steps":[{"text":"Teil eins, prüfen; morgen","done":true},{"text":"Teil zwei","done":false}]});
    let id = planning::save_task(&store.db()?, &original)?;
    let path = dir.path().join("aufgaben.ics");
    transfer::export(
        &store,
        "tasks-ics",
        &[id],
        &path,
        &AtomicBool::new(false),
        &|_| {},
    )?;
    let raw = std::fs::read_to_string(&path)?;
    assert!(raw.lines().all(|line| line.len() <= 75));
    assert!(!raw.contains("BEGIN:VEVENT"));
    assert!(raw.contains("RRULE:FREQ=MONTHLY"));
    let destination = Store::open(&dir.path().join("destination"))?;
    assert_eq!(transfer::import_cards(&destination.db()?, &raw)?, 1);
    assert_eq!(transfer::import_cards(&destination.db()?, &raw)?, 0);
    let imported = tasks(&destination)?.remove(0);
    for key in [
        "title",
        "due",
        "repeat",
        "priority",
        "notes",
        "remind_at",
        "steps",
    ] {
        assert_eq!(imported[key], original[key], "{key}");
    }
    assert_eq!(imported["uid"], tasks(&store)?[0]["uid"]);
    let calendar = task_format::calendar(&imported)?;
    assert_eq!(transfer::import_cards(&destination.db()?, &calendar)?, 0);
    let foreign=cal("BEGIN:VTODO\r\nUID:foreign@example.test\r\nSUMMARY:Fremde Uhrzeit\r\nDUE;TZID=Europe/Berlin:20320402T173000\r\nX-KEEP:Zusatz\r\nBEGIN:VALARM\r\nACTION:DISPLAY\r\nTRIGGER;RELATED=END:-PT30M\r\nDESCRIPTION:Erinnerung\r\nEND:VALARM\r\nEND:VTODO\r\n");
    transfer::import_cards(&store.db()?, &foreign)?;
    let foreign_task = tasks(&store)?
        .into_iter()
        .find(|v| s(v, "title") == "Fremde Uhrzeit")
        .unwrap();
    planning::save_task(
        &store.db()?,
        &json!({"id":foreign_task["id"],"notes":"Nur Notiz"}),
    )?;
    let edited = tasks(&store)?
        .into_iter()
        .find(|v| v["id"] == foreign_task["id"])
        .unwrap();
    let exported = task_format::component(&edited)?;
    assert!(exported.contains("DUE;TZID=Europe/Berlin:20320402T173000"));
    assert!(exported.contains("TRIGGER;RELATED=END:-PT30M"));
    assert!(exported.contains("X-KEEP:Zusatz"));
    let complex = foreign
        .replace("UID:foreign@example.test", "UID:complex@example.test")
        .replace("X-KEEP:Zusatz", "RRULE:FREQ=MONTHLY;BYDAY=1MO");
    transfer::import_cards(&store.db()?, &complex)?;
    let complex = tasks(&store)?
        .into_iter()
        .find(|v| s(v, "uid") == "complex@example.test")
        .unwrap();
    assert!(!s(&complex, "task_readonly").is_empty());
    assert!(planning::save_task(&store.db()?, &json!({"id":complex["id"],"done":true})).is_err());
    assert!(task_format::component(&complex)?.contains("RRULE:FREQ=MONTHLY;BYDAY=1MO"));
    Ok(())
}
