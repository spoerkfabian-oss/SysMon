# Notes

## Owner decisions
- 2026-12-23: SysMon is a Linux app (Zorin OS, Ubuntu, Debian) in Rust with two tabs: disk space
  (like WizTree) and hardware monitor (like HWMonitor). This replaces the earlier idea of the same
  day with Windows, overlay, terminal view and web dashboard.
- 2026-12-23: Packages are `.deb` and `.tar.gz`, with a self-updater as in the guide, section 7.
- 2026-12-23: Answers in German, code and docs in English.
- 2026-12-23: Licence MIT.
- 2026-12-23: Phase 2 comes from another session. From now on only one session works on SysMon.
- 2026-12-23, later: The session on branch `claude/fervent-babbage-0ba6gl` builds phase 4 and goes on
  with SysMon alone. This replaces the earlier choice of `claude/affectionate-gauss-si8e8j`.
- 2026-12-23: Test on the owner's Lenovo V17 G2 (Zorin OS 18): "everything works".
- 2026-12-23: The whole user interface is in English. The hardware tab is a mix of the Windows task
  manager and HWMonitor. The lines in the treemap are thinner.
- 2026-12-24: SysMon takes over the look of the owner's app Musiton: flat, square, dark.
- 2026-12-24: SysMon warns of heat, full drives and full memory, always, also in the background. It must
  be possible to switch it off. No warning about the battery.
- 2026-12-24: Timesaver is a standard tool in every app, always built in, for example for finding bugs.
- 2026-12-24: Before the next release: the largest files, duplicates, recording (with a button and always
  in the background, both can be left off) and a display over games. Then everything is released together.
- 2026-12-24: The processes get a third tab of their own.
- 2026-12-26: Ideas from Mission Center and the system monitor of GNOME: more and better graphs over the
  whole height with the numbers at the right, an overview, more about the memory, the load of Intel
  graphics, and processes sorted into apps and the rest. Every release says what is new.
- 2026-12-27, owner, 16 questions about the functions of other task managers: control programs first; simple for
  everybody, expert functions behind a switch; services may also be started and stopped (with the password that Linux
  asks for); no check for viruses, nothing is sent; other users only to look at. **Finished and tested parts of
  phases 11 to 16 may go to `main` without asking again.** Everything else still needs the owner's OK.
- 2026-12-27: The memory dump is written by SysMon itself (a plain core file without registers), so nothing has to be
  installed. Only memory in use that is in no file, zeros take no space, readable only for the user. Ubuntu and Zorin
  (`kernel.yama.ptrace_scope` = 1) refuse it without administrator rights.
- 2026-12-30: **The owner allows asking for the password for memory dumps** (hard rule 3 names it now). `pkexec` starts
  the installed `/opt/sysmon-desktop/sysmon --send-memory`, never one in the user's folders. It reads only, refuses programs of
  other users, and sends the memory through a pipe. The file is written by the normal SysMon. Tested with a fake
  `pkexec`; the real password window must still be checked on the owner's computer.
- 2026-12-27: The package of a program is shown to everybody, not only to experts. It is asked once per program.
- 2026-12-27: Windows save only the settings that were changed in them, merged into the file. So a window with an old
  copy never switches something on again that was switched off elsewhere.
- 2026-12-27: Mini window as a process of its own and as an X11 program (as the small display): only so can it stay
  on top on Wayland. The big window stays as it is, so a scan or a recording goes on. X11 window managers forget
  "on top" for a window that is not shown yet, so it is said again with the first values.
- 2026-12-27: The icon beside the clock uses the crate `ksni` (Unlicense), because `gdbus` cannot offer a service. It
  lives in the background process. Off by default, because Debian's GNOME has no place for icons.
- 2026-12-27: Ctrl+Shift+Esc is an own key of GNOME's keyboard settings, only after a click, and never if the keys
  already do something else there. It opens a new window each time: on Wayland no program can bring another one to
  the front. Other desktops than GNOME are told that this is not possible.
- 2026-12-27: Finer settings. Limits are a few fixed choices and not free numbers: easier to click, and nothing
  senseless can be entered. An own heat limit replaces the maker's for processor and graphics card everywhere,
  except for the two hottest places inside AMD cards. "Usual settings" never switches the keeping of
  values on again. Saved tables keep °C, so that old and new ones fit together.
