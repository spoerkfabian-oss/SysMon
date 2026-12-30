//! What is known about the chosen program, and the buttons that change it.

use std::collections::BTreeSet;

use egui::{Button, Color32, Grid, Label, RichText, ScrollArea, Sense, Ui, vec2};
use sysmon_sensors::{Connection, Details, Insight, Process, Snapshot, Thread};

use super::graph::{Graph, Line, Scale};
use super::hardware::{DISK, GPU, LEAST_SPEED, MEMORY, speed};
use super::look;
use crate::control::{Control, saver_cores};
use crate::format;
use crate::history::Series;
use crate::processes::{Uses, must_not_pause, protection};
use crate::state::{Action, Dump, DumpStep, ProcessList, State};

/// Longer lists would only slow the window down.
const MOST: usize = 200;

pub(super) fn show(
    state: &State,
    snapshot: &Snapshot,
    chosen: &[&Process],
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
    let list = &state.processes;
    let expert = state.settings.expert;
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("Hide details").clicked() {
                actions.push(Action::DeselectProcess);
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let name = list.name(chosen).unwrap_or_default();
                let name = format::name(name.as_ref());
                ui.add(Label::new(RichText::new(name).heading().strong()).truncate());
            });
        });
    });
    if chosen.is_empty() {
        ui.weak("This program has ended.");
        return;
    }
    ScrollArea::vertical()
        .id_salt("program")
        .auto_shrink(false)
        .show(ui, |ui| {
            buttons(list, snapshot, chosen, ui, actions);
            graphs(list, snapshot, chosen, ui);
            if let Some(details) = &list.details {
                let insight = list.insight.as_ref().filter(|_| expert);
                facts(list, details, insight, chosen, ui);
                lists(details, ui);
                if let Some(insight) = insight {
                    inside(insight, ui);
                }
                if expert {
                    dump_button(list, chosen, ui, actions);
                }
            } else {
                ui.weak("Reading more …");
            }
        });
}

fn buttons(
    list: &ProcessList,
    snapshot: &Snapshot,
    chosen: &[&Process],
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
    if let Some(reason) = protection(chosen) {
        ui.weak(reason);
        return;
    }
    let all: BTreeSet<u32> = snapshot.cpu.cores.iter().map(|core| core.number).collect();
    let cores: Option<BTreeSet<u32>> = list
        .details
        .as_ref()
        .map(|details| details.cores.iter().copied().collect())
        .filter(|cores: &BTreeSet<u32>| !cores.is_empty() && all.len() > 1);
    ui.add_enabled_ui(!list.controlling, |ui| {
        let mut button = |ui: &mut Ui, text: &str, help: &str, control: Control| {
            if ui.button(text).on_hover_text(help).clicked() {
                actions.push(Action::Control(control));
            }
        };
        ui.horizontal_wrapped(|ui| {
            if chosen.iter().any(|process| process.paused) {
                let help = "It goes on exactly where it was.";
                button(ui, "Continue", help, Control::Continue);
            } else if !must_not_pause(chosen) {
                let help = "It stands still and uses no processor until you continue it.";
                button(ui, "Pause", help, Control::Pause);
            }
            if chosen.iter().any(|process| process.nice > 0) {
                let help = "Linux asks for your password for this.";
                button(ui, "Usual priority …", help, Control::UsualPriority);
            } else {
                let help =
                    "Others go first when the processor is busy. Undoing it needs your password.";
                button(ui, "Lower priority", help, Control::LowerPriority);
            }
            if let Some(cores) = &cores {
                let saver = saver_cores(&all);
                if *cores == saver {
                    let help = "It may use all cores again.";
                    button(ui, "Saver mode off", help, Control::Cores(all.clone()));
                } else {
                    let help = "It may only use a quarter of the cores, so others are faster.";
                    button(ui, "Saver mode", help, Control::Cores(saver));
                }
            }
        });
        if let Some(cores) = &cores {
            let allowed = cores.intersection(&all).count();
            let title = format!("Cores: {allowed} of {}", all.len());
            ui.collapsing(title, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for core in &all {
                        let mut on = cores.contains(core);
                        // Without any core it could not run.
                        let last = on && allowed == 1;
                        let tick = egui::Checkbox::new(&mut on, format!("Core {core}"));
                        if ui.add_enabled(!last, tick).changed() {
                            let mut cores = cores.clone();
                            if on {
                                cores.insert(*core);
                            } else {
                                cores.remove(core);
                            }
                            actions.push(Action::Control(Control::Cores(cores)));
                        }
                    }
                });
                if ui
                    .add_enabled(allowed < all.len(), Button::new("All cores"))
                    .clicked()
                {
                    actions.push(Action::Control(Control::Cores(all.clone())));
                }
            });
        }
    });
}

