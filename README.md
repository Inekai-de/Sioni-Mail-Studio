# Sioni Mail Studio

**Deutsch** · [English](README.en.md)

**[Installer herunterladen (EXE)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Setup_Windows_x64.exe)** · **[Portable ZIP](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Portable_x64.zip)** · [Quellpaket](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Quellcode.zip) · [SHA-256](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/SHA256SUMS.txt)

[![Version 2.9.1](https://img.shields.io/badge/Version-2.9.1-1469b8)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/tag/v2.9.1) ![Windows x64](https://img.shields.io/badge/Windows-x64-155399) ![Sprachen](https://img.shields.io/badge/Sprachen-6-087966) ![Portable ZIP](https://img.shields.io/badge/Portable-ZIP-087966) [![MIT](https://img.shields.io/badge/License-MIT-6450ad)](LICENSE) [![Downloads](https://img.shields.io/github/downloads/Inekai-de/Sioni-Mail-Studio/total?color=1469b8)](https://github.com/Inekai-de/Sioni-Mail-Studio/releases)

Ein kostenloser E-Mail-Client für Windows x64. Sioni bringt mehrere Postfächer, Kalender, Kontakte, Anhänge, Aufgaben und Notizen in einem Fenster zusammen. Entwickelt in Rust, ohne KI-Funktionen.

**6 Oberflächensprachen**  
Deutsch · English · Español · Français · Italiano · Português

![Posteingang mit zwei Konten, farbigen Favoriten und geöffneter Nachricht](screenshots/posteingang.png)

## Neu in 2.9.1

Der Update-Hinweis bleibt beim Start sichtbar. Stabile Updates lassen sich auch nach manuellem Download automatisch installieren, selbst wenn Testversionen angeboten werden. Die Auswahl „Alle Ordner“ ist standardmäßig ausgeblendet und unter Einstellungen → Darstellung → Ordneransicht zuschaltbar.

## Neu in 2.9

- **Kalender** · Mit Strg mehrere eigene Einzeltermine auswählen und unter „Termine bearbeiten“ eine einheitliche Uhrzeit setzen. Die Vorschau zeigt die Zieldaten. Ein früheres Ende als der Beginn bedeutet den nächsten Tag. Bei Folgeterminen lässt sich die Änderung von Zeit und Ort auch für das Original übernehmen. Ohne Haken bleibt es beim bisherigen Verhalten.
- **Freie Zeiten** · Kalendergrenzen lassen sich einzeln speichern. Lokal gespeicherte Entwürfe behalten die Vorschläge für eine erneute Konfliktprüfung.
- **Posteingang** · Bis zu vier Suchbereiche kombinieren. Der Hinweis am Doppelpfeil nennt weitere Treffergruppen. Mit Pfeil rechts zur nächsten Gruppe springen. Beim Nachladen werden nur betroffene Treffer neu zugeordnet.
- **Lesebestätigungen** · Konto und Status bereits vor dem Laden filtern. Die Übersicht zeigt die gewünschte Adresse und bietet eine Entscheidungshistorie. Abruf und Vorschau senden keine Bestätigung. Adressen in Mail-Kopfzeilen sind keine Identitätsnachweise.
- **Rückruf** · Verknüpfte lokale Berichte haben Vorrang. Ein Treffer bedeutet keinen erfolgreichen Rückruf.
- **Versand** · Bei einer Auswahl einen neuen Versandtag festlegen und die jeweilige Ortszeit behalten. Überfällige Mails beim Aktivieren der Zeitgrenze prüfen. Bereits laufende Übertragungen lassen sich damit nicht stoppen.
- **Newsletter** · Abmeldedatum nachtragen und neue Mails nach Fristende lokal nachsehen. Keine automatische Abmeldung. Ältere Beobachtungen ohne Verweis bei Bedarf über die Originalmail erneuern.
- **Anlagen und Kontakte** · Beim Sammeldruck identische PDF-Inhalte abwählen und die Druckseiten zählen. Aus mehreren Mails bereinigte EML-Kopien erstellen. Mehrere Kontakte als getrennte Visitenkarten anhängen. Vor dem Versand die freigegebenen Felder prüfen.
- **Aufgaben** · Board nach Titel und Fälligkeit filtern. Die Spalten laden jeweils 50 Karten nach. Ein Statuswechsel aktualisiert nur betroffene Spalten.
- **Speicher und Updates** · Die Speicherübersicht lädt ab dem letzten Treffer weiter. Der Verlauf fasst Updateprüfungen zusammen und vergleicht nach Übergabe an den Installer die nächste gestartete Version mit dem Ziel.

## Neu in 2.8

- Doppelklick im Monatskalender öffnet den gewählten Termin. Bei nur einem Termin genügt ein Doppelklick auf den Tag. Für einen weiteren Eintrag „Termin hinzufügen“ wählen.
- Bei „Ganztägig“ fehlen feste Uhrzeiten. Haken entfernen, Beginn und Ende setzen und speichern. Unter „Wiederholung“ lassen sich einzelne Tage mit denselben Uhrzeiten anlegen. Änderungen im Wiederholungsdialog gelten nur für die Kopien.
- Anfragen nach Lesebestätigungen gemeinsam prüfen, Sperrgründe und Entscheidungen nachlesen. Kein automatischer Versand.
- Lokale Nachrichtentitel, Hinweise pro Unterhaltung, Schnellfilter, Suchgruppen ohne doppelte Treffer und alternative Bedingungen für Formatierungsregeln.
- Verspätete geplante Nachrichten auf Wunsch anhalten, mehrere Versandzeiten verschieben, Newsletter nach einer Abmeldung beobachten und Rückrufberichte zuordnen.
- PDF-Anlagen mehrerer Mails gemeinsam drucken, einzelne Anlagen aus einer EML-Kopie entfernen und Kontakte als VCF-Datei weitergeben.
- Freie Zeiten einfügen, Tageslimits setzen, eigene Arbeitstage und Feiertage berücksichtigen sowie lokale Aufgaben auf einem Board verschieben.
- Unter Updates die letzten zehn Schritte prüfen. Für einen einmaligen Diagnosestart beim Start Umschalt gedrückt halten oder --diagnose verwenden. Automatischer Abruf, Versand und Updates pausieren in dieser Sitzung.

## Neu in 2.7.1

- Der Pfeil neben „Alle auswählen“ sitzt mittig. Das Auswahlfeld bleibt gleich groß.
- Unter Einstellungen → Updates sucht die aktivierte Startprüfung bei jedem Programmstart. Für den automatischen Ablauf zusätzlich Download und sofortige Installation aktivieren. Solange Sioni gesperrt oder offline ist, wartet die Startprüfung. Offene Dialoge, Entwürfe und laufende Arbeiten können die Installation zurückstellen. Manuelle Einstellungen bleiben erhalten. Windows kann eine Bestätigung verlangen.
- Neue Anfragen nach Lesebestätigungen erscheinen beim laufenden Posteingangsabruf und am Nachrichtenkopf, sofern die betreffenden Kopfzeilen vorliegen. Abruf und Vorschau senden keine Bestätigung. Nur nach ausdrücklicher Bestätigung im Lesebereich kann eine einzelne Antwort in den Postausgang gelangen. Abweichende Ziele und ältere Anfragetypen bleiben gesperrt. Die Anzeige nennt die in der Mail angegebenen Adressen, deren Echtheit sie nicht beweist.

## Neu in 2.7

- In der Seitenleiste zwischen allen Ordnern, Ordnern mit ungelesenen Nachrichten und den zehn zuletzt aktiven Eingangsordnern wechseln. Entscheidend ist das jüngste Nachrichtendatum.
- In der erweiterten Suche einzelne Ordner, Unterordner, gesendete Nachrichten und dynamische Archive kombinieren. Die Papierkorb-Einstellung gilt je Suchprofil. Unter „Technische Kopfzeilen“ nach Delivered-To oder Message-ID suchen, soweit die Kopfzeilen lokal vorliegen.
- Eine Textauswahl per Rechtsklick drucken. Bei PDF-Anlagen Seitenbereiche eingeben, Dateien mit den Pfeiltasten im Dialog sortieren und die Begleitmail bei Bedarf abwählen.
- Beim Zusammenführen lokaler Kontakte Foto und beide Notizen übernehmen. Ausnahmen für gemeinsame Telefonnummern speichern. Bis zu zehn Zusammenführungen lassen sich in umgekehrter Reihenfolge zurücknehmen, wenn Kontakte und Listen unverändert sind.
- Unter Kalendernavigation Wochenbeginn und KW-Spalte für die Monatsansicht einstellen. Die KW entspricht dem Montag der Zeile. Für lokale Aufgaben Intervalle von 1 bis 99 Wochen oder Monaten ab Fälligkeit oder Erledigung wählen.
- In der Speicherübersicht nach Spalten sortieren und mit der Lupe einzelne Ordner prüfen. Ab 100 Treffern weitere Seiten laden. Drei Archivfristen vergleichen. Ein Verschieben innerhalb desselben Postfachs schafft keinen Serverplatz.

## Neu in 2.6

- In der Nachrichtenliste über das Kästchen am Datum einen Abschnitt auswählen. Das Menü neben „Alle auswählen“ trennt geladene Nachrichten und alle Treffer. Die Gruppierung „Ungelesene zuerst“ lässt sich je Ansicht wählen.
- Eigene Empfängeradressen einschließlich Aliasen über die Suche eingrenzen. Über das Kontaktsymbol nach bekannten Absendern filtern. „Warum diese Farbe?“ erklärt die Reihenfolge der Regeln.
- Bei Antworten aus dem Posteingang optional nach erfolgreichem Versand archivieren. Große Dateien nur nach Bestätigung als Organisationslink teilen.
- Unterhaltungen chronologisch als Text drucken oder eine Mail mit lokalen PDF-Anlagen ausgeben. Die Druckvorschau bietet auch die PDF-Ausgabe. Unter Anhänge lässt sich der Suchfortschritt prüfen.
- Lokale Kontaktkarten vergleichen und zusammenführen. Der letzte Schritt lässt sich zurücknehmen, solange die zusammengeführte Karte und ihre Listen unverändert sind.
- Im Kalender zusätzliche Zeitzonen und Abfahrtserinnerungen nutzen. Pflichtzusagen und neue Stimmen prüfen. Aufgaben für heute auswählen oder alle zwei Wochen bzw. drei Monate wiederholen.
- Archivordner nach Monaten und eine Volumenvorschau für 90, 180 und 365 Tage. Das Verschieben innerhalb eines Kontos reduziert das Postfachvolumen nicht.

## Neu in 2.5.1

Mit Umschalt + Klick wählst du einen zusammenhängenden Bereich aus, auch über Tagesgrenzen hinweg. Strg + Umschalt + Klick fügt einen weiteren Bereich hinzu.

## Neu in 2.5

- Nachrichtenaktionen nach Themen durchsuchen, vier Schnellaktionen anpassen und bei Mehrfachauswahl passende Befehle verwenden.
- GitHub-Updates mit Fortschritt, Pause und Fortsetzen. Download und Installation getrennt freigeben. Beide bleiben standardmäßig manuell.
- Suchordner prüfen, Trefferzahl pro Bereich wählen, Tastenkürzel einrichten, Formatierungen vorab sehen und mögliche Newsletter lokal zuordnen.
- Dateigruppen ändern, gleichnamige Anhänge finden und Namensmuster speichern. Eigene Warnwörter, Vorlagenanlagen und Prüfung persönlicher Serienanlagen.
- Geschäftliche Termine auf Wunsch verkürzen, je Umfrageoption einen Ort festlegen und Microsoft-To-Do-Schritte mit Schreibrechten bearbeiten.
- Offlineprüfung blockweise speichern und fehlende Nachrichten nach Konto prüfen.

## Neu in 2.4

- Suchgruppen im Posteingang einblenden, Treffer zusammenführen, Nachrichtentabs finden und Schnellfilter pro Ordner merken.
- In der Mailsuche mehrere Anhangstypen mit „alle“ oder „mindestens einer“ verknüpfen. Eigene Endungsgruppen, Versionsvergleich und Namensmuster für ausgewählte Dateien.
- Antworterinnerung mit gewählter Zeit, Nachfragen als Einzelentwürfe, Vorlagen mit Anlagen, persönliche Anlagen bei Serienmails und Regeltest in Reihenfolge.
- Folgetermine mit abweichenden Zeiten und Orten, Konflikthinweisen und Übernahme in eine Umfrage. CalDAV und To Do benötigen ein passendes Konto und Schreibrechte.
- Offlineprüfung fortsetzen und nur fehlende IMAP-Kopfzeilennachrichten vollständig laden.

## Welche Datei brauche ich?

| Download | Verwendung |
| --- | --- |
| [Setup für Windows x64](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Setup_Windows_x64.exe) | Installation und Aktualisierung einer vorhandenen Installation |
| [Portable Version](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Portable_x64.zip) | Komplett in einen beschreibbaren Ordner entpacken und SioniMailStudio.exe starten |
| [Update für vorhandene portable Installationen](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Portable_Update_x64.exe) | Im bisherigen Programmordner aktualisieren. Für die Ersteinrichtung die ZIP verwenden |
| [Vollständiges Quellpaket](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/Sioni_Mail_Studio_2.9.1_Quellcode.zip) | Eigener Build mit den zugehörigen Ressourcen und Abhängigkeiten |
| [SHA-256-Prüfsummen](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/download/v2.9.1/SHA256SUMS.txt) | Heruntergeladene Dateien vor dem Öffnen vergleichen |

**Reguläre Veröffentlichung.** Die Windows-Pakete sind unsigniert. Die Installationsprüfung erfolgt unter Wine. Der Praxistest unter Windows 11 mit WebView2 und Virenschutz steht aus. Vor einem Update das Profil vollständig sichern und die Wiederherstellung prüfen.

## Im Alltag

- **Posteingang** · IMAP- und POP3-Konten gemeinsam lesen, nach ungelesenen Nachrichten filtern und Absender farbig hervorheben. Die Häkchen für die aktuelle Auswahl sind unabhängig von Markierungen und Favoriten.
- **Anhänge** · Suche nach dem Dateinamen oder dem Absender. Grenze die Treffer nach Dateityp, Zeitraum, Größe und Postfach ein.
- **Kalender** · Öffne einen Termin im Monatskalender per Doppelklick. Für unregelmäßige Treffen kannst du mehrere einzelne Folgetage auswählen, ohne eine feste Serie anzulegen.
- **Organisation** · Verwalte Kontakte, erstelle Aufgaben aus Nachrichten und halte private Notizen fest.

### Anhänge finden

![Anhangsliste mit Dateitypen und Filtern](screenshots/anhaenge.png)

### Monatsübersicht und kompakter Termin

![Kalender im dunklen Design mit Tagesagenda](screenshots/kalender.png)

<details>
<summary>Termin bearbeiten</summary>

![Kompakte Terminansicht mit weiteren Optionen](screenshots/termin.png)

</details>

### Updates

Unter **Einstellungen → Allgemein → Updates** prüft „Jetzt prüfen“ den signierten Katalog direkt bei GitHub. Die automatische Prüfung beim Start ist optional. Für 2.3.1 und ältere Versionen ist einmalig ein manueller Wechsel erforderlich. Weitere Updates bezieht Sioni direkt von GitHub Releases. Die App prüft die signierten Metadaten, Paketgröße und SHA-256. Standardmäßig bestätigst du Download und Installation einzeln. Für stabile Versionen kannst du beide Schritte unabhängig automatisieren. Die App startet die Installation erst nach erfolgreicher Prüfung und wartet bei offenen Arbeiten.

![Manuelle Update-Prüfung und optionale Einstellungen](screenshots/updates.png)

Alle Abbildungen zeigen die Programmoberfläche mit erfundenen Beispieldaten in einer Chromium-Testumgebung.

## Selbst bauen

Der Git-Bestand zeigt den Anwendungscode. Zum Bauen das **vollständige Quellpaket** oben verwenden. Es enthält auch die lokalen Cargo-Pakete, Grafiken, PDF.js, Lizenztexte und Windows-Laufzeitkomponenten, die in den automatisch erzeugten GitHub-Archiven fehlen.

1. Unter Windows x64 Rust mit dem Ziel x86_64-pc-windows-msvc, Visual Studio C++ Build Tools und Windows SDK einrichten. Für den Installer zusätzlich Inno Setup 7 installieren.
2. Das Quellpaket in einen eigenen Ordner entpacken. Eigene Änderungen an src oder ui dort übernehmen.
3. Im Ordner mit Cargo.toml **make_onedir.cmd** ausführen. Für das Setup **make_installer.cmd** verwenden. Zum Starten wird Microsoft Edge WebView2 benötigt.

## Lizenz und Rückmeldungen

Sioni Mail Studio ist ein kostenloses Privatprojekt von Chris Dimperl. Für den eigenen Code und die eigene Dokumentation gilt die [MIT-Lizenz](LICENSE). [Drittkomponenten](THIRD_PARTY_NOTICES.md) behalten ihre jeweiligen Lizenzen. Zwingende gesetzliche Rechte bleiben unberührt.

Für Fehlerberichte bitte Windows-Version, Sioni-Version und Schritte zum Nachstellen angeben. Persönliche Informationen vor dem Hochladen entfernen. Für Sicherheitsmeldungen gelten die [Hinweise zur vertraulichen Meldung](SECURITY.md).

**[Version 2.9.1 herunterladen](https://github.com/Inekai-de/Sioni-Mail-Studio/releases/tag/v2.9.1)** · [Erste Schritte](ERSTE_SCHRITTE.md) · [Änderungen](CHANGELOG.md) · [Sicherheit](SECURITY.md)

## Mehr von Sioni

[Sioni](https://sioni.de/) · [Forum](https://forum.sioni.de/) · [Sioni Windows Toolkit Pro](https://github.com/Inekai-de/Sioni-Windows-Toolkit-Pro) · [Sioni Song Studio](https://github.com/Inekai-de/Sioni-Song-Studio)
