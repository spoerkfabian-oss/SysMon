# SysMon

[English](README.md) · Deutsch

SysMon zeigt in einem schnellen Fenster, was deine Festplatte füllt und wie es deinem Computer gerade geht.
Es ist für alle mit Zorin OS, Ubuntu, Debian oder einem anderen 64-Bit-Linux.

![Der Tab Disk space mit einer Liste der Ordner und bunten Rechtecken](docs/images/disk.png)

## Download
- Mit dem [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub): Er installiert SysMon und hält es aktuell.
- Zorin OS 17, Ubuntu 22.04, Debian 12 und neuer: Lade `SysMon-linux-amd64.deb` von der
  [neuesten Version](https://github.com/spoerkfabian-oss/SysMon/releases/latest) herunter und öffne die Datei mit einem Doppelklick. Starte danach
  „SysMon“ aus dem Menü (im Terminal: `sysmon-desktop`).
- Andere Distributionen: Entpacke `SysMon-linux-x86_64.tar.gz` von derselben Seite und starte `sysmon`. Diese Fassung
  aktualisiert sich nicht selbst.

Das `.deb` fragt bei jedem Start bei GitHub nach, ob es eine neuere Version gibt. Installiert wird sie erst, wenn du
zustimmst, und Linux fragt nach deinem Passwort.

## Highlights
- **Sieh, was den Platz belegt.** Jedes Rechteck ist eine Datei: je größer die Datei, desto größer das Rechteck. Zeige mit
  der Maus darauf und du siehst Pfad, Größe und Anteil. Listen zeigen die größten und die doppelten Dateien.

  ![Dateien mit gleichem Inhalt in einer Liste](docs/images/duplicates.png)
- **Alle Werte deines Computers.** Jeder Prozessorkern, Arbeitsspeicher, Laufwerke, Netzwerk, Grafikkarte, Temperaturen,
  Lüfter und Akku, mit Graphen der letzten 1 bis 10 Minuten.

  ![Die Übersicht mit Graphen von Prozessor und Arbeitsspeicher](docs/images/hardware.png)
  ![Die Seite des Arbeitsspeichers mit den größten Verbrauchern](docs/images/memory.png)
- **Kenne deine Programme.** Was jede App verbraucht, mit allem, was dazugehört. Ein Rechtsklick pausiert, bremst,
  startet neu oder beendet sie.

  ![Laufende Programme, daneben die Details von einem](docs/images/processes.png)
  ![Das Rechtsklick-Menü eines Programms](docs/images/menu.png)
- **Finde den Übeltäter.** „Peaks“ nennt die Programme, die in den letzten 5 Minuten plötzlich viel mehr verbraucht haben.

  ![Programme mit einem plötzlichen Anstieg](docs/images/peaks.png)
- **Vorsichtig mit deinen Daten.** SysMon braucht keine Root-Rechte und löscht nie Dateien: Du kannst sie nur nach einer
  Rückfrage in den Papierkorb verschieben. Auch bevor es ein Programm beendet, fragt es nach.

Die Oberfläche ist auf Englisch. Die Bilder zeigen ausgedachte Beispieldaten.

## Benutzen
1. **Disk space:** Klicke auf ein Laufwerk, warte kurz und klicke dann immer wieder auf den größten Ordner.
2. **Hardware:** Klicke links auf ein Bauteil, um seine Graphen zu sehen. Fahre mit der Maus über einen Graphen, um die
   Werte dieses Moments zu sehen.
3. **Processes:** Klicke auf ein Programm für Details, oder mache einen Rechtsklick für alles, was du damit tun kannst.

Den Rest erklärt „Handbook“ im Fenster in kurzen Kapiteln. Alles in einer Liste (auf Englisch):
[docs/GUIDE.md](docs/GUIDE.md).

## Aus dem Quellcode bauen
Du brauchst Rust (<https://rustup.rs>) und einen C-Compiler (`sudo apt install build-essential`).

```bash
cargo run --release
```

### Für Entwickler
- Alle Prüfungen: `scripts/check.sh`
- Bildschirmfoto ohne Bildschirm: `cargo run -- --screenshot a.png --tab disk /usr`
  (oder `--tab hardware`, `--tab processes`; `--help` zeigt alle Optionen). Es überschreibt nie eine Datei.
- Bilder dieser Seite: `scripts/readme-pictures.sh`
- Geschwindigkeit und Speicher: `SCAN=/usr cargo test --release -p sysmon-scan -- --ignored --nocapture`
- Pakete: [packaging/README.md](packaging/README.md). Jeder Push nach `main`, der mehr als Dokumentation ändert,
  veröffentlicht eine Version. Was für Nutzer neu ist, kommt in `NEWS.md`; das Update-Fenster zeigt es.
- Aufbau: [ARCHITECTURE.md](ARCHITECTURE.md). Plan: [ROADMAP.md](ROADMAP.md). Entscheidungen: [NOTES.md](NOTES.md).

## Timesaver
Solange [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) auf demselben Computer offen ist und „Live“ zeigt, sagt SysMon ihm, wie lange seine
eigene Arbeit dauert. Das hilft, langsame Stellen zu finden. Namen von Dateien oder Programmen sendet es nie, und nichts
verlässt den Computer. „Settings …“ schaltet es aus.

## Die Programme

| Programm | Was es ist | Systeme |
|---|---|---|
| [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub) | Installiert, aktualisiert und startet die Programme | Windows, Linux |
| [Ungine](https://github.com/spoerkfabian-oss/Ungine) | Spiele-Engine mit Editor | Windows, Linux |
| [Musiton](https://github.com/spoerkfabian-oss/Musiton) | Musikstudio (DAW) | Windows, Linux |
| [Soundify](https://github.com/spoerkfabian-oss/Soundify) | Wavetable-Synthesizer, als Programm und Plugin | Windows, Linux |
| [Ambiton](https://github.com/spoerkfabian-oss/Ambiton) | Synthesizer für Geräusche und Soundeffekte | Windows, Linux |
| [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) | Profiler für Code und Bilder pro Sekunde | Windows, Linux |
| [Knowlify](https://github.com/spoerkfabian-oss/Knowlify) | Notizen und Zeichenfläche | Windows, Linux |
| [SysMon](https://github.com/spoerkfabian-oss/SysMon) | Systemmonitor | Linux |
| [Vaultiton](https://github.com/spoerkfabian-oss/Vaultiton) | Archiv für Presets und Dateien | Windows, Linux |

## Lizenz
MIT, siehe [LICENSE](LICENSE). Die Schrift Inter in `crates/sysmon-app/assets/fonts` hat ihre eigene, die SIL Open Font
License.