/// A graph of something that the program uses.
struct Part {
    name: &'static str,
    series: Series,
    value: Option<f64>,
    color: Color32,
    /// The graph goes at least up to here.
    least: f64,
    text: fn(f64) -> String,
}

fn graphs(list: &ProcessList, snapshot: &Snapshot, chosen: &[&Process], ui: &mut Ui) {
    const HEIGHT: f32 = 64.0;
    let uses = Uses::of(chosen.iter().copied());
    let percent = |value| format::optional(Some(value), 1, "%");
    let (cpu, memory) = (
        uses.load.map(f64::from),
        uses.memory.map(|bytes| bytes as f64),
    );
    let cpu = Part {
        name: "CPU",
        series: Series::ProgramLoad,
        value: cpu,
        color: look::ACCENT,
        least: 5.0,
        text: percent,
    };
    let memory = Part {
        name: "Memory",
        series: Series::ProgramMemory,
        value: memory,
        color: MEMORY,
        // Not at the upper edge, although it hardly ever changes.
        least: memory.map_or(0.0, |bytes| bytes * 1.3).max(1e8),
        text: |value| format::bytes(value as u64),
    };
    let disk = Part {
        name: "Disk",
        series: Series::ProgramDisk,
        value: uses.disk,
        color: DISK,
        least: LEAST_SPEED,
        text: |value| speed(Some(value)),
    };
    let gpu = Part {
        name: "GPU",
        series: Series::ProgramGpu,
        value: uses.gpu.map(f64::from),
        color: GPU,
        least: 5.0,
        text: percent,
    };
    let mut parts = vec![cpu, memory, disk, gpu];
    parts.retain(|part| part.value.is_some());
    for row in parts.chunks(2) {
        ui.columns(2, |columns| {
            for (ui, part) in columns.iter_mut().zip(row) {
                let now = part.value.map_or(format::MISSING.into(), part.text);
                ui.label(RichText::new(format!("{}  {now}", part.name)).strong());
                let line = Line {
                    series: part.series.clone(),
                    color: part.color,
                    name: part.name.to_owned(),
                };
                let scale = Scale::Highest(part.least);
                let graph = Graph::new(&list.history, snapshot.time, &[line], &scale);
                let size = vec2(ui.available_width(), HEIGHT);
                let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                graph.paint(ui.painter(), rect, (4, 2));
                graph.explain(ui, &response, part.text);
            }
        });
        ui.add_space(4.0);
    }
}

fn facts(
    list: &ProcessList,
    details: &Details,
    insight: Option<&Insight>,
    chosen: &[&Process],
    ui: &mut Ui,
) {
    let mut facts = Vec::new();
    facts.extend(
        details
            .running
            .map(|time| ("Running for", format::long(time))),
    );
    facts.push(("Processes", chosen.len().to_string()));
    facts.extend(details.threads.map(|count| ("Threads", count.to_string())));
    let path = |path: &std::path::PathBuf| format::name(path.as_os_str());
    facts.extend(details.program.as_ref().map(|file| ("Program", path(file))));
    let command = details.command.as_ref();
    facts.extend(command.map(|command| ("Started with", format::name(command.as_ref()))));
    facts.extend(
        details
            .folder
            .as_ref()
            .map(|folder| ("Works in", path(folder))),
    );
    let package = list.source.as_ref().and_then(|source| source.text.clone());
    facts.extend(package.map(|package| ("Package", package)));
    let main = insight.and_then(|insight| insight.threads.first());
    facts.extend(main.map(|thread| ("Right now", doing(thread))));
    Grid::new("facts")
        .num_columns(2)
        .spacing(vec2(12.0, 4.0))
        .show(ui, |ui| {
            for (name, value) in facts {
                ui.weak(name);
                // A command can be thousands of letters long.
                let short: String = value.chars().take(300).collect();
                ui.add(Label::new(short).wrap()).on_hover_text(value);
                ui.end_row();
            }
        });
    ui.add_space(4.0);
}