- 2026-12-27: What programs used in the last days. The background process keeps only names and sums, one small file
  per day, written every minute. It does not know the apps, because their icons need memory; the window adds
  them. A program that ends between two looks (10 seconds) is not counted for that time.
- 2026-12-27: More values. The addresses come from the C library through the crate `nix`, because `/proc/net` is
  empty for IPv4 addresses per device. Which programs are connected is read every 4 seconds, only while a network
  page is open. Only IPv4 addresses are shown: a device has several long ones of IPv6 that change.
- 2026-12-27: Start and services. Switching off writes `Hidden=true`, which all desktops and systemd know. A program
  of the system is covered by a small file in `~/.config/autostart`; SysMon only takes away a file that is exactly the
  one it wrote. Services are read with one `systemctl show`, every 10 seconds while they are on the screen.
  Tested with a real systemd in a namespace of its own (`a_real_service`); the password window of the desktop is not.
- 2026-12-27: Control of programs. A normal user may lower a priority but not raise it again, so "Usual priority …"
  uses `pkexec renice`. The saver mode therefore only limits the cores (the last quarter), because that can be undone
  without a password. System programs and those of the desktop stay protected, as with ending.
- 2026-12-26: Handbook as a tab of its own, in English like the rest of the window. Its text is one file in the
  program, so it always fits the version and needs no internet.
- 2026-12-26: The pages of processor, memory, disks and graphics cards read the running programs, but only
  while they are open. With several graphics cards the list is left out, because it is not known per card.
- 2026-12-26: More about the memory. The
  modules come from the notes of the device manager, because the firmware's table is only for administrators.
- 2026-12-26: The window has its own buttons like Musiton, the same for all apps of the owner. The title bar
  of the system stays as a setting.
- 2026-12-26: Graphs are straight lines from corner to corner, one corner for the average of 3 seconds, not
  round and (after a try) not as stairs. Big graphs in the overview, even if
  they do not all fit into the window, and more graphs for each part.
- 2026-12-26: The session on `claude/affectionate-gauss-si8e8j` works on SysMon until Monday 2026-12-28,
  because the other one has reached its limit. Then `claude/fervent-babbage-0ba6gl` goes on.
- 2026-12-31: `claude/fervent-babbage-0ba6gl` goes on alone from `build-16`. New work goes to `main` only after the
  owner's OK.
- 2027-01-01: Timesaver does **not** always run along in SysMon, and there is no crash memory (the other apps have both).
  It stays as it is: SysMon is measured only while Timesaver is open and shows "Live".
- 2027-01-01: A right click in the tab Processes opens a menu. It only marks the line and does not open the details.
  What is not possible is grey, with the reason. Restarting always asks. The search uses Google. Menus also for
  services, programs at login and the lists of programs in the tab Hardware.
- 2027-01-01: Wishes passed on by the Creative Hub session, all for one release together with the menu: the README layout of
  the suite with a German version, peaks, more contrast in the treemap, units at the graphs, a filter for programs.
- 2027-01-01: Passed on by the Creative Hub session and confirmed here: the column that sorts stands out, more space before
  "Handbook", a description and topics for the GitHub page (only the owner can enter them).

## Decisions by Claude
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
- 2026-12-23: The power of the processor is not shown, because Linux gives it only to administrators.
  The window says so.
- 2026-12-26: The load of Intel graphics is added up from the user's own programs (`fdinfo`, Linux 5.19 and
  newer), like Mission Center does. Programs of the system are missing in it; the window says so.
- 2026-12-23: NVIDIA cards that may sleep are asked only every 10 seconds, too. A sleeping card stays
  in the window with the note that it sleeps.
- 2026-12-23: Names of AMD and Intel cards come from `/usr/share/misc/pci.ids` (package `pci.ids`,
  which the `.deb` should recommend). Without the list only the maker is shown.
- 2026-12-23: The package is called `sysmon-desktop` (`/opt/sysmon-desktop`, `/usr/bin/sysmon-desktop`),
  because Microsoft already has a `sysmon` for Linux. File names, `build.txt` and tags follow the
  owner's other apps, so that Creative Hub can install SysMon.
