use super::*;
use std::io::BufRead;
use std::time::{Duration, Instant};

#[derive(Default)]
struct Stream {
    folders: HashMap<PathBuf, String>,
    journal: Option<BufReader<File>>,
    partial: String,
    handled: usize,
    total: Option<usize>,
    read: usize,
    source_blocked: usize,
    source_errors: usize,
    folder: String,
    last: Option<Instant>,
}

impl Stream {
    fn map(
        &mut self,
        import: &mut Import,
        physical: &Path,
        logical: &str,
        depth: usize,
    ) -> Result<()> {
        ensure!(depth < 64, "Die Ordnerstruktur ist zu tief.");
        self.folders.insert(physical.to_owned(), logical.to_owned());
        for e in fs::read_dir(physical)? {
            let e = e?;
            let p = e.path();
            if !e.file_type()?.is_dir() {
                continue;
            }
            let meta = p.join(".sioni-folder.json");
            if !meta.is_file() {
                continue;
            }
            let v: Value = serde_json::from_slice(&fs::read(meta)?)?;
            let child = below(
                logical,
                v["name"].as_str().context("Outlook-Ordnername fehlt.")?,
            );
            import.observe(&child, v["kind"].as_str())?;
            self.map(import, &p, &child, depth + 1)?;
        }
        Ok(())
    }

    fn pump(&mut self, import: &mut Import, root: &Path, dest: &str, finished: bool) -> Result<()> {
        if self.journal.is_none() {
            let file = match File::open(root.join(".sioni-ready")) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
                Err(e) => return Err(e.into()),
            };
            self.map(import, root, dest, 0)?;
            self.journal = Some(BufReader::new(file));
        }
        let start = Instant::now();
        loop {
            check(import.cancel)?;
            let size = self
                .journal
                .as_mut()
                .unwrap()
                .read_line(&mut self.partial)?;
            if size == 0 || !self.partial.ends_with('\n') {
                break;
            }
            let line = std::mem::take(&mut self.partial);
            let parts: Vec<_> = line.trim_end().split('/').collect();
            let leaf = parts.last().copied().unwrap_or("");
            let valid = leaf.split_once('.').is_some_and(|(stem, ext)| {
                stem.len() == 32
                    && stem.bytes().all(|b| b.is_ascii_hexdigit())
                    && matches!(ext, "eml" | "ics" | "vcf")
            });
            ensure!(
                valid
                    && parts.len() <= 64
                    && parts[..parts.len() - 1]
                        .iter()
                        .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit())),
                "Der Outlook-Konverter hat einen ungültigen Eintrag gemeldet."
            );
            let path = parts.iter().fold(root.to_owned(), |p, c| p.join(c));
            let folder = self
                .folders
                .get(path.parent().context("Ordner fehlt.")?)
                .context("Outlook-Ordnername fehlt.")?;
            if let Err(err) = import.file(&path, folder, Layout::Outlook, false, parts.len()) {
                check(import.cancel)?;
                import.file_error(folder, &path, &err);
            }
            // These files belong to the converter. The finishing pass never consumes an unannounced item.
            let _ = fs::remove_file(&path);
            if extension(&path) == "eml" {
                let _ = fs::remove_file(path.with_extension("json"));
            }
            self.folder = folder.clone();
            self.handled += 1;
            if !finished && start.elapsed() >= Duration::from_millis(150) {
                break;
            }
            if self
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_millis(300))
            {
                self.report(import);
            }
        }
        if self.handled > 0
            && (finished
                || self
                    .last
                    .is_none_or(|t| t.elapsed() >= Duration::from_millis(300)))
        {
            self.report(import);
        }
        Ok(())
    }
    fn report(&mut self, import: &Import) {
        self.last = Some(Instant::now());
        (import.show)(
            json!({"phase":"outlook-stream","label":"Outlook lesen und in Sioni speichern","folder":self.folder,
            "current":self.read.max(self.handled),"total":self.total,"stored":self.handled,"added":import.count,
            "duplicates":import.duplicates,"replaced":import.replaced,"blocked":import.blocked+self.source_blocked,"readErrors":import.read_errors+self.source_errors}),
        );
    }
}

