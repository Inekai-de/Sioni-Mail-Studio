# Regressionstests für 2.6

Die Python-Szenarien verwenden ein temporäres Profil, den Rust-Testprozess und Chromium. Erst die Abhängigkeiten und UI-Ressourcen wie für den normalen Build bereitstellen. Zusätzlich werden Python, Playwright und für pdf26.py ReportLab benötigt.

1. Mit `cargo test --locked --no-run` den Testprozess bauen.
2. `python tests/qa26.py PFAD_ZUM_TESTPROZESS PFAD_ZU_CHROMIUM` ausführen. Weitere Szenarien sind comfort26.py, pdf26.py, range251.py und perf251.py.
3. `cargo test --locked` führt die regulären Rust-Tests aus. Der Brückentest startet nur explizit mit einem Testprofil.

Die Tests verwenden Beispieldaten. Die WebView2-Oberfläche unter Windows, externe Postfächer und ein physischer Drucker benötigen separate Tests.