- 2026-12-23: Safer than the guide, section 7: the download has no name on the disk, so there is no
  work folder to protect or tidy up. A small program of the package checks the file again as
  administrator, on its own copy, and refuses other packages and older versions. A release without
  a checksum is never installed.
- 2026-12-23: Instead of a marker file, SysMon is started again with the result of the installation.
- 2026-12-23: `ureq` with its own encryption and certificates, so that `curl` is not needed.
- 2026-12-23: The workflow "Test build" is gone, because every release now has a package.
- 2026-12-24: The process list is a part of the hardware tab. The processor share is of all cores
  together, as in the Windows task manager. Memory is what a process does not share with others.
- 2026-12-24: Processes with the same program file and kind of owner are one line. Programs that run
  others (`python`, `bash`, `java` …) go by the name the process gives itself or by their script.
  If neither is known, every process has its own line, because they may not belong together.
- 2026-12-24: Ending first asks the program (SIGTERM). Only if it is still there after 4 seconds,
  the window offers force (SIGKILL). No password and so no programs of the system.
- 2026-12-24: `ui/look.rs` holds a copy of Musiton's values instead of depending on that repository.
  Only the dark version. The colours of file types, hardware parts and "hot" stay, because they mean
  something. The font Inter makes the program 1.2 MB bigger; its licence is in both packages.
- 2026-12-24: Warnings come from a process of its own without a window. The package starts it after the
  login for every user (`/etc/xdg/autostart`), so SysMon writes nothing into the user's autostart folder.
  It ends when it cannot reach the desktop any more, because Linux does not end it by itself.
- 2026-12-24: A problem must last 30 seconds. The same one is told again only after 10 good minutes, or
  after the next login. Network and read-only drives are left out.
- 2026-12-24: Settings are a small JSON file. What is missing in it counts as switched on.
- 2026-12-24: Timesaver's client wakes up 100 times per second even without a viewer (0.3 % of a processor
  core). So SysMon starts it only while something listens at port 47800, seen in `/proc/net/tcp`.
- 2026-12-24: The client is pinned to a commit. To update it, change `rev` in `Cargo.toml`. The background
  process that warns is not measured, because it must stay as small as possible.
- 2026-12-24: "Warnings …" is now "Settings …", because there is more than one kind of setting.
- 2026-12-24: Duplicates are compared with SHA-256 over the whole file. Hard links and the trash are left
  out, because moving them away frees nothing. A group with one file left disappears from the list, so
  the last copy is never offered. Before one goes to the trash from this list, SysMon looks whether it
  and another copy are still unchanged.
- 2026-12-24: Kept values: `~/.local/share/sysmon-desktop/history`, one file of JSON lines per day (UTC),
  one line per minute. A line `columns` says what the numbers mean, because parts can come and go. Files
  older than 30 days are deleted; these are SysMon's own files. Tables use the comma and `;` in countries
  that write 12,5, else LibreOffice would read numbers as dates. Closing the window asks if a
  recording is not saved yet, and an update waits for it.
- 2026-12-24: The small display is a process of its own (`--overlay`) and always an X11 window that the
  window manager leaves alone. Wayland lets no program put itself on top, but shows X11 windows through
  Xwayland. Tried with mutter 46 on X11, also over a window in full screen; not yet on a Wayland desktop
  or with a real game.
- 2026-12-24: Timesaver's client is pinned to its build-13, which can show several programs at once. SysMon
  gives it its name and build number, nothing else.
- 2027-01-01: Every long step has a fixed name for Timesaver (the owner wants this in all apps): `start_job` and the
  scans need one. Never names of files or programs. Each job has a thread of its own, so the lines in Timesaver are
  used again (`Tracer::measure`), else a long session would have hundreds of them. The background process is still
  not measured. The time of "Choose a place …" contains the waiting for the user.
- 2026-12-26: Looking for open graphics devices needs a look at all files of a program. So each known
  program has its turn every 5 seconds, new ones at once. The background process never does it.
- 2026-12-26: Type and speed of the memory come from `/run/udev/data/+dmi:id`, because the table of the
  firmware itself is only for administrators.
- 2026-12-26: A process belongs to an app if the desktop started it for that app (name of its cgroup), or
  else if it has the name of the app's program. Ending an app ends everything in its line.