pub(super) fn transfer(
    import: &mut Import,
    pst: Option<&Path>,
    store_id: Option<&str>,
    root: &Path,
    dest: &str,
    depth: usize,
) -> Result<()> {
    let cancel = import.cancel;
    let show = import.show;
    let mut stream = Stream::default();
    let mut consume = |event: Option<&Value>| {
        if let Some(v) = event {
            if v["phase"] == "outlook-read" {
                stream.read = v["current"].as_u64().unwrap_or_default() as usize;
                stream.source_blocked = v["sourceBlocked"].as_u64().unwrap_or_default() as usize;
                stream.source_errors = v["sourceReadErrors"].as_u64().unwrap_or_default() as usize;
                stream.total = v["total"].as_u64().map(|n| n as usize);
                if stream.handled == 0 {
                    let mut progress = v.clone();
                    progress["added"] = import.count.into();
                    progress["duplicates"] = import.duplicates.into();
                    progress["replaced"] = import.replaced.into();
                    progress["blocked"] = (import.blocked + stream.source_blocked).into();
                    progress["readErrors"] = (import.read_errors + stream.source_errors).into();
                    show(progress);
                }
            } else {
                show(v.clone());
            }
        }
        stream.pump(import, root, dest, false)
    };
    let extracted = if let Some(p) = pst {
        crate::outlook::extract(p, root, cancel, show, &mut consume)
    } else {
        crate::outlook::extract_store(
            store_id.context("Outlook-Postfach fehlt.")?,
            root,
            cancel,
            show,
            &mut consume,
        )
    };
    check(cancel)?;
    stream.pump(import, root, dest, true)?;
    extracted?;
    ensure!(
        stream.partial.is_empty(),
        "Der Outlook-Konverter hat einen ungültigen Eintrag gemeldet."
    );
    import.journal_complete = stream.journal.is_some();
    // Also recognises exchanges produced by an older converter without a journal.
    let total = fs::read_to_string(root.join(".sioni-written"))
        .ok()
        .and_then(|s| s.trim().parse().ok());
    import.filing = Some((stream.handled, total, Instant::now()));
    import.filing_progress(dest, false, true);
    let tail = import.read_dir(root, dest, Layout::Outlook, depth);
    import.filing_progress(dest, false, true);
    import.filing = None;
    import.journal_complete = false;
    tail
}

#[cfg(test)]
mod streaming_tests {
    use super::*;
    use std::io::Write;