fn lists(details: &Details, ui: &mut Ui) {
    if details.hidden {
        ui.weak("Linux does not tell everything that this program has open.");
        if details.files.is_empty() && details.connections.is_empty() {
            return;
        }
    }
    let connections = details.connections.iter().map(connection);
    section("Connections", connections, details.connections.len(), ui);
    let files = details
        .files
        .iter()
        .map(|file| format::name(file.as_os_str()));
    section("Open files", files, details.files.len(), ui);
}

fn section(title: &str, lines: impl Iterator<Item = String>, count: usize, ui: &mut Ui) {
    egui::CollapsingHeader::new(format!("{title} ({count})"))
        // The number changes, but it stays the same list.
        .id_salt(title)
        .show(ui, |ui| {
            for line in lines.take(MOST) {
                ui.add(Label::new(&line).truncate());
            }
            rest(count, ui);
        });
}

fn rest(count: usize, ui: &mut Ui) {
    if count > MOST {
        ui.weak(format!("… and {} more", count - MOST));
    }
}

fn connection(connection: &Connection) -> String {
    let kind = if connection.udp { "UDP" } else { "TCP" };
    match connection.remote {
        Some(remote) => format!("{remote}  ({kind})"),
        None => format!("waits at {}  ({kind})", connection.local),
    }
}

/// What a thread does, in plain words.
fn doing(thread: &Thread) -> String {
    match thread.state {
        'R' => return "works".into(),
        'T' => return "is paused".into(),
        't' => return "is held by a debugger".into(),
        'Z' | 'X' => return "has ended".into(),
        _ => {}
    }
    let Some(place) = &thread.waits_in else {
        return match thread.state {
            'D' => "waits for a drive or another device".into(),
            _ => "waits".into(),
        };
    };
    let has = |parts: &[&str]| parts.iter().any(|part| place.contains(part));
    let what = if has(&["futex"]) {
        "another thread"
    } else if has(&[
        "epoll",
        "poll_schedule",
        "do_sys_poll",
        "do_poll",
        "select",
        "io_cqring",
    ]) {
        "something to happen"
    } else if has(&["nanosleep"]) {
        "a certain time"
    } else if has(&["pipe", "unix_stream", "unix_wait", "unix_dgram", "eventfd"]) {
        "another program"
    } else if has(&[
        "inet_csk_accept",
        "sk_wait",
        "wait_for_more_packets",
        "tcp_",
        "udp_",
    ]) {
        "the network"
    } else if has(&["do_wait", "kernel_wait"]) {
        "a program that it has started"
    } else if has(&["n_tty", "wait_woken"]) {
        "an input"
    } else if has(&["sigtimedwait", "sigsuspend", "do_pause", "sys_pause"]) {
        "a signal"
    } else if thread.state == 'D' || has(&["io_schedule", "folio_wait", "jbd2"]) {
        "a drive or another device"
    } else {
        return format!("waits ({place})");
    };
    format!("waits for {what} ({place})")
}

