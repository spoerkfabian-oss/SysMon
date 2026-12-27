# SysMon

A fast system app for Linux (Zorin OS, Ubuntu, Debian) with three tabs:

- **Disk space**: scans a folder or the whole system and shows what fills it up, as
  a list and as a treemap (coloured rectangles, the bigger the file, the bigger the rectangle).
- **Hardware**: live load and clock of every processor core, memory, disks, temperatures with
  minimum and maximum, network, graphs of the last 1 to 10 minutes, fans, power, graphics cards of NVIDIA, AMD
  and Intel, and battery.
- **Processes**: the running programs sorted into apps and the rest, with what they use, and a way to end, pause and slow them down.
  Also what starts after logging in, the services, the users, and what each program used in the last 30 days.

SysMon needs no root rights. It never deletes your files. It changes them only if you move them to the
trash yourself, and it asks before that. It also asks before it ends a program.
The user interface is in English.

## Install
For 64-bit Zorin OS 17, Ubuntu 22.04, Debian 12 and newer:
1. Open <https://github.com/spoerkfabian-oss/SysMon/releases/latest>.
2. Download `SysMon-linux-amd64.deb` and open it with a double click.
3. Start "SysMon" from the menu (in a terminal: `sysmon-desktop`).

SysMon then asks GitHub at every start whether there is a newer version. It installs one only after
you agree, and Linux asks for your password. "Check for updates" at the top right looks again.
`SysMon-linux-x86_64.tar.gz` is for other distributions: unpack it and start `sysmon`. It does not
update itself.

## Use
- Click a drive to scan it. With a result on the screen, the drives are behind "Drives".
- Or click "Choose folder …" or "Home folder", or type a folder and click "Scan". "Cancel" stops the scan.
- Click a folder in the list or in the treemap to look inside. "Up" or Backspace goes back.
- Click the small arrow in front of a folder to open it inside the list. A clicked file is marked in
  the list and in the treemap.
- Click a colour at the bottom to show only videos, pictures and so on, or only caches, Rust `target`
  folders, `node_modules` or the trash. A second click or "All" shows everything again.
- "Large folders" lists folders that take up unusually much space. A click goes there.
- Right-click a file or folder to show it in the file manager, copy its path or move it to the trash.
  The space is free only after you empty the trash.
- The top row is also the title bar: drag it to move the window, double-click it for full size, pull at the
  edges of the window to change its size. The three buttons at its right end minimize, maximize and close.
  "Settings …" → "Title bar of the system" brings the usual frame back.
- "Handbook" explains everything in short chapters, with a search. The "?" at the right of each page of the tab
  "Hardware" opens its chapter.
- Click "Hardware" for the live values. "Overview" shows everything at a glance. Click a part on the
  left to see its graphs with the numbers beside them. Move the mouse over a graph to see what was
  measured at that moment. "All sensors"
  lists every value with minimum and maximum. Yellow means warm, red means hot.
  "Reset min/max" starts the lowest and highest values anew.
- Click the tab "Processes" for a list of the running programs with their share of the processor, memory,
  disk and graphics card. The apps from your menu come first, each with everything that was started from
  it. Click a title such as "CPU" to sort, or type into "Search". The arrow shows the single processes.
- "Settings …", "Expert" adds threads, loaded libraries and a button that saves the memory of a program.
- Click a program for its details at the right: graphs, package, open files, connections, and the buttons "Pause",
  "Lower priority" and "Saver mode". Tick "Tree" to see which program has started which.
- In the tab "Processes", "At login" switches off programs that start by themselves, "Services" starts and stops
  services after a question, and "Users" shows who is logged in.
- To end a program, click it, then "End program …", and confirm. Programs of the system and those
  your desktop needs cannot be ended here.
- "Largest files" above the list shows the 500 biggest files of the open folder, wherever they are in it.
- "Duplicates" finds files of 1 MB and more with the same content. SysMon only reads them. You decide what
  goes to the trash, one file at a time. On drives with btrfs, copies may share their space already, so
  less may become free.
- "Record" in the tab "Hardware" notes all values, at most once per second. "Stop and save …" makes a table (.csv) of
  them, for example for LibreOffice.
- A small part of SysMon also keeps one average for each minute of the last 30 days, only on your
  computer. "Save the last days …" makes a table of them. "Settings …" switches this off.
- "Mini window" shows all loads in a small window on top of the others. "Settings …", "Windows and keys" adds an
  icon beside the clock and Ctrl+Shift+Esc.
- "Settings …" can show a small display with load and temperature over other windows and games, in a corner
  of the screen. It takes no clicks and stays when SysMon is closed, until you choose "Off". After a new
  login it comes back when you open SysMon. If a game covers it, choose "borderless window" in the game.
- SysMon warns with a message of your desktop when a part is too hot, a drive has less than 10% free
  or 90% of the memory is used. This also works while its window is closed: a small part of SysMon
  starts with your desktop. "Settings …" at the top right switches each kind or everything off, and
  shows a test message. The `.tar.gz` starts this part only when you open SysMon.
- While our tool [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) is open on the same computer
  and shows "Live", SysMon tells it how long its own work takes. This helps to find slow places. It never
  sends names of files or programs, and nothing leaves the computer. "Settings …" switches it off.

## Build
Needs Rust (<https://rustup.rs>) and a C compiler (`sudo apt install build-essential`).

```bash
cargo run --release
```

## For developers
- All checks: `scripts/check.sh`
- Screenshot without a screen: `cargo run -- --screenshot a.png --tab disk /usr`
  (or `--tab hardware`, `--tab processes`; `--help` shows all options). It never overwrites a file.
- Speed and memory: `SCAN=/usr cargo test --release -p sysmon-scan -- --ignored --nocapture`
- Packages: `packaging/README.md`. Every push to `main` that changes more than documentation
  publishes a release. Write what is new for the user into `NEWS.md`; the update window shows it.
- Structure: `ARCHITECTURE.md`. Plan: `ROADMAP.md`. Decisions: `NOTES.md`.

## Licence
MIT, see `LICENSE`. The font Inter in `crates/sysmon-app/assets/fonts` has its own, the SIL Open Font
License.
