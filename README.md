# SysMon

A fast system app for Linux (Zorin OS, Ubuntu, Debian) with two tabs:

- **Disk space**: scans a folder or the whole system and shows what fills it up, as
  a list and as a treemap (coloured rectangles, the bigger the file, the bigger the rectangle).
- **Hardware**: live load and clock of every processor core, memory, disks, temperatures with
  minimum and maximum, network, graphs of the last minute, fans, power, graphics cards of NVIDIA, AMD and Intel, and battery.

SysMon needs no root rights. It never deletes anything. It changes files only if you move them to the
trash yourself, and it asks before that.
The user interface is in English. Packages (`.deb`) follow in phase 4, see `ROADMAP.md`.

## Use
- Click a drive to scan it. With a result on the screen, the drives are behind "Laufwerke".
- Or click "Choose folder …" or "Home folder", or type a folder and click "Scan". "Cancel" stops the scan.
- Click a folder in the list or in the treemap to look inside. "Nach oben" or Backspace goes back.
- Click the small arrow in front of a folder to open it inside the list. A clicked file is marked in
  the list and in the treemap.
- Click a colour at the bottom to show only videos, pictures and so on, or only caches, Rust `target`
  folders, `node_modules` or the trash. A second click or "Alles" shows everything again.
- "Large folders" lists folders that take up unusually much space. A click goes there.
- Right-click a file or folder to show it in the file manager, copy its path or move it to the trash.
  The space is free only after you empty the trash.
- Click "Hardware" for the live values. Click a part on the left to see its graphs; "All sensors"
  lists every value with minimum and maximum. Yellow means warm, red means hot.
  "Min/Max zurücksetzen" starts the lowest and highest values anew.

## Build
Needs Rust (<https://rustup.rs>) and a C compiler (`sudo apt install build-essential`).

```bash
cargo run --release
```

## For developers
- All checks: `scripts/check.sh`
- Screenshot without a screen: `cargo run -- --screenshot a.png --tab disk /usr`
  (or `--tab hardware`; `--help` shows all options). It never overwrites a file.
- Speed and memory: `SCAN=/usr cargo test --release -p sysmon-scan -- --ignored --nocapture`
- Structure: `ARCHITECTURE.md`. Plan: `ROADMAP.md`. Decisions: `NOTES.md`.

## Licence
MIT, see `LICENSE`.
