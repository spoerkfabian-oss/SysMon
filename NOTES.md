# Notes

## Owner decisions
- 2026-12-23: SysMon is a Linux app (Zorin OS, Ubuntu, Debian) in Rust with two tabs: disk space
  (like WizTree) and hardware monitor (like HWMonitor). This replaces the earlier idea of the same
  day with Windows, overlay, terminal view and web dashboard.
- 2026-12-23: Packages are `.deb` and `.tar.gz`, with a self-updater as in the guide, section 7.
- 2026-12-23: Answers in German, code and docs in English.
- 2026-12-23: Licence MIT.
- 2026-12-23: Phase 2 comes from another session. From now on only one session works on SysMon.
- 2026-12-23: The session on branch `claude/affectionate-gauss-si8e8j` goes on with SysMon alone.
- 2026-12-23: Test on the owner's Lenovo V17 G2 (Zorin OS 18): "everything works".
- 2026-12-23: The whole user interface is in English. The hardware tab is a mix of the Windows task
  manager and HWMonitor. The lines in the treemap are thinner.

## Decisions by Claude
- 2026-12-23: Test versions come from the workflow "Test build", which only the owner starts. Claude's
  cloud sessions may not create releases.
- 2026-12-23: User interface with `egui`/`eframe` (OpenGL): one small program file, no browser engine.
- 2026-12-23: `Projekt-Leitfaden.md`, agents and skills are copies from the owner's Timesaver project.
- 2026-12-23: Folder sizes use the space really taken on disk (blocks × 512), like `du`.
- 2026-12-23: Sizes are shown in steps of 1024 (1 GB = 1024 MB), like WizTree.
- 2026-12-23: The scanner stays on one file system, so `/proc`, network and USB drives are not
  counted when `/` is scanned. Each drive can be scanned on its own.
- 2026-12-23: NVIDIA laptop cards that sleep are not asked for values, because that wakes them up.
- 2026-12-23: The repository uses Git's SHA-256 format. `actions/checkout@v4` fails with it, so the
  workflow clones with plain `git`.

- 2026-12-23: Two sessions built phase 1 at the same time. The owner chose the version on `main`.
- 2026-12-23: The second graphics card of a laptop is not read while it sleeps, and only every
  10 seconds while it is awake, so that it can fall asleep. Its sensors are left out meanwhile.
- 2026-12-23: Left out as not measured: 127 °C (nothing connected) and the zone `INT3400 Thermal`,
  for which Intel's driver always says 20 °C.

- 2026-12-23: In the list, the arrow opens a folder and its name zooms into it. A click on a file in
  the treemap opens the folder around it and marks the file.

- 2026-12-23: The trash is done by `gio trash`, as in the file manager. The Rust package `trash` is no
  longer maintained and deletes the original after copying between drives, which breaks our rule 1.
- 2026-12-23: Never moved to the trash: the system, the home folder and folders around it, places
  with another drive in them, the trash itself, the scanned folder itself, and everything that
  changed after the question. Everything is checked again right before the move.
- 2026-12-23: The `.deb` in phase 4 must depend on `gio` and `gdbus` (package `libglib2.0-bin`).

- 2026-12-23: One filter at a time. A `target` folder counts as Rust's only with `.rustc_info.json` in
  it or `Cargo.toml` next to it. The filter runs in the window's thread, because it takes only
  about 20 ms for a million files.
- 2026-12-23: "Large folders" shows caches, `target`, `node_modules` and trash from 1 GB, and folders
  whose own files reach 1 GB and 5 % of the scan. It never says that something can be deleted.
- 2026-12-23: Only network devices with real hardware count. The data of VPNs, bridges and
  containers also goes through them and would count twice.
- 2026-12-23: Disk and network graphs show all devices together; the table shows each one.
- 2026-12-23: The load of Intel graphics and the power of the processor are not shown, because Linux
  gives them only to administrators. The window says so.
- 2026-12-23: NVIDIA cards that may sleep are asked only every 10 seconds, too. A sleeping card stays
  in the window with the note "Schläft gerade".
- 2026-12-23: Names of AMD and Intel cards come from `/usr/share/misc/pci.ids` (package `pci.ids`,
  which the `.deb` should recommend). Without the list only the maker is shown.

## Open questions for the owner
- None.

## Phase log
- 2026-12-23, phase 0: workspace, docs, agents, CI.
- 2026-12-23, phase 1: scanner, treemap, sensor reader, window with both tabs, screenshot mode.
  Measured: `/usr` with 96,000 entries in 0.05 s on 4 cores (files already in the memory cache); the
  sum equals `du`.

- 2026-12-23, phase 2: list with arrows, folder picker, drives, right-click menu with trash, filter,
  large folders. Measured with 1.1 million files on 4 cores, already in the memory cache: scan 0.9 s,
  filter 20 ms, treemap 8 ms, removing a folder 14 ms, 108 MB of memory. Before the filter was
  added, one million files took 0.6 s, and 2.6 s after emptying the memory cache.
- 2026-12-23, phase 3: network, graphs of the last minute, AMD and Intel cards, heat warning by the
  maker's limits, use of the battery. Drawing the full tab takes 0.5 ms in a debug build. Later:
  parts on the left like in the task manager, tables of sensors like in HWMonitor.

## Known issues
- If `/home` is a second view (bind mount) of a folder on a scanned drive, the home folder is not
  recognised there. The system's own rights should still prevent moving it to the trash.
- Moving a folder out of a scan with 100,000 files that have a second name elsewhere takes 20 ms.
- Trash and file manager are not tested on a real desktop yet, only `gio trash` itself.
- After moving something to the trash, a trash folder inside the scan does not grow in the window.
- The window needs `libxkbcommon-x11.so` (package `libxkbcommon-x11-0`) and does not start under
  X11 without it. The `.deb` in phase 4 must depend on it.
- The folder window comes from the system (desktop portal, else `zenity`). The build machine has
  neither, so it is not tested with a real desktop yet. Without both, the button does nothing.
  The `.deb` in phase 4 must depend on one of them.
- The build machine has no temperature sensors, fans, battery or graphics card. These parts are
  tested only with made-up files in the documented format, not on real hardware yet.
- btrfs snapshots may count shared data several times.
- Whether a laptop's second card really falls asleep while SysMon runs must be checked on a real laptop.
- With two NVIDIA cards, `nvidia-smi` also asks a sleeping one while the other is awake.
