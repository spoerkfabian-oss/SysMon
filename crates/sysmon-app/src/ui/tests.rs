use std::ffi::OsString;
use std::fs;
use std::ops::Range;
use std::time::Duration;

use egui::{Color32, Event, Key, vec2};
use sysmon_scan::{Drive, Found, Hint, Kind, Reason, Tree};
use sysmon_sensors::{
    Battery, Connection, Core, Cpu, Details, Gpu, GpuId, GpuMaker, GpuShare, Insight, Library,
    Memory, Process, ProcessId, Reader, Roots, Snapshot,
};
use tempfile::TempDir;

use crate::apps::Apps;
use crate::archive::Archive;
use crate::autostart::Folders;
use crate::control::Control;
use crate::drives::DriveInfo;
use crate::headless::Headless;
use crate::launch::Launch;
use crate::package::Source;
use crate::processes::{Choice, Ended, ProgramKey};
use crate::services::{Condition, Order, Service};
use crate::settings::{Corner, Settings};
use crate::state::{
    Action, Asked, Connections, Copied, Effect, FromPackage, Listing, More, Page, Recording,
    Search, SettingsGroup, Tab, Update,
};
use crate::system::Section;
use crate::table::Saved;
use crate::update::{Origin, Package, Release, UpdateError};
use crate::usage::Day;
use crate::users::Account;

fn program() -> Headless {
    Headless::new(vec2(1200.0, 700.0), 1.0)
}

fn click(program: &mut Headless, label: &str) {
    let button = program.button(label);
    program.click(button.unwrap_or_else(|| panic!("no button {label}")));
}

fn shows(program: &Headless, part: &str) -> bool {
    program.texts().iter().any(|text| text.contains(part))
}

fn folder() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("films/old")).unwrap();
    fs::write(dir.path().join("films/old/a.mkv"), vec![1; 3_000_000]).unwrap();
    fs::write(dir.path().join("notes.txt"), vec![1; 500_000]).unwrap();
    dir
}

fn scanned(dir: &TempDir) -> Headless {
    let mut program = program();
    let path = dir.path().to_string_lossy().into_owned();
    program.app.act(Action::SetPath(path));
    click_scan(&mut program);
    program.wait();
    program
}

fn click_scan(program: &mut Headless) {
    program.frame(Vec::new());
    click(program, "Scan");
}

fn shown(program: &Headless) -> String {
    let view = program.app.state.view.as_ref().unwrap();
    let path = view.scan.tree.path(view.folder);
    path.file_name().unwrap().to_string_lossy().into_owned()
}

#[test]
fn scan_shows_the_biggest_first_and_list_clicks_zoom() {
    let dir = folder();
    let mut program = scanned(&dir);
    let height = |name: &str| program.text(name).unwrap().y;
    assert!(height("films/") < height("notes.txt"));
    click(&mut program, "films/");
    assert_eq!(shown(&program), "films");
    click(&mut program, "old/");
    assert_eq!(shown(&program), "old");
    click(&mut program, "Up");
    assert_eq!(shown(&program), "films");
    program.key(Key::Backspace);
    program.key(Key::Backspace);
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.folder, Tree::ROOT);
}

#[test]
fn a_click_on_a_file_in_the_treemap_opens_its_folder() {
    let dir = folder();
    let mut program = scanned(&dir);
    // The film takes up most of the picture, which is right of the list.
    program.click(egui::pos2(650.0, 400.0));
    assert_eq!(shown(&program), "old");
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.scan.tree.kind(view.folder), Kind::Folder);
}

#[test]
fn folders_open_inside_the_list() {
    let dir = folder();
    let mut program = scanned(&dir);
    assert!(program.button("a.mkv").is_none());
    click(&mut program, "Expand: films");
    click(&mut program, "Expand: old");
    let place = |program: &Headless, name: &str| program.button(name).unwrap().y;
    let order = ["films/", "old/", "a.mkv", "notes.txt"].map(|name| place(&program, name));
    assert!(order.is_sorted(), "{order:?}");
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.folder, Tree::ROOT, "the arrow does not zoom");

    click(&mut program, "Collapse: films");
    assert!(program.button("a.mkv").is_none());
    assert!(program.button("notes.txt").is_some());
}

#[test]
fn the_same_file_is_selected_in_list_and_treemap() {
    let dir = folder();
    let mut program = scanned(&dir);
    let selected = |program: &Headless| {
        let view = program.app.state.view.as_ref().unwrap();
        let name = view.scan.tree.name(view.selected.unwrap());
        name.to_string_lossy().into_owned()
    };
    click(&mut program, "notes.txt");
    assert_eq!(selected(&program), "notes.txt");
    program.click(egui::pos2(650.0, 400.0));
    assert_eq!(selected(&program), "a.mkv");
    assert!(program.button("a.mkv").is_some(), "visible in the list");
}

#[test]
fn a_click_in_the_treemap_scrolls_the_list() {
    let dir = tempfile::tempdir().unwrap();
    for number in 0..200 {
        let size = 100_000 - number * 400;
        fs::write(dir.path().join(format!("{number}.txt")), vec![1; size]).unwrap();
    }
    let mut program = scanned(&dir);
    // The smallest files are at the lower right, and far down in the list.
    program.click(egui::pos2(1190.0, 640.0));
    let view = program.app.state.view.as_ref().unwrap();
    let name = view.scan.tree.name(view.selected.unwrap());
    let place = program.button(&name.to_string_lossy()).unwrap();
    assert!((100.0..660.0).contains(&place.y), "{place:?}");
}

#[test]
fn a_new_scan_starts_at_the_top_of_the_list() {
    let many = |prefix: &str| {
        let dir = tempfile::tempdir().unwrap();
        for number in 0..200 {
            let size = 100_000 - number * 400;
            let name = format!("{prefix}{number}.txt");
            fs::write(dir.path().join(name), vec![1; size]).unwrap();
        }
        dir
    };
    let (first, second) = (many("a"), many("b"));
    let mut program = scanned(&first);
    program.click(egui::pos2(1190.0, 640.0));
    assert!(program.button("a0.txt").is_none(), "scrolled down");
    program.app.act(Action::ScanFolder(second.path().into()));
    program.wait();
    assert!(program.button("b0.txt").is_some());
}

#[test]
fn a_click_on_a_drive_scans_it() {
    let dir = folder();
    let mut program = program();
    let drives = |program: &mut Headless| {
        let drive = Drive {
            point: dir.path().into(),
            kind: "ext4".into(),
            source: "/dev/sdb1".into(),
        };
        let info = DriveInfo { drive, space: None };
        program.app.act(Action::Drives(vec![info]));
        program.frame(Vec::new());
    };
    drives(&mut program);
    let label = format!(
        "Drive: {}",
        dir.path().file_name().unwrap().to_string_lossy()
    );
    click(&mut program, &label);
    program.wait();
    assert!(program.button("films/").is_some());
    assert!(program.button(&label).is_none());
    // With a result on the screen, the drives are in a menu.
    click(&mut program, "films/");
    click(&mut program, "Drives");
    click(&mut program, &label);
    program.wait();
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.folder, Tree::ROOT, "a new scan");
    assert!(program.button(&label).is_none(), "the menu is closed");
}

#[test]
fn cancel_stops_the_scan_at_once() {
    let mut program = program();
    program.app.state.start_scan("/".into());
    program.frame(Vec::new());
    program.frame(Vec::new());
    click(&mut program, "Cancel");
    assert!(program.app.state.scanning.is_none());
    assert!(program.button("Scan").is_some());
}

#[test]
fn a_wrong_folder_gives_a_message_that_can_be_closed() {
    let dir = folder();
    let mut program = program();
    program.app.scan(&dir.path().join("missing"));
    program.wait();
    assert!(shows(&program, "cannot be opened"));
    click(&mut program, "Close message");
    assert!(!shows(&program, "cannot be opened"));
}

#[test]
fn the_hardware_tab_shows_values_and_a_dash_for_missing_ones() {
    let mut program = program();
    click(&mut program, "Hardware");
    assert_eq!(program.app.state.tab, Tab::Hardware);
    let gpu = Gpu {
        name: Some("GTX 1070 Ti".into()),
        temperature: Some(61.0),
        ..Gpu::default()
    };
    program.app.act(Action::Sample(Box::new(Snapshot {
        cpu: Cpu {
            name: Some("Test CPU".into()),
            load: Some(42.0),
            cores: vec![Core {
                number: 3,
                load: None,
                mhz: Some(3700.0),
            }],
            ..Cpu::default()
        },
        memory: Some(Memory {
            total: 8 << 30,
            available: 6 << 30,
            swap_total: 0,
            swap_free: 0,
            ..Memory::default()
        }),
        gpus: vec![gpu],
        ..Snapshot::default()
    })));
    program.app.act(Action::SelectPage(Page::Cpu));
    program.wait();
    for part in ["Test CPU", "42%", "Core 3", "–  3.70 GHz"] {
        assert!(shows(&program, part), "{part}: {:?}", program.texts());
    }
    let pages: [(&str, &[&str]); 3] = [
        ("Memory", &["2.0 GB", "6.0 GB", "25%", "No swap"]),
        ("GPU", &["GTX 1070 Ti", "61 °C", "–"]),
        ("All sensors", &["no temperatures"]),
    ];
    for (page, parts) in pages {
        click(&mut program, page);
        for part in parts {
            assert!(shows(&program, part), "{part}: {:?}", program.texts());
        }
    }
    click(&mut program, "Disk space");
    assert_eq!(program.app.state.tab, Tab::Disk);
}

#[test]
fn lowest_and_highest_values_can_be_reset() {
    let sys = tempfile::tempdir().unwrap();
    let chip = sys.path().join("class/hwmon/hwmon0");
    fs::create_dir_all(&chip).unwrap();
    fs::write(chip.join("name"), "k10temp").unwrap();
    let mut reader = Reader::new(Roots {
        proc: sys.path().into(),
        sys: sys.path().into(),
        ..Roots::default()
    });
    let mut program = program();
    click(&mut program, "Hardware");
    program.app.act(Action::SelectPage(Page::Sensors));
    for value in ["30000", "80000", "50000"] {
        fs::write(chip.join("temp1_input"), value).unwrap();
        let sample = reader.sample(Duration::ZERO);
        program.app.act(Action::Sample(Box::new(sample)));
    }
    program.wait();
    for text in ["30 °C", "50 °C", "80 °C"] {
        assert!(shows(&program, text), "{text}");
    }
    click(&mut program, "Reset min/max");
    assert!(!shows(&program, "30 °C") && !shows(&program, "80 °C"));
    assert!(shows(&program, "50 °C"));
}

const TO_TRASH: &str = "Move to trash …";

/// Replaces the real trash by a script; the path is `$1`.
fn set_trash(program: &mut Headless, home: &TempDir, script: &str) {
    program.app.state.set_home(home.path().into());
    program.app.trash_command = ["sh", "-c", script, "sh"].map(OsString::from).to_vec();
}

fn wait_for_jobs(program: &mut Headless) {
    program.app.finish_jobs();
    program.wait();
}

fn ask_for_trash(program: &mut Headless, name: &str) {
    let row = program.button(name).unwrap();
    program.right_click(row);
    click(program, TO_TRASH);
    wait_for_jobs(program);
}

#[test]
fn trash_only_after_a_yes() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "rm -r -- \"$1\"");
    let film = dir.path().join("films");

    ask_for_trash(&mut program, "films/");
    let path = film.canonicalize().unwrap();
    assert!(shows(&program, &path.to_string_lossy()), "the whole path");
    assert!(shows(&program, "Folder with 1 file, 2.9 MB"));
    click(&mut program, "Cancel");
    wait_for_jobs(&mut program);
    assert!(film.exists() && program.app.state.trash.is_none());

    for key in [Key::Enter, Key::Escape] {
        ask_for_trash(&mut program, "films/");
        program.key(key);
        wait_for_jobs(&mut program);
        assert!(
            film.exists() && program.app.state.trash.is_none(),
            "{key:?}"
        );
    }

    ask_for_trash(&mut program, "films/");
    click(&mut program, "Move to trash");
    wait_for_jobs(&mut program);
    assert!(!film.exists() && dir.path().join("notes.txt").exists());
    assert!(program.button("films/").is_none());
    assert!(program.button("notes.txt").is_some());
    assert!(shows(&program, "is now in the trash"));
    assert!(shows(&program, "in 1 file and 0 folders"));
    // The film is gone from the treemap, too.
    program.click(egui::pos2(650.0, 400.0));
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.scan.tree.name(view.selected.unwrap()), "notes.txt");
}

#[test]
fn a_failed_trash_keeps_everything() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "echo not possible >&2; exit 1");
    ask_for_trash(&mut program, "notes.txt");
    click(&mut program, "Move to trash");
    wait_for_jobs(&mut program);
    assert!(shows(&program, "was not deleted. not possible"));
    assert!(program.button("notes.txt").is_some());
    // It works again after a failure, and a file that is gone disappears.
    std::fs::remove_file(dir.path().join("notes.txt")).unwrap();
    ask_for_trash(&mut program, "notes.txt");
    assert!(shows(&program, "no longer exists"));
    assert!(program.button("notes.txt").is_none());
}

#[test]
fn trashing_the_shown_folder_goes_up() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "rm -r -- \"$1\"");
    let view = program.app.state.view.as_ref().unwrap();
    let films = view.scan.tree.children(Tree::ROOT)[0];
    let old = view.scan.tree.children(films)[0];
    program.app.act(Action::ZoomTo(old));
    program.app.act(Action::AskTrash(films));
    program.app.finish_jobs();
    program.app.act(Action::ConfirmTrash);
    program.app.finish_jobs();
    program.wait();
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.folder, Tree::ROOT);
}

#[test]
fn no_scan_starts_while_something_is_moved_and_no_trash_during_a_scan() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "rm -r -- \"$1\"");
    let tree = &program.app.state.view.as_ref().unwrap().scan.tree;
    let films = tree.children(Tree::ROOT)[0];
    program.app.act(Action::AskTrash(films));
    program.app.finish_jobs();
    program.app.act(Action::ConfirmTrash);
    program.app.scan(dir.path());
    assert!(program.app.state.scanning.is_none());
    program.app.finish_jobs();
    program.app.scan(dir.path());
    assert!(program.app.state.scanning.is_some());
    program.app.act(Action::AskTrash(films));
    assert!(program.app.state.trash.is_none());
}

#[test]
fn the_scanned_folder_itself_cannot_go_to_the_trash() {
    let mut program = scanned(&folder());
    program.app.act(Action::AskTrash(Tree::ROOT));
    assert!(program.app.state.trash.is_none());
}

#[test]
fn the_menu_copies_the_path_in_list_and_treemap() {
    let dir = folder();
    let mut program = scanned(&dir);
    let root = dir.path().canonicalize().unwrap();
    let notes = program.button("notes.txt").unwrap();
    for (place, file) in [
        (notes, "notes.txt"),
        (egui::pos2(650.0, 400.0), "films/old/a.mkv"),
    ] {
        program.right_click(place);
        click(&mut program, "Copy path");
        let path = root.join(file).to_string_lossy().into_owned();
        assert_eq!(program.copied.take(), Some(path));
        assert!(program.button("Copy path").is_none(), "closed");
    }
}

#[test]
fn a_filter_shows_only_its_files_in_list_and_treemap() {
    let dir = folder();
    let mut program = scanned(&dir);
    click(&mut program, "Documents");
    assert!(program.button("films/").is_none());
    assert!(program.button("notes.txt").is_some());
    program.click(egui::pos2(650.0, 400.0));
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.scan.tree.name(view.selected.unwrap()), "notes.txt");
    click(&mut program, "Music");
    assert!(shows(&program, "Nothing here matches the filter"));
    click(&mut program, "Music");
    assert!(program.button("films/").is_some(), "a second click ends it");
}

#[test]
fn trash_with_a_filter_shows_the_whole_size() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    fs::write(dir.path().join("films/list.txt"), vec![1; 1_000_000]).unwrap();
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "rm -r -- \"$1\"");
    click(&mut program, "Documents");
    ask_for_trash(&mut program, "films/");
    assert!(shows(&program, "Folder with 2 files, 3.8 MB"));
    assert!(shows(&program, "that the filter hides right now"));
    click(&mut program, "Move to trash");
    wait_for_jobs(&mut program);
    assert!(program.button("films/").is_none());
    assert!(program.button("notes.txt").is_some());
}

#[test]
fn a_hint_opens_its_folder() {
    let mut program = scanned(&folder());
    assert!(!shows(&program, "Large folders"));
    let scan = &mut program.app.state.view.as_mut().unwrap().scan;
    let films = scan.tree.children(Tree::ROOT)[0];
    scan.hints.push(Hint {
        folder: films,
        reason: Reason::Files,
        size: 3 << 30,
    });
    click(&mut program, "Music");
    click(&mut program, "Large folders (1)");
    let label = program
        .texts()
        .into_iter()
        .find(|t| t.starts_with("3.0 GB"));
    let label = label.unwrap().to_owned();
    assert!(label.contains("films"), "{label}");
    click(&mut program, &label);
    assert_eq!(shown(&program), "films");
    assert!(program.button("old/").is_some(), "the filter is off");
}

