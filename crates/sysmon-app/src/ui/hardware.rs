//! The tab for hardware values: all parts on the left, the chosen one with its graphs on the right.

use std::time::Duration;

use egui::{
    Align2, CentralPanel, Color32, FontId, Panel, Rect, RichText, ScrollArea, Sense, Stroke, Ui,
    pos2, vec2,
};
use sysmon_sensors::{Battery, Gpu, GpuMaker, Network, Snapshot};

use super::graph::{Graph, Line, Scale};
use super::look::{self, ACCENT, HOT};
use super::pages::View;
use super::{processes, recording};
use crate::format;
use crate::heat::hot_parts;
use crate::history::{Series, cpu_clock, cpu_temperature};
use crate::state::{Action, Heat, Page, State, gpu_heat, sensor_heat};

pub(super) const MEMORY: Color32 = Color32::from_rgb(178, 124, 240);
pub(super) const DISK: Color32 = Color32::from_rgb(98, 196, 98);
pub(super) const NETWORK: Color32 = Color32::from_rgb(232, 150, 72);
pub(super) const GPU: Color32 = Color32::from_rgb(60, 196, 200);
pub(super) const BATTERY: Color32 = Color32::from_rgb(214, 200, 84);

/// Lower speeds must not look like a lot.
pub(super) const LEAST_SPEED: f64 = 100.0 * 1024.0;

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(snapshot) = &state.snapshot else {
        CentralPanel::default().frame(look::area()).show(ui, |ui| {
            ui.centered_and_justified(|ui| ui.label("Reading the sensors …"));
        });
        return;
    };
    recording::bar(state, ui, actions);
    let entries = entries(snapshot, state.settings.heat_limit);
    // The chosen part can be gone, for example an unplugged disk.
    let page = match entries.iter().any(|entry| entry.page == state.page) {
        true => &state.page,
        false => &Page::Overview,
    };
    Panel::left("parts")
        .default_size(250.0)
        .size_range(190.0..=380.0)
        .show_separator_line(false)
        .frame(look::area())
        .show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = GAP;
                for entry in &entries {
                    if entry.show(state, snapshot.time, entry.page == *page, ui) {
                        actions.push(Action::SelectPage(entry.page.clone()));
                    }
                }
            });
        });
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        processes::message(&state.processes, ui, actions);
        let hot = hot_parts(snapshot, state.settings.heat_limit).into_iter();
        let hot: Vec<_> = hot
            .map(|part| format!("{} ({})", part.name, part.value))
            .collect();
        if !hot.is_empty() {
            let text = format!("Hot: {}", hot.join(", "));
            ui.colored_label(HOT, RichText::new(text).strong())
                .on_hover_text("Check that the fans are running and free of dust.");
        }
        let view = View {
            state,
            snapshot,
            page,
        };
        view.show(ui, actions);
    });
}

/// Height of a part in the list.
pub(super) const ENTRY: f32 = 62.0;
/// Space between two of them.
pub(super) const GAP: f32 = 2.0;

/// The parts that are measured, for the mini window.
pub(super) fn parts(state: &State) -> Vec<Entry> {
    let snapshot = state.snapshot.as_ref();
    let entries = snapshot.map(|snapshot| entries(snapshot, state.settings.heat_limit));
    let mut entries = entries.unwrap_or_default();
    entries.retain(|entry| entry.graph.is_some());
    entries
}

/// One part of the computer in the list on the left.
pub(super) struct Entry {
    page: Page,
    title: String,
    /// The most important values.
    lines: [String; 2],
    hot: bool,
    color: Color32,
    graph: Option<(Series, Scale)>,
}