- 2026-12-26: Icons are drawn with `resvg`, without fonts and photos, so that it stays small.
- 2026-12-26: News are lines in `NEWS.md`. The workflow puts those that are new since the last release into
  its notes, and the update window reads them from there.
- 2027-01-01: A menu belongs to its program and not to its line, because the list sorts itself anew every second
  (`ui/menu.rs`). Else a click could hit another program.
- 2027-01-02, decision of the owner: pure fixes go to `main` without asking once every check is green. New functions still
  need their OK.
- 2027-01-02, attack on SysMon itself (only in the container). Broke: deeply nested SVG icons used up the stack, a forged
  number in the use per program stopped the window, a pipe as settings or autostart file blocked forever, and
  `install-update` accepted a crafted argument without checking the package (no gain for an attacker, who already needs the
  password). All fixed with tests. Held: odd names, links and hard links with the real `gio trash`, folders 6000 deep, damaged
  `/proc` texts, and the two parts that run with more rights.
- 2027-01-02: started as administrator, SysMon only shows (`State::only_show`). All processes of the system would count as
  the user's own, and the rights of the system would no longer keep its files out of the trash. It still starts, because
  scanning everything that way is useful. Settings then count for the window only: files written as administrator would
  be closed to the user afterwards.
- 2027-01-01, after the audit: what cannot be written stays in memory (at most a day of minutes and 30 days of use
  per program) and is tried again every minute; settings every 30 seconds while a window is open. The hint about the
  kept values is a message of the desktop, so it comes only if warnings are switched on.
- 2027-01-01, after the audit: at most 600 samples wait for a window that does not take them; then the oldest are
  dropped, and a recording would have a gap there. An NVIDIA card whose driver hangs is shown with "No answer"; this fix is part of the commit about priorities.
- 2027-01-01, after the audit: the GitHub Actions are pinned to full commit ids. The release already depends on the
  tests: its packages come from a job that runs `scripts/check.sh` first.
- 2027-01-01, after the audit: running services that cannot be started by hand get the button "Stop …" (the owner's
  choice). The question warns that they cannot be started again by hand. Protected services stay protected.
- 2027-01-01, after the audit: raising a priority starts SysMon itself with `pkexec` instead of `renice`. It checks
  again after the password that these are the same processes of the same user. As with saving the memory, only the
  installed package can do that, because files in the user's own folders could have been changed by other programs.
- 2027-01-01, after the audit: a duplicate is compared byte by byte with another copy right before the trash.
- 2027-01-01: While an app is being opened again, no second restart can begin. Two could open it twice.
- 2027-01-01: Peaks are only looked for when new values arrive. With 500 processes it takes 8 ms, which was too much for
  each picture of the window. Measured with `speed_of_the_pages`: every page now takes about 1 ms or less.
- 2027-01-01: Peaks need the processes all the time, so the big window reads them every 10 seconds while no list is on the
  screen. There is no peak for the network: Linux tells normal users no traffic per program.
- 2027-01-01: The package of a program is looked for only after its details have arrived, because the menu waits for them.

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
- 2026-12-23, phase 4: packages, release workflow, updater. Played through with the real window, a
  stand-in for GitHub and a fake password window: found, downloaded, installed, started again.
- 2026-12-24, phase 5: list of running programs. Reading 419 processes takes 6 ms per second. Played
  through in the real window with two test programs, one of which ignored the polite request.
- 2026-12-24, phase 6: warnings. The background process takes 2 MB of its own memory and about 0.02 %
  of one processor core on the build machine, which has no sensors.
- 2026-12-24, phase 8: largest files, duplicates, recording, values of the last days, small display, tab
  for the processes. Recording, background and display were played through in real windows.
- 2026-12-26, phase 9: overview, bigger graphs, load of Intel graphics, apps, news. Reading 419 processes
  with the new values takes 11 ms per second, still only while the list is open.
- 2026-12-27, phases 10 to 13: handbook, control of programs, start and services, more values, last days.
- 2026-12-27, phase 14: finer settings, choice of graphs, holding the values.
- 2026-12-27, phase 16: expert functions. `gdb` could read a dump of a real program.
- 2026-12-27, phase 15: mini window, icon beside the clock, keys. Checked with openbox, the Xfce panel and the real
  `gsettings`; not yet on a real Zorin desktop.

