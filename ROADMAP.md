# Roadmap

| Phase | Content | Status |
|---|---|---|
| 0 | Project setup | done |
| 1 | Core scanner, sensor reader, basic window with both tabs | done |
| 2 | Disk space tab complete | done |
| 3 | Hardware tab complete | done |
| 4 | Packages and automatic updates | done, first release `build-1` |
| 5 | List of running programs | done |
| 6 | Warnings | done |
| 7 | Timesaver built in | done |
| 8 | More for the disk, recording, overlay | done |

A phase starts only when every box of the phase before it is ticked.

## Phase 0 – Project setup
- [x] Pinned Rust version, Cargo workspace, project docs, agents and skills
- [x] CI runs formatter, linter and tests on every push

## Phase 1 – Core scanner, sensor reader, basic window
- [x] Parallel folder scan with live progress and cancel; symbolic links and other file systems are not entered
- [x] Hard-linked files count once; unreadable folders are counted, never a crash
- [x] Treemap layout as a pure function; the areas match the sizes (tested)
- [x] Parsers for `/proc/stat`, `/proc/meminfo`, `/proc/diskstats`, hwmon, thermal, battery and `nvidia-smi`, tested with realistic sample strings
- [x] Sensor reader runs without root; missing sensors are left out
- [x] Window with both tabs: scan a folder and see treemap and list; see live hardware values
- [x] Screenshot mode, usable without a screen
- [x] Headless UI tests cover tabs, scan, cancel and zoom

## Phase 2 – Disk space tab complete
- [x] Expandable tree list next to the treemap, linked selection
- [x] Folder picker
- [x] List of drives
- [x] Right click: open in file manager, copy path, move to trash (only after a confirmation)
- [x] Filter by file type: videos, disk images, caches, Rust `target/` folders and more
- [x] Hints for unusually large folders
- [x] Speed measured on a folder with one million files

## Phase 3 – Hardware tab complete
- [x] Graphs of the last 60 seconds for load, clock, temperature, memory, disk, network
- [x] Min / current / max for every sensor, with a reset button
- [x] Clear colour warning when something gets hot, based on the sensor's own limits
- [x] NVIDIA, AMD and Intel graphics: load, memory, temperature, power, as far as the driver tells
- [x] Fans, battery and power use
- [x] Checked on the owner's real computer

## Phase 4 – Packages and automatic updates
As in `Projekt-Leitfaden.md`, section 7, Linux part only.
- [x] `.deb` and `.tar.gz` with menu entry, icon and AppStream `metainfo.xml`
- [x] Workflow "Installers": running build number (`build-<n>`), five newest releases are kept
- [x] Self-updater with SHA-256 check and a download that no other user can reach
- [x] Failed updates are reported once at the next start
- [x] Update played through once in a container with a fake `pkexec`

## Phase 5 – Running programs
- [x] List with name, processor and memory, one line per program, sortable and searchable
- [x] End a program only after a question; by force only after a second one
- [x] Programs of others, of the desktop and SysMon itself are protected
- [x] Read only while the list is on the screen; speed measured

## Phase 6 – Warnings
- [x] Messages of the desktop when something is too hot, a drive is almost full or memory runs out
- [x] Also while the window is closed; every kind and everything can be switched off
- [x] Each problem is told once, short peaks never
- [x] Played through with a real message service, an update of the program and logging out

## Phase 7 – Timesaver built in
- [x] Timesaver sees each frame, the list, the treemap and each reading of the sensors
- [x] Costs nothing while Timesaver is closed; can be switched off
- [x] Played through with the real Timesaver

## Phase 8 – More for the disk, recording, overlay
- [x] The largest files of a folder as a list
- [x] Files with the same content, with progress and a way to stop
- [x] Record values with a button and save them as a table
- [x] The last days in the background, can be switched off
- [x] A small display over other windows and games
- [x] The processes in a tab of their own

## Phase 9 – More to see
- [x] Overview of the whole computer, bigger graphs, values under the mouse, numbers at the right
- [x] Load of Intel graphics, video units, more about the memory
- [x] Own window buttons, bigger overview, more graphs for each part
- [x] Memory: the biggest programs, every module, swap traffic, waiting
- [x] The programs that use a part the most, and more facts about processor, disks and network
- [x] Processes sorted into apps with icons and the rest, with disk, graphics card and swap
- [x] Every release says what is new, also in the update window
- [ ] Checked on the owner's real computer

## Phase 10 – Handbook
Relayed on 2026-12-26 by the session that works on Musiton, as a wish of the owner for all apps.
- [x] A page "Handbook" in the window, built like a small book: chapters at the left, short text and pictures at
      the right, with search. Works without the internet.
- [x] Chapters: first steps, disk space, each page of the hardware tab, processes, warnings, recording, updates,
      and what the values mean ("What is a good temperature?", "Cached or used?")
- [x] A small "?" on each page of the hardware tab opens its chapter

The phases 11 to 16 are what the owner chose on 2026-12-27 (16 questions, see `NOTES.md`). Usual functions are always
there, the ones marked "expert" only after switching them on in the settings.

## Phase 11 – Control programs
- [x] Pause and continue; lower priority and back; choose the cores; saver mode with one click
- [x] Switch between "apps first" and a tree of who started whom
- [x] Details of a program: command, folder, running since, open files, connections, graphs of its own

## Phase 12 – Start of the computer and services
- [x] Programs that start with the desktop, each with a switch; switching off deletes nothing
- [x] Services with their state, start and stop; Linux asks for the password
- [x] Which users are logged in and what their programs use (only to look at)

## Phase 13 – More values
- [x] Disk: answer time, accesses per second
- [x] Network: own addresses, lost packets, which programs are connected
- [x] Battery: time left, charge cycles, health
- [x] Processor: share of system and programs, all caches, number of processes and threads
- [x] What each app used in the last 30 days, only on this computer, can be switched off and deleted

## Phase 14 – Finer settings
- [x] Own limits for warnings: temperature, free space, memory
- [x] How often to measure, length of the graphs, pause
- [x] Size of the text, °C or °F, which graphs a page shows, first page
- [x] Settings in groups with a list at the left, and a button that brings back the usual ones

## Phase 15 – Windows and keys
- [x] Mini window, always on top (as far as the desktop allows it), icon beside the clock
- [x] Ctrl+Tab, Ctrl+F, Delete; Ctrl+Shift+Esc opens SysMon if the owner switches it on

## Phase 16 – Expert functions
- [x] Threads, loaded libraries, what a program waits for
- [x] Memory dump, with a warning that it can be big and contain passwords
- [x] Which package a program comes from. Nothing is sent anywhere

## Phase 17 – Menu, peaks and README
- [x] Menu of the right mouse button for programs, services and programs at login; restart after a question
- [x] Peaks: which programs suddenly used more in the last minutes
- [x] Filter: all, apps, background; more contrast in the treemap; units and times at the graphs
- [x] README in the layout of the suite, in English and German, with pictures