#[test]
fn a_graphics_card_that_says_it_has_no_memory_is_shown() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    for second in 1..8 {
        let mut sample = busy_computer(second);
        let gpu = &mut sample.gpus[0];
        (gpu.memory_used, gpu.memory_total) = (Some(0), Some(0));
        let page = Page::Gpu(gpu.id);
        program.app.act(Action::Sample(Box::new(sample)));
        program.app.act(Action::SelectPage(page));
        program.input([]);
    }
    assert!(shows(&program, "Temperature"));
}

/// A computer with everything, `second` seconds after the start.
fn busy_computer(second: u32) -> Snapshot {
    use std::time::Duration;
    use sysmon_sensors::{CpuFacts, Disk, MemoryModule, MemoryModules, Network};
    let wave = (f64::from(second) / 6.0).sin() * 0.5 + 0.5;
    let percent = (wave * 90.0) as f32;
    Snapshot {
        time: Duration::from_secs(second.into()),
        cpu: Cpu {
            name: Some("Test CPU".into()),
            load: Some(percent),
            system: Some(percent / 4.0),
            threads: Some(1480),
            cores: (0..12)
                .map(|number| Core {
                    number,
                    load: Some((percent + number as f32 * 7.0) % 100.0),
                    mhz: Some(800.0 + percent * 40.0),
                })
                .collect(),
            facts: CpuFacts {
                cores: Some(6),
                most_mhz: Some(4800.0),
                caches: [Some(384 << 10), Some(3 << 20), Some(16 << 20), None],
            },
            waiting: Some(2.5),
        },
        running: Some(Duration::from_secs(93_900)),
        memory: Some(Memory {
            total: 16 << 30,
            available: (10 << 30) - (u64::from(second) << 26),
            swap_total: 2 << 30,
            swap_free: 1 << 30,
            free: Some(1 << 30),
            cached: Some(5 << 30),
            committed: Some(39 << 30),
            shared: Some(300 << 20),
            system: Some((500 + u64::from(second % 7) * 9) << 20),
            unwritten: Some(u64::from(second % 5) << 21),
            waiting: Some(1.5),
            swapped_in: Some(wave * 2e6),
            swapped_out: Some(0.0),
        }),
        memory_modules: Some(std::sync::Arc::new(MemoryModules {
            kind: Some("DDR4".into()),
            form: Some("SODIMM".into()),
            speed: Some(2667),
            modules: ["DIMM A", "DIMM B"]
                .map(|place| MemoryModule {
                    place: Some(place.into()),
                    size: 8 << 30,
                    maker: Some("Samsung".into()),
                    part: Some("M471A1K43DB1".into()),
                })
                .into(),
            slots: Some(2),
            most: Some(64 << 30),
        })),
        disks: vec![Disk {
            name: "nvme0n1".into(),
            size: Some(512 << 30),
            turning: Some(false),
            parts: vec!["nvme0n1".into(), "nvme0n1p2".into()],
            model: None,
            read: Some(wave * 3e8),
            written: Some((1.0 - wave) * 1e8),
            busy: Some(percent),
            accesses: Some(1200.0 * wave),
            answer: Some(0.2 + wave),
            total_read: Some(121 << 30),
            total_written: Some(443 << 30),
        }],
        networks: vec![Network {
            name: "enp5s0".into(),
            link: Some(2500),
            signal: None,
            wireless: false,
            // Pulled out for a while.
            received: (!(20..30).contains(&second)).then_some(wave * 1e7),
            sent: Some(2e5),
            total_received: Some(173 << 30),
            total_sent: Some(4 << 30),
            lost: Some((12, 90_000)),
        }],
        gpus: vec![Gpu {
            id: GpuId::parse("0000:03:00.0").unwrap(),
            maker: GpuMaker::Amd,
            name: Some("Radeon RX 6800".into()),
            load: Some(percent),
            video: Some(percent / 3.0),
            memory_used: Some(3 << 30),
            memory_total: Some(16 << 30),
            temperature: Some(40.0 + percent / 2.0),
            critical: Some(100.0),
            fan_rpm: Some(1210.0),
            power: Some(120.5),
            mhz: Some(2100.0),
            ..Gpu::default()
        }],
        batteries: vec![Battery {
            name: "BAT0".into(),
            percent: Some(83.0),
            status: Some("Discharging".into()),
            power: Some(18.0),
            health: Some(91.0),
            left: Some(Duration::from_secs(9000)),
            cycles: Some(213),
            full: Some(45.5),
            new: Some(50.0),
        }],
        ..Snapshot::default()
    }
}

#[test]
fn one_of_two_batteries_is_not_the_whole_computer() {
    let mut program = program();
    click(&mut program, "Hardware");
    let mut snapshot = busy_computer(1);
    let mut second = snapshot.batteries[0].clone();
    second.name = "BAT1".into();
    snapshot.batteries.push(second);
    program.app.act(Action::Sample(Box::new(snapshot)));
    program.wait();
    click(&mut program, "Battery (BAT1)");
    assert!(shows(&program, "Supplies") && shows(&program, "18.0 W"));
    assert!(!shows(&program, "Computer uses"));
}

#[test]
fn graphs_show_their_highest_value_and_the_network() {
    let mut program = program();
    click(&mut program, "Hardware");
    for second in 0..70 {
        program
            .app
            .act(Action::Sample(Box::new(busy_computer(second))));
    }
    program.wait();
    let pages: [(&str, &[&str]); 5] = [
        ("CPU", &["Test CPU", "12", "Core 11"]),
        ("Disk (nvme0n1)", &["Active time", "284.1 MB/s"]),
        ("Ethernet (enp5s0)", &["195.3 KB/s", "9.5 MB/s"]),
        ("GPU", &["Radeon RX 6800", "1210 rpm", "120.5 W"]),
        ("Battery (BAT0)", &["Computer uses", "18.0 W", "91%"]),
    ];
    for (page, parts) in pages {
        click(&mut program, page);
        for part in parts {
            assert!(shows(&program, part), "{part}: {:?}", program.texts());
        }
    }
    // The part is gone, for example unplugged.
    program.app.act(Action::Sample(Box::new(Snapshot {
        time: Duration::from_secs(70),
        ..Snapshot::default()
    })));
    program.wait();
    assert!(program.button("Battery (BAT0)").is_none());
    assert!(program.button("CPU").is_some());
}

#[test]
fn the_overview_shows_all_parts_with_their_totals() {
    let mut program = program();
    click(&mut program, "Hardware");
    program.app.act(Action::Sample(Box::new(busy_computer(3))));
    program.wait();
    for part in [
        "Core 11  ",
        "Swap  1.0 GB of 2.0 GB (50%)",
        "Send  195.3 KB/s, 4.0 GB in total",
        "121.0 GB in total",
        "nvme0n1 ",
    ] {
        assert!(shows(&program, part), "{part}: {:?}", program.texts());
    }
}

#[test]
fn the_overview_does_not_invent_a_memory() {
    let mut program = program();
    click(&mut program, "Hardware");
    program.app.act(Action::Sample(Box::default()));
    program.wait();
    assert!(shows(&program, "Memory –") && !shows(&program, "0 B of"));
}

#[test]
fn a_line_does_not_start_with_a_value_that_is_not_drawn() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let page = Page::Network("enp5s0".into());
    program.app.act(Action::SelectPage(page));
    for (second, received) in [(1, 5e8), (2, 0.0), (3, 0.0)] {
        let mut sample = busy_computer(second);
        sample.networks[0].received = Some(received);
        program.app.act(Action::Sample(Box::new(sample)));
    }
    program.wait();
    assert!(!shows(&program, "476.8 MB/s"), "{:?}", program.texts());
}

#[test]
fn parts_have_many_graphs_but_none_without_values() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::Sample(Box::new(busy_computer(3))));
    let gpu = busy_computer(3).gpus[0].id;
    for (page, names, missing) in [
        (Page::Cpu, vec!["Speed of every core"], "Fans"),
        (Page::Memory, vec!["Swap usage", "Reserved"], "Fans"),
        (
            Page::Disk("nvme0n1".into()),
            vec!["Read", "Write"],
            "Temperature",
        ),
        (
            Page::Network("enp5s0".into()),
            vec!["Receive", "Send"],
            "Fans",
        ),
        (Page::Gpu(gpu), vec!["Power", "Fan"], "Voltage"),
    ] {
        program.app.act(Action::SelectPage(page));
        program.wait();
        let texts = program.texts();
        for name in names {
            assert!(texts.contains(&name), "{name}: {texts:?}");
        }
        assert!(!texts.contains(&missing), "{missing}");
    }
}

#[test]
fn graphs_use_the_whole_window_and_have_numbers_beside_them() {
    let mut program = Headless::new(vec2(1280.0, 900.0), 1.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::Sample(Box::new(busy_computer(3))));
    for (page, lowest) in [
        (Page::Overview, "Radeon RX 6800  "),
        (Page::Memory, "DIMM B"),
    ] {
        // These pages have more graphs than fit into a usual window.
        let height = 1700.0;
        program.size = vec2(1280.0, height);
        program.app.act(Action::SelectPage(page));
        program.wait();
        let texts = program.texts();
        let lowest = texts.iter().find(|text| text.starts_with(lowest)).unwrap();
        let place = program.text(lowest).unwrap();
        assert!(
            (height - 40.0..height - 5.0).contains(&place.y),
            "{lowest}: {place:?}"
        );
    }
    assert!(program.text("In use").unwrap().x > 1060.0);
    // The mouse on the last measurement.
    program.input([Event::PointerMoved(egui::pos2(1050.0, 300.0))]);
    assert!(shows(&program, "now") && shows(&program, "Memory"));
}

#[test]
fn the_load_of_intel_is_explained() {
    let mut program = program();
    click(&mut program, "Hardware");
    let gpu = |load| Gpu {
        maker: GpuMaker::Intel,
        load,
        mhz: Some(350.0),
        ..Gpu::default()
    };
    let page = Page::Gpu(GpuId::default());
    program.app.act(Action::SelectPage(page));
    for (load, hint) in [
        (None, "only to administrators"),
        (Some(7.0), "Added up from your own programs"),
    ] {
        program.app.act(Action::Sample(Box::new(Snapshot {
            gpus: vec![gpu(load)],
            ..Snapshot::default()
        })));
        program.wait();
        assert!(shows(&program, hint), "{:?}", program.texts());
        assert_eq!(shows(&program, "Utilization"), load.is_some());
    }
}

/// `GRAPHS=folder cargo test --release -p sysmon-app -- --ignored --nocapture graph_picture`
#[test]
#[ignore = "measurement and pictures"]
fn graph_picture() {
    let mut program = Headless::new(vec2(1280.0, 800.0), 1.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sys = tempfile::tempdir().unwrap();
    let mut reader = laptop(&sys);
    for second in 0..70 {
        let mut sample = busy_computer(second);
        sample.sensors = reader.sample(sample.time).sensors;
        // As restless as in real life.
        let noise = |row: u32| (second * 7919 + row * 104_729).wrapping_mul(2_654_435_761) >> 16;
        let restless = |row: u32, wave: f32| (noise(row) % 45) as f32 + wave * 0.5;
        for core in &mut sample.cpu.cores {
            let load = restless(core.number, core.load.unwrap());
            core.load = Some(load);
            core.mhz = Some(900.0 + load * 35.0);
        }
        sample.cpu.load = sample.cpu.load.map(|load| restless(20, load));
        for (sensor, row) in sample.sensors.iter_mut().zip(30..) {
            sensor.value -= f64::from(noise(row) % 6);
        }
        let disk = &mut sample.disks[0];
        disk.busy = disk.busy.map(|busy| restless(21, busy));
        disk.read = disk
            .read
            .map(|read| read * f64::from(noise(22) % 100) / 100.0);
        disk.written = disk
            .written
            .map(|read| read * f64::from(noise(23) % 100) / 100.0);
        let gpu = &mut sample.gpus[0];
        gpu.load = gpu.load.map(|load| restless(24, load));
        gpu.power = Some(80.0 + restless(25, 0.0));
        let network = &mut sample.networks[0];
        network.received = network
            .received
            .map(|r| r * f64::from(noise(26) % 100) / 100.0);
        program.app.act(Action::Sample(Box::new(sample)));
    }
    program.wait();
    let before = std::time::Instant::now();
    for _ in 0..100 {
        program.frame(Vec::new());
    }
    println!("{:?} per frame", before.elapsed() / 100);
    let Some(folder) = std::env::var_os("GRAPHS") else {
        return;
    };
    let folder = std::path::PathBuf::from(folder);
    for (page, file) in [
        ("CPU", "cpu.png"),
        ("Overview", "overview.png"),
        ("Memory", "memory.png"),
        ("Disk (nvme0n1)", "disk.png"),
        ("Ethernet (enp5s0)", "net.png"),
        ("GPU", "gpu.png"),
        ("All sensors", "sensors.png"),
    ] {
        click(&mut program, page);
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    }
    for chapter in crate::handbook::chapters() {
        program.app.act(Action::ReadChapter(chapter.key));
        program.wait();
        let file = format!("book-{}.png", chapter.key);
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    }
    let mut program = list_with_apps();
    program.size = vec2(1280.0, 1300.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::SelectPage(Page::Memory));
    for second in 4..70 {
        let mut sample = busy_computer(second);
        sample.processes = program.app.state.snapshot.take().unwrap().processes;
        program.app.act(Action::Sample(Box::new(sample)));
    }
    program.wait();
    crate::cli::save(&program.screenshot(), &folder.join("ram.png")).unwrap();
    let gpu = busy_computer(3).gpus[0].id;
    for (page, file) in [
        (Page::Cpu, "cpu2.png"),
        (Page::Disk("nvme0n1".into()), "disk2.png"),
        (Page::Gpu(gpu), "gpu2.png"),
    ] {
        program.app.act(Action::SelectPage(page));
        program.wait();
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    }
    program.size = vec2(1280.0, 800.0);
    click(&mut program, "Processes");
    click(&mut program, "Expand: Web Browser");
    crate::cli::save(&program.screenshot(), &folder.join("apps.png")).unwrap();
    program.app.state.settings.expert = true;
    let own = ProcessId::current(std::process::id()).unwrap();
    let details = || {
        Box::new(More {
            details: Details {
                cores: (0..16).collect(),
                ..Details::read(&[own])
            },
            insight: Some(Insight::read(&[own])),
            source: None,
        })
    };
    for (tree, size, file) in [
        (false, vec2(1280.0, 800.0), "program.png"),
        (true, vec2(1280.0, 800.0), "tree.png"),
        (true, vec2(640.0, 480.0), "tree-small.png"),
    ] {
        program.size = size;
        program.app.act(Action::ShowTree(tree));
        program.wait();
        for process in &mut program.app.state.snapshot.as_mut().unwrap().processes {
            if process.id.pid == 904 {
                process.parent = 901;
                process.paused = true;
            }
        }
        click(
            &mut program,
            if tree { "web  901" } else { "Web Browser (3)" },
        );
        for second in 70..130 {
            let mut sample = busy_computer(second);
            sample.processes = program.app.state.snapshot.take().unwrap().processes;
            for process in &mut sample.processes {
                process.load = Some((second * 7919 % 23) as f32);
            }
            program.app.act(Action::Sample(Box::new(sample)));
        }
        program.app.finish_jobs();
        let choice = program.app.state.processes.selected.clone().unwrap();
        program.app.act(Action::DetailsRead(choice, details()));
        program.wait();
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    }
}

/// The sensors of a usual laptop.
fn laptop(sys: &TempDir) -> Reader {
    for (file, text) in [
        ("hwmon0/name", "coretemp"),
        ("hwmon0/temp1_input", "71000"),
        ("hwmon0/temp1_label", "Package id 0"),
        ("hwmon0/temp1_max", "100000"),
        ("hwmon0/temp2_input", "69000"),
        ("hwmon0/temp2_label", "Core 0"),
        ("hwmon0/temp3_input", "71000"),
        ("hwmon0/temp3_label", "Core 1"),
        ("hwmon1/name", "nvme"),
        ("hwmon1/temp1_input", "93000"),
        ("hwmon1/temp1_label", "Composite"),
        ("hwmon1/temp1_max", "84000"),
        ("hwmon2/name", "ideapad"),
        ("hwmon2/fan1_input", "2900"),
        ("hwmon3/name", "acpitz"),
        ("hwmon3/temp1_input", "52000"),
        ("hwmon4/name", "iwlwifi_1"),
        ("hwmon4/temp1_input", "44000"),
        ("hwmon5/name", "BAT0"),
        ("hwmon5/in0_input", "11800"),
    ] {
        let path = sys.path().join("class/hwmon").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    Reader::new(Roots {
        proc: sys.path().into(),
        sys: sys.path().into(),
        ..Roots::default()
    })
}

#[test]
fn a_small_window_shows_all_values_and_no_empty_graphs() {
    let mut program = Headless::new(vec2(640.0, 400.0), 1.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::Sample(Box::new(busy_computer(1))));
    program.app.act(Action::SelectPage(Page::Cpu));
    program.wait();
    let last = program.text("Logical processors").unwrap();
    let first = program.text("Waiting").unwrap();
    let graph = program.text("Core 0").unwrap();
    assert!(last.x < 580.0 && last.y > first.y, "{last:?} {first:?}");
    assert!(graph.y > last.y, "the numbers are above the graphs");
    assert!(
        !shows(&program, "100 °C"),
        "this computer tells no temperature"
    );
}

#[test]
fn sensors_are_sorted_by_device() {
    let sys = tempfile::tempdir().unwrap();
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sample = laptop(&sys).sample(Duration::ZERO);
    program.app.act(Action::Sample(Box::new(sample)));
    program.app.act(Action::SelectPage(Page::Cpu));
    program.wait();
    // The page of the CPU has only its own sensors.
    assert!(shows(&program, "Package id 0") && !shows(&program, "Composite"));
    click(&mut program, "All sensors");
    let height = |name: &str| program.text(name).unwrap_or_else(|| panic!("{name}")).y;
    let order = ["CPU", "Package id 0", "Disk", "Composite", "System"];
    let order = order.map(height);
    assert!(order[1..].is_sorted(), "{order:?}");
    assert!(shows(&program, "93 °C hot") && shows(&program, "2900 rpm"));
    assert!(shows(&program, "Voltage 0"), "in0 has no name");
}

/// Tests may run as root, who can read everything. But nobody can open a path that is longer than
/// the system allows, so this puts one long path into another one.
#[test]
fn the_trash_question_warns_about_unreadable_content() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let long: std::path::PathBuf = std::iter::repeat_n("x".repeat(200), 12).collect();
    let (first, second) = (dir.path().join("deep"), dir.path().join("more"));
    fs::create_dir_all(first.join(&long)).unwrap();
    fs::create_dir_all(second.join(&long)).unwrap();
    fs::rename(&second, first.join(&long).join("more")).unwrap();
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "exit 1");
    let warning = "Not everything in it could be read";
    ask_for_trash(&mut program, "deep/");
    assert!(shows(&program, warning), "{:?}", program.texts());
    click(&mut program, "Cancel");
    ask_for_trash(&mut program, "films/");
    assert!(!shows(&program, warning));
}