- 2027-01-01, phase 17, menu, peaks, README: see `NEWS.md`. Restarting was played through in a real window with a test program.
  Not tested: the group of its own (no systemd session on the build machine) and the browser.
- **Attack round (2027-01-02)**: a test that clicks, types and resizes at random with impossible values
  (`a_monkey_breaks_nothing`, run by hand with `SEED` and `MONKEY`), hostile folders, a full disk, several windows with
  damaged settings, and a false Timesaver. As `root` SysMon keeps no settings and never connects to Timesaver, so such
  tests must run as a normal user. Found and fixed: files with big holes kept the search for duplicates busy for hours,
  a pipe in place of today's values stopped the background part, a narrow window crashed in the handbook, sums could
  overflow, the disk speed after a gap was too high, and counting a deep process tree was slow. A hole counts as zeros,
  and what a file wastes is counted by its size on the disk, for the order of the groups as well.

## Known issues
- The load of Intel graphics, the apps with their icons, and the type of the memory are tested only with
  made-up files and with a few apps on the build machine, not on Zorin OS yet.
- The own window frame is tested on X11 with a small window manager, not on Zorin OS or Wayland yet.
- Icons that only wrap a photo in an SVG file, and old `.xpm` icons, are shown as a grey square.
- The window for saving a table comes from the system, like the folder window. It is not tested on a real
  desktop yet, only the saving itself.
- How warnings look on Zorin OS, and whether the background process lets a second graphics card fall
  asleep, must still be checked on the owner's computer.
- The list of names that the desktop needs (`processes::protection`) is written from general knowledge
  of the desktops. It is not checked on Zorin OS yet.
- A drawing (`.svg`) of an app with absurd numbers, such as a radius of 1e38, can keep the library busy for
  very long. Then no apps are found. Seen only with pictures that were damaged on purpose.
- The update window knows only the news of the five newest releases, because older ones are deleted.
- If `/home` is a second view (bind mount) of a folder on a scanned drive, the home folder is not
  recognised there. The system's own rights should still prevent moving it to the trash.
- Moving a folder out of a scan with 100,000 files that have a second name elsewhere takes 20 ms.
- Trash and file manager are not tested on a real desktop yet, only `gio trash` itself.
- After moving something to the trash, a trash folder inside the scan does not grow in the window.
- The folder window comes from the system (desktop portal, else `zenity`). The build machine has
  neither, so it is not tested with a real desktop yet. Without both, the button does nothing;
  the `.deb` depends on one of them.
- The build machine has no temperature sensors, fans, battery or graphics card. These parts are
  tested only with made-up files in the documented format, not on real hardware yet.
- btrfs snapshots may count shared data several times.
- Whether a laptop's second card really falls asleep while SysMon runs must be checked on a real laptop.
- With two NVIDIA cards, `nvidia-smi` also asks a sleeping one while the other is awake.
- The checksum of an update comes from the same GitHub account as the file. It finds damage, but does
  not help if somebody takes over the account. Signed packages would.
- The password window (`pkexec`) and the menu entry must still be checked on the owner's computer.
- From the audit of 2027-01-01, rare and only listed: a process that ends while its details are read could mix with a new one
  of the same number; a scan of very many files has no limit for its memory; facts about the processor are read again
  only if the number of cores changes; between the last check and `gio trash` a path could still be exchanged (then another
  file goes to the trash, where it can be restored).
  The load of a thread could be wrong once if its number is used again at once; the 10 seconds over midnight count for
  the new day; right after a restart the details of a program can be old until the next sample.
  The search for apps has no limit for the number of files. Values for the graphs that cannot be written for longer than a day are lost; the
  message says so, but it comes only if warnings are switched on.
  Not true: an old search for duplicates cannot replace a newer one, because each has a channel of its own.
  Hanging network drives: later. Not true for the user: the size in `Progress` stays the same after a removal, but it is
  only shown while a scan runs.
- A folder whose path is longer than 4096 letters cannot be opened. It is counted as not readable.
- If cores are switched on or off, the load of the processes is wrong for one sample.
- An SVG icon whose masks or patterns use each other many times can keep one core busy until SysMon closes. The window
  goes on, but the apps have no icons and names then. Needs a hostile app that is already installed.
