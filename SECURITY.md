# Sicherheit und Datenschutz

Bitte veröffentliche keine Nachrichten, Zugangsdaten, Datenbanken, Sicherungen oder Wiederherstellungsschlüssel. Auch Protokolle und Screenshots können personenbezogene Daten enthalten.

Für einen Sicherheitsbericht verwende die private Meldefunktion von GitHub, sofern sie für dieses Repository aktiviert ist. Andernfalls frage in einem GitHub-Issue ohne technische Einzelheiten nach einem vertraulichen Meldeweg. Veröffentliche keine vertraulichen Details in Issues.

Sioni Mail Studio 2.3.2 ist unsigniert. Die Prüfsummen dienen dem Vergleich mit den veröffentlichten Dateien. Sie ersetzen keine digitale Signatur. Bei abweichenden Werten die Datei nicht starten.

App-Sperre, Datenbankverschlüsselung und Sicherungskennwort schützen unterschiedliche Bereiche. Bewahre Schlüssel getrennt von Sicherungen auf und beachte, dass Exporte, temporäre Dateien und ältere Kopien außerhalb der Datenbank liegen können.


## Aktualisierungen

Die App liest den signierten Katalog direkt aus diesem GitHub-Repository und lädt passende Windows-Pakete aus GitHub Releases. Das Programm prüft die Signaturkette mit dem eingebetteten öffentlichen Schlüssel, Ablaufzeiten, Versionsfolge, Länge und SHA-256. Die separate Prüfsummenliste dient dem manuellen Vergleich. Die Signaturen des Update-Katalogs sind unabhängig von der Windows-Authenticode-Signatur.

Private Schlüssel gehören ausschließlich in die geschützte Umgebung der Herausgeber. Für neue Freigaben muss der signierte Katalog erneuert werden. Die früheste Ablaufzeit im Katalog ist für die nächste Erneuerung maßgeblich.
