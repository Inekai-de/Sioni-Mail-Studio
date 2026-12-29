# Erste Schritte mit Sioni Mail Studio

## Installation oder Update

1. Lade das Setup und die SHA-256-Liste aus derselben Veröffentlichung herunter.
2. Öffne PowerShell im Downloadordner. Führe `Get-FileHash .\Sioni_Mail_Studio_2.3.2_Setup_Windows_x64.exe -Algorithm SHA256` aus und vergleiche die vollständige Ausgabe des Hashwerts mit dem Eintrag für das Setup. Bei Abweichung die Datei nicht ausführen.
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

Ab 2.3.2 unter **Einstellungen → Allgemein → Updates** auf **Jetzt prüfen** klicken. Auf Wunsch täglich beim ersten Programmstart prüfen. Die Auswahl der passenden Ausgabe erfolgt automatisch. Ohne Internetzugang oder bei ungültiger Signatur bleibt die Installation erhalten.