fn entries(snapshot: &Snapshot, heat_limit: Option<u8>) -> Vec<Entry> {
    let percent = |value: Option<f32>| format::optional(value, 0, "%");
    let cpu = &snapshot.cpu;
    let temperature = cpu_temperature(&snapshot.sensors);
    let degrees = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
    let overview = Entry {
        page: Page::Overview,
        title: "Overview".into(),
        lines: ["Everything at a glance".into(), String::new()],
        hot: false,
        color: Color32::GRAY,
        graph: None,
    };
    let mut entries = vec![
        overview,
        Entry {
            page: Page::Cpu,
            title: "CPU".into(),
            lines: [
                format!("{}   {}", percent(cpu.load), clock(cpu_clock(cpu))),
                degrees.unwrap_or_default(),
            ],
            hot: temperature.is_some_and(|sensor| sensor_heat(sensor, heat_limit) == Heat::Hot),
            color: ACCENT,
            graph: Some((Series::CpuLoad, Scale::Fixed(100.0))),
        },
    ];
    if let Some(memory) = &snapshot.memory {
        entries.push(Entry {
            page: Page::Memory,
            title: "Memory".into(),
            lines: [
                used_of(memory.used(), memory.total),
                percent(part(memory.used(), memory.total)),
            ],
            hot: false,
            color: MEMORY,
            graph: Some((Series::Memory, Scale::Fixed(100.0))),
        });
    }
    for disk in &snapshot.disks {
        entries.push(Entry {
            page: Page::Disk(disk.name.clone()),
            title: format!("Disk ({})", disk.name),
            lines: match &disk.model {
                Some(model) => [model.clone(), percent(disk.busy)],
                None => [percent(disk.busy), String::new()],
            },
            hot: false,
            color: DISK,
            graph: Some((Series::DiskBusy(disk.name.clone()), Scale::Fixed(100.0))),
        });
    }
    for network in &snapshot.networks {
        entries.push(Entry {
            page: Page::Network(network.name.clone()),
            title: format!("{} ({})", network_kind(network), network.name),
            lines: [
                format!("Receive {}", speed(network.received)),
                format!("Send {}", speed(network.sent)),
            ],
            hot: false,
            color: NETWORK,
            graph: Some((
                Series::NetIn(network.name.clone()),
                Scale::Highest(LEAST_SPEED),
            )),
        });
    }
    for (number, gpu) in snapshot.gpus.iter().enumerate() {
        let title = match snapshot.gpus.len() {
            1 => "GPU".into(),
            _ => format!("GPU {number}"),
        };
        let (value, graph) = if gpu.asleep {
            ("Asleep".into(), None)
        } else if gpu.silent {
            ("No answer".into(), None)
        } else if hides_load(gpu) {
            let graph = (Series::GpuClock(gpu.id), Scale::Highest(LEAST_CLOCK));
            (clock(gpu.mhz.map(f64::from)), Some(graph))
        } else {
            let graph = (Series::GpuLoad(gpu.id), Scale::Fixed(100.0));
            (percent(gpu.load), Some(graph))
        };
        let degrees = gpu.temperature.map(|_| degrees_of(gpu));
        entries.push(Entry {
            page: Page::Gpu(gpu.id),
            title,
            lines: [
                gpu_name(gpu).to_owned(),
                format!("{value}   {}", degrees.unwrap_or_default()),
            ],
            hot: gpu_heat(gpu, heat_limit) == Heat::Hot,
            color: GPU,
            graph,
        });
    }
    for battery in &snapshot.batteries {
        entries.push(Entry {
            page: Page::Battery(battery.name.clone()),
            title: format!("Battery ({})", battery.name),
            lines: [
                percent(battery.percent),
                battery_status(battery).to_lowercase(),
            ],
            hot: false,
            color: BATTERY,
            graph: Some((Series::Charge(battery.name.clone()), Scale::Fixed(100.0))),
        });
    }
    let (count, hot) = (
        snapshot.sensors.len(),
        hot_parts(snapshot, heat_limit).len(),
    );
    entries.push(Entry {
        page: Page::Sensors,
        title: "All sensors".into(),
        lines: [
            format!("{count} values with min and max"),
            match hot {
                0 => String::new(),
                hot => format!("{hot} hot"),
            },
        ],
        hot: hot > 0,
        color: Color32::GRAY,
        graph: None,
    });
    entries
}

