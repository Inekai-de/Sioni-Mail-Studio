# Regressionstests für 2.6

Die Python-Szenarien verwenden ein temporäres Profil, den Rust-Testprozess und Chromium. Erst die Abhängigkeiten und UI-Ressourcen wie für den normalen Build bereitstellen. Zusätzlich werden Python, Playwright und für pdf26.py ReportLab benötigt.

1. Mit `cargo test --locked --no-run` den Testprozess bauen.
2. `python tests/qa26.py PFAD_ZUM_TESTPROZESS PFAD_ZU_CHROMIUM` ausführen. Weitere Szenarien sind comfort26.py, pdf26.py, range251.py und perf251.py.
3. `cargo test --locked` führt die regulären Rust-Tests aus. Der Brückentest startet nur explizit mit einem Testprofil.

Die Tests verwenden Beispieldaten. Die WebView2-Oberfläche unter Windows, externe Postfächer und ein physischer Drucker benötigen separate Tests.

## Tests für 2.8

Für die vollständigen Tests das Quellpaket des Releases entpacken. Es enthält unter anderem die PDF.js-Ressourcen. Die Skripte erhalten dieselben beiden Pfade wie qa26.py. Für die Kalenderfälle TZ=Europe/Berlin verwenden. keyboard28.py setzt deutsche Chromium-Sprachressourcen voraus. Unter Linux LANGUAGE=de_DE und LANG=de_DE.UTF-8 setzen.

- qa28.py und keyboard28.py prüfen Folgetermine und ziffernweise Uhrzeiteingabe.
- edge28.py prüft ungültige Zeiten, Nachttermine und individuelle Abweichungen.
- days28.py prüft die Verschiebung monatlicher Aufgaben, Tageslimit und Belegung vor Versand.
- rules28.py und mail28.py prüfen Suchgruppen, Formatierungsregeln, Updateverlauf, Leseanfragen, Listenkennung und Rückrufbericht.
- extraqa28.py und pdf28.py prüfen Visitenkarte, Aufgabenboard, freie Zeiten und die gemeinsame PDF-Vorschau. pdf28.py benötigt zusätzlich reportlab.