#[test]
fn hot_parts_are_named_and_sleeping_cards_show_no_values() {
    let mut program = program();
    click(&mut program, "Hardware");
    let gpu = |temperature, asleep| Gpu {
        temperature,
        asleep,
        ..Gpu::default()
    };
    let sample = |gpu| {
        Action::Sample(Box::new(Snapshot {
            gpus: vec![gpu],
            ..Snapshot::default()
        }))
    };
    program
        .app
        .act(Action::SelectPage(Page::Gpu(GpuId::default())));
    program.app.act(sample(gpu(Some(60.0), false)));
    program.wait();
    assert!(!shows(&program, "Hot:"));
    program.app.act(sample(gpu(Some(95.0), false)));
    program.wait();
    assert!(shows(&program, "Hot: Graphics card (95 °C)"));
    program.app.act(sample(gpu(None, true)));
    program.wait();
    assert!(shows(&program, "Asleep right now") && !shows(&program, "Power"));
    let silent = Gpu {
        silent: true,
        ..Gpu::default()
    };
    program.app.act(sample(silent));
    program.wait();
    assert!(shows(&program, "does not answer") && !shows(&program, "Power"));
    assert!(!shows(&program, "Hot:"));
}

#[test]
fn a_hot_processor_is_named_once() {
    let sys = tempfile::tempdir().unwrap();
    let chip = sys.path().join("class/hwmon/hwmon0");
    fs::create_dir_all(&chip).unwrap();
    for (file, text) in [
        ("name", "coretemp"),
        ("temp1_input", "95000"),
        ("temp1_label", "Package id 0"),
        ("temp2_input", "97000"),
        ("temp2_label", "Core 0"),
        ("temp3_input", "50000"),
    ] {
        fs::write(chip.join(file), text).unwrap();
    }
    let mut reader = Reader::new(Roots {
        proc: sys.path().into(),
        sys: sys.path().into(),
        ..Roots::default()
    });
    let mut program = program();
    click(&mut program, "Hardware");
    program.app.act(Action::Sample(Box::new(
        reader.sample(std::time::Duration::ZERO),
    )));
    program.app.act(Action::SelectPage(Page::Cpu));
    program.wait();
    assert!(program.texts().contains(&"Hot: CPU (97 °C)"));
    assert!(shows(&program, "power of the CPU"));
    // The chosen entry has the red mark at its left edge; the words are not red there.
    let row = program.button("CPU").unwrap().y as usize;
    let marks = pixels(&program, 0..30, row..row + 1);
    assert!(marks.contains(&super::look::HOT));
    let words = pixels(&program, 80..230, row - 25..row + 25);
    assert!(!words.contains(&super::look::HOT) && words.contains(&super::look::SELECTED));
}

fn pixels(program: &Headless, columns: Range<usize>, rows: Range<usize>) -> Vec<Color32> {
    let image = program.screenshot();
    let pixels = rows.flat_map(|y| columns.clone().map(move |x| (x, y)));
    pixels.map(|(x, y)| image[(x, y)]).collect()
}

#[test]
fn the_dangerous_button_shows_focus_and_mouse() {
    let (mut program, _) = process_list();
    click(&mut program, "game");
    click(&mut program, "End program …");
    let place = program.button("End program").unwrap();
    // The upper edge of the button; its text is lower.
    let (x, y) = (place.x as usize, place.y as usize);
    let edge = |program: &Headless| pixels(program, x..x + 1, y - 14..y - 7);
    let calm = edge(&program);
    assert!(!calm.contains(&Color32::WHITE));
    program.key(Key::Tab);
    assert!(edge(&program).contains(&Color32::WHITE), "has the focus");
    program.key(Key::Tab);
    program.input([Event::PointerMoved(place)]);
    assert_ne!(edge(&program), calm, "is under the mouse");
}

#[test]
fn a_copy_built_by_hand_says_that_it_does_not_update() {
    let mut program = program();
    program.app.act(Action::CheckUpdate(Asked::Automatically));
    assert!(
        program.app.state.update_message.is_none(),
        "quiet at the start"
    );
    click(&mut program, "Check for updates");
    assert!(shows(&program, "does not update itself"));
    click(&mut program, "OK");
    assert!(!shows(&program, "does not update itself"));
}

#[test]
fn an_update_is_installed_only_after_a_question() {
    let mut program = program();
    let found = Ok(Some(Release::unreachable(12)));
    program
        .app
        .act(Action::UpdateChecked(Asked::Automatically, found));
    program.wait();
    assert!(!shows(&program, "Install the update?"));
    click(&mut program, "Update available");
    assert!(shows(&program, "SysMon build 12 (9.0 MB)"));
    assert!(shows(&program, "What is new") && shows(&program, "The first news"));
    // The Enter key must not install anything by accident.
    program.key(Key::Enter);
    assert!(!shows(&program, "Install the update?"));
    assert!(matches!(program.app.state.update, Update::Available(_)));
    click(&mut program, "Update available");
    click(&mut program, "Install");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "GitHub could not be reached"));
    assert!(
        program.button("Update available").is_some(),
        "can be tried again"
    );
}

#[test]
fn only_a_check_by_the_user_reports_problems() {
    for (asked, message) in [(Asked::ByUser, true), (Asked::Automatically, false)] {
        for result in [Ok(None), Err(UpdateError::Answer)] {
            let mut program = program();
            program.app.act(Action::UpdateChecked(asked, result));
            assert_eq!(program.app.state.update_message.is_some(), message);
        }
    }
}

#[test]
fn an_update_waits_for_the_trash() {
    let dir = folder();
    let mut program = scanned(&dir);
    let state = &mut program.app.state;
    let view = state.view.as_ref().unwrap();
    let file = view.scan.tree.children(Tree::ROOT)[0];
    state.origin = Origin::Package(11);
    let check = state.apply(Action::CheckUpdate(Asked::ByUser));
    assert_eq!(check, Some(Effect::CheckUpdate(Asked::ByUser, 11)));
    let found = Ok(Some(Release::unreachable(12)));
    state.apply(Action::UpdateChecked(Asked::ByUser, found));
    assert!(state.apply(Action::ConfirmUpdate).is_some());
    assert!(state.apply(Action::AskTrash(file)).is_some());
    let package = Package::empty();
    assert_eq!(state.apply(Action::UpdateDownloaded(Ok(package))), None);
    let effect = state.apply(Action::CancelTrash);
    assert!(matches!(effect, Some(Effect::InstallUpdate(_))));
    assert!(!state.may_trash(file), "nothing new while SysMon closes");
}

#[test]
fn the_result_of_an_update_is_shown() {
    let mut program = program();
    program.app.act(Action::UpdateEnded(126));
    program.wait();
    assert!(shows(&program, "the password was not entered"));
}

/// The list with a browser of two processes, a system service and a game.
fn process_list() -> (Headless, Vec<ProcessId>) {
    let mut program = program();
    let id = ProcessId::current(std::process::id()).unwrap();
    let process = |name: &str, pid, load, own| Process {
        id: id.with_pid(pid),
        parent: 1,
        paused: false,
        user: Some(if own { 1000 } else { 0 }),
        nice: 0,
        name: name.into(),
        load: Some(load),
        memory: Some(3 << 28),
        own,
        runner: false,
        swap: None,
        disk: None,
        gpu: Vec::new(),
        gpu_memory: None,
        app: None,
    };
    let processes = vec![
        process("web", 901, 4.0, true),
        process("web", 902, 3.0, true),
        process("service", 903, 1.0, false),
        process("game", 904, 50.0, true),
    ];
    let ids = processes.iter().map(|process| process.id).collect();
    program.app.act(Action::Sample(Box::new(Snapshot {
        processes,
        ..Snapshot::default()
    })));
    click(&mut program, "Hardware");
    assert!(!program.app.state.shows_processes());
    assert!(!shows(&program, "End program"));
    click(&mut program, "Processes");
    assert!(program.app.state.shows_processes());
    (program, ids)
}

