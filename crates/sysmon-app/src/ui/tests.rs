use std::fs;
use std::time::Duration;

use egui::{Key, vec2};
use sysmon_scan::{Drive, Kind, Tree};
use sysmon_sensors::{Core, Cpu, Gpu, Memory, Reader, Roots, Snapshot};
use tempfile::TempDir;

use crate::drives::DriveInfo;
use crate::headless::Headless;
use crate::state::{Action, Tab};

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
    click(program, "Scannen");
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
    click(&mut program, "Nach oben");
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
    click(&mut program, "Aufklappen: films");
    click(&mut program, "Aufklappen: old");
    let place = |program: &Headless, name: &str| program.button(name).unwrap().y;
    let order = ["films/", "old/", "a.mkv", "notes.txt"].map(|name| place(&program, name));
    assert!(order.is_sorted(), "{order:?}");
    let view = program.app.state.view.as_ref().unwrap();
    assert_eq!(view.folder, Tree::ROOT, "the arrow does not zoom");

    click(&mut program, "Zuklappen: films");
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
    assert!((100.0..640.0).contains(&place.y), "{place:?}");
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
        "Laufwerk: {}",
        dir.path().file_name().unwrap().to_string_lossy()
    );
    click(&mut program, &label);
    program.wait();
    assert!(program.button("films/").is_some());
    assert!(program.button(&label).is_none());
    // With a result on the screen, the drives are in a menu.
    click(&mut program, "films/");
    click(&mut program, "Laufwerke");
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
    click(&mut program, "Abbrechen");
    assert!(program.app.state.scanning.is_none());
    assert!(program.button("Scannen").is_some());
}

#[test]
fn a_wrong_folder_gives_a_message_that_can_be_closed() {
    let dir = folder();
    let mut program = program();
    program.app.scan(&dir.path().join("missing"));
    program.wait();
    assert!(shows(&program, "lässt sich nicht öffnen"));
    click(&mut program, "Meldung schließen");
    assert!(!shows(&program, "lässt sich nicht öffnen"));
}

#[test]
fn the_hardware_tab_shows_values_and_a_dash_for_missing_ones() {
    let mut program = program();
    click(&mut program, "Hardware");
    assert_eq!(program.app.state.tab, Tab::Hardware);
    let gpu = Gpu {
        name: "GTX 1070 Ti".into(),
        temperature: Some(61.0),
        ..Gpu::default()
    };
    program.app.act(Action::Sample(Snapshot {
        cpu: Cpu {
            name: Some("Test CPU".into()),
            load: Some(42.0),
            cores: vec![Core {
                number: 3,
                load: None,
                mhz: Some(3700.0),
            }],
        },
        memory: Some(Memory {
            total: 8 << 30,
            available: 6 << 30,
            swap_total: 0,
            swap_free: 0,
        }),
        gpus: vec![gpu],
        ..Snapshot::default()
    }));
    program.wait();
    for part in [
        "Test CPU",
        "42 %",
        "Kern 3: –, 3700 MHz",
        "2,0 GB von 8,0 GB",
        "Kein Swap",
        "Temperatur 61 °C",
        "Leistung –",
        "keine Temperaturen",
    ] {
        assert!(shows(&program, part), "{part}: {:?}", program.texts());
    }
    click(&mut program, "Speicherplatz");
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
    });
    let mut program = program();
    click(&mut program, "Hardware");
    for value in ["30000", "80000", "50000"] {
        fs::write(chip.join("temp1_input"), value).unwrap();
        let sample = reader.sample(Duration::ZERO);
        program.app.act(Action::Sample(sample));
    }
    program.wait();
    for text in ["30 °C", "50 °C", "80 °C"] {
        assert!(shows(&program, text), "{text}");
    }
    click(&mut program, "Min/Max zurücksetzen");
    assert!(!shows(&program, "30 °C") && !shows(&program, "80 °C"));
    assert!(shows(&program, "50 °C"));
}