    fn stage(root: &Path, seq: usize, raw: &[u8], subject: &str) -> Result<String> {
        let name = format!("{seq:032x}");
        let dir = root.join("1/2");
        fs::write(
            dir.join(format!("{name}.json")),
            serde_json::to_vec(&json!({"outlookSubject":subject,"key":format!("item-{seq}")}))?,
        )?;
        fs::write(dir.join(format!("{name}.eml")), raw)?;
        Ok(format!("1/2/{name}.eml"))
    }
    fn tree(root: &Path) -> Result<()> {
        for (path, name) in [("1", "Team"), ("1/2", "Briefe"), ("1/3", "Leer")] {
            let path = root.join(path);
            fs::create_dir_all(&path)?;
            fs::write(
                path.join(".sioni-folder.json"),
                serde_json::to_vec(&json!({"name":name,"kind":"custom"}))?,
            )?;
        }
        Ok(())
    }
    #[test]
    fn imports_committed_items_during_writing_and_retries_without_duplicates() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let store = Store::open(profile.path())?;
        tree(source.path())?;
        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let event_log = std::cell::RefCell::new(&mut events);
        let show = |value: Value| event_log.borrow_mut().push(value);
        let mut import = Import::new(&store, &cancel, &show, "Testimport")?;
        let raw = b"From: sample@example.test\r\nSubject: Demo\r\n\r\nFirst message.";
        let first = stage(source.path(), 1, raw, "Erster Brief")?;
        let mut journal = File::create(source.path().join(".sioni-ready"))?;
        write!(journal, "{first}")?;
        journal.flush()?;
        let mut stream = Stream::default();
        stream.pump(&mut import, source.path(), "Testimport", false)?;
        assert_eq!(import.count, 0);
        writeln!(journal)?;
        journal.flush()?;
        stream.pump(&mut import, source.path(), "Testimport", false)?;
        assert_eq!(
            import.count,
            1,
            "{:?}",
            store::rows(&import.db, "SELECT subject,reason FROM import_findings", [])?
        );
        let published = store.db()?.query_row(
            "SELECT raw_path FROM messages WHERE subject='Erster Brief'",
            [],
            |r| r.get::<_, String>(0),
        )?;
        assert!(store.root.join(&published).is_file());
        let second = stage(source.path(), 2, raw, "Zweiter Brief")?;
        writeln!(journal, "{second}")?;
        journal.flush()?;
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        assert!(stream
            .pump(&mut import, source.path(), "Testimport", false)
            .is_err());
        assert_eq!(import.count, 1);
        cancel.store(false, std::sync::atomic::Ordering::Relaxed);
        drop(journal);
        drop(stream);
        drop(import);
        let mut retry = Import::new(&store, &cancel, &show, "Testimport")?;
        let first = stage(source.path(), 1, raw, "Erster Brief")?;
        fs::write(
            source.path().join(".sioni-ready"),
            format!("{first}\n{second}\n"),
        )?;
        let stray = stage(source.path(), 3, raw, "Unvollständig")?;
        let mut resumed = Stream::default();
        resumed.pump(&mut retry, source.path(), "Testimport", true)?;
        retry.journal_complete = true;
        retry.read_dir(source.path(), "Testimport", Layout::Outlook, 0)?;
        assert_eq!((retry.count, retry.duplicates), (1, 1));
        assert!(source.path().join(stray).is_file());
        assert_eq!(
            retry
                .db
                .query_row("SELECT count(*) FROM messages", [], |r| r.get::<_, i64>(0))?,
            2
        );
        assert_eq!(
            retry.db.query_row(
                "SELECT count(*) FROM folders WHERE name='Testimport/Team/Leer'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1
        );
        assert!(event_log
            .borrow()
            .iter()
            .any(|e| e["phase"] == "outlook-stream" && e["added"] == 1));
        Ok(())
    }
    #[test]
    fn blocked_duplicate_and_read_error_have_separate_counts_and_report_entries() -> Result<()> {
        use crate::{attachment_guard as guard, security_providers::Scan};
        let profile = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let store = Store::open(profile.path())?;
        tree(source.path())?;
        let cancel = AtomicBool::new(false);
        let mut import = Import::new(&store, &cancel, &|_| {}, "Testimport")?;
        let clean = b"From: demo@example.test\r\nMessage-ID: <demo@example.test>\r\n\r\nSample";
        let blocked=b"From: demo@example.test\r\nContent-Type: application/octet-stream; name=fixture.txt\r\n\r\nSample";
        let mut journal = File::create(source.path().join(".sioni-ready"))?;
        for (seq, raw, subject) in [
            (1, clean.as_slice(), "A"),
            (2, clean.as_slice(), "A"),
            (3, blocked.as_slice(), "Prüfbeispiel"),
        ] {
            writeln!(journal, "{}", stage(source.path(), seq, raw, subject)?)?;
        }
        let missing = stage(source.path(), 4, b"", "Nicht lesbar")?;
        fs::remove_file(source.path().join(&missing))?;
        writeln!(journal, "{missing}")?;
        drop(journal);
        guard::TEST_PROVIDER.with(|c| {
            c.set(Some(|_, name| {
                if name == "fixture.txt" {
                    Scan::Blocked
                } else {
                    Scan::Checked
                }
            }))
        });
        let read = Stream::default().pump(&mut import, source.path(), "Testimport", true);
        guard::TEST_PROVIDER.with(|c| c.set(None));
        read?;
        assert_eq!(
            (
                import.count,
                import.duplicates,
                import.blocked,
                import.read_errors
            ),
            (1, 1, 1, 1),
            "{:?}",
            store::rows(&import.db, "SELECT subject,reason FROM import_findings", [])?
        );
        let findings = store::rows(
            &import.db,
            "SELECT kind,subject,folder FROM import_findings WHERE run=? ORDER BY seq",
            [&import.report_id],
        )?;
        assert_eq!(
            findings[0],
            json!({"kind":"blocked","subject":"Prüfbeispiel","folder":"Testimport/Team/Briefe"})
        );
        assert_eq!(findings[1]["kind"], "read");
        assert_eq!(findings[1]["subject"], "Nicht lesbar");
        assert_eq!(
            import
                .db
                .query_row("SELECT count(*) FROM attachments", [], |r| r
                    .get::<_, i64>(0))?,
            0
        );
        Ok(())
    }
    #[test]
    fn rejects_journal_entries_outside_the_exchange() -> Result<()> {
        let profile = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let store = Store::open(profile.path())?;
        let cancel = AtomicBool::new(false);
        fs::write(source.path().join(".sioni-ready"), b"../outside.eml\n")?;
        let mut import = Import::new(&store, &cancel, &|_| {}, "Testimport")?;
        assert!(Stream::default()
            .pump(&mut import, source.path(), "Testimport", true)
            .is_err());
        assert_eq!(import.count, 0);
        Ok(())
    }

