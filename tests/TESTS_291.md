# Prüfungen für 2.9.1

Die Python-Skripte brauchen Playwright, Chromium und für die Oberflächentests die mit cargo test --no-run --bin SioniMailStudio erzeugte Testdatei. Nur mit temporären Profilen ausführen.

- startup291compat.py CHROMIUM prüft die ursprünglichen Update-Szenarien.
- boot291.py TESTDATEI CHROMIUM startet die Oberfläche mit dem Rust-Testprozess. Im Testmodus kommt das Angebot aus einem synthetischen Profil. Die Prüfung umfasst vier Kombinationen für Start und Popup.
- ui291.py TESTDATEI CHROMIUM prüft den Ordnerschalter, einen konkurrierenden Mailhinweis und die Reaktion auf einen offenen Entwurf.
- settings291.py TESTDATEI CHROMIUM prüft den gespeicherten Installationsschalter und den Weg über die manuelle Update-Suche.
- matrix291.py TESTDATEI CHROMIUM prüft 256 Kombinationen mit simulierter Update-Schnittstelle.
- Für den Zusatztest signed_29_packages_291 in SIONI_FIXTURE_29 das Verzeichnis mit dem signierten 2.9-Katalog als catalog.json und den zwei unveränderten EXE-Dateien aus v2.9 angeben. Der Katalog muss noch gültig sein. cargo test --locked --offline --bin SioniMailStudio signed_29_packages_291 -- --ignored
- handoff291.rs.txt ist der separate Windows-Testtreiber für die Übergabe. In einer isolierten Testumgebung als Rust-Programm mit den Projektabhängigkeiten kompilieren. Er startet das als Argument übergebene Setup im Verzeichnis der Test-EXE und beendet sich nach dessen Bestätigung. Nur in einer entbehrlichen Testinstallation verwenden.

Der mitgelieferte Katalog ist der öffentliche Stand von 2.9. Eine private Testfassung darf ihn nicht ersetzen.