#[test]
fn pages_say_which_programs_use_a_part_and_what_it_is() {
    let mut program = list_with_apps();
    program.size = vec2(1280.0, 1500.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    let drive = |source: &str, point: &str| DriveInfo {
        drive: sysmon_scan::Drive {
            point: point.into(),
            kind: "ext4".into(),
            source: source.into(),
        },
        space: Some(sysmon_scan::Space {
            total: 100 << 30,
            used: 60 << 30,
            available: 35 << 30,
            read_only: false,
        }),
    };
    let drives = vec![
        drive("/dev/nvme0n1p2", "/"),
        drive("/dev/nvme0n1p2", "/home"),
        drive("/dev/sdb1", "/media/stick"),
    ];
    program.app.act(Action::Drives(drives));
    let gpu = busy_computer(3).gpus[0].id;
    let pages: [(Page, &[&str]); 4] = [
        (
            Page::Cpu,
            &[
                "Web Browser  57.0%",
                "4.80 GHz",
                "16.0 MB",
                "1 d 2 h 5 min",
                "2.5%",
            ],
        ),
        (
            Page::Disk("nvme0n1".into()),
            &[
                "Web Browser  1.9 MB/s",
                "SSD",
                "512.0 GB",
                "/  (ext4)  35.0 GB free of 100.0 GB",
            ],
        ),
        (Page::Network("enp5s0".into()), &["2.5 Gbit/s"]),
        (Page::Gpu(gpu), &["Web Browser  "]),
    ];
    for (page, parts) in pages {
        program.app.act(Action::SelectPage(page));
        program.wait();
        for part in parts {
            assert!(shows(&program, part), "{part}: {:?}", program.texts());
        }
        assert!(!shows(&program, "/media/stick"), "not on this disk");
        assert!(!shows(&program, "/home  "), "the same space again");
    }
    // Before anything is measured, its place is already there.
    program.app.act(Action::SelectPage(Page::Cpu));
    let empty = Snapshot::default();
    program.app.act(Action::Sample(Box::new(empty)));
    program.wait();
    assert!(shows(&program, "Programs that work the most"));
}

#[test]
fn the_memory_page_shows_who_uses_it_and_what_is_plugged_in() {
    let mut program = list_with_apps();
    program.size = vec2(1280.0, 1500.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    assert!(!program.app.state.shows_processes(), "that takes time");
    program.app.act(Action::SelectPage(Page::Memory));
    assert!(program.app.state.shows_processes());
    program.wait();
    for part in [
        "Web Browser  2.2 GB  14.1%",
        "service  768.0 MB  4.7%",
        "DIMM B",
        "Samsung",
        "M471A1K43DB1",
        "64.0 GB",
        "300.0 MB",
        "Swap traffic",
        "Programs wait for memory",
        "5.0%",
    ] {
        assert!(shows(&program, part), "{part}: {:?}", program.texts());
    }
    program.app.act(Action::SearchProcesses("web".into()));
    program
        .app
        .act(Action::ShowPrograms(crate::state::Kinds::Apps));
    program.app.act(Action::ShowSection(Section::Services));
    program.app.act(Action::Pause(true));
    click(&mut program, "Show all programs");
    assert!(program.app.state.paused, "nobody asked to go on");
    assert!(program.button("service").is_some(), "really all");
    assert_eq!(program.app.state.tab, Tab::Processes);
    assert_eq!(
        program.app.state.processes.sorting,
        crate::processes::Sorting::Memory
    );
}

#[test]
fn programs_are_sorted_and_searched() {
    let (mut program, _) = process_list();
    let height = |program: &Headless, name| program.button(name).unwrap().y;
    assert!(height(&program, "game") < height(&program, "web (2)"));
    click(&mut program, "Sort by Name");
    assert!(height(&program, "service") < height(&program, "web (2)"));
    click(&mut program, "Expand: web");
    assert!(program.button("Process 902").is_some());
    program.app.act(Action::SearchProcesses("GA".into()));
    program.wait();
    assert!(program.button("game").is_some() && program.button("web (2)").is_none());
}

/// The list with an app of three processes and a system service.
fn list_with_apps() -> Headless {
    let mut program = Headless::new(vec2(1280.0, 800.0), 1.0);
    program.app.find_apps = || Apps::with("org.Web", "web", "Web Browser");
    program.app.act(Action::SelectTab(Tab::Processes));
    let mut sample = busy_computer(3);
    sample.processes = process_list().0.app.state.snapshot.unwrap().processes;
    let helper = &mut sample.processes[3];
    helper.name = "helper".into();
    helper.app = Some("org.Web".into());
    helper.disk = Some(2e6);
    helper.gpu = vec![GpuShare {
        card: GpuId::default(),
        unit: "render".into(),
        load: 12.0,
    }];
    program.app.act(Action::Sample(Box::new(sample)));
    program.app.finish_jobs();
    program.wait();
    program
}

#[test]
fn an_administrator_can_look_but_changes_nothing() {
    let mut program = list_with_apps();
    program.app.state.only_show();
    program.wait();
    assert!(shows(&program, "SysMon was started as administrator"));
    program.app.act(Action::CloseTableMessage);
    let web = program.app.state.snapshot.as_ref().unwrap().processes[3].id;
    let state = &mut program.app.state;
    state.apply(Action::SelectProcess(Choice::One(web)));
    state.origin = Origin::Package(1);
    let service = crate::services::ServiceId {
        scope: crate::services::Scope::System,
        name: "cups.service".into(),
    };
    let actions = [
        Action::AskTrash(Tree::ROOT),
        Action::AskEnd,
        Action::AskRestart,
        Action::Control(Control::Pause),
        Action::AskDump,
        Action::AskOrder(service, Order::Stop),
        Action::SwitchLogin("web.desktop".into(), false),
        Action::SwitchShortcut(true),
        Action::ShowInFileManager(Tree::ROOT),
        Action::ShowProgramFile,
        Action::SearchProgram,
        Action::SearchWeb("web".into()),
        Action::PickFolder,
        Action::StartRecording,
        Action::ExportHistory,
        Action::AskDeleteHistory,
        Action::DeleteHistory,
        Action::TestWarning,
        Action::CheckUpdate(Asked::ByUser),
        Action::AskUpdate,
        Action::ConfirmUpdate,
    ];
    for (number, action) in actions.into_iter().enumerate() {
        state.apply(Action::CloseTableMessage);
        assert_eq!(state.apply(action), None, "action {number}");
        assert!(state.table_message.is_some(), "action {number}");
    }
    assert!(state.processes.ending.is_none() && !state.processes.controlling);
    // Settings count for this window only, and nothing is started or written.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    program.app.start_background = || panic!("started as administrator");
    program.app.use_settings(Some(file.clone()));
    program.app.act(Action::ChangeSettings(Settings {
        heat: true,
        history: true,
        ..program.app.state.settings
    }));
    program.app.finish_jobs();
    program.app.save_at_end();
    assert!(!file.exists() && program.app.state.settings.history);
    // It is said on every tab.
    program.app.act(Action::SelectTab(Tab::Disk));
    program.wait();
    assert!(shows(&program, "SysMon was started as administrator"));
}

#[test]
fn apps_come_first_with_everything_that_belongs_to_them() {
    let mut program = list_with_apps();
    assert!(shows(&program, "Apps (1)") && shows(&program, "Other programs (1)"));
    let height = |program: &Headless, name| program.button(name).unwrap().y;
    let app = program.button("Web Browser (3)").unwrap();
    assert!(app.y < height(&program, "service"));
    // The icon has its colour.
    let (x, y) = (app.x as usize, app.y as usize);
    let left = pixels(&program, 0..x, y..y + 1);
    assert!(left.contains(&Color32::RED));
    // The columns whose values are known, and only those.
    for column in ["Sort by Disk", "Sort by GPU"] {
        click(&mut program, column);
    }
    assert!(program.button("Sort by GPU memory").is_none());
    click(&mut program, "Expand: Web Browser");
    assert!(height(&program, "Process 901: web") > height(&program, "Process 904: helper"));
    click(&mut program, "Web Browser (3)");
    click(&mut program, "End program …");
    assert!(shows(&program, "End “Web Browser”?"));
    assert!(shows(&program, "Everything that was started from it"));
    click(&mut program, "Cancel");
    // A narrow window leaves columns out, but never the first two.
    program.size = vec2(480.0, 500.0);
    program.wait();
    assert!(program.button("Sort by Memory").is_some());
    assert!(program.button("Sort by GPU").is_none());
}

#[test]
fn the_column_that_sorts_is_brighter() {
    let mut program = list_with_apps();
    // A free spot of the line "service", right of the middle of each column.
    let brightness = |program: &Headless, column: &str| {
        let x = program.button(column).unwrap().x as usize;
        let y = program.button("service").unwrap().y as usize + 9;
        let color = pixels(program, x..x + 1, y..y + 1)[0];
        u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b())
    };
    for (chosen, other) in [("Name", "Disk"), ("Disk", "Name")] {
        let (chosen, other) = (format!("Sort by {chosen}"), format!("Sort by {other}"));
        click(&mut program, &chosen);
        program.app.state.processes.selected = None;
        program.frame(vec![egui::Event::PointerGone]);
        program.frame(Vec::new());
        assert!(
            brightness(&program, &chosen) > brightness(&program, &other),
            "{chosen}"
        );
    }
}

#[test]
fn the_list_uses_a_wide_window_up_to_its_right_edge() {
    let mut program = list_with_apps();
    let last = |program: &Headless| program.button("Sort by GPU").unwrap().x;
    for width in [1000.0, 1900.0] {
        program.size = vec2(width, 700.0);
        program.wait();
        // The middle of the last column.
        assert!(last(&program) > width - 100.0, "{width}");
    }
}

#[test]
fn a_program_is_ended_only_after_a_question() {
    let (mut program, ids) = process_list();
    click(&mut program, "End program …");
    assert!(!shows(&program, "End “"), "nothing is selected");
    click(&mut program, "service");
    assert!(shows(&program, "service: It belongs to the system"));
    click(&mut program, "End program …");
    assert!(!shows(&program, "End “"));

    click(&mut program, "web (2)");
    click(&mut program, "End program …");
    assert!(shows(&program, "End “web”?") && shows(&program, "2 processes: 901, 902"));
    program.key(Key::Enter);
    assert!(!shows(&program, "End “"), "the Enter key ends nothing");
    assert!(program.app.state.processes.ending.is_none());

    // From here on without the window, so that the test ends nothing real.
    let state = &mut program.app.state;
    state.apply(Action::AskEnd);
    let effect = state.apply(Action::ConfirmEnd);
    let [web, other, ..] = ids[..] else { panic!() };
    assert_eq!(effect, Some(Effect::EndProcesses(vec![web, other], false)));
    assert_eq!(state.apply(Action::ConfirmEnd), None, "only once");
    state.apply(Action::ProcessesEnded(Ended {
        remaining: vec![other],
        refused: false,
    }));
    program.wait();
    assert!(shows(&program, "“web” does not react"));
    let state = &mut program.app.state;
    let effect = state.apply(Action::ConfirmEnd);
    assert_eq!(effect, Some(Effect::EndProcesses(vec![other], true)));
    state.apply(Action::ProcessesEnded(Ended::default()));
    program.wait();
    assert!(shows(&program, "“web” was ended."));
}

#[test]
fn only_what_is_visible_can_be_ended() {
    let (mut program, ids) = process_list();
    click(&mut program, "Expand: web");
    click(&mut program, "Process 902");
    click(&mut program, "End program …");
    assert!(shows(&program, "End “Process 902 of web”?"));
    let ending = program.app.state.processes.ending.clone().unwrap();
    assert_eq!(ending.ids, [ids[1]]);
    click(&mut program, "Cancel");
    click(&mut program, "Collapse: web");
    assert_eq!(program.app.state.processes.selected, None);
    click(&mut program, "game");
    program.app.act(Action::SearchProcesses("web".into()));
    program.wait();
    click(&mut program, "End program …");
    assert!(!shows(&program, "End “"));
}

fn all_texts(program: &Headless) -> Vec<String> {
    program.texts().into_iter().map(str::to_owned).collect()
}

fn settings_group(program: &mut Headless, group: SettingsGroup) {
    program.app.act(Action::ShowSettings(group));
    program.wait();
}

#[test]
fn the_finer_settings_count_at_once() {
    let mut program = program();
    let mut snapshot = busy_computer(5);
    snapshot.gpus[0].temperature = Some(50.0);
    program.app.act(Action::Sample(Box::new(snapshot)));
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.wait();
    assert!(shows(&program, "50 °C"));
    click(&mut program, "Settings …");
    click(&mut program, "°F");
    click(&mut program, "125%");
    click(&mut program, "Measuring");
    click(&mut program, "Twice per second");
    click(&mut program, "5 minutes");
    let settings = program.app.state.settings;
    assert!(settings.fahrenheit);
    assert_eq!(
        (settings.size, settings.interval, settings.length),
        (125, 500, 5)
    );
    let minutes = std::time::Duration::from_secs(300);
    assert_eq!(program.app.state.history.length(), minutes);
    assert!(shows(&program, "122 °F"));

    let private = Settings {
        usage: false,
        ..settings
    };
    program.app.act(Action::ChangeSettings(private));
    program.wait();
    click(&mut program, "Usual settings …");
    click(&mut program, "Yes, bring them back");
    let usual = Settings {
        usage: false,
        ..Settings::default()
    };
    assert_eq!(program.app.state.settings, usual);
    assert!(shows(&program, "50 °C"));
}

#[test]
fn every_name_of_a_graph_hides_one() {
    let mut program = program();
    program.size = vec2(1280.0, 2500.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    for second in 1..4 {
        program
            .app
            .act(Action::Sample(Box::new(busy_computer(second))));
    }
    let gpu = GpuId::parse("0000:03:00.0").unwrap();
    // These need sensors, which this computer does not have.
    let unknown = [
        "Temperature",
        "Temperatures",
        "All temperatures",
        "Power",
        "Fans",
    ];
    for page in [
        Page::Overview,
        Page::Cpu,
        Page::Memory,
        Page::Disk("nvme0n1".into()),
        Page::Network("enp5s0".into()),
        Page::Gpu(gpu),
    ] {
        program.app.act(Action::SelectPage(page.clone()));
        for name in crate::graphs::names(&page).filter(|name| !unknown.contains(name)) {
            program.app.act(Action::ChangeSettings(Settings::default()));
            program.wait();
            let before = all_texts(&program);
            let settings = Settings {
                hidden: Default::default(),
                ..Settings::default()
            };
            let hidden = settings.hidden.with(&page, name, false);
            program
                .app
                .act(Action::ChangeSettings(Settings { hidden, ..settings }));
            program.wait();
            assert_ne!(before, all_texts(&program), "{page:?}: {name}");
        }
    }
    program.app.act(Action::ChangeSettings(Settings::default()));
    program
        .app
        .act(Action::SelectPage(Page::Network("enp5s0".into())));
    program.wait();
    click(&mut program, "Graphs …");
    let tick = program.tick("Send").unwrap();
    program.click(tick);
    let hidden = program.app.state.settings.hidden;
    assert_eq!(hidden.texts(), ["Network: Send"]);
}

#[test]
fn the_own_limit_for_heat() {
    let sys = tempfile::tempdir().unwrap();
    let chip = sys.path().join("class/hwmon/hwmon9");
    fs::create_dir_all(&chip).unwrap();
    for (file, text) in [
        ("name", "amdgpu"),
        ("temp1_input", "70000"),
        ("temp1_label", "edge"),
        ("temp2_input", "95000"),
        ("temp2_label", "junction"),
        ("temp2_crit", "110000"),
    ] {
        fs::write(chip.join(file), text).unwrap();
    }
    let mut reader = Reader::new(Roots {
        proc: sys.path().join("proc"),
        sys: sys.path().into(),
        ..Roots::default()
    });
    let sample = reader.sample(Duration::ZERO);
    let hot = |limit| {
        let parts = crate::heat::hot_parts(&sample, limit).into_iter();
        parts.map(|part| part.value).collect::<Vec<_>>()
    };
    assert_eq!(hot(Some(65)), ["70 °C"]);
    assert!(hot(Some(90)).is_empty(), "the junction is always hotter");
    assert!(hot(None).is_empty());
}

#[test]
fn a_pause_misses_no_peak_and_ends_in_lists_that_are_read_again() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sys = tempfile::tempdir().unwrap();
    let mut reader = laptop(&sys);
    let mut sample = |value: f64, paused| {
        program.app.act(Action::Pause(paused));
        let file = sys.path().join("class/hwmon/hwmon0/temp1_input");
        fs::write(file, (value * 1000.0).to_string()).unwrap();
        let sample = reader.sample(Duration::ZERO);
        let main = crate::history::cpu_temperature(&sample.sensors)
            .unwrap()
            .clone();
        program.app.act(Action::Sample(Box::new(sample)));
        program.app.state.range(&main).max
    };
    assert_eq!(sample(50.0, false), 50.0);
    assert_eq!(sample(95.0, true), 95.0);
    program.app.act(Action::SelectTab(Tab::Processes));
    program.app.act(Action::Pause(true));
    program.app.act(Action::ShowSection(Section::Services));
    assert!(!program.app.state.paused);
}

#[test]
fn values_can_stand_still() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sample = |program: &mut Headless, second| {
        program
            .app
            .act(Action::Sample(Box::new(busy_computer(second))));
        program.wait();
    };
    sample(&mut program, 1);
    click(&mut program, "Record");
    click(&mut program, "Pause values");
    sample(&mut program, 2);
    let time = |program: &Headless| program.app.state.snapshot.as_ref().unwrap().time.as_secs();
    assert_eq!(time(&program), 1);
    let Recording::Running(table) = &program.app.state.recording else {
        panic!("no recording");
    };
    assert_eq!(table.len(), 1, "goes on");
    click(&mut program, "Continue values");
    sample(&mut program, 3);
    assert_eq!(time(&program), 3);
    // Without programs there would be nothing to look at.
    program.app.act(Action::Pause(true));
    program.app.act(Action::SelectTab(Tab::Processes));
    assert!(!program.app.state.paused);
}

/// Presses a key.
fn press(program: &mut Headless, key: egui::Key, modifiers: egui::Modifiers) {
    program.input([true, false].map(|pressed| Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }));
}

#[test]
fn keys_change_the_tab_and_find_the_search() {
    use egui::{Key, Modifiers};
    let mut program = process_list().0;
    program.app.act(Action::SelectTab(Tab::Disk));
    program.wait();
    press(&mut program, Key::Tab, Modifiers::CTRL);
    assert_eq!(program.app.state.tab, Tab::Hardware);
    let back = Modifiers::CTRL | Modifiers::SHIFT;
    press(&mut program, Key::Tab, back);
    press(&mut program, Key::Tab, back);
    assert_eq!(program.app.state.tab, Tab::Handbook, "around the end");
    press(&mut program, Key::Tab, back);
    assert_eq!(program.app.state.tab, Tab::Processes);

    press(&mut program, Key::F, Modifiers::CTRL);
    program.input([Event::Text("ga".into())]);
    assert_eq!(program.app.state.processes.search, "ga");
    // While typing this key only changes the text.
    let place = program.text("game").unwrap();
    program.app.act(Action::SearchProcesses("ga".into()));
    press(&mut program, Key::Delete, Modifiers::NONE);
    assert!(program.app.state.processes.ending.is_none());
    program.click(place);
    press(&mut program, Key::Delete, Modifiers::NONE);
    assert!(program.app.state.processes.ending.is_some(), "asks");
    // The question comes first.
    press(&mut program, Key::Tab, Modifiers::CTRL);
    assert_eq!(program.app.state.tab, Tab::Processes);
}

#[test]
fn delete_is_only_for_what_is_on_the_screen() {
    let (home, dir) = (tempfile::tempdir().unwrap(), folder());
    let mut program = scanned(&dir);
    set_trash(&mut program, &home, "true");
    click(&mut program, "notes.txt");
    program.key(Key::Delete);
    wait_for_jobs(&mut program);
    assert!(program.app.state.trash.take().is_some(), "asks");
    let tree = &program.app.state.view.as_ref().unwrap().scan.tree;
    let films = tree.children(sysmon_scan::Tree::ROOT);
    let films = *films.iter().find(|n| tree.name(**n) == "films").unwrap();
    for leave in [Action::ZoomTo(films), Action::ShowList(Listing::Largest)] {
        program.app.act(Action::ZoomUp);
        program.app.act(Action::Select(films));
        program.app.act(leave);
        program.key(Key::Delete);
        assert!(program.app.state.trash.is_none());
    }
}

#[test]
fn the_mini_window_shows_every_part() {
    let mut program = Headless::new(vec2(250.0, 330.0), 1.0);
    program.app.state.mini = true;
    program.app.open_window = |options| {
        assert!(options.is_empty());
        Err(std::io::Error::other("no desktop"))
    };
    program.wait();
    assert!(shows(&program, "Reading the sensors"));
    program.commands.clear();
    program.app.act(Action::Sample(Box::new(busy_computer(1))));
    program.wait();
    for part in ["CPU", "Memory", "Disk (nvme0n1)", "GPU"] {
        assert!(program.button(part).is_some(), "{part}");
    }
    assert!(program.button("Overview").is_none());
    let sizes = |program: &Headless| {
        let sizes = program.commands.iter();
        sizes
            .filter(|c| matches!(c, egui::ViewportCommand::InnerSize(_)))
            .count()
    };
    program.app.act(Action::Sample(Box::new(busy_computer(2))));
    program.wait();
    assert_eq!(sizes(&program), 1, "the user can change it afterwards");

    let on_top = egui::ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop);
    assert!(program.commands.contains(&on_top));
    program.click(program.tick("On top").unwrap());
    assert!(!program.app.state.settings.mini_on_top);
    let normal = egui::ViewportCommand::WindowLevel(egui::WindowLevel::Normal);
    assert!(program.commands.contains(&normal));
    click(&mut program, "Open SysMon");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "no desktop"));
}

#[test]
fn the_icon_is_only_switched_on_where_there_is_a_place_for_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut program = program();
    program.app.start_background = || Ok(());
    program.app.check_icon = || Err(std::io::Error::other("no place"));
    program
        .app
        .use_settings(Some(dir.path().join("settings.json")));
    click(&mut program, "Settings …");
    program.app.finish_jobs();
    click(&mut program, "Windows and keys");
    program.click(program.tick("Icon beside the clock").unwrap());
    program.app.finish_jobs();
    program.wait();
    assert!(program.app.state.settings.icon);
    assert!(shows(&program, "no place"));
    // The small display starts all the same.
    program.app.start_overlay = || Err(std::io::Error::other("was started"));
    click(&mut program, "Top left");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "was started"));
}

#[test]
fn warnings_can_be_switched_off() {
    let mut program = program();
    click(&mut program, "Settings …");
    click(&mut program, "Warnings");
    assert!(program.app.state.settings.warns());
    let kind = |program: &mut Headless, label| {
        let place = program.text(label).unwrap();
        program.click(place);
    };
    kind(&mut program, "Something is too hot");
    let settings = program.app.state.settings;
    assert_eq!(
        settings,
        Settings {
            heat: false,
            ..Settings::default()
        }
    );
    kind(&mut program, "Warn me, also when SysMon is closed");
    assert!(!program.app.state.settings.warns());
    let report = Action::SettingsReport(Err("no room".into()));
    program.app.act(report);
    program.wait();
    assert!(shows(&program, "no room"));
    click(&mut program, "Close");
    assert!(program.app.state.settings_window.is_none());

    click(&mut program, "Settings …");
    click(&mut program, "Timesaver");
    kind(&mut program, "Let Timesaver measure SysMon");
    assert!(!program.app.state.settings.timesaver);

    click(&mut program, "Windows and keys");
    click(&mut program, "Top right");
    assert_eq!(program.app.state.settings.overlay, Some(Corner::TopRight));
    click(&mut program, "Off");
    assert_eq!(program.app.state.settings.overlay, None);

    let state = &mut program.app.state;
    let before = state.settings;
    let effect = state.apply(Action::ChangeSettings(Settings::default()));
    assert_eq!(
        effect,
        Some(Effect::SaveSettings(before, Settings::default()))
    );
}

#[test]
fn settings_are_kept_and_shared_between_windows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config/settings.json");
    let window = || {
        let mut program = program();
        program.app.start_background = || Err(std::io::Error::other("started"));
        program.app.use_settings(Some(file.clone()));
        program.app.finish_jobs();
        program
    };
    let message = |program: &Headless| match &program.app.state.settings_window.as_ref()?.message {
        Some(Err(text)) => Some(text.clone()),
        _ => None,
    };
    let (mut first, mut second) = (window(), window());
    let off = Settings {
        warn: false,
        history: false,
        usage: false,
        ..Settings::default()
    };
    first.app.act(Action::OpenSettings);
    let quiet = Settings {
        warn: false,
        ..Settings::default()
    };
    first.app.act(Action::ChangeSettings(quiet));
    first.app.finish_jobs();
    assert!(message(&first).is_some(), "still needed for the history");
    first.app.act(Action::OpenSettings);
    first.app.act(Action::ChangeSettings(off));
    first.app.finish_jobs();
    assert_eq!(Settings::load(&file), off);
    assert_eq!(message(&first), None, "nothing to start");

    // The other window learns of it before anything can be changed there.
    assert!(second.app.state.settings.warns());
    second.app.act(Action::OpenSettings);
    second.app.finish_jobs();
    assert_eq!(second.app.state.settings, off);
    assert_eq!(window().app.state.settings, off);

    second.app.act(Action::ChangeSettings(Settings::default()));
    second.app.finish_jobs();
    assert!(message(&second).unwrap().contains("started"));
    assert!(Settings::load(&file).warns());
}