impl Entry {
    /// Returns whether it was clicked.
    pub(super) fn show(&self, state: &State, now: Duration, chosen: bool, ui: &mut Ui) -> bool {
        const HEIGHT: f32 = ENTRY;
        const PICTURE: egui::Vec2 = vec2(64.0, 42.0);
        let size = vec2(ui.available_width(), HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let label = || egui::WidgetInfo::selected(egui::Role::Button, true, chosen, &self.title);
        response.widget_info(label);
        let painter = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if chosen {
            painter.rect_filled(rect, 0.0, look::SELECTED);
        } else if response.hovered() {
            painter.rect_filled(rect, 0.0, look::HOVERED);
        }
        let left = pos2(rect.left() + 8.0, rect.center().y);
        let picture = Rect::from_min_size(left - vec2(0.0, PICTURE.y / 2.0), PICTURE);
        if let Some((series, scale)) = &self.graph {
            let lines = [Line {
                series: series.clone(),
                color: self.color,
                name: String::new(),
            }];
            Graph::new(&state.history, now, &lines, scale).paint(&painter, picture, (1, 1));
        } else if self.page == Page::Overview {
            painter.rect_filled(picture, 0.0, look::SUNKEN);
            // Looks like the graphs on that page.
            for (color, y) in [ACCENT, MEMORY, NETWORK, DISK].into_iter().zip(0u8..) {
                let top = picture.left_top() + vec2(8.0, 6.0 + 8.0 * f32::from(y));
                let bar = Rect::from_min_size(top, vec2(PICTURE.x - 16.0, 5.0));
                painter.rect_filled(bar, 0.0, color.gamma_multiply(0.7));
            }
        } else {
            painter.rect_filled(picture, 0.0, look::SUNKEN);
            // Looks like a list.
            for line in 0u8..4 {
                let y = picture.top() + 9.0 + 8.0 * f32::from(line);
                let stroke = Stroke::new(1.5, self.color.gamma_multiply(0.7));
                painter.hline(picture.left() + 10.0..=picture.right() - 24.0, y, stroke);
                painter.hline(picture.right() - 18.0..=picture.right() - 10.0, y, stroke);
            }
        }
        if self.hot {
            let mark = Rect::from_min_size(rect.min, vec2(4.0, HEIGHT));
            painter.rect_filled(mark, 0.0, HOT);
        }
        let mut place = pos2(picture.right() + 10.0, rect.top() + 5.0);
        let visuals = ui.visuals();
        let strong = visuals.strong_text_color();
        let title = look::title_font(look::TITLE);
        painter.text(place, Align2::LEFT_TOP, &self.title, title, strong);
        place.y += 20.0;
        let color = match (chosen, self.hot) {
            // Red is hard to read there; the mark says it, too.
            (true, _) => look::ON_SELECTED,
            (false, true) => HOT,
            (false, false) => visuals.text_color(),
        };
        for line in &self.lines {
            let font = FontId::proportional(look::SMALL);
            painter.text(place, Align2::LEFT_TOP, line, font, color);
            place.y += 15.5;
        }
        response.clicked()
    }
}

/// The upper edge of a clock graph is at least here, in MHz.
pub(super) const LEAST_CLOCK: f64 = 1000.0;

pub(super) fn speed(value: Option<f64>) -> String {
    value.map_or(format::MISSING.into(), |value| {
        format!("{}/s", format::bytes(value as u64))
    })
}

pub(super) fn clock(mhz: Option<f64>) -> String {
    format::optional(mhz.map(|mhz| mhz / 1000.0), 2, "GHz")
}

pub(super) fn part(used: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (used as f64 / total as f64 * 100.0) as f32)
}

pub(super) fn used_of(used: u64, total: u64) -> String {
    format!("{} of {}", format::bytes(used), format::bytes(total))
}

pub(super) fn network_kind(network: &Network) -> &'static str {
    if network.wireless {
        "Wi-Fi"
    } else {
        "Ethernet"
    }
}

pub(super) fn gpu_name(gpu: &Gpu) -> &str {
    gpu.name.as_deref().unwrap_or(match gpu.maker {
        GpuMaker::Nvidia => "NVIDIA",
        GpuMaker::Amd => "AMD",
        GpuMaker::Intel => "Intel",
    })
}

/// Intel's driver does not tell the load.
pub(super) fn hides_load(gpu: &Gpu) -> bool {
    gpu.load.is_none() && gpu.maker == GpuMaker::Intel
}

pub(super) fn degrees_of(gpu: &Gpu) -> String {
    format::degrees(gpu.temperature)
}

pub(super) fn is_discharging(battery: &Battery) -> bool {
    battery.status.as_deref() == Some("Discharging")
}

pub(super) fn battery_status(battery: &Battery) -> &'static str {
    match battery.status.as_deref() {
        Some("Charging") => "Charging",
        Some("Discharging") => "On battery",
        Some("Full") => "Full",
        Some("Not charging") => "Not charging",
        _ => "Unknown",
    }
}
