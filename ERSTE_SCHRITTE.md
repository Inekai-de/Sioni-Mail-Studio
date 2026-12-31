# Erste Schritte mit Sioni Mail Studio

## Installation oder Update

1. Lade das Setup und die SHA-256-Liste aus derselben Veröffentlichung herunter.
2. Öffne PowerShell im Downloadordner. Führe `Get-FileHash .\Sioni_Mail_Studio_2.7_Setup_Windows_x64.exe -Algorithm SHA256` aus und vergleiche die vollständige Ausgabe des Hashwerts mit dem Eintrag für das Setup. Bei Abweichung die Datei nicht ausführen.
3. Sichere ein vorhandenes Profil vollständig und schließe Sioni. Für ein Update verwende den bisherigen Installationsordner.
4. Öffne nach der Installation zuerst ein Testprofil. Prüfe Posteingang, Kalender und Anhänge, bevor du mit produktiven Daten arbeitest.

## Drei häufige Fragen

**Wieso steht bei „Markiert“ eine andere Zahl als bei der Auswahl?** Die Häkchen bestimmen, auf welche Mails sich die nächste Aktion bezieht. „Markiert“ ist ein dauerhafter Filter. Farbige Mail-Favoriten zählen separat.

**Wie lege ich einen Stammtisch mit wechselnden Terminen an?** Öffne einen eigenen lokalen Einzeltermin per Doppelklick. Wähle unter „Wiederholung“ die Option „An einem anderen Tag wiederholen …“ und klicke die gewünschten Tage an. Die neuen Termine bleiben unabhängig bearbeitbar.

**Wo sind die weiteren Felder?** „Weitere Optionen“ im Terminfenster zeigt die zusätzlichen Einstellungen. „Ansicht merken“ speichert deine Wahl. F1 öffnet die Hilfe.

## Gerätewechsel

Eine vollständige, passwortgeschützte Sicherung anlegen und getrennt vom Rechner aufbewahren. Beim Probelauf in einem separaten Profil Nachrichten, Anhänge, Kontakte, Kalender und Kontozugänge kontrollieren. Das alte Profil erst entfernen, wenn die Wiederherstellung überprüft ist. Eine Kopie des Datenordners kann von Schlüsseln des bisherigen Windows-Kontos abhängen.


## Portable Ausgabe

Für die erste Einrichtung die portable ZIP vollständig in einen beschreibbaren Ordner entpacken. Für den Umstieg von 2.3.1 die vollständige Sicherung prüfen, Sioni schließen, die Datei mit der Endung Portable_Update_x64.exe starten und den bisherigen Ordner mit portable.flag wählen. Die Datei Setup_Windows_x64.exe gehört zur installierten Ausgabe.

## Updates in der App

Ab 2.3.2 unter **Einstellungen → Allgemein → Updates** auf **Jetzt prüfen** klicken. Für einen vollautomatischen Ablauf die Prüfung bei jedem Start, den automatischen Download und die sofortige Installation aktivieren. Die Auswahl der passenden Ausgabe erfolgt automatisch. Ohne Internetzugang oder bei ungültiger Signatur bleibt die Installation erhalten.

## Hinweise zu 2.4

Unter Postfachkomfort → Suchgruppen bis zu drei Suchen wählen und im Posteingang anzeigen lassen. Die aufklappbaren Bereiche zeigen jeweils zehn aktuelle Nachrichten. „Zusammenführen“ erweitert die Liste seitenweise. „Tab finden“ berücksichtigt Betreff, Absender und Konto.

Unter Anhänge → Filter und Ansichten eigene Dateigruppen anlegen, etwa STL, 3MF und STEP. Die Auswahl der Endungen bleibt bei gespeicherten Suchen erhalten. Für „Versionen anzeigen“ mehrere gleichnamige Anhänge auswählen. „Namensmuster“ zeigt die geplanten Namen. Bei Kollisionen ergänzt das Programm eine Nummer.

Bei der Nachrichtenvorlage mit Anlagen werden lokale Kopien in der Profildatenbank gespeichert. Schütze dein Profil und die Sicherungen. Für persönliche Serienanlagen eine Spalte „Dateiname“ mit eindeutigen einfachen Dateinamen einfügen und den Ordner auswählen. Nur Entwürfe. Prüfe jede Zuordnung vor dem Senden. Organisationslinks von OneDrive funktionieren unter Umständen nicht für externe Adressen. Es gibt keinen automatischen Upload.

Für einen Stammtisch den Einzeltermin öffnen, „Wiederholung“ und zusätzliche Tage wählen. Einzelne Zeiten und Orte lassen sich anpassen. Für die Abstimmung mindestens zwei Zeiten mit gemeinsamem Ort wählen. Die Umfrage ersetzt die offene Eingabe. Bei eigenen synchronisierten CalDAV-Einzelterminen ohne Teilnehmer im Onlinemodus arbeiten. Netzwerkfehler können Teilerfolge verursachen. Vor erneutem Anlegen den Serverstand prüfen. Microsoft To Do erfordert Schreibrechte, damit du vorhandene Schritte abhaken oder wieder öffnen kannst.

Die Offlineprüfung merkt sich den Fortschritt im Profil. Bei geänderten Ordnern neu prüfen. Beschädigte vollständige Kopien, lokale Archive und POP3-Daten werden nicht überschrieben. Nach einem Abbruch bei sehr vielen Lücken kann eine erneute Vollprüfung nötig sein.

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

## Hinweise zu 2.5.1

Klicke auf die erste Mail und dann mit gedrückter Umschalttaste auf die letzte. Ein weiterer Umschaltklick erweitert oder verkürzt den Bereich. Mit Strg + Umschalt + Klick fügst du einen Bereich hinzu.

## Hinweise zu 2.5

Im Kontextmenü einer Mail direkt „Drucken“ oder „Quelle“ eingeben. Pfeiltasten wechseln den Treffer. Escape leert zuerst die Suche. Über „Anpassen“ die vier Plätze belegen.

Unter Einstellungen → Updates den automatischen Download und den sofortigen Installationsstart einzeln wählen. Auch beim Sofortstart prüft Sioni das Paket. Offene Arbeiten zuerst abschließen. Unterbrochene Downloads lassen sich bei Unterstützung durch GitHub fortsetzen. Für die portable Ausgabe gibt es ein eigenes Updatepaket.

Unter Postfachkomfort die Suchgruppen und mögliche Newsletter prüfen. Eine lokale Zuordnung meldet dich beim Anbieter nicht ab. Das Öffnen einer bestätigten Abmeldeseite kann die Abmeldung direkt auslösen.

Bei den Anhängen eine Datei auswählen und „Weitere Versionen finden“ öffnen. Erst der Inhaltsvergleich liest die Dateien ein. Der Platzhalter {Firma} nutzt den ersten Teil der Absenderdomain. Persönliche Serienanlagen vor dem Erstellen der Entwürfe prüfen.

Für Terminumfragen können die Vorschläge jetzt verschiedene Orte haben. Erweiterte To-Do-Funktionen brauchen ein verbundenes Microsoft-Konto und Schreibrechte. Die Offlineprüfung speichert ihre Treffer im Profil. Bei Änderungen an den Ordnern neu prüfen.