#[test]
fn settings_that_cannot_be_saved_are_tried_again() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("config"), "a file, not a folder").unwrap();
    let mut program = program();
    program.app.start_background = || Ok(());
    program
        .app
        .use_settings(Some(dir.path().join("config/settings.json")));
    program.app.act(Action::OpenSettings);
    let off = Settings {
        warn: false,
        ..Settings::default()
    };
    program.app.act(Action::ChangeSettings(off));
    program.app.finish_jobs();
    assert_eq!(program.app.state.settings, off, "it still counts here");
    program.wait();
    assert!(shows(&program, "could not be saved"));
    fs::remove_file(dir.path().join("config")).unwrap();
    program.app.retry_settings(Duration::ZERO);
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "The settings are saved now."));
    assert_eq!(
        Settings::load(&dir.path().join("config/settings.json")),
        off
    );
}

#[test]
fn the_largest_files_are_listed_from_everywhere() {
    let dir = folder();
    let mut program = scanned(&dir);
    assert!(program.button("a.mkv").is_none());
    click(&mut program, "Largest files");
    let height = |program: &Headless, name: &str| program.button(name).unwrap().y;
    assert!(height(&program, "a.mkv") < height(&program, "notes.txt"));
    assert!(program.button("films/").is_none());
    click(&mut program, "a.mkv");
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.scan.tree.name(view.selected.unwrap()), "a.mkv");
    // The filter counts here, too.
    click(&mut program, "Documents");
    assert!(program.button("a.mkv").is_none());
    assert!(program.button("notes.txt").is_some());
}

#[test]
fn duplicates_are_found_and_the_last_copy_leaves_the_list() {
    let dir = folder();
    let copy = dir.path().join("copy.mkv");
    fs::copy(dir.path().join("films/old/a.mkv"), &copy).unwrap();
    let mut program = scanned(&dir);
    click(&mut program, "Duplicates");
    assert!(program.button("a.mkv").is_none(), "only after a click");
    click(&mut program, "Look for duplicates");
    program.app.finish_duplicates();
    program.wait();
    assert!(shows(&program, "2 times the same"));
    assert!(program.button("a.mkv").is_some());

    // One of them goes to the trash.
    let home = tempfile::tempdir().unwrap();
    set_trash(
        &mut program,
        &home,
        &format!("mv \"$1\" {}", home.path().display()),
    );
    let place = program.button("copy.mkv").unwrap();
    program.right_click(place);
    click(&mut program, "Move to trash …");
    program.app.finish_jobs();
    program.wait();
    click(&mut program, "Move to trash");
    program.app.finish_jobs();
    program.wait();
    assert!(!copy.exists());
    assert!(program.button("a.mkv").is_none(), "no longer a duplicate");
    assert!(shows(&program, "No two files here"));
}

#[test]
fn a_new_scan_ends_the_search_for_duplicates() {
    let dir = folder();
    let mut program = scanned(&dir);
    program.app.act(Action::ShowList(Listing::Duplicates));
    program.app.act(Action::FindDuplicates);
    let old = program.app.state.view.as_ref().unwrap().generation;
    program.app.act(Action::ScanFolder(dir.path().into()));
    program.wait();
    let late = Found::default();
    program.app.act(Action::DuplicatesFound(old, late));
    program.wait();
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.duplicates, Search::NotStarted);
    click(&mut program, "Duplicates");
    click(&mut program, "Look for duplicates");
    program.app.act(Action::CancelDuplicates);
    program.wait();
    assert!(program.button("Look for duplicates").is_some());
}

#[test]
fn a_recording_is_only_gone_when_it_is_saved_or_discarded() {
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sample = |program: &mut Headless, second| {
        program
            .app
            .act(Action::Sample(Box::new(busy_computer(second))));
        program.wait();
    };
    sample(&mut program, 1);
    click(&mut program, "Record");
    for second in 2..64 {
        sample(&mut program, second);
    }
    assert!(shows(&program, "0:01:02"));
    // An update would close the window.
    program.app.state.update = Update::Ready(Package::empty());
    program.app.act(Action::CloseTableMessage);
    assert!(matches!(program.app.state.update, Update::Ready(_)));
    program.wait();
    assert!(shows(&program, "The update waits"));
    program.app.state.update = Update::None;

    program.app.save_table = |table| {
        assert_eq!(table.len(), 62);
        Saved::Failed(table, "no room".into())
    };
    click(&mut program, "Stop and save …");
    program.app.finish_jobs();
    sample(&mut program, 64);
    assert!(shows(&program, "no room"));
    assert!(shows(&program, "(0:01:02) is not saved yet"));

    program.app.save_table = Saved::Cancelled;
    click(&mut program, "Save …");
    program.app.finish_jobs();
    program.wait();
    assert!(!shows(&program, "no room"));
    assert!(shows(&program, "not saved yet"));

    program.app.save_table = |_| Saved::Yes("/home/me/values.csv".into());
    click(&mut program, "Save …");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Saved as /home/me/values.csv"));
    click(&mut program, "Record");
    sample(&mut program, 65);
    assert!(shows(&program, "0:00:01"), "starts from the beginning");
}

#[test]
fn a_recording_ends_after_a_day() {
    let mut state = crate::state::State::new(None);
    state.apply(Action::StartRecording);
    let sample = |second| {
        Action::Sample(Box::new(Snapshot {
            time: Duration::from_secs(second),
            ..Snapshot::default()
        }))
    };
    for second in 1..24 * 60 * 60 {
        assert_eq!(state.apply(sample(second)), None);
    }
    let end = state.apply(sample(24 * 60 * 60));
    assert!(matches!(end, Some(Effect::SaveRecording(table)) if table.len() == 24 * 60 * 60));
}

#[test]
fn the_values_of_the_last_days_can_be_saved_and_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut program = program();
    program.app.archive = Some(dir.path().into());
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::Sample(Box::new(busy_computer(1))));
    program.wait();
    program.app.save_table = |table| {
        assert_eq!(table.len(), 1);
        Saved::Yes("days.csv".into())
    };
    let save = |program: &mut Headless| {
        click(program, "Save the last days …");
        program.app.finish_jobs();
        program.wait();
    };
    save(&mut program);
    assert!(shows(&program, "there are none yet"));

    let mut archive = Archive::new(dir.path().into());
    let values = crate::table::measure(&busy_computer(1));
    archive.add(crate::table::now(), values).unwrap();
    archive.finish().unwrap();
    save(&mut program);
    assert!(shows(&program, "Saved as days.csv"));

    click(&mut program, "Settings …");
    settings_group(&mut program, SettingsGroup::Kept);
    click(&mut program, "Delete the kept values …");
    click(&mut program, "Keep them");
    program.app.act(Action::DeleteHistory);
    program.app.finish_jobs();
    assert_eq!(
        dir.path().read_dir().unwrap().count(),
        1,
        "only after a yes"
    );
    click(&mut program, "Delete the kept values …");
    click(&mut program, "Delete");
    program.app.finish_jobs();
    let kept = |entry: std::io::Result<std::fs::DirEntry>| entry.unwrap().file_name() != "deleted";
    assert!(!dir.path().read_dir().unwrap().any(kept));
}

#[test]
fn the_small_display_starts_when_it_is_switched_on() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let mut program = program();
    program.app.start_background = || Ok(());
    program.app.start_overlay = || Err(std::io::Error::other("no X11"));
    program.app.use_settings(Some(file.clone()));
    program.app.act(Action::OpenSettings);
    let mut settings = Settings {
        memory: false,
        ..Settings::default()
    };
    program.app.act(Action::ChangeSettings(settings));
    program.app.finish_jobs();
    program.wait();
    assert!(!shows(&program, "no X11"));
    settings.overlay = Some(Corner::BottomLeft);
    program.app.act(Action::ChangeSettings(settings));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(
        &program,
        "Saved, but the small display could not be started (no X11)"
    ));
    assert_eq!(Settings::load(&file), settings);
}

#[test]
fn the_handbook_can_be_read_and_searched() {
    let mut program = program();
    click(&mut program, "Hardware");
    program.app.act(Action::Sample(Box::new(busy_computer(3))));
    program.app.act(Action::SelectPage(Page::Memory));
    program.wait();
    click(&mut program, "?");
    assert_eq!(program.app.state.tab, Tab::Handbook);
    assert!(shows(&program, "What is swap?"), "{:?}", program.texts());
    click(&mut program, "First steps");
    assert!(shows(&program, "Moving the window"));

    program.app.act(Action::SearchHandbook("dust".into()));
    program.wait();
    assert!(shows(&program, "If something is red"));
    assert!(program.text("First steps").is_none(), "only what was found");
    program.app.act(Action::SearchHandbook("nonsense".into()));
    program.wait();
    assert!(shows(&program, "No chapter has these words."));
    program.app.act(Action::SearchHandbook(String::new()));
    program.app.act(Action::ReadChapter("battery"));
    program.size = vec2(1280.0, 1200.0);
    program.wait();
    click(&mut program, "Next: Processes");
    assert!(shows(&program, "Ending a program"));
}

#[test]
fn the_settings_can_be_closed_in_the_smallest_window() {
    let mut program = Headless::new(vec2(640.0, 400.0), 1.0);
    click(&mut program, "Settings …");
    assert!(program.button("Close").unwrap().y < 395.0);
}

#[test]
fn the_window_has_its_own_buttons() {
    use egui::ViewportCommand::{BeginResize, Close, Decorations, Maximized, Minimized, StartDrag};
    let mut program = Headless::new(vec2(1000.0, 600.0), 1.0);
    let orders = |program: &mut Headless| std::mem::take(&mut program.commands);
    orders(&mut program);
    click(&mut program, "Minimize the window");
    click(&mut program, "Maximize the window");
    click(&mut program, "Close the window");
    assert_eq!(
        orders(&mut program),
        [Minimized(true), Maximized(true), Close]
    );

    let press = |pos, pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let handle = program.text("Settings …").unwrap() - vec2(120.0, 0.0);
    let twice = [true, false, true, false].map(|pressed| press(handle, pressed));
    program.input([Event::PointerMoved(handle)]);
    program.input(twice);
    assert_eq!(orders(&mut program), [Maximized(true)]);

    // The system keeps the release of the mouse for itself.
    let drag = |from: egui::Pos2, way| {
        let to = Event::PointerMoved(from + way);
        [Event::PointerMoved(from), press(from, true), to]
    };
    program.input(drag(handle, vec2(20.0, 5.0)));
    assert_eq!(orders(&mut program), [StartDrag]);
    program.input(drag(egui::pos2(500.0, 598.0), vec2(0.0, 9.0)));
    let south = BeginResize(egui::ResizeDirection::South);
    assert_eq!(orders(&mut program), std::slice::from_ref(&south));
    click(&mut program, "Hardware");
    assert_eq!(program.app.state.tab, Tab::Hardware, "the next click works");

    program.size = vec2(1000.0, 900.0);
    program.wait();
    click(&mut program, "Settings …");
    let switch = program.text("Title bar of the system").unwrap();
    program.click(switch);
    orders(&mut program);
    program.click(switch);
    assert_eq!(orders(&mut program), [Decorations(false)]);
    // The window also obeys while a question is open.
    program.input(drag(handle, vec2(20.0, 5.0)));
    program.input(drag(egui::pos2(500.0, 898.0), vec2(0.0, 9.0)));
    click(&mut program, "Close the window");
    assert_eq!(orders(&mut program), [StartDrag, south, Close]);
    assert!(program.app.state.settings_window.is_some());
    program.click(switch);
    click(&mut program, "Close");
    assert_eq!(orders(&mut program), [Decorations(true)]);
    assert!(program.button("Close the window").is_none());
}

#[test]
fn closing_the_window_asks_about_a_recording() {
    let mut program = program();
    program.app.close_requested();
    assert!(!program.app.state.closing, "nothing to lose");
    program.app.act(Action::StartRecording);
    program.app.act(Action::Sample(Box::new(busy_computer(1))));
    program.app.close_requested();
    program.wait();
    assert!(shows(&program, "Close without saving"));
    program.key(Key::Enter);
    assert!(!shows(&program, "Close without saving"));
    assert!(matches!(program.app.state.recording, Recording::Running(_)));
    program.app.close_requested();
    let effect = program.app.state.apply(Action::CloseAnyway);
    assert_eq!(effect, Some(Effect::CloseWindow));
    program.app.close_requested();
    assert!(!program.app.state.closing);
}

#[test]
fn the_last_copy_is_not_trashed_as_a_duplicate() {
    let dir = folder();
    let copy = dir.path().join("copy.mkv");
    let original = dir.path().join("films/old/a.mkv");
    fs::copy(&original, &copy).unwrap();
    let mut program = scanned(&dir);
    click(&mut program, "Duplicates");
    click(&mut program, "Look for duplicates");
    program.app.finish_duplicates();
    program.wait();
    // Changed by another program after the search.
    fs::write(&original, "another film").unwrap();
    let home = tempfile::tempdir().unwrap();
    set_trash(&mut program, &home, "exit 1");
    let place = program.button("copy.mkv").unwrap();
    program.right_click(place);
    click(&mut program, "Move to trash …");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "may be the only one"));
    assert!(program.app.state.trash.is_none());
    assert!(copy.exists());

    // The same if it happens while the question is open.
    fs::copy(&copy, &original).unwrap();
    program.app.act(Action::FindDuplicates);
    program.app.finish_duplicates();
    program.wait();
    let place = program.button("copy.mkv").unwrap();
    program.right_click(place);
    click(&mut program, "Move to trash …");
    program.app.finish_jobs();
    program.wait();
    fs::remove_file(&original).unwrap();
    set_trash(&mut program, &home, "rm -- \"$1\"");
    click(&mut program, "Move to trash");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "may be the only one"));
    assert!(copy.exists());
}

#[test]
fn experts_see_more_of_a_program_and_can_save_its_memory() {
    let mut program = list_with_apps();
    let ids: Vec<_> = {
        let snapshot = program.app.state.snapshot.as_ref().unwrap();
        snapshot
            .processes
            .iter()
            .map(|process| process.id)
            .collect()
    };
    let own = ProcessId::current(std::process::id()).unwrap();
    let more = || {
        let mut insight = Insight::read(&[own]);
        insight.threads.truncate(1);
        insight.threads[0].state = 'S';
        insight.threads[0].waits_in = Some("futex_wait_queue".into());
        insight.libraries = [Library {
            path: "/usr/lib/old.so".into(),
            replaced: true,
        }]
        .into();
        Box::new(More {
            details: Details::default(),
            insight: Some(insight),
            source: Some(Source {
                program: "/usr/bin/web".into(),
                text: Some("web 1.0".into()),
            }),
        })
    };
    let read = |program: &mut Headless, choice: Choice| {
        program.app.act(Action::SelectProcess(choice.clone()));
        program.app.finish_jobs();
        program.app.act(Action::DetailsRead(choice, more()));
        program.wait();
    };
    read(&mut program, Choice::One(ids[0]));
    assert!(shows(&program, "web 1.0"));
    assert!(!shows(&program, "another thread") && !shows(&program, "Threads"));
    assert!(program.button("Save the memory …").is_none());

    program.app.state.settings.expert = true;
    program.wait();
    assert!(shows(
        &program,
        "waits for another thread (futex_wait_queue)"
    ));
    assert!(shows(&program, "Some libraries were updated"));
    let libraries = program.text("Loaded libraries (1)").unwrap();
    program.click(libraries);
    assert!(shows(&program, "/usr/lib/old.so  (old version)"));

    // Nothing is saved before a yes.
    program.app.save_dump = |_, name, _| {
        assert_eq!(name, "web");
        Ok(Some("/home/a/web.core".into()))
    };
    let effect = program.app.state.apply(Action::AskDump);
    assert_eq!(effect, Some(Effect::CheckDump(ids[0])));
    program.app.act(Action::ConfirmDump);
    program.app.act(Action::DumpChecked(Ok(Some(3 << 30))));
    program.wait();
    assert!(shows(&program, "about 3.0 GB") && shows(&program, "passwords"));
    program.key(Key::Enter);
    program.app.finish_jobs();
    assert!(program.app.state.processes.dump.is_none());
    assert!(program.app.state.processes.message.is_none());

    program.app.state.apply(Action::AskDump);
    program.app.act(Action::DumpChecked(Ok(Some(1))));
    program.wait();
    click(&mut program, "Choose where to save it …");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Saved as /home/a/web.core"));

    program.app.state.apply(Action::AskDump);
    program.app.act(Action::DumpChecked(Ok(None)));
    program.wait();
    assert!(shows(&program, "asks for your password"));
    program.app.act(Action::CancelDump);
    let state = &mut program.app.state;
    state.apply(Action::AskDump);
    state.apply(Action::DumpChecked(Ok(Some(1))));
    let save = Effect::SaveDump(ids[0], "web".into());
    assert_eq!(state.apply(Action::ConfirmDump), Some(save));
    // It can be cancelled whatever is chosen and switched meanwhile.
    state.apply(Action::DeselectProcess);
    state.settings.expert = false;
    program.wait();
    assert!(shows(&program, "Saving the memory of “web”") && program.button("Cancel").is_some());
    let state = &mut program.app.state;
    state.settings.expert = true;
    state.apply(Action::SelectProcess(Choice::One(ids[0])));
    assert_eq!(state.apply(Action::CancelDump), Some(Effect::StopDump));
    state.apply(Action::DumpDone(Ok(None)));
    assert!(state.processes.dump.is_none());

    program.app.state.apply(Action::AskDump);
    program
        .app
        .act(Action::DumpChecked(Err("only an administrator".into())));
    program.wait();
    assert!(shows(&program, "only an administrator"));
    // A program of several processes has more than one memory.
    program.app.state.processes.dump = None;
    program
        .app
        .act(Action::SelectProcess(Choice::Program(ProgramKey::App(
            "org.Web".into(),
        ))));
    assert_eq!(program.app.state.apply(Action::AskDump), None);
}

