# Architecture

```
sysmon-scan     sysmon-sensors      (no UI, do not know each other)
        \          /
         sysmon-app                 (window, connects everything)
```

## sysmon-scan
| Module | Job |
|---|---|
| `scan` | Reads folders in parallel. `start(path)` returns a `ScanHandle` with progress, cancel and result |
| `tree` | `Tree`: all files in one flat list. Parents come before children, children lie next to each other |
| `mounts` | Parses `/proc/self/mountinfo` to stay on one file system |
| `drives` | The drives that a user knows, and how full they are |
| `treemap` | `layout`: sizes to rectangles. `cells`: the nested picture of a folder |
| `category` | File type from the extension; special folders like caches |
| `filter` | `Selection`: the sizes when only some files count. `Shown`: a tree through a filter |
| `duplicates` | Finds files with the same content in the background; only reads |
| `hints` | Folders that take up unusually much space |

## sysmon-sensors
| Module | Job |
|---|---|
| `parse` | Pure functions: text of system files to numbers |
| `reader` | `Reader::sample(now)`: finds and reads everything below `Roots` (`/proc`, `/sys`) |
| `gpu` | AMD and Intel cards below `/sys/class/drm` |
| `clients` | What the user's programs use of the graphics cards, from `/proc/<pid>/fdinfo`. Only a window needs it |
| `power` | Decides once per sample and device whether it may be asked, so that laptop cards can sleep |
| `details` | Command, folder, open files and connections of a few processes, and the addresses of this computer, only while somebody looks at them |
| `insight` | Threads and loaded libraries of a few processes, only for experts |
| `process` | Running programs, read only while somebody looks at them. `ProcessId` is number and start time |
| `nvidia` | `NvidiaWatcher`: runs `nvidia-smi` on its own thread with a timeout |
| `snapshot` | The data types |

## sysmon-app
| Module | Job |
|---|---|
| `state` | `State` and `Action`; `State::apply` is the only place that changes the state |
| `app` | Runs effects (start and cancel scans), takes news from the threads |
| `ui` | Draws the state and returns actions. All fonts, sizes and general colours are in `ui::look`. The pages of the hardware tab are in `ui::pages`, the frame and buttons of the window in `ui::window_bar` |
| `picker` | The system's window for choosing a folder, on its own thread |
| `drives` | Thread that watches the drives; every drive is asked on its own thread, because a dead network drive may never answer |
| `trash` | Checks and moves files to the trash with `gio trash`. The only place that changes files of the user |
| `apps` | The apps in the menu of the desktop with names and icons, and which process belongs to which. Read in the background each time the tab is opened |
| `processes` | Groups and sorts processes, says which are protected, and ends them. The only place that ends programs |
| `control` | Pauses programs, changes their priority and their cores. Asks for the password with `pkexec` only to raise a priority |
| `system` | What the tab "Processes" shows beside the programs, and what is being changed there |
| `autostart` | Programs that start after logging in. Switches them with files in `~/.config/autostart`, never touches the originals |
| `services` | Reads and orders services with `systemctl`, which asks for the password through the desktop |
| `users` | Who is logged in (`loginctl`), and sums per user |
| `background` | The process without a window that warns and keeps values (`--background`). One per user, ends after logging out |
| `warnings` | Pure decisions about what is wrong and when to tell it; sends messages with `gdbus` |
| `settings` | What is switched on, in `~/.config/sysmon-desktop/settings.json` |
| `trace` | Lets Timesaver measure the window, the sensor thread and every long step in the background, only while it is open. Steps have fixed names |
| `handbook` | The chapters of the handbook. The text is in `handbook.md` and becomes blocks once; `ui::handbook` draws them |
| `heat` | Names the parts that are too hot |
| `files` | Shows files in the file manager |
| `launch` | Opens apps again and the browser, each in a systemd group of its own, so that they do not count as a part of SysMon |
| `peaks` | Finds the programs whose use rose the most in the last 5 minutes |
| `graphs` | Which graphs of the hardware pages the user has hidden |
| `history` | The last minutes for the graphs, as long as the settings say. A missing value breaks the line |
| `package` | Which package a program comes from (`dpkg-query`, Flatpak, Snap) |
| `dump` | Saves the memory of a process as a core file; only reads the process. Asks for the password with `pkexec` if Linux wants that |
| `mini` | The mini window (`--mini`), a process of its own; draws with the same `App` as the big window |
| `tray` | The icon beside the clock, in the background process (crate `ksni`, the only user of D-Bus as a service) |
| `shortcut` | Ctrl+Shift+Esc in the keyboard settings of GNOME, with `gsettings` |
| `overlay` | The small display over other windows (`--overlay`), a process of its own |
| `table` | Measured values as a table with changing columns, saved as CSV |
| `archive` | The values of the last 30 days, written by the background process |
| `usage` | What each program used on each of the last 30 days, written by the background process. The window finds the apps for the names |
| `monitor` | Thread that reads the sensors, as often as the settings say |
| `headless`, `raster` | The program without a screen, for tests and screenshots |
| `update` | Looks for a newer release on GitHub, downloads and checks it, and hands it to the scripts in `packaging/` |
| `cli`, `window`, `format` | Command line, real window, numbers as text |

## Data flow
Click or news from a thread → `Action` → `State::apply` → maybe an `Effect` (start or cancel a scan)
→ next frame draws the new state.

## Rules
1. `sysmon-scan` and `sysmon-sensors` never depend on `sysmon-app` or `egui`.
2. The UI never changes data; it returns `Action`s. Only `ui::Cache` (finished pictures) lives there.
3. Every scan has a `Generation`. Results of older scans are ignored.
4. The scanner does not enter mount points below the root or folders on another device. They are
   listed as `Kind::Foreign`, so that they are not taken for empty folders. On btrfs it
   enters subvolumes, which have their own device number.
5. A file with several names (hard links) counts once, at the first path in the alphabet.
6. A sensor is named by its device path, chip and channel, never by `hwmonN`, which can change.
7. Taking something out of a `Tree` keeps all other ids valid. The result is the same as a new scan.
8. Slow single tasks run with `App::start_job`; their result comes back as an `Action`.
9. Loads and speeds need two samples. The first sample has none (`None`, shown as "–").
10. A process is ended through a handle (pidfd) that is opened first and then compared with the start
    time. So a new process with the same number is never hit.
11. Only the background process warns, never the window. Both share nothing but the settings file.