    #[test]
    fn a_thousand_messages_stream_and_repeat_without_copying_mail_twice() -> Result<()> {
        use std::{sync::mpsc, thread, time::Duration};
        const COUNT: usize = 1000;
        let profile = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let store = Store::open(profile.path())?;
        tree(source.path())?;
        let cancel = AtomicBool::new(false);
        let root = source.path();
        for repeat in [false, true] {
            let start = Instant::now();
            let mut import = Import::new(&store, &cancel, &|_| {}, "Testimport")?;
            let (first_ready, wait_first) = mpsc::channel();
            let (first_saved, wait_saved) = mpsc::channel();
            let mut stream = Stream::default();
            thread::scope(|scope| -> Result<()> {
                let producer=scope.spawn(move ||->Result<()>{
                    let mut journal=std::io::BufWriter::new(File::create(root.join(".sioni-ready"))?);
                    for seq in 1..=COUNT{
                        let raw=format!("From: local@example.test\r\nMessage-ID: <{seq}@example.test>\r\nSubject: Archivbrief {seq}\r\n\r\nSynthetischer Brief Nummer {seq}");
                        writeln!(journal,"{}",stage(root,seq,raw.as_bytes(),&format!("Archivbrief {seq}"))?)?;
                        if seq==1 {journal.flush()?;first_ready.send(())?;wait_saved.recv_timeout(Duration::from_secs(20))?;}
                        if seq%24==0 {journal.flush()?;}
                    }
                    journal.flush()?;Ok(())
                });
                wait_first.recv_timeout(Duration::from_secs(20))?;
                stream.pump(&mut import, root, "Testimport", false)?;
                first_saved.send(())?;
                assert_eq!(stream.handled, 1);
                while !producer.is_finished() {
                    stream.pump(&mut import, root, "Testimport", false)?;
                    thread::sleep(Duration::from_millis(5));
                }
                producer.join().expect("synthetic producer")?;
                stream.pump(&mut import, root, "Testimport", true)?;
                Ok(())
            })?;
            let expected = if repeat { (0, COUNT) } else { (COUNT, 0) };
            assert_eq!((import.count, import.duplicates), expected);
            assert_eq!(import.blocked + import.read_errors, 0);
            assert_eq!(
                import
                    .db
                    .query_row("SELECT count(*) FROM messages", [], |r| r
                        .get::<_, usize>(0))?,
                COUNT
            );
            println!(
                "SYNTHETIC_STAGING repeat={repeat} items={COUNT} elapsed_ms={}",
                start.elapsed().as_millis()
            );
        }
        Ok(())
    }
}