/// Looks at a real program: `EXPERT=<process number> GRAPHS=<folder>`.
#[test]
#[ignore = "for looking at pictures and at a dump of a real program"]
fn expert_pictures() {
    let folder = std::path::PathBuf::from(std::env::var_os("GRAPHS").unwrap());
    let pid = std::env::var("EXPERT").unwrap().parse().unwrap();
    let id = ProcessId::current(pid).unwrap();
    let mut program = list_with_apps();
    program.size = vec2(1280.0, 1000.0);
    program.app.state.settings.expert = true;
    let process = &mut program.app.state.snapshot.as_mut().unwrap().processes[0];
    process.id = id;
    program.app.act(Action::SelectProcess(Choice::One(id)));
    program.app.finish_jobs();
    program.wait();
    for name in ["Loaded libraries (", "Threads ("] {
        let texts = program.texts();
        let title = texts
            .iter()
            .find(|text| text.starts_with(name))
            .unwrap()
            .to_string();
        let place = program.text(&title).unwrap();
        program.click(place);
    }
    crate::cli::save(&program.screenshot(), &folder.join("e-inside.png")).unwrap();
    program.app.act(Action::AskDump);
    program.app.finish_jobs();
    program.wait();
    crate::cli::save(&program.screenshot(), &folder.join("e-dump.png")).unwrap();
    program.app.act(Action::CancelDump);
    program.app.state.apply(Action::AskDump);
    program.app.act(Action::DumpChecked(Ok(None)));
    program.wait();
    crate::cli::save(&program.screenshot(), &folder.join("e-password.png")).unwrap();
    crate::dump::write(id, &folder.join("e.core"), &crate::dump::Stop::default()).unwrap();
}

#[test]
fn a_program_is_changed_with_the_buttons_beside_the_list() {
    let mut program = list_with_apps();
    assert!(!shows(&program, "Running for") && program.button("Pause").is_none());
    click(&mut program, "service");
    assert!(shows(&program, "It belongs to the system"));
    assert!(
        program.button("Pause").is_none(),
        "not for programs of others"
    );
    click(&mut program, "Web Browser (3)");
    program.app.finish_jobs();
    let details = Details {
        command: Some("/usr/bin/web --new".into()),
        cores: (0..16).collect(),
        threads: Some(42),
        connections: [Connection {
            local: "10.0.0.2:4000".parse().unwrap(),
            remote: Some("93.184.216.34:443".parse().unwrap()),
            udp: false,
        }]
        .into(),
        ..Details::default()
    };
    let choice = program.app.state.processes.selected.clone().unwrap();
    program.app.act(Action::DetailsRead(
        choice.clone(),
        Box::new(More {
            details: details.clone(),
            ..More::default()
        }),
    ));
    program.wait();
    assert!(shows(&program, "/usr/bin/web --new") && shows(&program, "CPU  57.0%"));
    let connections = program.text("Connections (1)").unwrap();
    program.click(connections);
    assert!(shows(&program, "93.184.216.34:443  (TCP)"));

    let state = &mut program.app.state;
    let effect = state.apply(Action::Control(Control::Pause));
    let Some(Effect::ControlProcesses(ids, Control::Pause)) = effect else {
        panic!("{effect:?}");
    };
    assert_eq!(ids.len(), 3);
    let again = state.apply(Action::Control(Control::Pause));
    assert_eq!(again, None, "one after the other");
    let failed = Err("Linux did not allow this.".to_owned());
    let read = state.apply(Action::Controlled(failed));
    assert!(matches!(read, Some(Effect::ReadDetails(..))));
    let sample = state.snapshot.as_mut().unwrap();
    for process in &mut sample.processes {
        process.paused = true;
        process.nice = 10;
    }
    // An answer for something else is not shown.
    let other = Choice::One(ids[0]);
    state.apply(Action::DetailsRead(other, Box::default()));
    assert_eq!(state.processes.details, Some(details));
    program.wait();
    assert!(shows(&program, "Linux did not allow this."));
    for button in ["Continue", "Usual priority …", "Saver mode"] {
        assert!(program.button(button).is_some(), "{button}");
    }
    let state = &mut program.app.state;
    state.apply(Action::SelectProcess(Choice::One(ids[1])));
    assert_eq!(state.processes.details, None, "of the one before");
    click(&mut program, "Hide details");
    assert!(program.button("Continue").is_none());
}

#[test]
fn the_tree_can_be_opened_and_closed() {
    let mut program = list_with_apps();
    let sample = program.app.state.snapshot.as_mut().unwrap();
    sample.processes[3].parent = 901;
    program.app.act(Action::ShowTree(true));
    program.wait();
    assert!(program.button("helper  904").is_some());
    click(&mut program, "helper  904");
    assert!(program.app.state.processes.selected.is_some());
    click(&mut program, "Collapse: web");
    assert!(program.button("helper  904").is_none());
    assert!(
        program.app.state.processes.selected.is_none(),
        "it is hidden"
    );
    assert!(program.button("web  901  (+1)").is_some());
    // In a small window the details are below the list.
    program.size = vec2(640.0, 480.0);
    program.wait();
    click(&mut program, "web  901  (+1)");
    assert!(program.button("Pause").is_some());
    assert!(shows(&program, "web and 1 below it"));
    assert_eq!(
        program.app.state.chosen().len(),
        2,
        "all that the line shows"
    );
}

/// Some programs that start after logging in, and where they are.
fn login_folder() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    Folders::below(dir.path());
    for (file, name, more) in [
        (
            "own/autostart/cloud",
            "Cloud Storage",
            "Comment=Keeps your files up to date",
        ),
        ("own/autostart/chat", "Chat", "Hidden=true"),
        ("shared/updates", "Software Updates", "NoDisplay=true"),
        (
            "shared/keys",
            "Password Keeper",
            "X-GNOME-Autostart-Phase=PreDisplayServer",
        ),
    ] {
        let text = format!("[Desktop Entry]\nName={name}\nExec=/usr/bin/x --start\n{more}\n");
        fs::write(dir.path().join(format!("{file}.desktop")), text).unwrap();
    }
    dir
}

#[test]
fn a_program_is_kept_from_starting_after_logging_in() {
    let dir = login_folder();
    let mut program = list_with_apps();
    program.app.login = Some(Folders::below(dir.path()));
    program.app.act(Action::ShowSection(Section::Login));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Your programs (2)") && shows(&program, "Keeps your files"));
    assert!(shows(&program, "Needed by the desktop (1)"));
    let state = |program: &Headless| -> Vec<_> {
        let entries = program.app.state.system.login.as_ref().unwrap().iter();
        entries
            .map(|entry| (entry.name.clone(), entry.on))
            .collect()
    };
    let before = state(&program);
    assert_eq!(before[1], ("Cloud Storage".into(), true));
    let file = "cloud.desktop".to_owned();
    program.app.act(Action::SwitchLogin(file, false));
    program.app.finish_jobs();
    assert_eq!(state(&program)[1], ("Cloud Storage".into(), false));
    assert!(program.app.state.system.working.is_none());
    // A problem is told.
    program
        .app
        .act(Action::SwitchLogin("gone/x.desktop".into(), true));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "This could not be changed"));
}

fn some_services() -> Vec<Service> {
    vec![
        Service::with("backup.service", "Nightly backup", Condition::Failed),
        Service::with("bluetooth.service", "Bluetooth service", Condition::Running),
        Service::with("cups.service", "Printers", Condition::Running),
        Service::with(
            "dbus.service",
            "Messages between programs",
            Condition::Running,
        ),
        Service::with("audit.service", "Watches the system", Condition::Running)
            .only_others_start_it(),
        Service::with("ssh.service", "Remote login", Condition::Stopped),
        Service::with("keymap.service", "Set the keyboard", Condition::Done),
    ]
}

#[test]
fn a_service_is_only_stopped_after_a_question() {
    let mut program = list_with_apps();
    program.app.find_services = || Ok(some_services());
    program.app.act(Action::ShowSection(Section::Services));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Ended with an error (1)") && shows(&program, "Running (4)"));
    let state = &mut program.app.state;
    let services = some_services();
    let (bluetooth, bus, ssh) = (&services[1].id, &services[3].id, &services[5].id);
    assert_eq!(
        state.apply(Action::AskOrder(bus.clone(), Order::Stop)),
        None
    );
    assert!(state.system.asking.is_none(), "the system needs it");
    assert_eq!(
        state.apply(Action::AskOrder(bluetooth.clone(), Order::Stop)),
        None
    );
    program.wait();
    assert!(shows(&program, "Stop “Bluetooth service”?"));
    assert!(shows(&program, "A keyboard or mouse with Bluetooth"));
    assert!(!shows(&program, "You cannot start it again by hand"));
    program.key(Key::Escape);
    let audit = services[4].id.clone();
    program.app.act(Action::AskOrder(audit, Order::Stop));
    program.wait();
    assert!(shows(&program, "You cannot start it again by hand"));
    // The Enter key must not stop anything by accident.
    program.key(Key::Enter);
    assert!(program.app.state.system.asking.is_none());
    assert!(program.app.state.system.working.is_none());
    let state = &mut program.app.state;
    state.apply(Action::AskOrder(bluetooth.clone(), Order::Stop));
    let effect = state.apply(Action::ConfirmOrder);
    assert_eq!(
        effect,
        Some(Effect::OrderService(bluetooth.clone(), Order::Stop))
    );
    // One after the other.
    assert_eq!(
        state.apply(Action::AskOrder(ssh.clone(), Order::Start)),
        None
    );
    assert!(state.system.asking.is_none());
    let problem = Err("Nothing was changed: the password was not entered.".into());
    let read = state.apply(Action::SystemChanged(problem));
    assert_eq!(read, Some(Effect::ReadServices));
    program.wait();
    assert!(shows(&program, "the password was not entered"));
    let state = &mut program.app.state;
    assert_eq!(
        state.apply(Action::AskOrder(ssh.clone(), Order::Start)),
        None
    );
    let start = state.apply(Action::ConfirmOrder);
    assert_eq!(start, Some(Effect::OrderService(ssh.clone(), Order::Start)));
    // This list is older than the start, so it is read once more.
    state.apply(Action::SystemChanged(Ok(())));
    let read = state.apply(Action::ServicesRead(Ok(some_services())));
    assert_eq!(read, Some(Effect::ReadServices));
    assert_eq!(state.apply(Action::ServicesRead(Ok(some_services()))), None);
}

#[test]
fn users_are_shown_with_what_they_use() {
    let mut program = list_with_apps();
    program.app.find_users = || vec![Account::with(1000, "anna", true)];
    program.app.act(Action::ShowSection(Section::Users));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "anna") && shows(&program, "Logged in  ·  3 processes"));
    assert!(shows(&program, "57.0%"));
    // Back to the programs, with their apps.
    program.app.act(Action::ShowSection(Section::Programs));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Web Browser (3)"));
}

/// Pictures of the sections beside the programs, for looking at them.
#[test]
#[ignore]
fn system_picture() {
    let folder = std::path::PathBuf::from(std::env::var_os("GRAPHS").unwrap());
    let dir = login_folder();
    let mut program = list_with_apps();
    program.app.login = Some(Folders::below(dir.path()));
    program.app.find_services = || Ok(some_services());
    program.app.find_users = || vec![Account::with(1000, "anna", true)];
    for (size, name) in [(vec2(1100.0, 560.0), ""), (vec2(640.0, 480.0), "-small")] {
        program.size = size;
        for (section, file) in [
            (Section::Programs, "programs"),
            (Section::Login, "login"),
            (Section::Services, "services"),
            (Section::Users, "users"),
            (Section::History, "days"),
        ] {
            program.app.act(Action::ShowSection(section));
            program.app.finish_jobs();
            if section == Section::History {
                program.app.act(Action::UsageRead(some_days()));
            }
            program.wait();
            let file = folder.join(format!("s-{file}{name}.png"));
            crate::cli::save(&program.screenshot(), &file).unwrap();
        }
    }
    program.app.act(Action::ShowSection(Section::Services));
    program.app.finish_jobs();
    let id = some_services()[1].id.clone();
    program.app.act(Action::AskOrder(id, Order::Stop));
    program.wait();
    crate::cli::save(&program.screenshot(), &folder.join("s-ask.png")).unwrap();
}

/// What was used today and three days ago.
fn some_days() -> Vec<(jiff::civil::Date, Day)> {
    let today = crate::usage::today();
    let before = today.saturating_sub(jiff::Span::new().days(3));
    let web = ("web", 1.5, Some(3e9), 4.0);
    vec![
        (today, Day::with(&[web, ("sync", 0.2, Some(5e8), 8.0)])),
        (before, Day::with(&[web, ("kernel", 0.1, None, 9.0)])),
    ]
}

#[test]
fn the_last_days_of_every_program() {
    let dir = tempfile::tempdir().unwrap();
    let mut program = list_with_apps();
    program.app.archive = Some(dir.path().into());
    click(&mut program, "Last days");
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "Nothing was kept yet"));
    program.app.act(Action::UsageRead(some_days()));
    program.wait();
    assert!(shows(&program, "Apps (1)") && shows(&program, "Web Browser"));
    assert!(shows(&program, "System (1)"));
    assert!(shows(&program, "3 h 0 min") && shows(&program, "open for 8 h 0 min"));
    click(&mut program, "Today");
    assert!(shows(&program, "1 h 30 min") && !shows(&program, "System (1)"));

    // The button in the settings deletes this too.
    assert!(!shows(&program, "Switched off"));
    let file = dir.path().join("programs-2026-12-27.json");
    std::fs::write(&file, "{}").unwrap();
    click(&mut program, "Settings …");
    settings_group(&mut program, SettingsGroup::Kept);
    click(&mut program, "Delete the kept values …");
    click(&mut program, "Delete");
    program.app.finish_jobs();
    assert!(!file.exists());
    program.app.act(Action::ChangeSettings(Settings {
        usage: false,
        ..Settings::default()
    }));
    program.app.act(Action::CloseSettings);
    program.wait();
    assert!(shows(&program, "Switched off"));
}

/// A network page with a browser that is connected to two others.
fn network_page() -> Headless {
    let mut program = list_with_apps();
    program.app.act(Action::SelectTab(Tab::Hardware));
    program
        .app
        .act(Action::SelectPage(Page::Network("enp5s0".into())));
    let connection = |remote: &str| Connection {
        local: "10.0.0.2:4000".parse().unwrap(),
        remote: Some(remote.parse().unwrap()),
        udp: false,
    };
    let remotes = ["93.184.216.34:443", "1.1.1.1:443", "127.0.0.1:631"].map(connection);
    let snapshot = program.app.state.snapshot.as_ref().unwrap();
    // Two processes of the browser that share them.
    let own = snapshot.processes.iter().filter(|process| process.own);
    let ids: Vec<_> = own.take(2).map(|process| process.id).collect();
    let address = |name: &str, ip: &str| (name.to_owned(), ip.parse().unwrap());
    program.app.act(Action::ConnectionsRead(Connections {
        addresses: vec![
            address("enp5s0", "192.168.178.23"),
            address("lo", "127.0.0.1"),
        ],
        connections: ids.into_iter().map(|id| (id, remotes.into())).collect(),
    }));
    program.wait();
    program
}

#[test]
fn the_network_page_shows_who_is_connected() {
    let mut program = network_page();
    assert!(shows(&program, "192.168.178.23") && !shows(&program, "127.0.0.1"));
    assert!(
        shows(&program, "Web Browser  2"),
        "not those inside the computer"
    );
    assert!(shows(&program, "Lost packets") && shows(&program, "0.01%"));
    // They are read again after some seconds, but only while the page is open.
    let state = &mut program.app.state;
    let mut sample = |second, page: Page| {
        state.page = page;
        let mut sample = busy_computer(second);
        sample.processes = state.snapshot.take().unwrap().processes;
        state.apply(Action::Sample(Box::new(sample)))
    };
    let page = Page::Network("enp5s0".into());
    let first = sample(10, page.clone());
    let Some(Effect::ReadConnections(ids)) = first else {
        panic!("{first:?}");
    };
    assert_eq!(ids.len(), 3, "only the user's own");
    assert_eq!(sample(20, page.clone()), None, "the first one still runs");
    let nothing = Connections {
        addresses: Vec::new(),
        connections: Default::default(),
    };
    program.app.act(Action::ConnectionsRead(nothing));
    let state = &mut program.app.state;
    let mut next = |second, page: Page| {
        state.page = page;
        let mut sample = busy_computer(second);
        sample.processes = state.snapshot.take().unwrap().processes;
        state.apply(Action::Sample(Box::new(sample))).is_some()
    };
    assert!(!next(12, page.clone()) && !next(21, Page::Memory) && next(22, page));
}

