"use strict";
const MailHelp = (() => {
  const sections = I18n.table(() => ([I18n.translate("Einstieg & Postfächer"),I18n.translate("Lesen & Schreiben"),I18n.translate("Ordnung im Postfach"),I18n.translate("Schutz & Verschlüsselung"),I18n.translate("Kalender & Gerätewechsel")]));
  // id, group, icon, title, introduction, steps, troubleshooting, setting
  const originalArticles = [
    ["desk-kontakte",1,"contacts","Kontakte und Gruppen","Kontakte durchsuchen und die Korrespondenz öffnen.",["Wähle eine Gruppe oder die Favoriten.","Klicke auf einen Namen. Rechts findest du Kontaktdaten und letzte E-Mails.","Über den Stern kannst du Kontakte zu den Favoriten hinzufügen."],"Zum Anrufen muss in Windows eine Telefonanwendung eingerichtet sein."],
    ["desk-dateien",1,"attachment","Anhänge filtern und ansehen","Finde Dateien in lokal verfügbaren E-Mails.",["Grenze die Auswahl nach Postfach, Dateityp oder Zeitraum ein.","Wähle eine Zeile für die Vorschau. Die Schaltfläche Zur E-Mail führt zur Nachricht.","Setze Häkchen für eine gemeinsame Ablage."],"Bei kleinen Fenstern öffnet sich die Vorschau separat."],
    ["desk-aufgaben",1,"tasks","Mein Tag und Teilaufgaben","Plane die nächsten Schritte in der Aufgabenansicht.",["Wähle eine Liste oder Mein Tag.","Klicke auf die Aufgabe, um Teilaufgaben abzuhaken oder den Termin zu bearbeiten."],"Der Stern kennzeichnet hohe Priorität."],
    ["desk-notizen",1,"notes","Notizbücher und Schlagwörter","Schreiben, formatieren und wiederfinden.",["Erstelle eine Notiz und gib ihr einen Titel.","Trage das Notizbuch und durch Kommas getrennte Schlagwörter ein.","Hefte häufig verwendete Einträge an. Gelöschte Notizen kannst du im Papierkorb wiederherstellen."],"Die Notizen werden lokal automatisch gespeichert. Mailnotizen bleiben separat zugänglich."],
    ["post-und-termine",1,"mail","Direktantwort, Suche und Termine","Mit Antworten schreibst du direkt unter der geöffneten Mail.",[
      "Unter Einstellungen → Allgemein kannst du die Direktantwort ausschalten. Im Schreibfenster fortsetzen übernimmt deinen Text und seine Formatierung.",
      "Klicke unter der Mail auf Direkt antworten. Bei HTML-Mails erscheint die Formatierungsleiste über deinem Text. Ziehe den Griff am oberen Rand nach oben oder unten. Sioni merkt sich die Höhe.",
      "Im Hauptfenster kannst du für mehr Platz die Trennlinie zwischen Mailliste und Lesebereich nach links ziehen.",
      "Wähle oben im Suchfeld Überall, um Mails, Termine, Aufgaben, Kontakte und Notizen zu finden.",
      "Öffne bei einer Mail die Nachrichtenaktionen und wähle Termin aus E-Mail erstellen. Prüfe das Datum. Im Termin führt Originalmail öffnen zurück.",
      "Wähle neben Senden die Antworterinnerung und einen Tag. Ab 9 Uhr erinnert dich die laufende App. Trifft vorher eine Antwort auf deine Mail ein, entfällt die Erinnerung.",
      "Im Termin kannst du zwei verschiedene Erinnerungszeiten wählen."],"","Allgemein"],
    ["sicherungsplan",4,"shield","Automatische Sicherungen","Unter Daten → Sicherung und Gerätewechsel findest du Automatische Sicherungen.",[
      "Bei „Einrichtung sichern“ und „Automatische Sicherungen“ zeigt Grün „Passwortschutz aus“ und Rot „Passwortschutz an“. Klicke auf die Anzeige, um den Schutz für künftige Sicherungen zu ändern.",
      "Wähle den Zielordner. Mit „Jetzt sichern“ beginnt die Sicherung sofort. Schaltest du tägliche Sicherungen ein, startet die erste fällige Sicherung beim Speichern.",
      "Beim Import kannst du Jetzt sichern und danach importieren wählen. Erst nach der fertigen Sicherung beginnt die Übernahme.",
      "Während du weiterarbeitest, wächst im Zielordner eine .partial-Datei. Sobald unten „Sicherung gespeichert“ erscheint, kannst du die fertige .sionimail-Datei unter Daten wiederherstellen."],"",""],
    ["sprache",0,"globe","Sprache wechseln","Öffne Einstellungen → Allgemein → Sprache.",["Wähle die gewünschte Sprache aus der Liste. Die App speichert deine Auswahl für den nächsten Start.","Eigene Ordnernamen, Kontakte und Nachrichten erscheinen im Original."],"","Allgemein"],
    ["updates",0,"download","Updates","Unter Einstellungen → Updates kannst du den signierten Katalog auf GitHub prüfen.",["Klicke auf „Jetzt prüfen“. Bei aktivierter Startprüfung sucht Sioni bei jedem Programmstart. Ist das Profil gesperrt oder offline, wartet die Prüfung. Neue Profile prüfen beim Start. Der Update-Dialog bleibt bis zur Entscheidung geöffnet.","Standardmäßig bestätigst du Download und Installation einzeln. Für einen vollautomatischen Ablauf aktiviere Startprüfung, automatischen Download und sofortige Installation. Bei offenen Dialogen und laufender Arbeit wartet die Installation. Unterbrochene Downloads lassen sich fortsetzen, sofern GitHub den Teilabruf unterstützt. Erstelle vorher eine vollständige Sicherung und schließe offene Entwürfe.","Die Prüfung berücksichtigt nur passende Pakete für deine Ausgabe. Eine Veröffentlichung auf GitHub erscheint erst nach Aufnahme in den signierten Katalog."],"Bei einem Prüfungsfehler bleibt die aktuelle Installation erhalten.","Updates"],
    ["farbschema",0,"layout","Farbschema wechseln","Öffne Einstellungen → Allgemein → Erscheinungsbild.",[
      "Wähle dein Farbschema. Die Auswahl gilt sofort in allen geöffneten Sioni-Fenstern.",
      "Das Profil merkt sich deine Auswahl für den nächsten Start.",
      "Mit „Vorschautext unter dem Betreff anzeigen“ schaltest du den Textauszug für alle Postfächer ein oder aus."],"","Allgemein"],
    ["postfachfarbe",0,"mail","Postfachfarbe auswählen","Unter Einstellungen → Konten findest du bei jeder Adresse die Aktion Postfachfarbe.",[
      "Wähle eine Farbe oder Neutral. Der Umschlag erscheint an der Postfachadresse in der Seitenleiste, in der gemeinsamen Nachrichtenliste und im Von-Feld beim Schreiben.",
      "Die Spalte Von zeigt den Absender. Klicke auf Von, um nach Absender zu sortieren. Der grüne Haken kennzeichnet den Standard-Absender."],"","Konten"],
    ["schnellablage",2,"folder","Schnellablage und Rückgängig","Markiere eine oder mehrere Mails desselben Postfachs und öffne Schnellablage oder Verschieben im Kontextmenü.",[
      "Klicke in der Schnellablage auf einen Ordnerfavoriten, um die Auswahl sofort dorthin zu verschieben. Weitere Ziele findest du über die Suche oder die Ordnerliste.",
      "Strg+Z in der Mailliste nimmt die letzte Schnellablage oder das Verschieben in den Papierkorb zurück. Drücke die Tasten erneut, um den vorherigen Schritt zurückzunehmen.",
      "Rückgängig neben der Bestätigung oder in der Statusleiste bringt jede Mail in ihren ursprünglichen Ordner zurück. Eine dabei neu angelegte, unveränderte Regel wird mit zurückgenommen."],""],
    ["postfachaktivitaet",0,"clock","Aktivitäten pro Postfach","Klicke unten auf das Uhrsymbol oder den Statustext.",[
      "Mailabruf zeigt den letzten Abruf mit Zeitpunkt und Anzahl neuer Mails. Für IMAP siehst du zusätzlich den Stand der Importübertragung.",
      "Mit Anhalten, Fortsetzen und Dauerhaft abbrechen steuerst du die Importaufträge des jeweiligen Postfachs. Der normale Abruf läuft weiter."],""],
    ["kontaktverlauf",1,"contacts","Korrespondenz eines Kontakts","Unter Letzte Korrespondenz stehen die jüngsten Mails zu den hinterlegten Adressen.",[
      "Verlauf öffnen zeigt weitere empfangene und gesendete Nachrichten. Nur mit Anhang grenzt die Liste ein.",
      "Ein Klick auf eine Nachricht öffnet das Lesefenster."],""],
    ["suchfilterleiste",1,"search","Aktive Suchfilter","Unter dem Suchfeld siehst du die Kriterien der aktuellen Suche.",[
      "Im Suchfilter wählst du unter „Anhänge“ den Dateityp. Sioni erkennt ihn erst, wenn die Mail vollständig geladen ist. Die Mindestgröße in MB bezieht sich auf die ganze Mail.",
      "Ein Klick auf das Kreuz entfernt genau dieses Kriterium. Die anderen Filter gelten weiter, auch bei einer leeren Trefferliste.",
      "Keine Treffer? Mit „Suchfilter ändern“ passt du die Suche an. Mit „Suche beenden“ kommst du zum vorherigen Ordner zurück. Im Suchfeld geht das auch mit Esc.",
      "Letzte 7, 30 oder 90 Tage werden bei jedem Aufruf eines gespeicherten Suchordners neu berechnet."],""],
    ["postfachpaket",0,"archive","Postfächer exportieren und gezielt importieren","Unter Daten kannst du einzelne, mehrere oder alle Postfächer in einer ZIP-Datei sichern.",[
      "Wähle Postfächer exportieren. Setze die Häkchen bei den gewünschten Konten oder bei Alle Postfächer. Lokale Ordner haben ein eigenes Häkchen. Unter Nachrichten gilt die Postfachauswahl auch für EML, MBOX und Outlook-PST.",
      "Unter „PST- oder MBOX-Dateien importieren“ wählst du eine oder mehrere Dateien. Öffne Sioni-Pakete über „Datei wählen“. Prüfe das Zielpostfach. Sioni übernimmt die Ordnerstruktur und überspringt vorhandene Mails. Zum Aktualisieren wähle „Vorhandene Mails ersetzen“.",
      "Duplikate überspringen behält die gespeicherte Mail. Vorhandene Mails ersetzen übernimmt den Inhalt und die Anhänge der importierten Kopie. Im Ergebnis siehst du beide Anzahlen."]],
    ["kontaktkarte",4,"contacts","Kontaktkarte und Geburtstage","Suche im Adressbuch nach einem Namen, einer Adresse, einer Telefonnummer oder der Firma.",[
      "Ein Klick auf den Bildkreis der Kontaktkarte öffnet den Editor. Wähle Foto hinzufügen, Foto ändern oder Foto entfernen und dann Speichern. Du kannst auch eine JPG-, PNG-, GIF- oder WebP-Datei vom Handy auswählen.",
      "Kontakte → Importieren → vCard oder CSV übernimmt eingebettete Kontaktbilder aus einer VCF-Datei. Bei eindeutig wiedererkannten lokalen Kontakten ergänzt der Import ein fehlendes Foto. Ein bereits zugewiesenes Bild bleibt erhalten.",
      "Privat und Geschäftlich haben eigene Anschriften, E-Mails und Telefonnummern. Position, Abteilung und Firma stehen im geschäftlichen Bereich. Unter Weitere Angaben kannst du zusätzliche E-Mail-Adressen, Telefonnummern und vollständige Anschriften eintragen. Jede Zeile hat eine eigene Schaltfläche zum Entfernen. Auch die weiteren Nummern und Orte sind durchsuchbar.",
      "Über das Kreuz, den Papierkorb oder Anschrift entfernen löschst du einzelne Angaben. Erst Speichern übernimmt die Änderung. Ein Klick auf eine E-Mail-Adresse der Karte öffnet das Verfassenfenster mit dieser Adresse.",
      "Der Schalter für Geburtstagshinweise steht in Einstellungen → Allgemein unter Erinnerungen und Teilnahmeantworten. Am Geburtstag erinnert die laufende, entsperrte App einmal. Über die Glocke kannst du den Hinweis schließen oder verschieben."]],
    ["importzuordnung",0,"folder","Importordner mit dem Postfach zusammenführen","Öffne Daten → Importordner zusammenführen, wenn die importierten Mails bereits im richtigen Konto liegen.",[
      "Wähle das Postfach. Beim Öffnen ist dein zuletzt gewähltes Postfach vorausgewählt. Die Postfachliste nennt auch die Anzahl der Vorschläge je Konto. Die Vorschau zeigt Quelle, Ziel und Nachrichtenanzahl. Entferne den Haken bei Ordnern, die du so behalten möchtest.",
      "Leere Outlook-Ordner wie Kalender oder Kontakte kannst du aus der Mailansicht ausblenden. Unter Ausgeblendete Ordner kannst du sie wieder einblenden. Nachrichten aus einem zweiten Postausgang erscheinen im Postausgang des Kontos. Sie bleiben ohne Versandtermin. Du kannst sie dort zur Bearbeitung in die Entwürfe übernehmen.",
      "Mit Ordner selbst zuordnen wählst du Quelle und Ziel im selben Postfach. Die Vorschau umfasst auch die Unterordner. Mit Postfach öffnen gelangst du nach dem Zusammenführen in den passenden Posteingang.",
      "Archiv › Posteingang wird dem Posteingang zugeordnet. Eigene Ordner wie MUFON behalten namensgleiche Unterordner wie Posteingang und Gesendet. Eigene Unterordner und ihre Inhalte bleiben zusammen. Enthält das äußere Archiv ausschließlich eigene Ordner, kannst du seine Auflösung ausdrücklich einschalten.",
      "Wähle, wie Sioni mit Duplikaten umgeht, und klicke auf Zusammenführen. Die Zuordnung gilt auf diesem Gerät. Bereits auf dem Server vorhandene Mails behalten dort ihren Speicherort.",
      "Liegt das bisherige Archiv noch unter Lokale Ordner, nutze Daten → Lokales Archiv zuordnen. Prüfe die Zieladresse je Quelle. Nach der Übernahme räumt Sioni vollständig zugeordnete Quellordner auf."]],
    ["importuploads",0,"refresh","IMAP-Übertragungen dauerhaft abbrechen","Unter Daten → IMAP-Übertragungen siehst du die ausstehenden Mails und Ordner pro Postfach.",[
      "Beim Update auf 0.1.28 hält Sioni offene Importübertragungen einmalig vor dem ersten Abgleich an. Mit Fortsetzen gibst du die Aufträge des gewählten Postfachs wieder frei.",
      "Dauerhaft abbrechen entfernt die offenen Aufträge auch für künftige Programmstarts. Bei einer laufenden Importübertragung erreichst du diese Auswahl auch über das X an der Fortschrittsanzeige. Bereits begonnene Serveranfragen können noch fertig werden.",
      "Die importierten Mails bleiben lokal im Postfach lesbar. Für einen neuen Import kannst du die Serverübertragung wieder ausdrücklich auswählen."]],
    ["lokalarchiv",0,"archive","Ein altes Postfach als lokales Archiv nutzen","Unter Daten → Daten übernehmen kannst du Ordner und Nachrichten aus einem früheren Mailprogramm einlesen.",[
      "Unter Daten → Eine Outlook-Datei je Postfach wählst du die Konten und den Zielordner. Sioni schreibt eine PST je Postfach und öffnet jede fertige Kopie in klassischem Outlook zum Vergleich. Im Ergebnis siehst du die Dateinamen.",
      "Die PST enthält die Mailordner, Nachrichten, Anhänge und vorhandenen Originale. Kontoeinstellungen, Regeln und Anmeldungen kannst du unter Daten → Einrichtung sichern mitnehmen.",
      "Für Outlook wählst du ein geöffnetes Postfach oder eine PST-Datei. Beide Wege verwenden dein lokal eingerichtetes klassisches Outlook.",
      "Bei einer PST arbeitet Outlook mit einer Kopie. Sioni speichert fertige Nachrichten parallel. Das Fortschrittsfenster zeigt die Zähler für Outlook und Sioni. Betroffene Nachrichten findest du im Ergebnis mit Ordner und Grund.",
      "Für Thunderbird wählst du den Profilordner. Andere Programme können Nachrichten als EML, MBOX oder Maildir bereitstellen. Bei EML oder Maildir wählst du den obersten Ordner des Archivs.",
      "Wähle bei jeder Quelle das gewünschte Postfach. Eine eindeutige E-Mail-Adresse ist schon vorausgewählt. Für eine getrennte Sicherung wählst du das lokale Archiv als Ziel und vergibst einen Namen. Eigene und leere Ordner werden übernommen. Der Abschlussdialog öffnet das Ziel.",
      "Für ein bereits in Sioni eingerichtetes POP3-Konto nutze unter Daten die Funktion POP3-Postfach lokal kopieren. Du kannst die Kopie anschließend auch ohne Mailserver verwenden."],"Bei einem Thunderbird-IMAP-Profil sind nur heruntergeladene Inhalte für den Offline-Import verfügbar."],
    ["verschieberegel",2,"folder","Beim Verschieben eine Regel anlegen","Wähle im Menü einer Mail Verschieben … und den gewünschten Zielordner.",[
      "Schalte Regel für künftige Mails anlegen ein. Wähle die genaue Absenderadresse oder tippe einen Teil des Betreffs ein.",
      "Die Trefferzahl bezieht sich auf weitere Mails im Posteingang, Archiv und eigenen Ordnern desselben Postfachs. Aktiviere Passende vorhandene Mails ebenfalls verschieben, wenn diese gleich mit umziehen sollen. Bei Bedarf kannst du auch Entwürfe, Gesendet, Spam und Papierkorb durchsuchen.",
      "Unter Einstellungen → Regeln kannst du die Regel später ändern, ausschalten oder löschen."]],
    ["seitensortieren",2,"folder","Favoriten und Postfächer umsortieren","Ziehe einen Eintrag in der linken Seitenleiste bis zur blauen Einfügelinie.",[
      "Die Ordnerfavoriten, farbigen Mail-Favoriten und Postfächer haben jeweils ihre eigene Reihenfolge. Ein Postfach bewegt sich zusammen mit allen Unterordnern.",
      "Mit der Tastatur fokussierst du den Eintrag und drückst Alt+Pfeil nach oben oder unten. Sioni merkt sich die Reihenfolge."]],
    ["appsperre",3,"lock","App beim Start und am Arbeitsplatz sperren","Unter Einstellungen → Passwortschutz richtest du die Anmeldung für dieses Profil ein.",[
      "Wähle Passwort einrichten oder Passwort und Authenticator einrichten. Die Stärkeanzeige reagiert beim Tippen. Für 2FA scannst du den QR-Code mit deiner Authenticator-App oder gibst den Schlüssel manuell ein. Bestätige den sechsstelligen Code.",
      "Bewahre den Wiederherstellungscode getrennt auf. Mit deinem Passwort kannst du damit den verlorenen Authenticator entfernen und einen neuen koppeln.",
      "Mit dem Schloss oben rechts oder Strg+Umschalt+L sperrst du alle geöffneten Sioni-Fenster. Der nächste Programmstart verlangt ebenfalls die Anmeldung.",
      "Unter Passwortschutz ausschalten bestätigst du dein Passwort und bei aktivierter 2FA einen gültigen Code."],"Der Passwortschutz schützt die Bedienoberfläche. Die Profildateien unterliegen den Windows-Zugriffsrechten.","Passwortschutz"],
    ["gemeinsamezeiten",4,"clock","Gemeinsam freie Zeiten finden","Vergleiche deine Kalender mit den freigegebenen Zeiten mehrerer Personen.",[
      "Öffne Kalender → Freie Zeiten. Lege Startdatum, Dauer und Tageszeit fest. Wähle einen Tag, sieben oder vierzehn Tage und bei Bedarf Nur Mo–Fr.",
      "Wähle die Kalender und Personen aus. Bei einer zeitlich begrenzten Freigabe zeigt Sioni nur Stunden, die für alle gewählt und freigegeben sind. Eine ältere Tagesfreigabe kann bis zum nächsten Abgleich mit der aktualisierten Gegenstelle ohne Vorschläge bleiben.",
      "Unter Microsoft 365 · Personen und Räume kannst du bis zu 20 Adressen über dein verbundenes Geschäfts- oder Schulkonto prüfen. Falls eine Freigabe fehlt, nennt Sioni die betroffene Adresse.",
      "Wähle eine freie Zeit und den lokalen Zielkalender. Beim Speichern prüft Sioni den Zeitraum erneut und öffnet die Einladung als Entwurf. Prüfe die Empfänger und klicke auf Senden.",
      "Frei/Gebucht exportieren speichert die Belegung des gewählten Tages als ICS-Datei, wenn die Freigaben den gesamten Tag abdecken."],"Die Angaben beruhen auf dem letzten Kalenderabgleich. Der runde Pfeil oben im Kalender stößt einen neuen Abgleich an."],
    ["kalenderfreigabe",4,"share_calendar","Kalender mit Familie und Kollegen verbinden","Mit einer persönlichen Einladung verbindet ihr zwei eingerichtete Sioni-Postfächer. Für jede Person legst du Kalender und Zeitraum fest.",[
      "Öffne Kalender → Kalender freigeben. Wähle die Person aus dem Adressbuch oder gib ihre E-Mail-Adresse ein. Privat ist vorausgewählt. Für Kollegen kannst du Arbeit wählen. Sioni merkt sich deine letzte Wahl.",
      "Fortlaufend umfasst auch künftige Termine und Änderungen. Für einen Ausschnitt wählst du Tag, Woche oder Monat rund um das im Kalender markierte Datum. Über Einladung senden geht die Freigabe an genau diese Adresse.",
      "Die andere Person klickt in der Einladungsmail oder im Kalender auf Verbinden. Für den Abgleich müssen beide die aktuelle Sioni-Version, ein aktives Postfach und zum Übertragen eine Internetverbindung haben. Die Postfächer bewahren ausstehende Abgleiche auf. In anderen Mailprogrammen können die technischen Abgleichnachrichten sichtbar sein.",
      "Im Kalender schaltest du einzelne Personen über ihren Namen ein oder aus. Bei genügend Platz stehen die Kalender nebeneinander. Bei wenig Platz siehst du die Termine als Liste mit Namen. Überschneidungen tragen einen farbigen Hinweis. Freie Zeiten berücksichtigt die ausgewählten Kalender.",
      "Freigaben zeigt Absender, Gruppe, Zeitraum und Abgleichstand. Mit Widerrufen beendest du die Freigabe. Nach Zustellung entfernt Sioni die lokale Kalenderansicht beim Empfänger. Bereits gelesene oder anderweitig gesicherte Informationen bleiben bei der Person."],
      "Es werden Titel, Zeiten und Ort übertragen. Bei als privat oder vertraulich markierten Einträgen erscheint Gebucht. Notizen, Teilnehmerlisten und Erinnerungen bleiben bei dir. Bei ausgeschaltetem automatischem Abruf nutzt du Kalender jetzt abgleichen.",""],
    ["schreibwerkzeuge",1,"compose","Schrift, Absätze und Inhalte gestalten","Deine Auswahl im Nachrichtentext bleibt erhalten, wenn du ein Werkzeug auswählst.",[
      "Unter Text formatieren stellst du Schrift und Größe ein. Wähle Schriftfarbe oder Texthervorhebung, eine Überschrift, Aufzählung oder Ausrichtung. Unter Weitere Formate → Format übertragen nimmst du am Cursor ein Format auf, markierst den Zieltext und klickst erneut.",
      "Über Weitere Formate → Standardschrift einstellen speicherst du Schrift, Größe und Farbe für neue Nachrichten und Antworten.",
      "Link und Bild liegen direkt in der Formatleiste. Unter Einfügen findest du auch Tabellen und Trennlinien. Strg+K bearbeitet auch einen vorhandenen Link. Mit Tab wechselst du zwischen Tabellenzellen.",
      "Klicke doppelt auf ein Bild, um Größe, Ausrichtung, Drehung oder Ausschnitt anzupassen. Über Einfügen → Visitenkarte wählst du einen Kontakt und die sichtbaren Angaben.",
      "Bilder vom Gerät werden mit der Nachricht versendet. Der Empfänger kann sie auch ohne einen Abruf von einer externen Bildadresse sehen."],"Ein Entwurf bewahrt Textformatierung, Linkziele, Tabellen und eingebettete Bilder."],
    ["farbfavoriten",2,"marker","Nachrichtenfavoriten anlegen und einfärben","Das Favoritenkästchen und der schmale Streifen am linken Rand tragen dieselbe Farbe.",[
      "Klicke links beim Abschnitt Mail-Favoriten auf das Plus. Gib der Farbe einen Namen und wähle einen Farbton.",
      "Klicke mit der rechten Maustaste auf eine Mail und wähle „Favorit und Farbe …“. Im selben Menü kannst du auch mehreren ausgewählten Mails dieselbe Farbe geben.",
      "Unter Einstellungen → Allgemein → Favoriten in der Nachrichtenliste kannst du den Randstreifen ausblenden. Ob auch der Betreff die Favoritenfarbe trägt, wählst du separat. Beides gilt sofort für vorhandene und neue Mails.",
      "Unter Daten → Postfächer exportieren sicherst du die Mail-Favoriten mit ihren Farben und Absendern. Sie werden beim Import des Postfachpakets übernommen.",
      "Wähle links den Farbnamen, um alle zugehörigen Mails zu sehen. Über den Stift bearbeitest du die Farbe."],"Die goldene Markierung steht für eine Markierung ohne eigene Farbe. Deine Ordnerfavoriten findest du weiterhin unter Favoriten."],
    ["spaltensortierung",2,"sort","Nachrichten nach Spalten sortieren","Klicke auf eine Spaltenüberschrift, um alle passenden Nachrichten in dieser Ansicht zu sortieren.",[
      "Ein weiterer Klick auf dieselbe Spalte wechselt zwischen aufsteigender und absteigender Reihenfolge. Der Pfeil markiert die aktive Richtung.",
      "Bei wenig Platz öffnet die Sortierschaltfläche neben den Listenfiltern die vollständige Auswahl. Dort kannst du auch nach Favorit, Anhang und Kategorie sortieren.",
      "Jeder Ordner merkt sich seine Einstellung. Bei Datumssortierung stehen die ausklappbaren Zeiträume zur Verfügung."],"Bei einer Unterhaltung beziehen sich Absender, Datum und Größe auf die gezeigte Mail. Für den Anhang zählt die gesamte angezeigte Unterhaltung."],
    ["antwortkontakte",1,"contacts","Empfänger auswählen und Antwortkontakte speichern","Beim Schreiben sucht Sioni im lokalen Adressbuch, in eingebundenen Kontakten und in ihren weiteren E-Mail-Adressen.",[
      "Tippe einen Teil des Namens oder der Adresse in An, Cc oder Bcc. Mit den Pfeiltasten wechselst du zwischen den Treffern. Enter übernimmt den markierten Kontakt. Tab übernimmt ihn und wechselt ins nächste Feld. Esc schließt die Vorschläge.",
      "Klicke auf An …, Cc … oder Bcc … und markiere mehrere Personen oder Kontaktlisten. Die Auswahl bleibt beim Weitersuchen erhalten. Übernehmen setzt sie in das gewählte Feld.",
      "Unter Kontakte → Kontaktlisten → Neue Kontaktliste speicherst du zum Beispiel deine Familie. Trage die Adressen ein oder wähle die Personen aus dem Adressbuch.",
      "Öffne „Neue E-Mail“, klicke auf „Gruppe …“ und wähle deine Liste. Bcc setzt deine eigene Adresse in An und verbirgt die Gruppenadressen. Bei Cc sehen alle Empfänger die Adressen.",
      "Mit „Adressen verbergen“ verschiebst du die Empfänger aus An und Cc nach Bcc. Sioni trägt deine eigene Adresse in An ein.",
      "Nach dem erfolgreichen Versand einer Antwort speichert Sioni die endgültigen Empfänger aus An und Cc. Eigene Adressen, Blindkopien und bereits vorhandene Kontakte werden ausgelassen. Die Übernahme lässt sich unter Allgemein → Versand abschalten."],"Bei gleichen Namen zeigt Sioni die Adressen einzeln. Prüfe den gewünschten Eintrag.","Allgemein"],
    ["bitdefender",3,"shield","Spam mit Bitdefender und Sioni sortieren","Öffne Einstellungen → Spamfilter. Unter „Bitdefender-Spamschutz“ legst du fest, wie Sioni bereits mit [spam] gekennzeichnete POP3-Mails einsortiert.",[
      "Klappe „Schutz für meine Postfächer“ auf. Bei jeder Adresse siehst du, ob Sioni die Markierung beim Abruf berücksichtigt.",
      "Ist eine unerwünschte Mail im Posteingang gelandet, wähle im Nachrichtenmenü „Als Spam markieren“. Ist eine gewünschte Mail im Spamordner gelandet, wähle „Kein Spam“."],"Eine Markierung im Betreff kann auch vom Absender stammen. Sioni zeigt die Ergebnisse der Windows-Inhaltsprüfung separat im Spamfilter an.","Spamfilter"],
    ["smime",3,"shield","S/MIME einrichten, signieren und verschlüsseln","S/MIME verwendet E-Mail-Zertifikate. Beim Signieren kann der Empfänger die Herkunft und Unversehrtheit prüfen. Verschlüsselte Inhalte lassen sich mit dem passenden privaten Schlüssel öffnen.",[
      "Wähle unter Einstellungen → S/MIME das Postfach. Importiere deine PFX- oder P12-Datei mit dem Windows-Assistenten. Das Zertifikat muss zu deiner E-Mail-Adresse passen. Windows verwaltet das Passwort und den privaten Schlüssel.",
      "Importiere für einen Empfänger eine öffentliche CER-, CRT-, DER- oder PEM-Datei. Vergleiche den angezeigten SHA-256-Fingerabdruck mit der Person über einen bereits bekannten zweiten Weg, bevor du ihn bestätigst.",
      "Öffne im Schreibfenster OpenPGP / S/MIME und wähle Signieren, Verschlüsseln oder beides. Zum Verschlüsseln braucht Sioni ein gültiges Empfängerzertifikat und für deine eigene gesendete Kopie ein eigenes verschlüsselungsfähiges Zertifikat. Verschlüsselte Blindkopien sendest du getrennt.",
      "Klicke bei einer eingegangenen Nachricht auf Signatur prüfen oder Entschlüsseln. Sioni zeigt gesondert an, ob Windows auch Zertifikatskette und Absender bestätigen konnte. Nur dann kann ein passendes öffentliches Empfängerzertifikat automatisch übernommen werden. Eine vorhandene Zuordnung kannst du nach Prüfung des neuen Fingerabdrucks bewusst ersetzen.",
      "Auf einem neuen PC importierst du zusätzlich deine eigene kennwortgeschützte PFX-Datei. Öffentliche Empfängerzertifikate und Zuordnungen sind in der Sioni-Profilsicherung enthalten."],"Ein fehlender privater Schlüssel, eine abgelaufene Gültigkeit oder fehlende Vertrauensinformationen können die jeweilige Prüfung verhindern.","S/MIME"],
    ["dateivorschau",1,"eye","Anhänge in der App ansehen","Die Vorschau findest du unter Anhänge und am Dateinamen in der geöffneten Nachricht.",[
      "Unter Daten → Daten übernehmen kannst du mit „EML-Datei öffnen …“ eine Mail ansehen, ohne sie zu importieren. Links und Bilder bleiben geschlossen.",
      "Öffne eine Mail und wähle „Weiterleiten“. Im HTML-Entwurf übernimmt Sioni verfügbare eingebettete und bereits geladene Bilder. Fehlt ein Bild, lade es bei Bedarf vor dem Weiterleiten in der Originalmail. Bei „Reiner Text“ prüfe die Anhänge.",
      "Um mehrere Mails gemeinsam weiterzuleiten, markiere sie und klicke auf Weiterleiten. Jede Mail liegt mit ihren Anlagen als eigene EML-Datei im Entwurf. Trage den Empfänger ein und klicke auf Senden.",
      "Markiere mehrere Mails und wähle Anhänge speichern. Wähle einmal den Zielordner. Sioni lädt fehlende Anhänge beim Mailserver, sofern er erreichbar ist.",
      "Unter Anhänge kannst du nach Dateityp filtern. Hake einzelne Dateien an und wähle Auswahl speichern oder Auswahl an neue E-Mail anhängen. Deine Auswahl bleibt beim Filtern erhalten.",
      "Bei mehreren Dateien wähle Alle Anhänge speichern und einmal den Zielordner. Gleichnamige Dateien erhalten eine Nummer. Einzelne Anhänge speicherst du weiter am Dateinamen.",
      "Klicke auf den Dateinamen oder das Auge. Bilder und PDFs kannst du einpassen und vergrößern.",
      "Wähle oben im Suchfeld PDF-Anhänge. Gib ein Wort aus dem Dokument ein. Jeder Treffer zeigt einen Textausschnitt und öffnet die passende Seite.",
      "Sioni durchsucht lokal geladene PDFs mit Text bis 32 MiB. Reine Bildscans und passwortgeschützte PDFs werden übersprungen.",
      "Mit Aus meinen Mails hängst du eine vorhandene Datei an eine Mail oder Direktantwort an. In der Dateivorschau beginnt In neuer E-Mail verwenden einen Entwurf mit dieser Datei.",
      "Bei einem PDF blätterst du mit den Pfeilen oder gibst eine Seitenzahl ein. Bei passwortgeschützten Dokumenten erscheint das Passwortfeld direkt in der Vorschau.",
      "Text und CSV kannst du direkt lesen. HTML-Dateien zeigen ihren Quelltext. Mit „Speichern unter …“ legst du eine eigene Kopie ab."],"Die Vorschau verarbeitet lokal geladene Anhänge. Für PDFs gilt eine Vorschaugrenze von 32 MB."],
    ["druckpdf",1,"print","Mail drucken oder als PDF speichern","Die Aktionen stehen im Lesebereich, im Einzelfenster und im Nachrichtenmenü.",[
      "Wähle Drucken … oder drücke Strg+P, um die Druckfassung der ausgewählten Nachricht mit Absender, Empfängern und Datum zu öffnen.",
      "Mit „Als PDF speichern …“ wählst du den Speicherort. Druck und PDF verwenden dieselbe Vorschau mit eingebetteten und bereits geladenen Bildern.",
      "Sioni lädt externe Bilder nur dann automatisch, wenn die Freigabe und die Sicherheitsprüfung es erlauben. Wähle bei Bedarf „Bilder laden“. Prüfe vor dem Drucken oder Speichern, ob QR-Codes und Barcodes vollständig zu sehen sind."],"Bei verschlüsselten Nachrichten benötigt Sioni zum Ausgeben den passenden privaten Schlüssel."],
    ["kategoriefarbe",2,"flag","Farben pro Kategorie und Stärke des Spamfilters","Kategorien lassen sich auch in langen Nachrichtenlisten an ihrer Farbe und ihrem Namen erkennen.",[
      "Lege unter Einstellungen → Allgemein → Kategorien die Namen fest und wähle pro Kategorie eine Farbe. Speichere die Kategorien. Über das Nachrichtenmenü weist du eine Kategorie zu. Die Ordnerleiste greift dieselbe Farbe auf.",
      "Unter Einstellungen → Spamfilter → Lokaler Spamfilter wählst du Zurückhaltend, Ausgewogen oder Streng. Ausgewogen entspricht der bisherigen Einstellung. Streng sortiert schon bei geringerer statistischer Sicherheit. Die Stufe wirkt auf den trainierten Filter für neue Nachrichten."],"Sperren gelten für alle aktuellen und künftigen Postfächer."],
    ["maillinks",0,"external","Links und E-Mail-Adressen öffnen","Webadressen öffnen deinen Standardbrowser. Bei einer E-Mail-Adresse öffnet Sioni einen neuen Entwurf.",[
      "Das funktioniert im Lesebereich und im eigenen Fenster, auch bei Webadressen und E-Mail-Adressen in reinen Textmails. Mit Tab und der Eingabetaste kannst du sie per Tastatur öffnen.",
      "Per Rechtsklick auf die Mail → „Mail prüfen“ siehst du bei bekannten Weiterleitungen von Microsoft Safe Links, Google, Facebook, YouTube und Proofpoint die eingebettete Zieladresse, soweit sie lesbar ist. Die tatsächlich geöffnete Seite kann abweichen.",
      "Im Spamordner sind Links gesperrt. Markiere eine irrtümlich einsortierte Nachricht als Kein Spam und öffne sie erneut."],"Bei einem auffälligen Link zeigt die Zielprüfung die tatsächliche Adresse."],
    ["beginn",0,"layout","In Sioni zurechtfinden","Links wechselst du zwischen Mail, Kalender, Kontakten, Anhängen, Aufgaben und Notizen. Das Reglersymbol unten links und das gleiche Symbol oben rechts öffnen dieselben Einstellungen.",[
      "Öffne Mail und wähle links unter deiner Postfachadresse den Posteingang. Die Überschrift an der Liste zeigt, in welchem Postfach du arbeitest.",
      "Ein Klick zeigt die Vorschau. Ein Doppelklick öffnet das Lesefenster. Über die drei Regler passt du Abruf, Lesebereich und Versand an.",
      "Das Fragezeichen oben rechts oder F1 öffnet diese Hilfe. Suche nach einem Begriff wie „Bilder“, „Passwort“ oder „neuer PC“. „Zurück“ führt zur vorherigen Ansicht."],"Bei wenig Platz zeigt Sioni die Bereiche nacheinander. Mit „Zur Nachrichtenliste“ kommst du aus der geöffneten Mail zurück.","Allgemein"],
    ["konto",0,"mail","Ein Postfach verbinden","Für jedes Konto führt Sioni eine eigene Ordnerstruktur. Halte die Adresse und die vom Mailanbieter vorgesehene Anmeldung bereit.",[
      "Wähle Einstellungen → Konten → Konto hinzufügen. Gib deine E-Mail-Adresse ein und nutze die angebotene Erkennung oder trage die Serverangaben deines Anbieters ein.",
      "Bei „Vorhandene Daten übernehmen?“ kannst du eine Datei oder einen Profilordner wählen. „Anmelden und importieren“ prüft deine Zugangsdaten und übernimmt anschließend die Auswahl vor dem ersten Abruf. Mit „Später importieren“ kannst du den Import jederzeit beim Konto öffnen.",
      "Öffne Einstellungen → Konten und wähle neben der Adresse „Auf POP3 umstellen“ oder „Auf IMAP umstellen“. Prüfe die Vorschau und wähle „Wechsel bestätigen“. Bei POP3 sichert Sioni fehlende Inhalte und Anhänge auf diesem Gerät. Bei IMAP kannst du pro Ordner entscheiden, welche lokalen Mails auf den Server sollen.",
      "Bei POP3 verbindet Sioni eine eindeutig erkannte Servermail mit der vollständigen Importmail im selben Konto. Der gewählte Ordner bleibt erhalten. Bereits vorhandene Doppelungen kannst du über Daten → POP3-Duplikate prüfen nach Zielordner durchsehen und zusammenführen.",
      "Bei IMAP kommen die Ordner vom Server. POP3 holt Nachrichten ab und verwendet für die Ablage lokale Ordner. Für ausgehende Nachrichten dient SMTP.",
      "Diese Version unterstützt keine Microsoft-Postfächer (Live, Hotmail, Outlook.com und Microsoft 365).",
      "Verwende die vom Anbieter vorgegebene sichere Verbindung und Anmeldemethode. Bei OAuth folgst du der Browseranmeldung. Manche Anbieter verlangen für ihre Passwortanmeldung ein App-Passwort.",
      "Ein grüner Haken in der Kontenliste kennzeichnet den festen Standard-Absender. Bei „Automatisch nach geöffnetem Postfach“ bleibt die Liste ohne Haken.",
      "Speichere das Konto. Öffne den Posteingang unter seiner Adresse und löse bei Bedarf oben „Synchronisieren“ aus."],"Bei einer abgelehnten Anmeldung prüfe Benutzername, Anmeldemethode und Serverangaben unter Konten → Bearbeiten.","Konten"],
    ["abruf",0,"refresh","Synchronisierung und Offlinezugriff","Beim normalen Abruf holt Sioni zuerst die Liste der Nachrichten. Das hält den ersten Abgleich auch bei großen Postfächern klein.",[
      "Lege unter Einstellungen → Allgemein fest, wie oft Sioni automatisch abruft. Speichere die Änderung im Bereich Synchronisierung.",
      "Klicke auf die Glocke, um E-Mail-Hinweise für eine Stunde oder bis morgen um 08:00 Uhr zu pausieren. Mit „Pause beenden“ hebst du die Pause auf.",
      "Unter Einstellungen → Allgemein legst du eine tägliche Ruhezeit für E-Mail-Hinweise fest. Mailabruf und Terminerinnerungen laufen weiter.",
      "Öffne eine Mail. Ein noch fehlender Inhalt wird vom Server geladen. Im Spamordner kannst du diesen Schritt bewusst auslösen.",
      "Wenn du auch ohne Netz lesen möchtest, aktiviere „Nachrichteninhalte zusätzlich für den Offlinezugriff laden“. Das benötigt Speicherplatz und mehr Zeit bei der Synchronisierung.",
      "Die Statusleiste zeigt den Fortschritt. Hinweise zu einzelnen Fehlern öffnest du dort über „Details“."],"Wenn nur die Liste sichtbar ist, öffne eine Nachricht bei bestehender Verbindung. Bereits geladene Inhalte kannst du offline lesen.","Allgemein"],
    ["ordner",0,"folder","Ordner je Postfach verwalten","Die Adresse über einem Ordnerbaum bestimmt, zu welchem Konto der Ordner gehört. Favoriten sind Verweise auf diese Ordner.",[
      "Klappe das gewünschte Postfach auf. Das Plus am Postfach legt einen Ordner direkt in diesem Konto an.",
      "Öffne die Aktionen deines eigenen Ordners. Dort kannst du einen Unterordner erstellen, den Ordner umbenennen, verschieben oder löschen. Prüfe vor dem Löschen das Konto und den Ordnerinhalt.",
      "„Alle Posteingänge“ zählt die ungelesenen Mails direkt in den Posteingängen deiner Konten. Klickst du unten rechts auf „Alle Ordner“, siehst du auch, in welchen Unterordnern noch ungelesene Mails liegen.",
      "Per Rechtsklick auf einen häufig verwendeten Ordner nimmst du ihn in die Favoriten auf. Posteingänge mehrerer Konten lassen sich dort einzeln öffnen.",
      "Klicke in den Suchergebnissen oder Mail-Favoriten mit der rechten Maustaste auf eine Mail und wähle „Zum Ablageordner“. Mit „Zurück“ gelangst du wieder zur vorherigen Liste.",
      "IMAP überträgt unterstützte Änderungen beim Abgleich. Der Server kann das Ändern seiner festgelegten Standardordner einschränken."],"Gleichnamige Ordner in zwei Konten sind getrennt. Über die Postfachadresse erkennst du den richtigen Ordner."],
    ["lesen",1,"layout","Lesebereich und separates Fenster","Du kannst die Nachrichtenliste allein verwenden oder eine Vorschau daneben öffnen.",[
      "Mit „Lesebereich“ über der Nachrichtenliste schaltest du die Vorschau ein und aus. Dieselbe Einstellung steht unter Allgemein → Synchronisierung.",
      "Ein Doppelklick oder die Eingabetaste auf einer ausgewählten Mail öffnet die Nachricht in einem eigenen Fenster. Dort kannst du antworten, weiterleiten oder einen Anhang speichern.",
      "Mit − und + stellst du die Größe des Nachrichtentexts zwischen 60 und 200 % ein. Ein Klick auf die Prozentzahl stellt wieder 100 % ein.",
      "Unter „Alle Posteingänge“ steht die Postfachadresse unter dem Absender. Im Kontextmenü zeigt „Postfach und Lesestatus“ den Ordner, die letzte Statusänderung und, falls erfasst, das erste Öffnen in Sioni.",
      "Eine empfangene Mail bleibt ungelesen, bis du sie per Doppelklick, Eingabetaste oder „In eigenem Fenster öffnen“ öffnest und der Inhalt dort sichtbar ist. Unter Einstellungen → Allgemein → Lesestatus kannst du das Markieren nach dem Öffnen auch selbst übernehmen.",
      "Das gilt für alle vorhandenen und neuen IMAP- und POP3-Postfächer. Beim ersten Abruf, im Lesebereich, beim Nachladen und bei späteren Abrufen bleibt der Lesestand erhalten. Für jedes IMAP-Postfach kannst du wählen, ob Sioni deine eigenen Leseänderungen dem Server mitteilt.",
      "Über Einstellungen → Allgemein → Lesestatus → Frühere Gelesen-Markierungen prüfen kannst du frühere automatische Markierungen korrigieren. Wähle alle Postfächer oder eine Adresse und einen Zeitraum. Hake die gewünschten Mails an und klicke auf „Auswahl auf ungelesen setzen“.",
      "Bei einem schmalen Fenster wechselt Sioni zur Nachricht. „Zur Nachrichtenliste“ bringt dich wieder zur Auswahl."],"Wenn ein einfacher Klick keine Vorschau zeigt, prüfe die Einstellung „Lesebereich anzeigen“.","Allgemein"],
    ["header",1,"file","Original-Header anzeigen und kopieren","Unter der Empfängerzeile jeder geöffneten Mail findest du „Original-Header“. Die Funktion ist im Lesebereich und im separaten Fenster gleich.",[
      "Klicke mit der rechten Maustaste auf eine einzelne Mail. Wähle unter „Details und Ausgabe“ den Eintrag „E-Mail als EML speichern …“ und lege Ordner und Dateinamen fest.",
      "Die EML-Datei enthält die Original-Kopfzeilen, den Nachrichtentext und alle Anhänge. Mit „Im Ordner zeigen“ findest du die gespeicherte Datei im Explorer.",
      "Klappe „Original-Header“ auf. Du siehst die Kopfzeilen in ihrer ursprünglichen Reihenfolge. Mehrere Received-Zeilen zeigen die einzelnen Stationen der Zustellung. Bei langen Angaben bleiben die Fortsetzungszeilen erhalten.",
      "Mit „Header kopieren“ gelangt der gesamte Header in die Zwischenablage, auch wenn nur ein Ausschnitt sichtbar ist. Du kannst ihn anschließend mit Strg+V einfügen.",
      "Klicke wieder auf „Original-Header“, um zur kompakten Ansicht zurückzukehren. Liegt der Header nur auf dem Server, lädt Sioni ihn beim Aufklappen."],"Bei einem Verbindungsfehler kannst du „Erneut laden“ wählen."],
    ["loeschen",2,"trash","Nachrichten auswählen, löschen und Ordner leeren","In der Nachrichtenliste stehen die Löschaktionen direkt unter den Filtern.",[
      "Markiere im Papierkorb eine oder mehrere Mails und klicke auf „Wiederherstellen“. Jede Mail kehrt in ihren ursprünglichen Ordner zurück. Fehlt der Ordner, fragt Sioni, ob die Mail in den Posteingang ihres Postfachs soll.",
      "Mit ↑ und ↓ wechselst du in der Liste zur vorherigen oder nächsten Mail. Im Auswahlmodus bewegst du den Fokus und setzt mit der Leertaste ein Häkchen.",
      "Mit „Auswählen“ erscheinen Häkchen. Klicke einzelne Zeilen an oder markiere einen zusammenhängenden Bereich mit Umschalt. „Alle auswählen“ oder Strg+A erfasst die gesamte gefilterte Ansicht über alle Datumsgruppen hinweg. Die Zahl zeigt den Umfang deiner Auswahl.",
      "Du möchtest mehrere Mails als gelesen markieren? Wähle „Auswählen“, setze die Häkchen und klicke auf „Auswahl als gelesen markieren“. Mit „Alle auswählen“ erreichst du auch die Mails weiter unten.",
      "Öffne den Spamordner und wähle „Spamordner leeren“. Die Abfrage nennt Postfach und Anzahl. Die Aktion gilt für den gesamten Ordner, auch wenn du einen Suchfilter gesetzt hast.",
      "Im Papierkorb kannst du eine einzelne Mail oder eine Auswahl mit „Endgültig löschen“ entfernen. „Papierkorb leeren“ erfasst alle beim Öffnen der Bestätigung enthaltenen Mails. Nach der endgültigen Löschung lässt sich die Aktion in Sioni nicht rückgängig machen.",
      "Unter Einstellungen → Allgemein → Fenster und Start kannst du einzelne oder alle Spamordner beim Beenden endgültig leeren lassen. Beim Minimieren und bei einem Update bleiben die Nachrichten erhalten."],"Mit Entf löschst du eine Auswahl direkt aus der Liste. Im Papierkorb fragt Sioni vorher nach."],
    ["nachrichtenliste",1,"inbox","Datum, Größe und Anhänge in der Liste","Bei der Datumssortierung fasst Sioni die Mails nach Kalenderzeiträumen zusammen. Die Woche beginnt am Montag.",[
      "Klicke auf Heute, Gestern oder einen anderen Zeitraum. Der Pfeil zeigt, ob die Gruppe geöffnet ist. Die Zahl rechts zählt alle passenden Einträge, auch die weiter unten im Ordner.",
      "Die App merkt sich je Ordner, welche Gruppen du geschlossen hast. Über „Weitere Nachrichten laden“ am Ende einer geöffneten Gruppe blätterst du in diesem Zeitraum weiter.",
      "Jede Zeile zeigt das Datum mit lokaler Uhrzeit und die Größe der gesamten Nachricht einschließlich Anhängen. Auf breiten Listen siehst du eigene Spalten. In der schmalen Liste stehen die Angaben unter dem Betreff.",
      "Die Büroklammer kennzeichnet eine Mail mit Dateianhang. In der Unterhaltungsansicht umfasst die Klammer die angezeigte Unterhaltung. Datum und Größe beziehen sich dort auf die angezeigte Nachricht.",
      "Im Menü „Nachrichtenansicht und Sortierung“ kannst du die Datumsgruppen ausblenden oder wieder einschalten. Die Sortierung nach Absender, Betreff oder Größe zeigt eine durchgehende Liste."],
      "Bei POP3 enthält die Kopfzeile häufig keine Angaben über einzelne Dateien. In diesem Fall erscheint die Klammer nach dem Laden der Mail. Ältere IMAP-Kopfzeilen ergänzt Sioni schrittweise beim Abruf."],
    ["bilder",1,"download","Bilder laden und Absender freigeben","Externe Bilder werden vom Server des Absenders geholt. Dieser Abruf kann verraten, dass du eine Mail geöffnet hast. Eingebettete Bilder liegen bereits in der Nachricht.",[
      "Öffne die Mail. Über dem Inhalt bietet „Bilder laden“ die Freigabe für diese eine Nachricht an.",
      "Kennst du den Absender und möchtest Bilder künftig sehen, wähle „Nur Bilder dieses Absenders erlauben“. Unter Einstellungen → Bilder wählst du „Automatisch bei freigegebenen Absendern“.",
      "Unter Einstellungen → Absender und Domains siehst du diese Adressen mit dem Zusatz „Nur externe Bilder“. Dort kannst du die Bildfreigabe entfernen.",
      "Markierst du die Absenderadresse oder die genaue Domain in diesem Postfach als sicher, überspringt Sioni den automatischen Vergleich von sichtbarer Webadresse und Linkziel. Eine Abweichung allein blockiert dann keine externen Bilder.",
      "Bei sicheren Absendern und Domains lädt Sioni alle verfügbaren Bilder von öffentlichen Servern automatisch, auch bei Hinweisen zum Text oder zu Links. Die Warnung vor unsichtbaren Zeichen entfällt. Das gilt nur für die Adresse oder die genaue Domain, die du in diesem Postfach als sicher markiert hast.",
      "Im Spamordner bleiben externe Bilder gesperrt. Im Papierkorb oder wenn dein Anbieter eine fehlgeschlagene Prüfung der Absenderdomain meldet, lädt Sioni Bilder nicht automatisch. Unsichere Bildziele bleiben gesperrt."],"Fehlt ein Bild nach dem Laden, kann es entfernt worden sein. Eine Freigabe kann einen nicht mehr erreichbaren Bildserver nicht ersetzen.","Bilder"],
    ["versand",1,"send","Schreiben, planen und Versand zurücknehmen","Neue Nachrichten lassen sich sofort versenden, als Entwurf behalten oder für einen späteren Zeitpunkt einplanen.",[
      "Öffne „Neue E-Mail“ oder drücke Strg+N. Prüfe bei mehreren Konten das Absenderpostfach.",
      "Klicke in „Gesendet“ mit der rechten Maustaste auf eine Mail und wähle „Als neue Mail bearbeiten“. Prüfe in der Kopie vor dem Senden die Empfänger und Anhänge.",
      "Ziehe Dateien aus dem Windows-Explorer direkt ins Schreibfenster, um sie anzuhängen.",
      "Bei einem einzelnen Empfänger kann „Absenderkonto prüfen“ erscheinen. Wechsle dann zum üblichen Postfach oder bestätige den Versand über das aktuelle Konto.",
      "Mit Strg+S speicherst du deinen Entwurf. Unten im Schreibfenster siehst du, ob deine letzten Änderungen gespeichert sind.",
      "Für einen späteren Versand wähle in den Versandoptionen „Später senden …“. Die Mail liegt bis zum Versand im Postausgang. Dort kannst du den Versand bearbeiten.",
      "Unter Einstellungen → Allgemein → Versand bestimmst du die Rücknahmefrist. Während dieser Zeit steht „Versand zurücknehmen“ in der Statusleiste.",
      "Für geplanten Versand muss Sioni laufen. Einen während der Schließzeit verpassten Termin holt die App beim nächsten Start nach."],"Eine bereits an den Mailserver übergebene Nachricht lässt sich mit der lokalen Rücknahme nicht mehr zurückholen.","Allgemein"],
    ["signatur",1,"edit","Signaturen pro Konto einrichten","Du kannst mehrere Signaturen mit Bildern und Links speichern.",[
      "Öffne Einstellungen → Signaturen. Lege mit dem Pluszeichen eine weitere Signatur an. Klicke auf ein eingefügtes Bild, um die Breite anzupassen.",
      "Wähle die Standardsignaturen für neue Mails und für Antworten oder Weiterleitungen. Speichere die Auswahl beim Konto.",
      "Über Einfügen → Signatur wechselst du beim Schreiben die Signatur. Reine Textmails übernehmen nur den Text."],"Für eine überprüfbare digitale Unterschrift verwende OpenPGP. Eine Textsignatur allein bestätigt die Herkunft nicht.","Signaturen"],
    ["vorlagen",1,"drafts","Wiederkehrende Texte als Vorlage","Vorlagen sparen Zeit bei wiederkehrenden Antworten. Die persönlichen Angaben kannst du vor dem Senden ergänzen.",[
      "Öffne Einstellungen → Vorlagen → Vorlage hinzufügen. Formatiere den Text und ergänze Bilder und Platzhalter. Sioni füllt die Felder beim Einfügen aus.",
      "Öffne eine neue Mail. Wähle die gespeicherte Vorlage über die Vorlagenaktion im Verfassenfenster.",
      "Prüfe Empfänger, Betreff und die eingefügten Angaben. Über „Text als Vorlage speichern“ kannst du auch aus einer vorhandenen Formulierung eine neue Vorlage anlegen."],"Eine Vorlage verschickt selbst keine Nachricht. Erst „Senden“ gibt deine ausgefüllte Mail in den Versand.","Vorlagen"],
    ["suchen",2,"search","Nachrichten suchen und Suchordner anlegen","Nutze das Suchfeld oben oder öffne die Filter daneben, um die Treffer einzugrenzen.",[
      "Die Lupe in der geöffneten Mail sucht im Nachrichtentext. Enter zeigt den nächsten Treffer, Umschalt+Enter den vorherigen.",
      "Mit Private Notiz kannst du dir etwas zur Mail merken. Unter Notizen → Mailnotizen oder in der Suche Überall findest du die Nachricht wieder.",
      "Tippe in das Suchfeld, zum Beispiel den Namen eines Absenders. Mit Strg+F springst du direkt hinein.",
      "Ein Rechtsklick auf eine Mail → „Weitere Mails dieser Domain“ findet auch andere Absender mit demselben Teil der Adresse nach dem @.",
      "Die Uhr am Suchfeld zeigt zuletzt geöffnete Mails und frühere Suchen. Du kannst beide Verläufe getrennt leeren.",
      "Öffne den Filter und kombiniere die benötigten Kriterien. Mit einem Namen für den Suchordner kannst du die Auswahl dauerhaft wiederverwenden.",
      "Ein Suchordner zeigt passende Nachrichten an ihren ursprünglichen Speicherorten. Entfernst du den Suchordner, entfernst du die gespeicherte Suche."],"Prüfe bei fehlenden Treffern den Suchbereich und ob der Nachrichteninhalt bereits lokal geladen wurde."],
    ["regeln",2,"filter","Regeln erstellen und vorab prüfen","Regeln automatisieren wiederkehrende Handgriffe, etwa das Ablegen bestimmter Nachrichten in einem Projektordner.",[
      "Öffne Einstellungen → Regeln → Regel hinzufügen. Benenne die Regel und wähle den vorgesehenen Postfachbereich.",
      "Lege Bedingungen, bei Bedarf Ausnahmen und die auszuführenden Aktionen fest. Wähle beim Verschieben einen Zielordner im passenden Postfach.",
      "Für eine automatische Weiterleitung wähle „Weiterleiten an“ und trage die Zieladresse ein. Sioni sendet neue Treffer beim Abruf mit ihren Anhängen über das empfangende Postfach.",
      "Prüfe mit der Vorschau, welche Nachrichten erfasst werden. Ändere die Bedingungen, wenn unerwartete Nachrichten erscheinen.",
      "Hat eine Regel die Mail verschoben, siehst du ihren Namen im Nachrichtenkopf. Regel bearbeiten öffnet diese Regel.",
      "Speichere die Regel und prüfe ihre Position in der Liste. Die Reihenfolge zählt, sobald mehrere Regeln auf dieselbe Nachricht passen."],"Ein automatischer Schutztreffer bleibt im Spamordner. Mit „Kein Spam“ holst du die Mail in den Posteingang.","Regeln"],
    ["schnell",2,"quick","Schnellschritte und Nachverfolgung","Schnellschritte bündeln Aktionen für gerade ausgewählte Mails. Mit einer Fahne merkst du dir Nachrichten für einen bestimmten Tag vor.",[
      "Öffne Einstellungen → Schnellschritte. Lege einen Namen und die gewünschte Folge von Aktionen fest.",
      "Ein Häkchen wählt eine Mail für die nächste Aktion aus. Der Reiter „Markiert“ zählt nur ausdrücklich markierte Mails. Die Farben deiner Mail-Favoriten zählen dort nicht mit.",
      "Wähle in der Nachrichtenliste eine oder mehrere Mails aus. Über den Blitz führst du den Schnellschritt für diese Auswahl aus.",
      "Für eine Wiedervorlage öffnest du die Fahne in der Nachricht oder ihre Aktionen per Rechtsklick und wählst einen Termin. Fällige Nachrichten erscheinen in „Mein Tag“."],"Prüfe vor Aktionen mit mehreren Nachrichten die Auswahl. Kontoabhängige Zielordner gehören zu ihrem jeweiligen Postfach.","Schnellschritte"],
    ["schutz",3,"shield","Wie der automatische Schutz arbeitet","Ab der ersten Nachricht prüft Sioni lokal Absenderangaben, sichtbare Linktexte, tatsächliche Ziele und auffällige Dateinamen. Für diese Grundprüfung brauchst du kein Training und keine Registrierung.",[
      "Beim Eingang wertet Sioni vorhandene serverseitige IMAP-Spamkennzeichen und die Absenderangaben aus. Linktext und Anhänge werden geprüft, wenn der Inhalt geladen ist.",
      "Markierst du die Absenderadresse oder die genaue Domain in diesem Postfach als sicher, überspringt Sioni den automatischen Vergleich von sichtbarer Webadresse und Linkziel. Eine Abweichung allein blockiert dann keine externen Bilder.",
      "Die übrigen Schutzprüfungen bleiben aktiv. Mit „Mail prüfen“ kannst du die Mail jederzeit vollständig prüfen, einschließlich der Linkziele.",
      "Bei Verdacht auf Phishing klicke mit der rechten Maustaste auf die Mail und wähle „Mail prüfen“. Vergleiche Absender und Antwortadresse sowie Linktext und Zieladresse. Sioni prüft geladene Inhalte lokal, ohne Links aufzurufen.",
      "Sioni sucht nach unsichtbaren Zeichen und nach Mischungen aus lateinischen, griechischen und kyrillischen Buchstaben. Bei ausgewählten Firmennamen prüft Sioni auch nach erfolgreicher Prüfung durch den Mailanbieter, ob die Absenderdomain zur Firma passt.",
      "Treffen mehrere unabhängige Täuschungsmerkmale zusammen, kann Sioni die eingehende Mail in den Spamordner dieses Kontos verschieben. Bei einem einzelnen Hinweis kannst du den Grund im Lesebereich aufklappen.",
      "Folge einer verdächtigen Aufforderung über einen schon bekannten Weg, etwa ein selbst geöffnetes Kundenportal. Bei einem auffälligen Link zeigt Sioni vor dem Öffnen die tatsächliche Zieladresse.",
      "Sioni prüft Anhänge auch in der Vorschau und vor automatischen Weiterleitungen. Öffne Nachrichtenaktionen → Ähnliche Nachrichten anzeigen, um ähnliche Mails in allen Postfächern zu prüfen.",
      "Unter Einstellungen → Spamfilter kannst du Linkwarnungen und automatische Ablage getrennt einstellen. Alte Nachrichten werden beim Lesen geprüft und behalten ihren bisherigen Ordner."],"Die Prüfung erkennt Merkmale, aber keine Absicht mit Gewissheit. Auch eine unauffällige Mail kann eine betrügerische Bitte enthalten.","Spamfilter"],
    ["spam",3,"spam","Spam markieren und Fehler korrigieren","Sperren gelten für alle aktuellen und künftigen Postfächer.",[
      "Wähle im Kontextmenü das rote „Als Spam markieren“. Der Dialog zählt weitere Mails derselben Adresse in Posteingängen, Archiven und eigenen Ordnern. Wähle nur die einzelne Nachricht oder alle angezeigten Treffer. Jede Mail landet im Spamordner ihres Kontos. Das zusätzliche Häkchen legt eine Regel für künftige Mails an.",
      "Der Reiter „Spam“ zeigt die Spamordner aller Postfächer. Klicke auf das Häkchen einer Mail oder wähle mehrere Mails und dann „Kein Spam“. Jede Mail kommt in den Posteingang ihres Kontos. Die Absenderregeln bleiben unverändert.",
      "Unter Einstellungen → Absender und Domains kannst du beide Listen durchsuchen. Sichere Einträge lassen sich nach Postfach filtern. Gesperrte Adressen und Domains gelten für alle Postfächer.",
      "Öffne per Rechtsklick „Sichere Absender und Domains …“. Du kannst die konkrete Adresse oder ihre genaue Domain für dieses Postfach freigeben. Mit „Eintrag anzeigen“ springst du nach dem Speichern direkt zum Eintrag. Eine ausdrücklich als Spam markierte Mail bleibt gesperrt.",
      "Mit „Absender immer zulassen“ holst du die ausgewählte Mail aus dem Spamordner in den Posteingang. Die Adresse ist damit in allen Postfächern erlaubt, auch bei gesperrter Domain.",
      "Entfernst du die letzte passende Freigabe für Adresse oder Domain, vergleicht Sioni die Linkziele auch bei älteren Mails wieder. Eine reine Bildfreigabe, eine Ausnahme im Spamfilter oder „Absender immer zulassen“ setzen diesen Vergleich nicht aus.",
      "Im Posteingang kannst du per Rechtsklick „Als erwünscht lernen“ wählen. Die Mail bleibt an ihrem Platz. Dabei entsteht keine Absenderfreigabe. Wiederkehrende Texte und Linkziele können schon vor dem zehnten Beispiel erkannt werden. Die Vergleichsmuster bleiben beim Leeren des Spamordners erhalten. Der Wortfilter beginnt ab zehn Spam-Mails und zehn erwünschten Mails."],"Automatisch abgelegte Treffer setzen keine persönliche Absendersperre. Prüfe Spam regelmäßig, besonders nach der Einrichtung.","Absender und Domains"],
    ["anbieter",3,"shield","Bitdefender und andere Schutzanbieter","Unter Einstellungen → Spamfilter → Virenschutz und Zusatzfilter siehst du, welche Schutzebene eine Meldung betrifft.",[
      "„Erneut erkennen“ fragt das Windows-Sicherheitscenter ab. Ein dort als aktiv gemeldetes Produkt schützt das Gerät. Die Windows-Inhaltsprüfung (AMSI) übergibt neu geladene Mailtexte kleiner Eingangsnachrichten bis 512 KiB an Windows. Das jüngste Ergebnis dieser Sitzung steht unter dem Schalter. Über Cloudfunktionen entscheidet das Schutzprodukt.",
      "Klappe „Mail-Erweiterungen von Herstellern“ auf. Sioni zeigt bekannte Registrierungen für Outlook und Thunderbird zusammen mit dem zugehörigen Programm. Bitdefenders Antispam-Leiste ist an diese Programme gebunden.",
      "Für einen bereits eingerichteten lokalen Dienst mit SpamAssassin-Protokoll öffne „Lokaler Zusatzfilter“. Wähle den Port und gib die Verbindung frei. Vor der Aktivierung prüft Sioni die Antwort des Dienstes.",
      "Nach der Freigabe gehen neu geladene Eingangsnachrichten bis 512 KiB an die Loopback-Adresse dieses Geräts. Nach einem Gerätewechsel ist eine neue Freigabe nötig. Unter „Freigabe aufheben“ beendest du die Übergabe."],"Ohne lokalen Dienst kannst du den Zusatzfilter ausgeschaltet lassen. Sionis eigener Spamfilter arbeitet unabhängig davon.","Spamfilter"],
    ["anhaenge",3,"attachment","Anhänge prüfen und speichern","Dateinamen und Symbole allein sagen wenig darüber aus, was eine Datei beim Öffnen tut. Sioni kennzeichnet unter anderem aktive Dateitypen und verdeckte Endungen.",[
      "Klappe einen Sicherheitshinweis in der Mail auf. Bei unerwarteten Anhängen kläre über eine bekannte Adresse oder Telefonnummer, ob die Datei tatsächlich versendet wurde.",
      "Wenn du die Datei erwartest, wähle ihren Namen und einen Speicherort. Unter Windows übergibt Sioni exportierte Anhänge an die Windows-Anlagenprüfung.",
      "Blockiert Windows oder dein Virenschutz die Datei, erscheint eine Meldung. Der Schutzverlauf des zuständigen Produkts liefert den Befund. Die Mail kann auch ohne den Anhang gelesen werden."],"Ein AV-Eintrag zum Installer und ein Fund im Mailverzeichnis betreffen unterschiedliche Dateien. Vergleiche in der Schutzmeldung Pfad und Dateiname."],
    ["schluessel",3,"lock","OpenPGP zum ersten Mal einrichten","Stell dir zwei Aufgaben vor. Dein öffentlicher Schlüssel ist für andere bestimmt. Den privaten Schlüssel und sein Passwort brauchst du selbst, um verschlüsselte Post zu lesen.",[
      "Unter Einstellungen → OpenPGP wählst du dein Postfach und „Geführt einrichten“. Verwende einen vorhandenen eigenen Schlüssel oder erstelle mit einem eigenen Passwort einen neuen.",
      "Speichere im zweiten Schritt deinen öffentlichen Schlüssel. Diesen Anhang darfst du deiner Kontaktperson schicken. Die Schlüsselerstellung und die Einrichtung finden auf deinem Gerät statt.",
      "Importiere im dritten Schritt den öffentlichen Schlüssel deiner Kontaktperson. Vergleicht den gesamten Fingerabdruck auf einem zweiten, bereits vertrauten Weg. Erst bei Übereinstimmung bestätigst du die Adresse.",
      "Im Verfassenfenster wählst du über „OpenPGP“ die gewünschte Option. Zum Verschlüsseln braucht Sioni bestätigte, verwendbare Schlüssel für die vorgesehenen Empfänger."],"Du kannst nach dem eigenen Schlüssel aufhören und den Kontakt später ergänzen. Bestehende eigene Schlüssel werden beim nächsten Start des Assistenten wieder angeboten.","OpenPGP"],
    ["pgplesen",3,"mail","Signaturen verstehen und verschlüsselte Post lesen","Die digitale Signatur bezieht sich auf den Inhalt und den verwendeten Schlüssel. Die Zuordnung zu einer Person bestätigst du über ihren Fingerabdruck.",[
      "Öffne eine signierte Mail und wähle „Signatur prüfen“. Gültig bei unbestätigtem Schlüssel heißt, dass der persönliche Vergleich noch fehlt.",
      "Wähle bei verschlüsselter Post „Entschlüsseln“. Verwende bei Bedarf das Passwort zu deinem privaten Schlüssel. Eine gespeicherte öffentliche Schlüsseldatei allein kann die Mail nicht entschlüsseln.",
      "Bei einem abweichenden Schlüssel frage die Person über einen bekannten Weg. Eine neue bestätigte Zuordnung ersetzt die frühere Zuordnung für diese Adresse in diesem Postfach."],"Fehlt dein alter privater Schlüssel, stelle ihn aus deiner geschützten Sicherung wieder her. Ein neu erzeugter Schlüssel öffnet ältere, an den alten Schlüssel verschlüsselte Post nicht.","OpenPGP"],
    ["kalender",4,"calendar","Termine, Farben und Erinnerungen","Im Kalender kannst du zwischen Tag, Woche und Monat wechseln. Die aktuelle Auswahl bestimmt den angezeigten Zeitraum.",[
      "Ein Klick auf einen Tag zeigt die Tagesagenda. Ein Doppelklick auf einen Termin öffnet ihn. Mit einem Doppelklick auf eine freie Stelle legst du einen Termin für diesen Tag an.",
      "„Weitere Optionen“ zeigt unter anderem die zweite Erinnerung und die Kalenderauswahl. „Weniger Optionen“ klappt die Felder wieder ein. Mit „Ansicht merken“ öffnet sich der nächste Termin in der gewählten Ansicht.",
      "Für unregelmäßige Treffen wählst du bei einem eigenen lokalen Einzeltermin unter „Wiederholung“ den Eintrag „An einem anderen Tag wiederholen …“. Wähle einen oder mehrere Tage. Jeder Folgetermin bleibt einzeln bearbeitbar. Doppelklicke im Monat auf den Termin. Entferne für eine feste Uhrzeit den Haken bei „Ganztägig“, ändere Beginn und Ende und speichere. Beim Wiederholen gelten die angezeigten Zeiten für die neuen Tage. Der Ausgangstermin bleibt dabei unverändert.",
      "Links unter „Meine Kalender“ legst du über „+ Kalender“ zum Beispiel Privat und Beruflich an. Im kleinen Monatskalender springst du per Klick zum Datum. Die Einstellungen für Monate und Kalenderwochen findest du unter Kalender & Adressbücher.",
      "Am Punktgriff kannst du Kalender ziehen oder mit Alt und den Pfeiltasten sortieren. Der Pfeil neben einem Termin in der Tagesagenda verschiebt ihn in einen anderen lokalen Kalender. Über das Farbfeld und „Kalender auflösen“ übernimmst du alle Termine in einen Zielkalender.",
      "Über „Kalender verbinden“ wählst du einen Teamkalender mit CalDAV oder Microsoft. Für eine Lesefreigabe per E-Mail wählst du genau den Kalender aus, den die andere Person sehen darf.",
      "Öffne Kalender. Mit „Heute“ und den Pfeilen springst du zum gewünschten Tag. „Neuer Termin“ öffnet den Editor.",
      "Wähle den Beginn. Das Ende folgt mit 30 Minuten Abstand oder deiner gewählten Dauer. Bei ganztägigen Terminen zählt der letzte eingestellte Tag mit. Die Priorität setzt eine Fahne, die Terminfarbe kennzeichnet weiterhin den Kalender oder den einzelnen Termin.",
      "Wähle im Termin eine Erinnerung. Zum eingestellten Zeitpunkt öffnet Sioni ein eigenes Fenster, auch bei minimiertem Hauptfenster. Über die Glocke erreichst du offene Erinnerungen auch nach einem Neustart. Plane bei Zeitzonenwechseln anhand der im Editor angezeigten Ortszeit."],"Erinnerungen laufen bei geöffneter App. Ob ein Ton abgespielt wird, legst du unter Allgemein → Erinnerungen und Teilnahmeantworten fest.","Allgemein"],
    ["dav",4,"contacts","Kalender und Adressbücher verbinden","E-Mails, Kalender und Kontakte können beim selben Anbieter unterschiedliche Serveradressen und Anmeldungen verwenden.",[
      "Öffne Einstellungen → Kalender & Adressbücher. Hinterlege die für CalDAV oder CardDAV vorgesehene Adresse und die Anmeldung deines Anbieters.",
      "Wähle die gewünschte Sammlung und starte den Abgleich. Prüfe im Kalender oder in Kontakte, welche Quelle du geöffnet hast.",
      "Für eine CalDAV-Aufgabenliste verwende Aufgaben → Liste verbinden. Die Auswahl oben wechselt zwischen lokalen Aufgaben und verbundenen Listen."],"Manche Sammlungen sind schreibgeschützt. Prüfe Zugriffsrechte und Quelle, wenn du einen Eintrag lesen, aber nicht ändern kannst.","Kalender & Adressbücher"],
    ["aufgaben",4,"tasks","Aufgabenlisten und Wiederholungen","Aufgaben können eine Fälligkeit, Notizen, Unterpunkte und eine Erinnerung enthalten. Mehrere Listen trennen zum Beispiel private und berufliche Aufgaben.",[
      "Öffne Aufgaben und wähle die gewünschte Liste. Mit „Neue Aufgabe“ legst du Titel, Fälligkeit und bei Bedarf eine Wiederholung fest.",
      "Markiere erledigte Unterpunkte einzeln. Beim Abschluss einer lokalen Serie kannst du den nächsten Eintrag öffnen.",
      "Über die Listenfunktionen exportierst oder importierst du Aufgaben im ICS-Format. Bei verbundenen Aufgabenserien können Änderungen eingeschränkt sein."],"Bei einem unerwarteten Eintrag prüfe die aktuell gewählte Aufgabenliste und den Zeitpunkt ihres letzten Abgleichs."],
    ["sicherung",4,"restore","Einrichtung auf einen neuen PC übertragen","Wähle, ob du nur die Einrichtung oder auch deine Mails und Anhänge auf den neuen PC mitnehmen möchtest.",[
      "Öffne Daten → Einrichtung sichern. Für lokale Mailarchive, Offlineinhalte und Anhänge nimm die Nachrichten in die Sicherung auf. Eine reine Einrichtung enthält diese Inhalte nicht.",
      "Die Sicherung übernimmt die gespeicherten Postfachanmeldungen. Nach dem Import rufen zuvor aktive Konten wieder Mails ab. Für den Umzug privater OpenPGP-Schlüssel auf einen anderen PC brauchst du ein Sicherungskennwort.",
      "Wähle auf dem neuen Gerät „Sicherung importieren“. Den bisherigen Datenstand bewahrt Sioni beim Austausch in einem eigenen Ordner auf.",
      "Wähle die Datei und klicke auf „Importieren“. Der Fortschritt läuft im eigenen Fenster. Sioni öffnet das wiederhergestellte Profil automatisch.",
      "Nach dem Import zeigt Sioni die Anzahl der übernommenen Nachrichten. Manche Mailanbieter verlangen eine neue Anmeldung. Einen lokalen Zusatzfilter gibst du am neuen Gerät erneut frei."],"Das Passwort der Sicherung und das Passwort eines privaten OpenPGP-Schlüssels sind unterschiedliche Passwörter. Bewahre beide auf."],
  ];
  const illustrations = {
    kalenderfreigabe:["Zwei Kalender verbinden",[["share_calendar","Person einladen"],["link","Einladung annehmen"],["calendar","Termine gemeinsam sehen"]]],
    ordner:["Ordner gehören zu ihrem Postfach",[["mail","Postfach A"],["folder","Projektordner A"],["marker","In Favoriten"]]],
    lesen:["Die drei Bereiche der Mailansicht",[["folder","Postfach & Ordner"],["inbox","Nachrichtenliste"],["mail","Lesebereich"]]],
    bilder:["Wann ein Bild geladen wird",[["mail","Mail öffnen"],["shield","Freigabe prüfen"],["download","Bild abrufen"]]],
    schutz:["Zwei Zeitpunkte für die Prüfung",[["inbox","Kopfzeilen beim Abruf"],["shield","Inhalt beim Laden"],["spam","Treffer im Spamordner"]]],
    schluessel:["Schlüssel für eine verschlüsselte Nachricht",[["user","Öffentlicher Schlüssel des Empfängers"],["lock","Du verschlüsselst"],["mail","Empfänger öffnet mit privatem Schlüssel"]]],
    pgplesen:["Eine Signatur zuordnen",[["mail","Signierte Nachricht"],["shield","Signatur prüfen"],["contacts","Kontakt bestätigen"]]],
    sicherung:["Einrichtung übertragen",[["data","Bisheriger PC"],["lock","Geschützte Sicherung"],["restore","Neuer PC"]]],
    versand:["Weg einer geplanten Mail",[["edit","Verfassen"],["clock","Postausgang"],["send","Versand bei laufender App"]]]
  };
  const detailedTopics = new Set(["signatur","sprache","schluessel","pgplesen","smime"]);
  function figure(data, localise = false) {
    const fig=document.createElement("figure"); fig.className="help-figure";
    const caption=document.createElement("figcaption");caption.textContent=localise ? tr(data[0]) : data[0];fig.append(caption);
    const diagram=document.createElement("ol"); diagram.className="help-diagram"; fig.append(diagram);
    for (const [glyph,label] of data[1]) {const li=document.createElement("li");li.innerHTML=icon(glyph)+"<span>"+esc(localise ? tr(label) : label)+"</span>";diagram.append(li);}
    return fig;
  }
  const fold = s=>s.toLowerCase().normalize("NFD").replace(/[\u0300-\u036f]/g,"").replace(/ß/g,"ss").replace(/œ/g,"oe").replace(/æ/g,"ae").replace(/[’‘]/g,String.fromCharCode(39)).replace(/[¿¡?!]/g," ").replace(/ph?ishing|pishing/g,"phishing");
  let selected="beginn",query="",back="mail";
  async function open(topic) {
    if (state.page!=="help") back=state.page;
    if (topic) {selected=topic;query="";}
    await navigate("help");
    if (!topic) $("#help-query")?.focus();
  }
  function render(view,header) {
    const articles = originalArticles.map(article => {
      if (I18n.code === "de") return article;
      const [id,group,glyph,,,,,setting] = article;
      if (detailedTopics.has(id)) return [id,group,glyph,tr(article[3]),tr(article[4]),article[5].map(s=>tr(s)),tr(article[6]),setting];
      const local = I18n.help[id];
      return [id,group,glyph,local?.[0] || tr(article[3]),local?.[1] || tr(article[4]),article[5].map(step=>tr(step)),tr(article[6]),setting];
    });
    header.querySelector("h1").textContent=I18n.translate("Hilfe");
    const name=modules.find(m=>m[0]===back)?.[1] || I18n.translate("Mail");
    if(typeof Support125!=="undefined")Support125.buttons(header);
    header.append(button(I18n.translate("Zurück zu ")+name,"chevron_left",()=>navigate(back)));
    const search=document.createElement("label");search.className="help-search";
    search.innerHTML=icon("search")+I18n.html('<input type="search" id="help-query" autocomplete="off" aria-label="Hilfe durchsuchen" placeholder="Hilfe durchsuchen …">');view.append(search);
    const input=search.querySelector("input"); input.value=query;
    const counts=document.createElement("small");counts.className="help-count";counts.setAttribute("role","status");view.append(counts);
    const layout=document.createElement("div"); layout.className="help-layout";view.append(layout);
    const nav=document.createElement("nav");nav.className="help-index";nav.ariaLabel=I18n.translate("Hilfethemen");
    const content=document.createElement("article");content.className="help-article";content.tabIndex=-1;layout.append(nav,content);
    const picker=document.createElement("select");picker.className="help-picker";picker.ariaLabel=I18n.translate("Hilfethema wählen");layout.prepend(picker);
    const synonyms={konto:"imap pop smtp konten account einrichtung",schutz:"pishing phishing fishing betrug fraud link linkschutz",anbieter:"bitdefender antivirus virenschutz plugin addin add-on spamassassin spamd",schluessel:"pgp openpgp gpg gnupg schluessel public key",sicherung:"backup restore export import neuer laptop umzug wiederherstellen",bilder:"bilderdownload grafik tracking newsletter externer inhalt",lesen:"vorschau doppelklick lesefenster",suchen:"suche filter suchordner"};
    view.classList.add("desk15","how15");
    const rail=Desk15.el("aside","side15"),topics=Desk15.el("div","topics15");
    topics.append(search,counts,nav,picker);
    layout.classList.add("grid15");layout.replaceChildren(rail,topics,content);
    rail.append(header);let group=-1;
    const categories=Desk15.el("div","groups15");rail.prepend(header.querySelector("h1"),categories);
    const index=articles.map(a=>fold([a[3],a[4],a[5].join(" "),a[6],sections[a[1]],synonyms[a[0]]||""].join(" ")));
    function draw() {
      const terms=fold(query).trim().split(/\s+/).filter(Boolean);
      const found=articles.filter((a,i)=>terms.every(t=>index[i].includes(t)));
      const matching=found.filter(a=>group<0||a[1]===group);
      const select=i=>{group=i;nav.scrollTop=0;draw()};
      categories.replaceChildren(Desk15.link(tr("Alle Themen"),"help",found.length,group<0,()=>select(-1)));
      sections.forEach((v,i)=>categories.append(Desk15.link(v,articles.find(a=>a[1]===i)?.[2]||"folder",found.filter(a=>a[1]===i).length,group===i,()=>select(i))));
      content.scrollTop=0;
      let active=matching.find(a=>a[0]===selected)||matching[0];
      nav.replaceChildren();picker.replaceChildren();content.replaceChildren();
      nav.hidden=picker.hidden=!matching.length;
      counts.textContent=terms.length ? I18n.translate("{shown} von {total} Themen",{shown:matching.length,total:articles.length}) : "";
      if (!active) {content.append(emptyState("search",I18n.translate("Keine passenden Hilfethemen. Suche nach einem kürzeren Begriff, etwa „Bild“ oder „Spam“.")),button(I18n.translate("Suche leeren"),"close",()=>{input.value=query="";draw();input.focus();}));return;}
      selected=active[0];
      for (let i=0;i<sections.length;i++) {
        const rows=matching.filter(a=>a[1]===i);if (!rows.length) continue;
        const h=document.createElement("h3");h.textContent=sections[i];nav.append(h);
        const opt=document.createElement("optgroup");opt.label=sections[i];picker.append(opt);
        for (const a of rows) {
          const displayTitle=a[3]+(I18n.code!=="de" && originalArticles.includes(a)?" · DE":"");
          const b=button(displayTitle,a[2],()=>{selected=a[0];draw();content.focus();});nav.append(b);
          if (a===active) b.setAttribute("aria-current","page");
          opt.append(new Option(displayTitle,a[0],false,a===active));
        }
      }
      const [id,g,glyph,title,summary,steps,tip,setting]=active;
      const german = originalArticles.find(a=>a[0]===id);
      const showOriginal = I18n.code!=="de" && originalArticles.includes(active);
      content.lang = showOriginal ? "de" : I18n.code;
      const topic=document.createElement("h2");topic.innerHTML=icon(glyph)+"<span>"+esc(title)+"</span>";content.append(topic);
      const intro=document.createElement("p");intro.textContent=summary;content.append(intro);
      if (illustrations[id]) {
        content.append(figure(illustrations[id], I18n.code!=="de" && !showOriginal));
      }
      const list=document.createElement("ol");list.className="help-steps";
      for (const step of steps) {const li=document.createElement("li");li.textContent=step;list.append(li);}if(steps.length) content.append(list);
      const note=document.createElement("aside");note.className="help-tip";note.innerHTML=icon("info")+"<span>"+esc(tip)+"</span>";if(tip) content.append(note);
      if(I18n.code!=="de" && active!==german && id!=="sprache"){
        const full=document.createElement("details"), toggle=document.createElement("summary");
        toggle.textContent=I18n.translate("Ausführliche Anleitung auf Deutsch");full.append(toggle);
        const original=document.createElement("section");original.lang="de";
        const text=document.createElement("p");text.textContent=german[4];original.append(text);
        const steps=document.createElement("ol");
        for(const value of german[5]){const li=document.createElement("li");li.textContent=value;steps.append(li);}original.append(steps);
        if(illustrations[id])original.append(figure(illustrations[id]));
        if(german[6]){const tip=document.createElement("p");tip.textContent=german[6];original.append(tip);}
        full.append(original);content.append(full);
      }
      if (setting) content.append(button(I18n.translate("Einstellungen öffnen · ")+I18n.translate(setting),"rules",()=>{state.settingsTab=setting;return navigate("settings");}));
      if (id==="sicherung") content.append(button(I18n.translate("Daten öffnen"),"data",()=>navigate("data")));
      if (id==="kalender") content.append(button(I18n.translate("Kalender öffnen"),"calendar",()=>navigate("events")));
    }
    picker.onchange=()=>{selected=picker.value;draw();};
    input.oninput=()=>{query=input.value;group=-1;nav.scrollTop=0;draw();};
    input.onkeydown=e=>{if(e.key==="Enter"){e.preventDefault();content.focus();}};
    draw();
  }
  return {open,render};
})();
