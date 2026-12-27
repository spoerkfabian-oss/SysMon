//! What is known about the chosen program, and the buttons that change it.

use std::collections::BTreeSet;

use egui::{Button, Color32, Grid, Label, RichText, ScrollArea, Sense, Ui, vec2};
use sysmon_sensors::{Connection, Details, Process, Snapshot};

use super::graph::{Graph, Line, Scale};
use super::hardware::{DISK, GPU, LEAST_SPEED, MEMORY, speed};
use super::look;
use crate::control::{Control, saver_cores};
use crate::format;
use crate::history::Series;
use crate::processes::{Uses, must_not_pause, protection};
use crate::state::{Action, ProcessList};

/// Longer lists would only slow the window down.
const MOST: usize = 200;

pub(super) fn show(
    list: &ProcessList,
    snapshot: &Snapshot,
    chosen: &[&Process],
    ui: &mut Ui,
    actions: &mut Vec<Action>,
) {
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
                facts(details, chosen, ui);
                lists(details, ui);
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

fn facts(details: &Details, chosen: &[&Process], ui: &mut Ui) {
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
            if count > MOST {
                ui.weak(format!("… and {} more", count - MOST));
            }
        });
}

fn connection(connection: &Connection) -> String {
    let kind = if connection.udp { "UDP" } else { "TCP" };
    match connection.remote {
        Some(remote) => format!("{remote}  ({kind})"),
        None => format!("waits at {}  ({kind})", connection.local),
    }
}