#[test]
fn new_values_of_processor_disk_and_battery() {
    let mut program = list_with_apps();
    program.size = vec2(1280.0, 1100.0);
    program.app.act(Action::SelectTab(Tab::Hardware));
    for (page, parts) in [
        (Page::Cpu, &["L1 cache", "384.0 KB", "3.0 MB", "1,480"][..]),
        (
            Page::Disk("nvme0n1".into()),
            &["Answer time", "Accesses/s", " ms"],
        ),
        (
            Page::Battery("BAT0".into()),
            &["Empty in about", "2 h 30 min", "213", "45.5 Wh"],
        ),
    ] {
        program.app.act(Action::SelectPage(page));
        program.app.finish_jobs();
        program.wait();
        for part in parts {
            assert!(shows(&program, part), "{part}");
        }
    }
}

/// Pictures of the pages with new values, for looking at them.
#[test]
#[ignore]
fn value_pictures() {
    let folder = std::path::PathBuf::from(std::env::var_os("GRAPHS").unwrap());
    let mut program = network_page();
    for second in 4..64 {
        let mut sample = busy_computer(second);
        sample.processes = program.app.state.snapshot.take().unwrap().processes;
        program.app.state.apply(Action::Sample(Box::new(sample)));
    }
    program.size = vec2(1280.0, 900.0);
    for (page, file) in [
        (Page::Network("enp5s0".into()), "v-net.png"),
        (Page::Cpu, "v-cpu.png"),
        (Page::Disk("nvme0n1".into()), "v-disk.png"),
        (Page::Battery("BAT0".into()), "v-battery.png"),
    ] {
        program.app.state.page = page;
        program.wait();
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    }
}

/// Pictures of the settings, for looking at them.
#[test]
#[ignore]
fn settings_pictures() {
    let folder = std::path::PathBuf::from(std::env::var_os("GRAPHS").unwrap());
    let mut program = program();
    program.app.act(Action::SelectTab(Tab::Hardware));
    for second in 1..60 {
        program
            .app
            .act(Action::Sample(Box::new(busy_computer(second))));
    }
    let save = |program: &mut Headless, file: &str| {
        program.wait();
        crate::cli::save(&program.screenshot(), &folder.join(file)).unwrap();
    };
    program.wait();
    click(&mut program, "Pause values");
    program
        .app
        .act(Action::SelectPage(Page::Disk("nvme0n1".into())));
    program.wait();
    click(&mut program, "Graphs …");
    save(&mut program, "x-graphs.png");
    press(&mut program, egui::Key::Escape, egui::Modifiers::NONE);

    let size = program.size;
    program.app.state.mini = true;
    program.size = crate::ui::wanted_size(&program.app.state).unwrap();
    save(&mut program, "x-mini.png");
    program.size = crate::mini::LEAST_SIZE;
    save(&mut program, "x-mini-small.png");
    program.app.state.mini = false;
    program.size = size;
    save(&mut program, "x-bar.png");
    program.app.act(Action::OpenSettings);
    for (size, name) in [(vec2(900.0, 560.0), ""), (vec2(640.0, 400.0), "-small")] {
        program.size = size;
        for (group, file) in [
            (SettingsGroup::Look, "look"),
            (SettingsGroup::Measuring, "measuring"),
            (SettingsGroup::Warnings, "warnings"),
            (SettingsGroup::Kept, "kept"),
            (SettingsGroup::Windows, "windows"),
            (SettingsGroup::Expert, "expert"),
        ] {
            settings_group(&mut program, group);
            program.app.act(Action::ShortcutRead(Ok(false)));
            save(&mut program, &format!("x-{file}{name}.png"));
        }
    }
}

/// Opens the menu of this line with the right mouse button.
fn open_menu(program: &mut Headless, line: &str) {
    let place = program.button(line).or_else(|| program.text(line));
    program.right_click(place.unwrap_or_else(|| panic!("{line}")));
    program.app.finish_jobs();
    program.wait();
}

#[test]
fn the_menu_stays_with_its_program_when_the_list_changes() {
    let (mut program, ids) = process_list();
    open_menu(&mut program, "web (2)");
    let chosen = Some(Choice::Program(ProgramKey::Program {
        name: "web".into(),
        own: true,
    }));
    assert_eq!(program.app.state.processes.selected, chosen);
    // It is only marked. The details stay closed.
    assert!(program.button("Show details").is_some());
    assert!(program.button("Hide details").is_none());
    // Now it is the first in the list and no longer the second.
    let before = program.button("web (2)").unwrap();
    let mut sample = program.app.state.snapshot.clone().unwrap();
    sample.processes[0].load = Some(90.0);
    program.app.act(Action::Sample(Box::new(sample)));
    program.wait();
    assert_ne!(program.button("web (2)").unwrap(), before);
    click(&mut program, "End program …");
    let ending = program.app.state.processes.ending.clone().unwrap();
    assert_eq!(ending.ids, ids[..2]);
    assert!(shows(&program, "End “web”?"));
}

#[test]
fn the_menu_of_a_system_program_says_why_it_cannot_be_ended() {
    let (mut program, _) = process_list();
    open_menu(&mut program, "service");
    assert!(shows(&program, "It belongs to the system"));
    for line in ["Pause", "Lower priority", "Restart …"] {
        let place = program.button(line).unwrap();
        program.click(place);
        assert!(program.app.state.processes.ending.is_none(), "{line}");
        assert!(!program.app.state.processes.controlling, "{line}");
        open_menu(&mut program, "service");
    }
    // Looking is always possible.
    click(&mut program, "Show details");
    assert!(program.button("Hide details").is_some());
}

#[test]
fn an_app_is_opened_again_only_after_it_has_ended() {
    let mut program = list_with_apps();
    click(&mut program, "Expand: Web Browser");
    // Also from one of its processes, but then the question names the whole app.
    open_menu(&mut program, "Process 901: web");
    click(&mut program, "Restart …");
    assert!(shows(&program, "Restart “Web Browser”?") && shows(&program, "3 processes"));
    let state = &mut program.app.state;
    let effect = state.apply(Action::ConfirmEnd);
    let Some(Effect::EndProcesses(ids, false)) = effect else {
        panic!("{effect:?}");
    };
    assert_eq!(ids.len(), 3);
    // One does not react, so nothing is opened yet.
    let ended = Ended {
        remaining: vec![ids[0]],
        refused: false,
    };
    assert_eq!(state.apply(Action::ProcessesEnded(ended)), None);
    assert!(matches!(
        state.apply(Action::ConfirmEnd),
        Some(Effect::EndProcesses(_, true))
    ));
    let app = Launch::App {
        id: "org.Web".into(),
        file: "/apps/org.Web.desktop".into(),
    };
    let effect = state.apply(Action::ProcessesEnded(Ended::default()));
    let launch = Effect::Launch(app, Some("Web Browser".into()));
    assert_eq!(effect, Some(launch));

    // Not a second time before the app is open again.
    state.apply(Action::AskRestart);
    assert!(state.processes.ending.is_none());
    state.apply(Action::Restarted(Ok("open".into())));

    // If Linux does not allow it, the app still runs.
    state.apply(Action::AskRestart);
    state.apply(Action::ConfirmEnd);
    let refused = Ended {
        remaining: Vec::new(),
        refused: true,
    };
    assert_eq!(state.apply(Action::ProcessesEnded(refused)), None);
    assert!(matches!(state.processes.message, Some(Err(_))));
}

#[test]
fn the_menu_copies_and_searches_only_the_name() {
    let (mut program, _) = process_list();
    open_menu(&mut program, "web (2)");
    let state = &mut program.app.state;
    let mut copy = |what| state.apply(Action::CopyOfProgram(what));
    let text = |text: &str| Some(Effect::CopyText(text.into()));
    assert_eq!(copy(Copied::Name), text("web"));
    assert_eq!(copy(Copied::Numbers), text("901 902"));
    let search = state.apply(Action::SearchProgram);
    let expected = Effect::Launch(Launch::Search("web".into()), None);
    assert_eq!(search, Some(expected));
    state.processes.details = Some(Details {
        program: Some("/usr/bin/web".into()),
        ..Details::default()
    });
    let path = state.apply(Action::CopyOfProgram(Copied::Path));
    assert_eq!(path, text("/usr/bin/web"));
}

#[test]
fn an_app_that_runs_again_is_not_opened_twice() {
    let mut program = list_with_apps();
    program.app.app_runs = |_, id| id == "org.Web";
    program.app.launch = |_| Err("It was opened.".into());
    let choice = Choice::Program(ProgramKey::App("org.Web".into()));
    let state = &mut program.app.state;
    state.apply(Action::SelectProcess(choice));
    state.apply(Action::AskRestart);
    state.apply(Action::ConfirmEnd);
    program.app.act(Action::ProcessesEnded(Ended::default()));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "“Web Browser” is still running"));
    assert!(!program.app.state.processes.restarting);
}

#[test]
fn what_was_only_marked_elsewhere_cannot_be_ended_in_the_list() {
    let mut program = list_with_apps();
    program.app.act(Action::SelectTab(Tab::Hardware));
    let choice = Choice::Program(ProgramKey::App("org.Web".into()));
    program.app.act(Action::OpenMenu(choice.clone()));
    program.app.act(Action::SelectTab(Tab::Processes));
    assert_eq!(program.app.state.processes.selected, None);
    // With its details on the screen, everybody sees what is chosen.
    program.app.act(Action::SelectProcess(choice.clone()));
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::SelectTab(Tab::Processes));
    assert_eq!(program.app.state.processes.selected, Some(choice));
}

#[test]
fn restart_is_grey_if_another_part_of_the_app_is_protected() {
    let mut program = list_with_apps();
    let mut sample = program.app.state.snapshot.clone().unwrap();
    sample.processes[3].name = "Xwayland".into();
    program.app.act(Action::Sample(Box::new(sample)));
    program.wait();
    click(&mut program, "Expand: Web Browser");
    open_menu(&mut program, "Process 901: web");
    assert!(program.grey("Restart …") && !program.grey("End program …"));
}

#[test]
fn a_failed_search_is_told_where_it_was_asked_for() {
    let mut program = program();
    program.app.launch = |_| Err("The browser cannot be opened.".into());
    program.app.act(Action::SelectTab(Tab::Processes));
    program.app.act(Action::ShowSection(Section::Services));
    program.app.act(Action::SearchWeb("cups".into()));
    program.app.finish_jobs();
    program.wait();
    assert!(shows(&program, "The browser cannot be opened."));
}

#[test]
fn the_menu_does_not_wait_for_the_package() {
    let (mut program, ids) = process_list();
    let state = &mut program.app.state;
    let choice = Choice::One(ids[3]);
    let effect = state.apply(Action::OpenMenu(choice.clone()));
    let read = |package| Effect::ReadDetails(choice.clone(), vec![ids[3]], false, package);
    assert_eq!(effect, Some(read(FromPackage::Later)));
    let more = || {
        Box::new(More {
            details: Details {
                program: Some("/usr/bin/game".into()),
                ..Details::default()
            },
            ..More::default()
        })
    };
    let effect = state.apply(Action::DetailsRead(choice.clone(), more()));
    assert_eq!(effect, Some(read(FromPackage::Wanted)));
    // If there is none to be found, it is not asked for again and again.
    let effect = state.apply(Action::DetailsRead(choice.clone(), more()));
    assert_eq!(effect, None);
}

#[test]
fn only_apps_or_only_the_rest() {
    let mut program = list_with_apps();
    let lines = |program: &Headless| {
        let app = program.button("Web Browser (3)").is_some();
        (app, program.button("service").is_some())
    };
    assert_eq!(lines(&program), (true, true));
    click(&mut program, "Apps");
    assert_eq!(lines(&program), (true, false));
    click(&mut program, "Web Browser (3)");
    click(&mut program, "Background");
    assert_eq!(lines(&program), (false, true));
    // What is hidden must not be ended by accident.
    assert_eq!(program.app.state.processes.selected, None);
    click(&mut program, "All");
    assert_eq!(lines(&program), (true, true));
}

#[test]
fn the_hardware_tab_has_the_menu_too() {
    let mut program = list_with_apps();
    program.app.act(Action::SelectTab(Tab::Hardware));
    program.app.act(Action::SelectPage(Page::Memory));
    program.app.act(Action::SearchProcesses("game".into()));
    program.wait();
    let line = program
        .texts()
        .into_iter()
        .find(|text| text.starts_with("Web Browser  "));
    let line = line.unwrap().to_owned();
    open_menu(&mut program, &line);
    click(&mut program, "End program …");
    assert!(shows(&program, "End “Web Browser”?"));
    click(&mut program, "Cancel");
    open_menu(&mut program, &line);
    click(&mut program, "Show details");
    // The search would have hidden it.
    assert!(program.button("Web Browser (3)").is_some());
    assert!(program.button("Hide details").is_some());
}

#[test]
fn services_and_login_programs_have_a_menu() {
    let mut program = Headless::new(vec2(1000.0, 800.0), 1.0);
    program.app.find_services = || Ok(some_services());
    program.app.act(Action::SelectTab(Tab::Processes));
    program.app.act(Action::ShowSection(Section::Services));
    program.app.finish_jobs();
    program.wait();
    let services = some_services();
    let service = services.iter().find(|s| s.orders().contains(&Order::Stop));
    let service = service.unwrap();
    open_menu(&mut program, &service.title);
    assert!(program.button("Copy name").is_some());
    let stop = program
        .texts()
        .iter()
        .filter(|text| **text == "Stop …")
        .count();
    let buttons = services
        .iter()
        .filter(|s| s.orders().contains(&Order::Stop));
    assert_eq!(stop, buttons.count() + 1, "one more in the menu");
    click(&mut program, "Copy name");
    assert!(program.button("Copy name").is_none(), "it closes");
}

#[test]
fn a_program_that_suddenly_uses_more_is_named() {
    let mut program = list_with_apps();
    click(&mut program, "Peaks");
    assert!(shows(&program, "No program has used much more so far."));
    let mut sample = program.app.state.snapshot.clone().unwrap();
    sample.time += Duration::from_secs(20);
    sample.processes[2].load = Some(71.0);
    program.app.act(Action::Sample(Box::new(sample)));
    program.wait();
    assert!(shows(&program, "from 1.0% to 71.0%, just now") && shows(&program, "+ 70.0%"));
    open_menu(&mut program, "service");
    assert!(shows(&program, "It belongs to the system"));
}

#[test]
fn the_line_of_a_program_has_a_gap_while_it_does_not_run() {
    let mut program = list_with_apps();
    let choice = Choice::Program(ProgramKey::App("org.Web".into()));
    program.app.act(Action::SelectProcess(choice));
    let full = program.app.state.snapshot.clone().unwrap();
    let mut sample = |seconds, kept: &dyn Fn(&Process) -> bool| {
        let mut sample = full.clone();
        sample.time += Duration::from_secs(seconds);
        sample.processes.retain(kept);
        program.app.act(Action::Sample(Box::new(sample)));
    };
    sample(1, &|_| true);
    // Programs were not read in this one, which is not the same as not running.
    sample(2, &|_| false);
    sample(3, &|_| true);
    sample(4, &|process| process.name == "service");
    sample(5, &|_| true);
    let pieces = program.app.state.processes.history;
    let pieces = pieces.pieces(&crate::history::Series::ProgramMemory);
    let lengths: Vec<_> = pieces.iter().map(Vec::len).collect();
    assert_eq!(lengths, [3, 1]);
}

#[test]
fn peaks_follow_new_values_while_they_are_on_the_screen() {
    let mut program = list_with_apps();
    let sample = |program: &mut Headless, load: f32| {
        let mut sample = program.app.state.snapshot.clone().unwrap();
        sample.time += Duration::from_secs(20);
        sample.processes[2].load = Some(load);
        program.app.act(Action::Sample(Box::new(sample)));
        program.wait();
    };
    sample(&mut program, 1.0);
    program.app.act(Action::ShowSection(Section::Peaks));
    program.wait();
    assert!(!shows(&program, "+ 70.0%"));
    sample(&mut program, 71.0);
    assert!(shows(&program, "+ 70.0%"));
    // What happened while another tab was open is there at once.
    program.app.act(Action::SelectTab(Tab::Handbook));
    sample(&mut program, 91.0);
    program.app.act(Action::SelectTab(Tab::Processes));
    program.wait();
    assert!(shows(&program, "+ 90.0%"));
}