fn inside(insight: &Insight, ui: &mut Ui) {
    let mut threads: Vec<_> = insight.threads.iter().collect();
    // Those that work the most come first. The others keep their order.
    threads.sort_by(|a, b| b.load.unwrap_or(0.0).total_cmp(&a.load.unwrap_or(0.0)));
    let count = threads.len();
    egui::CollapsingHeader::new(format!("Threads ({count})"))
        .id_salt("Threads")
        .show(ui, |ui| {
            let grid = Grid::new("threads").num_columns(4).spacing(vec2(12.0, 3.0));
            grid.show(ui, |ui| {
                for title in ["Name", "Load", "CPU time", "Right now"] {
                    ui.weak(title);
                }
                ui.end_row();
                for thread in threads.iter().take(MOST) {
                    let name = format::name(thread.name.as_ref());
                    ui.label(name)
                        .on_hover_text(format!("Thread {}", thread.id));
                    ui.label(format::optional(thread.load, 1, "%"));
                    ui.label(format!(
                        "{} s",
                        format::decimal(thread.used.as_secs_f64(), 1)
                    ));
                    ui.add(Label::new(doing(thread)).truncate());
                    ui.end_row();
                }
            });
            rest(count, ui);
        });
    let replaced = insight.libraries.iter().filter(|library| library.replaced);
    if replaced.count() > 0 {
        ui.weak(
            "Some libraries were updated since this program was started. It uses the new ones after \
             you close and open it.",
        );
    }
    if insight.hidden {
        ui.weak("Linux does not tell all libraries of this program.");
    }
    let libraries = insight.libraries.iter().map(|library| {
        let old = if library.replaced {
            "  (old version)"
        } else {
            ""
        };
        format!("{}{old}", format::name(library.path.as_os_str()))
    });
    section("Loaded libraries", libraries, insight.libraries.len(), ui);
}

/// The memory is being saved. This stays visible whatever is chosen meanwhile.
pub(super) fn dump_progress(list: &ProcessList, ui: &mut Ui, actions: &mut Vec<Action>) {
    let saving = |dump: &&Dump| dump.step == DumpStep::Saving;
    if let Some(dump) = list.dump.as_ref().filter(saving) {
        ui.horizontal(|ui| {
            ui.spinner();
            let name = format::name(dump.name.as_ref());
            ui.label(format!("Saving the memory of “{name}” …"));
            if ui.button("Cancel").clicked() {
                actions.push(Action::CancelDump);
            }
        });
    }
}

fn dump_button(list: &ProcessList, chosen: &[&Process], ui: &mut Ui, actions: &mut Vec<Action>) {
    ui.add_space(6.0);
    let reason = match chosen {
        [process] if !process.own => Some("Only for your own programs."),
        [_] => None,
        _ => Some("Only for a single process. Open the program in the list and click one of them."),
    };
    let button = Button::new("Save the memory …");
    let button = ui.add_enabled(reason.is_none() && list.dump.is_none(), button);
    let button = button.on_hover_text("For finding errors in the program, with a debugger.");
    if button
        .on_disabled_hover_text(reason.unwrap_or("Please wait …"))
        .clicked()
    {
        actions.push(Action::AskDump);
    }
}

/// Asks before the memory is saved.
pub(super) fn dump_dialog(list: &ProcessList, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(dump) = &list.dump else {
        return;
    };
    let DumpStep::Asking(size) = dump.step else {
        return;
    };
    let modal = egui::Modal::new(egui::Id::unique("dump")).show(ui.ctx(), |ui| {
        ui.set_width(440.0);
        let name = format::name(dump.name.as_ref());
        ui.heading(format!("Save the memory of “{name}”?"));
        ui.add_space(6.0);
        ui.label(match size {
            Some(size) => format!(
                "The file gets about {}. The program goes on meanwhile.",
                format::bytes(size)
            ),
            None => {
                "The file can get as big as the memory that the program uses. The program goes \
                     on meanwhile. Linux asks for your password, because only an administrator may \
                     do this here."
                    .to_owned()
            }
        });
        let warning = "It can contain passwords, messages and everything else that the program \
                       knows. Give it to nobody whom you do not trust, and put it in the trash \
                       when you do not need it any more.";
        ui.colored_label(ui.visuals().warn_fg_color, warning);
        ui.weak("SysMon sends nothing.");
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            let cancel = ui.button("Cancel");
            // So that the Enter key never says yes by accident.
            if ui.memory(|memory| memory.focused().is_none()) {
                cancel.request_focus();
            }
            if cancel.clicked() {
                actions.push(Action::CancelDump);
            }
            if ui.button("Choose where to save it …").clicked() {
                actions.push(Action::ConfirmDump);
            }
        });
    });
    if modal.should_close() {
        actions.push(Action::CancelDump);
    }
}
