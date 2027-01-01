# SysMon

English · [Deutsch](README.de.md)

SysMon shows what fills up your disk and how your computer is doing right now, in one fast window.
It is for everybody with Zorin OS, Ubuntu, Debian or another 64-bit Linux.

![The tab Disk space with a list of folders and a picture of coloured rectangles](docs/images/disk.png)

## Download
- With the [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub): it installs SysMon and keeps it up to date.
- Zorin OS 17, Ubuntu 22.04, Debian 12 and newer: download `SysMon-linux-amd64.deb` from the
  [newest release](https://github.com/spoerkfabian-oss/SysMon/releases/latest) and open it with a double click. Then start "SysMon" from the
  menu (in a terminal: `sysmon-desktop`).
- Other distributions: unpack `SysMon-linux-x86_64.tar.gz` from the same page and start `sysmon`. It does not
  update itself.

The `.deb` asks GitHub at every start whether there is a newer version. It installs one only after you agree, and
Linux asks for your password.

## Highlights
- **See what takes up the space.** Every rectangle is a file, the bigger the file, the bigger the rectangle. Point at one
  for its path, size and share. Lists show the largest files and files that you have twice.

  ![Files with the same content in a list](docs/images/duplicates.png)
- **All values of your computer.** Every processor core, memory, disks, network, graphics card, temperatures, fans and
  battery, with graphs of the last 1 to 10 minutes.

  ![The overview with graphs of the processor and the memory](docs/images/hardware.png)
  ![The page of the memory with the programs that use the most](docs/images/memory.png)
- **Know your programs.** What each app uses, with everything that belongs to it. A right click pauses, slows down,
  restarts or ends it.

  ![Running programs, with the details of one beside them](docs/images/processes.png)
  ![The menu of the right mouse button for a program](docs/images/menu.png)
- **Find the culprit.** "Peaks" names the programs that suddenly used much more in the last 5 minutes.

  ![Programs with a sudden rise of processor, memory or disk use](docs/images/peaks.png)
- **Careful with your data.** SysMon needs no root rights and never deletes files: you can only move them to the trash,
  after a question. It asks before it ends a program, too.

The user interface is in English. The pictures show made-up example data.

## Use
1. **Disk space:** click a drive, wait a moment, then click the biggest folder again and again.
2. **Hardware:** click a part on the left for its graphs. Move the mouse over a graph to see the values of that moment.
3. **Processes:** click a program for details, or right-click it for everything you can do with it.

"Handbook" in the window explains the rest in short chapters. Everything in one list: [docs/GUIDE.md](docs/GUIDE.md).

## Build from source
Needs Rust (<https://rustup.rs>) and a C compiler (`sudo apt install build-essential`).

```bash
cargo run --release
```

### For developers
- All checks: `scripts/check.sh`
- Screenshot without a screen: `cargo run -- --screenshot a.png --tab disk /usr`
  (or `--tab hardware`, `--tab processes`; `--help` shows all options). It never overwrites a file.
- Pictures of this page: `scripts/readme-pictures.sh`
- Speed and memory: `SCAN=/usr cargo test --release -p sysmon-scan -- --ignored --nocapture`
- Packages: [packaging/README.md](packaging/README.md). Every push to `main` that changes more than documentation
  publishes a release. Write what is new for the user into `NEWS.md`; the update window shows it.
- Structure: [ARCHITECTURE.md](ARCHITECTURE.md). Plan: [ROADMAP.md](ROADMAP.md). Decisions: [NOTES.md](NOTES.md).

## Timesaver
While [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) is open on the same computer and shows "Live", SysMon tells it how long its own work
takes. This helps to find slow places. It never sends names of files or programs, and nothing leaves the computer.
"Settings …" switches it off.

## The suite

| App | What it is | Systems |
|---|---|---|
| [Creative Hub](https://github.com/spoerkfabian-oss/Creative-Hub) | Installs, updates and starts the suite | Windows, Linux |
| [Ungine](https://github.com/spoerkfabian-oss/Ungine) | Game engine with editor | Windows, Linux |
| [Musiton](https://github.com/spoerkfabian-oss/Musiton) | Digital audio workstation | Windows, Linux |
| [Soundify](https://github.com/spoerkfabian-oss/Soundify) | Wavetable synthesizer, app and plugin | Windows, Linux |
| [Ambiton](https://github.com/spoerkfabian-oss/Ambiton) | Foley and sound-effect synthesizer | Windows, Linux |
| [Timesaver](https://github.com/spoerkfabian-oss/Timesaver) | Profiler for code and frames | Windows, Linux |
| [Knowlify](https://github.com/spoerkfabian-oss/Knowlify) | Notes and canvas | Windows, Linux |
| [SysMon](https://github.com/spoerkfabian-oss/SysMon) | System monitor | Linux |
| [Vaultiton](https://github.com/spoerkfabian-oss/Vaultiton) | Archive for presets and assets | Windows, Linux |

## Licence
MIT, see [LICENSE](LICENSE). The font Inter in `crates/sysmon-app/assets/fonts` has its own, the SIL Open Font License.