/// How long one picture of each page takes, with many programs and long graphs.
#[test]
#[ignore = "only measures"]
fn speed_of_the_pages() {
    let mut program = list_with_apps();
    program.app.state.settings.length = 10;
    let pattern = program.app.state.snapshot.clone().unwrap().processes;
    for second in 4..604 {
        let mut sample = busy_computer(second);
        sample.processes = (0..500)
            .map(|number| {
                let mut process = pattern[number as usize % pattern.len()].clone();
                process.id = process.id.with_pid(5000 + number);
                process.name = format!("program {}", number / 2);
                process.load = Some(((second * 31 + number * 17) % 50) as f32 / 10.0);
                process
            })
            .collect();
        program.app.act(Action::Sample(Box::new(sample)));
    }
    let measure = |program: &mut Headless, name: &str| {
        program.wait();
        let start = std::time::Instant::now();
        for _ in 0..40 {
            program.frame(Vec::new());
        }
        println!("{:>6.2} ms  {name}", start.elapsed().as_secs_f64() * 25.0);
    };
    for section in [Section::Programs, Section::Peaks, Section::Users] {
        program.app.act(Action::ShowSection(section));
        measure(&mut program, &format!("{section:?}"));
    }
    program.app.act(Action::ShowSection(Section::Programs));
    program.app.act(Action::ShowTree(true));
    measure(&mut program, "Tree");
    program.app.act(Action::SelectTab(Tab::Hardware));
    let snapshot = program.app.state.snapshot.clone().unwrap();
    for page in [
        Page::Overview,
        Page::Cpu,
        Page::Memory,
        Page::Disk(snapshot.disks[0].name.clone()),
        Page::Network(snapshot.networks[0].name.clone()),
        Page::Sensors,
    ] {
        program.app.act(Action::SelectPage(page.clone()));
        measure(&mut program, &format!("{page:?}"));
    }
}

/// Pictures of what is new, to be looked at.
#[test]
#[ignore]
fn menu_pictures() {
    let folder = std::path::PathBuf::from(std::env::var_os("GRAPHS").unwrap());
    let save = |program: &Headless, name: &str| {
        crate::cli::save(&program.screenshot(), &folder.join(name)).unwrap();
    };
    let mut program = list_with_apps();
    open_menu(&mut program, "Web Browser (3)");
    save(&program, "menu.png");
    program.key(Key::Escape);
    open_menu(&mut program, "service");
    save(&program, "menu-system.png");
    let mut sample = program.app.state.snapshot.clone().unwrap();
    sample.time += Duration::from_secs(20);
    sample.processes[2].load = Some(71.0);
    sample.processes[0].memory = Some(5 << 30);
    program.app.act(Action::Sample(Box::new(sample)));
    program.app.act(Action::ShowSection(Section::Peaks));
    program.key(Key::Escape);
    program.wait();
    save(&program, "peaks.png");
}

/// An example app with an icon of one colour: its name, its program and the colour.
const EXAMPLES: [(&str, &str, &str); 6] = [
    ("Web Browser", "browser", "#4aa3ff"),
    ("Photo Editor", "photos", "#f0a040"),
    ("Music Player", "music", "#b47cf0"),
    ("Space Game", "spacegame", "#ff6f61"),
    ("Text Editor", "editor", "#60c48c"),
    ("Video Call", "call", "#40c4c8"),
];

/// The programs of a computer that does not exist, `second` seconds after the start.
fn example_processes(second: u32) -> Vec<Process> {
    let first = process_list()
        .0
        .app
        .state
        .snapshot
        .unwrap()
        .processes
        .remove(0);
    let noise = |row: u32| (second * 7919 + row * 104_729).wrapping_mul(2_654_435_761) >> 16;
    let mut pid = 2100;
    let mut add = |name: &str, own, load: f32, megabytes: u64, disk| {
        pid += 7;
        let restless = (noise(pid) % 30) as f32 / 30.0;
        Process {
            id: first.id.with_pid(pid),
            name: name.into(),
            load: Some(load * (0.7 + restless * 0.6)),
            memory: Some(megabytes << 20),
            own,
            disk,
            ..first.clone()
        }
    };
    let game = if second < 40 { 3.0 } else { 46.0 };
    let photos = if second < 50 { 420 } else { 1900 };
    let mut all = vec![
        add("spacegame", true, game, 2900, Some(2.1e6)),
        add("browser", true, 6.2, 640, Some(3.2e5)),
        add("browser", true, 2.8, 410, Some(0.0)),
        add("browser", true, 1.1, 280, Some(0.0)),
        add(
            "photos",
            true,
            4.4,
            photos,
            Some(if second < 50 { 0.0 } else { 3.8e7 }),
        ),
        add("call", true, 3.1, 350, Some(0.0)),
        add("music", true, 0.9, 190, Some(8.0e4)),
        add("editor", true, 0.3, 95, Some(0.0)),
        add("gnome-shell", true, 2.2, 380, Some(0.0)),
        add("pipewire", true, 0.8, 24, Some(0.0)),
        add("gvfsd", true, 0.0, 9, Some(0.0)),
        add("Xwayland", true, 0.7, 88, Some(0.0)),
    ];
    for (name, load, megabytes) in [
        ("NetworkManager", 0.1, 21),
        ("systemd-journald", 0.2, 34),
        ("cupsd", 0.0, 12),
        ("bluetoothd", 0.0, 7),
        ("packagekitd", 0.4, 46),
    ] {
        all.push(add(name, false, load, megabytes, None));
    }
    all
}

fn example_apps() -> Apps {
    let folder = tempfile::tempdir().unwrap();
    let apps = folder.path().join("applications");
    fs::create_dir(&apps).unwrap();
    for (name, program, color) in EXAMPLES {
        let icon = folder.path().join(format!("{program}.svg"));
        let picture = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'>\
             <rect x='1' y='1' width='18' height='18' rx='5' fill='{color}'/>\
             <circle cx='10' cy='10' r='4.5' fill='white' fill-opacity='.85'/></svg>"
        );
        fs::write(&icon, picture).unwrap();
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName={name}\nExec={program}\nIcon={}\n",
            icon.display()
        );
        fs::write(apps.join(format!("{program}.desktop")), entry).unwrap();
    }
    crate::apps::find_in(&[folder.path().to_path_buf()], "")
}

/// The pictures of the README. `scripts/readme-pictures.sh` makes the folder and starts this.
#[test]
#[ignore = "pictures"]
fn readme_pictures() {
    let place = |name| std::path::PathBuf::from(std::env::var_os(name).unwrap());
    let (demo, folder) = (place("DEMO"), place("PICTURES"));
    let save = |program: &Headless, name: &str| {
        let file = folder.join(name);
        // Only these pictures are ever replaced.
        let _ = fs::remove_file(&file);
        crate::cli::save(&program.screenshot(), &file).unwrap();
    };
    let mut program = Headless::new(vec2(1200.0, 720.0), 2.0);
    program.app.act(Action::SelectTab(Tab::Disk));
    program.app.scan(&demo);
    program.wait();
    save(&program, "disk.png");
    click(&mut program, "Duplicates");
    click(&mut program, "Look for duplicates");
    program.app.finish_duplicates();
    program.wait();
    save(&program, "duplicates.png");

    program.app.find_apps = example_apps;
    program.app.act(Action::SelectTab(Tab::Hardware));
    let sys = tempfile::tempdir().unwrap();
    let mut reader = laptop(&sys);
    for second in 0..75 {
        let mut sample = busy_computer(second);
        sample.cpu.name = Some("Example CPU".into());
        sample.sensors = reader.sample(sample.time).sensors;
        for sensor in &mut sample.sensors {
            // Nothing is hot here.
            if sensor.kind == sysmon_sensors::SensorKind::Temperature {
                sensor.value = sensor.value.min(58.0) - f64::from(second % 5);
            }
        }
        let noise = |row: u32| (second * 7919 + row * 104_729).wrapping_mul(2_654_435_761) >> 16;
        let restless = |row: u32, wave: f32| (noise(row) % 35) as f32 + wave * 0.5;
        for core in &mut sample.cpu.cores {
            let load = restless(core.number, core.load.unwrap());
            core.load = Some(load);
            core.mhz = Some(900.0 + load * 35.0);
        }
        sample.cpu.load = sample.cpu.load.map(|load| restless(20, load));
        let gpu = &mut sample.gpus[0];
        gpu.load = gpu.load.map(|load| restless(24, load));
        sample.processes = example_processes(second);
        program.app.act(Action::Sample(Box::new(sample)));
        if second == 1 {
            // So that its graphs are filled. The apps are known by now.
            program.app.act(Action::AppsFound(example_apps()));
            let choice = Choice::Program(ProgramKey::App("photos".into()));
            program.app.state.apply(Action::SelectProcess(choice));
        }
    }
    program.app.act(Action::SelectPage(Page::Overview));
    program.wait();
    save(&program, "hardware.png");
    program.app.act(Action::SelectPage(Page::Memory));
    program.app.finish_jobs();
    program.wait();
    save(&program, "memory.png");

    program.app.act(Action::SelectTab(Tab::Processes));
    program.app.finish_jobs();
    program.wait();
    program.app.state.processes.details_shown = false;
    program.wait();
    let line = program.button("Photo Editor").unwrap();
    program.right_click(line);
    let state = &mut program.app.state;
    let choice = state.processes.selected.clone().unwrap();
    let details = Details {
        oldest: state.chosen().first().map(|process| process.id),
        program: Some("/usr/bin/photos".into()),
        command: Some("photos Holiday.jpg".into()),
        cores: (0..12).collect(),
        threads: Some(18),
        running: Some(Duration::from_secs(1260)),
        ..Details::default()
    };
    let more = || {
        Box::new(More {
            details: details.clone(),
            source: Some(Source {
                text: Some("photos 4.2".into()),
                program: "/usr/bin/photos".into(),
            }),
            ..More::default()
        })
    };
    program.app.finish_jobs();
    program
        .app
        .state
        .apply(Action::DetailsRead(choice.clone(), more()));
    program.frame(Vec::new());
    program.frame(Vec::new());
    save(&program, "menu.png");
    program.key(Key::Escape);
    program
        .app
        .state
        .apply(Action::SelectProcess(choice.clone()));
    program.app.state.apply(Action::DetailsRead(choice, more()));
    program.frame(Vec::new());
    program.frame(Vec::new());
    save(&program, "processes.png");
    program.app.act(Action::ShowSection(Section::Peaks));
    program.app.finish_jobs();
    program.wait();
    save(&program, "peaks.png");
}

#[test]
fn no_size_of_the_window_breaks_a_page() {
    let dir = folder();
    let mut program = scanned(&dir);
    program.app.act(Action::Sample(Box::new(busy_computer(1))));
    for tab in [Tab::Disk, Tab::Hardware, Tab::Processes, Tab::Handbook] {
        program.app.act(Action::SelectTab(tab));
        for size in [vec2(1.0, 1.0), vec2(90.0, 3000.0), vec2(3000.0, 30.0)] {
            program.size = size;
            program.input([]);
        }
    }
}

/// Names as programs, files and devices can really have them.
const ODD: [&str; 14] = [
    "",
    " ",
    "\u{202e}gpj.exe",
    "a\nb\tc",
    "-rf",
    "--help",
    "<b>x</b>",
    "👩‍👩‍👧‍👦👩‍👩‍👧‍👦",
    "\u{0}",
    "../../etc",
    "Ä̸̢̛͔̭͎̮̰̙͔͖̮́̓̈́",
    "عربي עברית",
    "\u{2028}\u{2029}\u{ad}\u{3164}",
    "%s%n{}{0}\\x\"'",
];

/// Values that are possible, but never nice.
fn odd_computer(second: u32, random: &mut impl FnMut(usize) -> usize) -> Snapshot {
    let mut all = busy_computer(second % 100);
    all.time = Duration::from_secs(second.into());
    let bytes = [0, 1, 1023, 1 << 20, 1 << 40, u64::MAX / 2, u64::MAX];
    let mut process = list_with_apps()
        .app
        .state
        .snapshot
        .unwrap()
        .processes
        .remove(0);
    process.own = random(3) > 0;
    let count = [0, 1, 5, 300][random(4)];
    let first = process.id;
    all.processes = (0..count)
        .map(|number| {
            let mut process = process.clone();
            process.id = first.with_pid(4_000_000 + number);
            process.parent = 4_000_000 + random(count as usize + 1) as u32;
            process.name = match random(3) {
                0 => ODD[random(ODD.len())].into(),
                1 => "x".repeat(random(5000)),
                _ => format!("p{}", random(20)),
            };
            process.app = (random(4) == 0).then(|| "org.Web".into());
            process.own = random(4) > 0;
            process.paused = random(9) == 0;
            process.nice = random(40) as i32 - 20;
            process.load = [None, Some(0.0), Some(100.0), Some(33.3)][random(4)];
            process.memory = [None, Some(bytes[random(bytes.len())])][random(2)];
            process.swap = [None, Some(bytes[random(bytes.len())])][random(2)];
            process.disk = [None, Some(0.0), Some(1e300)][random(3)];
            process
        })
        .collect();
    if let Some(memory) = &mut all.memory {
        memory.total = bytes[random(bytes.len())];
        memory.available = bytes[random(bytes.len())];
        memory.swap_total = bytes[random(bytes.len())];
        memory.swap_free = bytes[random(bytes.len())];
        memory.cached = Some(bytes[random(bytes.len())]);
        memory.free = Some(bytes[random(bytes.len())]);
        memory.system = Some(bytes[random(bytes.len())]);
    }
    if random(3) == 0 {
        all.cpu.cores.truncate(random(12));
    }
    if random(4) == 0 {
        all.cpu.cores = (0..300)
            .map(|number| Core {
                number,
                load: None,
                mhz: Some(0.0),
            })
            .collect();
    }
    for disk in &mut all.disks {
        disk.name = ODD[random(ODD.len())].into();
    }
    if random(3) == 0 {
        all.memory = None;
        all.gpus.clear();
    }
    if random(3) == 0 {
        all.disks.clear();
        all.networks.clear();
        all.batteries.clear();
    }
    all
}

/// Clicks, types and resizes at random. `MONKEY` is the number of steps, `SEED` where to begin.
#[test]
#[ignore = "takes long; for searching errors by hand"]
fn a_monkey_breaks_nothing() {
    let number = |name, usual| std::env::var(name).map_or(usual, |text| text.parse().unwrap());
    let (steps, mut state) = (number("MONKEY", 500), number("SEED", 1));
    state = (state as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) as usize | 1;
    let mut random = move |below: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 11) % below.max(1)
    };
    let dir = folder();
    for name in ODD
        .iter()
        .filter(|name| !name.is_empty() && !name.contains(['\0', '/']))
    {
        fs::write(dir.path().join(name), vec![1; 1 << random(14)]).unwrap();
    }
    fs::create_dir(dir.path().join("empty")).unwrap();
    std::os::unix::fs::symlink("/", dir.path().join("root")).unwrap();
    let mut program = scanned(&dir);
    let app = &mut program.app;
    app.trash_command = vec!["false".into()];
    app.start_background = || Ok(());
    app.start_overlay = || Ok(());
    app.save_table = Saved::Cancelled;
    app.save_dump = |_, _, _| Ok(None);
    app.find_apps = || Apps::with("org.Web", "web", "Web \u{202e}Browser");
    let mut second = 0;
    let mut slowest = (Duration::ZERO, String::new());
    for step in 0..steps {
        let what = random(20);
        let at = egui::pos2(
            random(program.size.x as usize) as f32,
            random(program.size.y as usize) as f32,
        );
        let texts = program.texts();
        let label = texts
            .get(random(texts.len()))
            .map_or(String::new(), |text| (*text).to_owned());
        let place = program.text(&label).filter(|_| random(4) > 0).unwrap_or(at);
        // The system's own window for folders would wait for somebody.
        if label.starts_with("Choose folder") {
            continue;
        }
        let begin = std::time::Instant::now();
        match what {
            0..=8 => program.click(place),
            9 | 10 => program.right_click(place),
            11 => program.input([Event::Text(ODD[random(ODD.len())].into())]),
            12 => {
                let keys = [
                    Key::Escape,
                    Key::Enter,
                    Key::Tab,
                    Key::Delete,
                    Key::Backspace,
                    Key::ArrowDown,
                    Key::ArrowUp,
                    Key::Space,
                ];
                program.key(keys[random(keys.len())]);
            }
            13 => {
                let sizes = [
                    vec2(640.0, 400.0),
                    vec2(1200.0, 700.0),
                    vec2(3840.0, 2160.0),
                    vec2(1.0, 1.0),
                    vec2(300.0, 2000.0),
                ];
                program.size = sizes[random(sizes.len())];
                program.frame(Vec::new());
            }
            14 => {
                let delta = vec2(0.0, random(4000) as f32 - 2000.0);
                program.input([
                    Event::PointerMoved(place),
                    Event::MouseWheel {
                        source: egui::MouseWheelSource::Wheel,
                        unit: egui::MouseWheelUnit::Point,
                        delta,
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ]);
            }
            15 => {
                let other = egui::pos2(random(1200) as f32, random(700) as f32);
                let press = |pos, pressed| Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                };
                program.input([
                    Event::PointerMoved(place),
                    press(place, true),
                    Event::PointerMoved(other),
                    press(other, false),
                ]);
            }
            _ => {
                second += [1, 1, 1, 2, 60, 4000][random(6)];
                let sample = odd_computer(second, &mut random);
                program.app.act(Action::Sample(Box::new(sample)));
                program.frame(Vec::new());
            }
        }
        let took = begin.elapsed();
        if took > slowest.0 {
            slowest = (took, format!("step {step}, kind {what}, {label:.60}"));
        }
        if program.size.x < 300.0 {
            program.size = vec2(1200.0, 700.0);
        }
    }
    program.app.finish_jobs();
    eprintln!("slowest: {slowest:?}");
}
