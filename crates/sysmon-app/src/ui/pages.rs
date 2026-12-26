//! The pages of the hardware tab: graphs over the whole height, the numbers to their right.

use std::cell::Cell;

use egui::ecolor::Hsva;
use egui::{CentralPanel, Color32, Frame, Id, Panel, Rect, RichText, ScrollArea, Sense, Ui, vec2};
use sysmon_sensors::{Battery, Cpu, Disk, Gpu, GpuMaker, Memory, Network, Sensor, Snapshot};

use super::graph::{Graph, Line, Scale};
use super::hardware::*;
use super::look::{self, ACCENT, HOT, WARM};
use super::{heat_color, sensors};
use crate::format;
use crate::heat::device;
use crate::history::{Series, cpu_clock, cpu_temperature, sum};
use crate::state::{Action, Heat, Page, State, gpu_heat, sensor_heat};

/// Lowest height of the most important graph of a page, and of the others.
const BIG: f32 = 170.0;
const SMALL: f32 = 72.0;
/// Width of the numbers beside the graphs.
const NUMBERS: f32 = 212.0;
/// Narrower pages have the numbers above the graphs.
const WIDE: f32 = 620.0;
/// The second line in a graph.
const SECOND: Color32 = Color32::from_rgb(120, 170, 255);
const SWAP: Color32 = Color32::from_rgb(90, 200, 140);

/// A number with its name.
struct Value {
    name: &'static str,
    text: String,
    /// The colour of its line in a graph.
    line: Option<Color32>,
    /// The colour of the text if it is not the usual one.
    color: Option<Color32>,
}

fn value(name: &'static str, text: String) -> Value {
    Value {
        name,
        text,
        line: None,
        color: None,
    }
}

impl Value {
    fn line(self, color: Color32) -> Self {
        let line = Some(color);
        Self { line, ..self }
    }

    fn heat(self, heat: Heat, ui: &Ui) -> Self {
        let color = (heat != Heat::Normal).then(|| heat_color(heat, ui));
        Self { color, ..self }
    }
}

/// Everything on a page that is not a graph.
#[derive(Default)]
struct About {
    title: String,
    product: Option<String>,
    /// The most important numbers.
    values: Vec<Value>,
    /// Things that never or rarely change.
    details: Vec<(&'static str, String)>,
    /// What the user should know about the numbers.
    hints: Vec<&'static str>,
}

/// Shares the height of the window between the graphs. What else is on the page is only known when
/// it has been drawn, so the share comes from the last frame.
struct Heights {
    /// Height for one share.
    share: f32,
    shares: Cell<f32>,
    used: Cell<f32>,
}

impl Heights {
    fn take(&self, shares: f32, least: f32) -> f32 {
        let height = (self.share * shares).max(least).floor();
        self.shares.set(self.shares.get() + shares);
        self.used.set(self.used.get() + height);
        height
    }
}

/// What is needed for the pages.
pub(super) struct View<'a> {
    pub(super) state: &'a State,
    pub(super) snapshot: &'a Snapshot,
}

impl View<'_> {
    pub(super) fn show(&self, page: &Page, ui: &mut Ui, actions: &mut Vec<Action>) {
        let about = self.about(page, ui);
        title(ui, &about.title, about.product.as_deref());
        let wide = ui.available_width() >= WIDE;
        let numbers = !about.values.is_empty() || !about.details.is_empty();
        if wide && (numbers || !about.hints.is_empty()) {
            Panel::right("numbers")
                .exact_size(NUMBERS)
                .show_separator_line(false)
                .frame(Frame::new().inner_margin(egui::Margin {
                    left: 14,
                    ..Default::default()
                }))
                .show(ui, |ui| {
                    ScrollArea::vertical()
                        .id_salt("numbers")
                        .auto_shrink(false)
                        .show(ui, |ui| about.show(ui));
                });
        }
        CentralPanel::default().frame(Frame::NONE).show(ui, |ui| {
            let area = ScrollArea::vertical().id_salt(page).auto_shrink(false);
            area.show(ui, |ui| {
                let visible = ui.available_height();
                let id = Id::unique(("height of a share", page));
                let share = ui.data(|data| data.get_temp::<f32>(id));
                let heights = Heights {
                    share: share.unwrap_or(0.0),
                    shares: Cell::new(0.0),
                    used: Cell::new(0.0),
                };
                let top = ui.cursor().top();
                if !wide {
                    about.show(ui);
                }
                self.graphs(page, &heights, ui, actions);
                let others = ui.min_rect().bottom() - top - heights.used.get();
                if heights.shares.get() > 0.0 {
                    let share = ((visible - others - 1.0) / heights.shares.get()).max(0.0);
                    if (share - heights.share).abs() > 0.5 {
                        ui.data_mut(|data| data.insert_temp(id, share));
                        ui.ctx().request_repaint();
                    }
                }
            });
        });
    }

    fn about(&self, page: &Page, ui: &Ui) -> About {
        let snapshot = self.snapshot;
        let about = match page {
            Page::Overview => None,
            Page::Cpu => Some(self.about_cpu(&snapshot.cpu, ui)),
            Page::Memory => snapshot.memory.as_ref().map(|m| self.about_memory(m)),
            Page::Disk(name) => self.disk(name).map(about_disk),
            Page::Network(name) => self.network(name).map(about_network),
            Page::Gpu(id) => {
                let gpu = snapshot.gpus.iter().find(|gpu| gpu.id == *id);
                gpu.map(|gpu| about_gpu(gpu, ui))
            }
            Page::Battery(name) => self.battery(name).map(|b| self.about_battery(b)),
            Page::Sensors => Some(About {
                title: "All sensors".into(),
                ..About::default()
            }),
        };
        about.unwrap_or(About {
            title: "Overview".into(),
            product: snapshot.cpu.name.clone(),
            ..About::default()
        })
    }

    fn graphs(&self, page: &Page, heights: &Heights, ui: &mut Ui, actions: &mut Vec<Action>) {
        let snapshot = self.snapshot;
        let mut belongs: Vec<&Sensor> = Vec::new();
        match page {
            Page::Overview => self.overview(heights, ui),
            Page::Cpu => {
                self.cpu(&snapshot.cpu, heights, ui);
                let sensors = snapshot.sensors.iter();
                belongs.extend(sensors.filter(|sensor| device(sensor) == "CPU"));
            }
            Page::Memory => {
                if let Some(memory) = &snapshot.memory {
                    self.memory(memory, heights, ui);
                }
            }
            Page::Disk(name) => {
                let busy = [line(Series::DiskBusy(name.clone()), DISK, "Active time")];
                self.percent(ui, "Active time", heights.take(3.0, BIG), &busy);
                let lines = [
                    line(Series::DiskRead(name.clone()), DISK, "Read"),
                    line(Series::DiskWrite(name.clone()), SECOND, "Write"),
                ];
                self.speeds(ui, "Transfer rate", heights.take(2.0, SMALL), &lines);
                if let Some(disk) = self.disk(name) {
                    belongs = sensors::of_disk(disk, snapshot);
                }
            }
            Page::Network(name) => {
                let lines = [
                    line(Series::NetIn(name.clone()), NETWORK, "Receive"),
                    line(Series::NetOut(name.clone()), SECOND, "Send"),
                ];
                self.speeds(ui, "Throughput", heights.take(1.0, BIG), &lines);
            }
            Page::Gpu(id) => {
                if let Some(gpu) = snapshot.gpus.iter().find(|gpu| gpu.id == *id) {
                    self.gpu(gpu, heights, ui);
                    let address = format!("/{id}/");
                    let sensors = snapshot.sensors.iter();
                    belongs.extend(sensors.filter(|sensor| sensor.id.chip().contains(&address)));
                }
            }
            Page::Battery(name) => {
                let charge = [line(Series::Charge(name.clone()), BATTERY, "Charge")];
                self.percent(ui, "Charge", heights.take(3.0, BIG), &charge);
                if let Some(battery) = self.battery(name) {
                    let power = self.power_name(battery);
                    let lines = [line(Series::BatteryPower(name.clone()), BATTERY, power)];
                    let label = |top| format::optional(Some(top), 1, "W");
                    let height = heights.take(2.0, SMALL);
                    self.graph(ui, power, height, &lines, &Scale::Highest(5.0), label);
                }
            }
            Page::Sensors => sensors::all(self.state, &snapshot.sensors, ui, actions),
        }
        if !belongs.is_empty() {
            ui.add_space(4.0);
            sensors::table(self.state, &belongs, ui, actions);
        }
    }

    fn disk(&self, name: &str) -> Option<&Disk> {
        self.snapshot.disks.iter().find(|disk| disk.name == name)
    }

    fn network(&self, name: &str) -> Option<&Network> {
        let mut networks = self.snapshot.networks.iter();
        networks.find(|network| network.name == name)
    }

    fn battery(&self, name: &str) -> Option<&Battery> {
        let mut batteries = self.snapshot.batteries.iter();
        batteries.find(|battery| battery.name == name)
    }

    /// A graph with its name and its highest value above it.
    fn graph(
        &self,
        ui: &mut Ui,
        name: &str,
        height: f32,
        lines: &[Line],
        scale: &Scale,
        label: impl Fn(f64) -> String,
    ) {
        let graph = Graph::new(&self.state.history, self.snapshot.time, lines, scale);
        ui.spacing_mut().item_spacing.y = 3.0;
        ends(ui, name, &label(graph.top));
        let size = vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        if ui.is_rect_visible(rect) {
            let rows = if height > 140.0 { 4 } else { 2 };
            graph.paint(ui.painter(), rect, (12, rows));
            graph.explain(ui, &response, label);
        }
        ui.add_space(6.0);
    }

    fn percent(&self, ui: &mut Ui, name: &str, height: f32, lines: &[Line]) {
        self.graph(ui, name, height, lines, &Scale::Fixed(100.0), |top| {
            format::optional(Some(top), 0, "%")
        });
    }

    /// One line for reading or receiving, one for writing or sending.
    fn speeds(&self, ui: &mut Ui, name: &str, height: f32, lines: &[Line]) {
        let scale = Scale::Highest(LEAST_SPEED);
        self.graph(ui, name, height, lines, &scale, |top| speed(Some(top)));
    }

    fn degrees(&self, ui: &mut Ui, height: f32, series: Series, color: Color32, heat: Heat) {
        let color = match heat {
            Heat::Normal => color,
            Heat::Warm => WARM,
            Heat::Hot => HOT,
        };
        let lines = [line(series, color, "Temperature")];
        let scale = Scale::Fixed(100.0);
        self.graph(ui, "Temperature", height, &lines, &scale, |top| {
            format::optional(Some(top), 0, "°C")
        });
    }

    fn clock(&self, ui: &mut Ui, height: f32, series: Series, color: Color32) {
        let scale = Scale::Highest(LEAST_CLOCK);
        let lines = [line(series, color, "Speed")];
        self.graph(ui, "Speed", height, &lines, &scale, |top| clock(Some(top)));
    }

    /// Everything at one glance.
    fn overview(&self, heights: &Heights, ui: &mut Ui) {
        let snapshot = self.snapshot;
        let memory = snapshot.memory.unwrap_or_default();
        let sensor = cpu_temperature(&snapshot.sensors);
        let mut rings = vec![ring("CPU", snapshot.cpu.load, "%", ACCENT)];
        if let Some(sensor) = sensor {
            let color = match sensor_heat(sensor) {
                Heat::Normal => ACCENT,
                Heat::Warm => WARM,
                Heat::Hot => HOT,
            };
            rings.push(ring(
                "CPU temperature",
                Some(sensor.value as f32),
                "°C",
                color,
            ));
        }
        rings.push(ring(
            "Memory",
            part(memory.used(), memory.total),
            "%",
            MEMORY,
        ));
        if memory.swap_total > 0 {
            let used = part(memory.swap_used(), memory.swap_total);
            rings.push(ring("Swap", used, "%", SWAP));
        }
        for gpu in snapshot.gpus.iter().filter(|gpu| gpu.load.is_some()) {
            rings.push(ring("GPU", gpu.load, "%", GPU));
        }
        for disk in &snapshot.disks {
            rings.push(ring(&disk.name, disk.busy, "%", DISK));
        }
        rings_row(ui, &rings);

        let count = snapshot.cpu.cores.len();
        let mut cores = Vec::new();
        let mut legend = Vec::new();
        for (place, core) in snapshot.cpu.cores.iter().enumerate() {
            let color = rainbow(place, count);
            let name = format!("Core {}", core.number);
            let load = format::optional(core.load, 0, "%");
            legend.push((color, format!("{name}  {load}")));
            cores.push(line(Series::Core(core.number), color, &name));
        }
        self.percent(ui, "CPU, every core", heights.take(1.0, SMALL), &cores);
        legends(ui, &legend);

        let mut lines = vec![line(Series::Memory, MEMORY, "Memory")];
        let text = |name: &str, used, total| {
            let percent = format::optional(part(used, total), 0, "%");
            format!("{name}  {} ({percent})", used_of(used, total))
        };
        let mut legend = Vec::new();
        if memory.total > 0 {
            legend.push((MEMORY, text("Memory", memory.used(), memory.total)));
        }
        if memory.swap_total > 0 {
            lines.push(line(Series::Swap, SWAP, "Swap"));
            let text = text("Swap", memory.swap_used(), memory.swap_total);
            legend.push((SWAP, text));
        }
        self.percent(ui, "Memory and swap", heights.take(1.0, SMALL), &lines);
        legends(ui, &legend);

        let networks = &snapshot.networks;
        let lines = [
            line(Series::AllReceived, NETWORK, "Receive"),
            line(Series::AllSent, SECOND, "Send"),
        ];
        self.speeds(ui, "Network", heights.take(1.0, SMALL), &lines);
        let text = |name: &str, now: Option<f64>, all: Option<u64>| {
            format!("{name}  {}, {} in total", speed(now), size(all))
        };
        let received = sum(networks.iter().map(|n| n.received));
        let sent = sum(networks.iter().map(|n| n.sent));
        let all_received = sum(networks.iter().map(|n| n.total_received));
        let all_sent = sum(networks.iter().map(|n| n.total_sent));
        legends(
            ui,
            &[
                (NETWORK, text("Receive", received, all_received)),
                (SECOND, text("Send", sent, all_sent)),
            ],
        );

        let disks = &snapshot.disks;
        let lines = [
            line(Series::AllRead, DISK, "Read"),
            line(Series::AllWritten, SECOND, "Write"),
        ];
        self.speeds(ui, "Disks", heights.take(1.0, SMALL), &lines);
        let read = sum(disks.iter().map(|d| d.read));
        let written = sum(disks.iter().map(|d| d.written));
        let all_read = sum(disks.iter().map(|d| d.total_read));
        let all_written = sum(disks.iter().map(|d| d.total_written));
        legends(
            ui,
            &[
                (DISK, text("Read", read, all_read)),
                (SECOND, text("Write", written, all_written)),
            ],
        );
    }

    fn about_cpu(&self, cpu: &Cpu, ui: &Ui) -> About {
        let temperature = cpu_temperature(&self.snapshot.sensors);
        let heat = temperature.map_or(Heat::Normal, sensor_heat);
        let degrees = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
        let mut hints = Vec::new();
        if !sensors::shows_cpu_power(&self.snapshot.sensors) {
            hints.push("Linux shows the power of the CPU only to administrators.");
        }
        About {
            title: "CPU".into(),
            product: cpu.name.clone(),
            values: vec![
                value("Utilization", format::optional(cpu.load, 0, "%")).line(ACCENT),
                value("Speed", clock(cpu_clock(cpu))),
                value("Temperature", degrees.unwrap_or(format::MISSING.into())).heat(heat, ui),
            ],
            details: vec![("Logical processors", cpu.cores.len().to_string())],
            hints,
        }
    }

    fn cpu(&self, cpu: &Cpu, heights: &Heights, ui: &mut Ui) {
        let load = [line(Series::CpuLoad, ACCENT, "Utilization")];
        self.percent(ui, "Utilization", heights.take(3.0, BIG), &load);
        let temperature = cpu_temperature(&self.snapshot.sensors);
        let heat = temperature.map_or(Heat::Normal, sensor_heat);
        // An empty graph would only show its scale, which looks like a value.
        let (speed, degrees) = (cpu_clock(cpu).is_some(), temperature.is_some());
        if speed || degrees {
            let height = heights.take(1.0, SMALL);
            ui.columns(usize::from(speed) + usize::from(degrees), |columns| {
                let mut columns = columns.iter_mut();
                if let Some(ui) = columns.next().filter(|_| speed) {
                    self.clock(ui, height, Series::CpuClock, ACCENT);
                } else if let Some(ui) = columns.next() {
                    self.degrees(ui, height, Series::CpuTemperature, ACCENT, heat);
                }
                if let Some(ui) = columns.next().filter(|_| speed && degrees) {
                    self.degrees(ui, height, Series::CpuTemperature, ACCENT, heat);
                }
            });
        }
        const WIDTH: f32 = 150.0;
        let count = ((ui.available_width() / WIDTH) as usize).clamp(1, 8);
        // No row with only one or two in it if that can be avoided.
        let count = (count.div_ceil(2)..=count)
            .rev()
            .find(|count| cpu.cores.len().is_multiple_of(*count))
            .unwrap_or(count);
        for cores in cpu.cores.chunks(count) {
            let height = heights.take(0.5, 34.0);
            ui.columns(count, |columns| {
                for (ui, core) in columns.iter_mut().zip(cores) {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let load = format::optional(core.load, 0, "%");
                    let text = format!("{load}  {}", clock(core.mhz.map(f64::from)));
                    ends(ui, &format!("Core {}", core.number), &text);
                    let size = vec2(ui.available_width(), height);
                    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                    if ui.is_rect_visible(rect) {
                        let lines = [line(Series::Core(core.number), ACCENT, "Utilization")];
                        let scale = Scale::Fixed(100.0);
                        let now = self.snapshot.time;
                        let graph = Graph::new(&self.state.history, now, &lines, &scale);
                        graph.paint(ui.painter(), rect, (4, 2));
                        graph.explain(ui, &response, |load| format::optional(Some(load), 0, "%"));
                    }
                }
            });
        }
    }

    fn about_memory(&self, memory: &Memory) -> About {
        let used = memory.used();
        let mut values = vec![
            value("In use", format::bytes(used)).line(MEMORY),
            value("Usage", format::optional(part(used, memory.total), 0, "%")),
            value("Available", format::bytes(memory.available)),
            value("Cached files", size(memory.cached)),
            value("Reserved", size(memory.committed)),
        ];
        let mut hints = Vec::new();
        if memory.swap_total > 0 {
            values.push(value("Swap in use", format::bytes(memory.swap_used())).line(SWAP));
            values.push(value("Swap free", format::bytes(memory.swap_free)));
        } else {
            hints.push("No swap is set up.");
        }
        hints.push("Reserved is what programs have asked for. They rarely use all of it.");
        let mut details = Vec::new();
        if let Some(modules) = &self.snapshot.memory_modules {
            let slots = match modules.slots {
                Some(slots) => format!("{} of {slots}", modules.used),
                None => modules.used.to_string(),
            };
            details.extend(modules.kind.clone().map(|kind| ("Type", kind)));
            let speed = modules.speed.map(|speed| format!("{speed} MT/s"));
            details.extend(speed.map(|speed| ("Speed", speed)));
            details.extend(modules.form.clone().map(|form| ("Form", form)));
            details.push(("Slots used", slots));
        }
        About {
            title: "Memory".into(),
            product: Some(format::bytes(memory.total)),
            values,
            details,
            hints,
        }
    }

    fn memory(&self, memory: &Memory, heights: &Heights, ui: &mut Ui) {
        let lines = [line(Series::Memory, MEMORY, "Memory")];
        self.percent(ui, "Memory usage", heights.take(3.0, BIG), &lines);
        if memory.swap_total > 0 {
            let lines = [line(Series::Swap, SWAP, "Swap")];
            self.percent(ui, "Swap usage", heights.take(2.0, SMALL), &lines);
        }
        let Some(free) = memory.free.filter(|free| *free <= memory.available) else {
            return;
        };
        ends(ui, "What the memory is used for", "");
        let parts = [
            ("Programs", memory.used(), MEMORY.gamma_multiply(0.75)),
            (
                "Files, given back when needed",
                memory.available - free,
                MEMORY.gamma_multiply(0.35),
            ),
            ("Free", free, look::HOVERED),
        ];
        let size = vec2(ui.available_width(), 30.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let mut left = rect.left();
        for (_, bytes, color) in parts {
            let width = rect.width() * bytes as f32 / memory.total.max(1) as f32;
            let place = Rect::from_x_y_ranges(left..=left + width, rect.y_range());
            // A thin gap between the parts.
            let place = place.with_max_x(place.right() - 1.0);
            ui.painter().rect_filled(place, 0.0, color);
            left += width;
        }
        let text = |(name, bytes, color)| (color, format!("{name}  {}", format::bytes(bytes)));
        legends(ui, &parts.map(text));
    }

    fn gpu(&self, gpu: &Gpu, heights: &Heights, ui: &mut Ui) {
        if gpu.asleep {
            ui.weak("Asleep right now to save power.");
            return;
        }
        if hides_load(gpu) {
            let height = heights.take(3.0, BIG);
            self.clock(ui, height, Series::GpuClock(gpu.id), GPU);
        } else {
            let lines = [line(Series::GpuLoad(gpu.id), GPU, "Utilization")];
            self.percent(ui, "Utilization", heights.take(3.0, BIG), &lines);
        }
        if gpu.video.is_some() {
            let lines = [line(Series::GpuVideo(gpu.id), SECOND, "Video")];
            let name = "Watching and recording video";
            self.percent(ui, name, heights.take(1.0, SMALL), &lines);
        }
        if gpu.memory_used.is_some() {
            let lines = [line(Series::GpuMemory(gpu.id), MEMORY, "Memory")];
            let scale = match gpu.memory_total {
                Some(total) => Scale::Fixed(total as f64),
                None => Scale::Highest(LEAST_GPU_MEMORY),
            };
            let height = heights.take(1.0, SMALL);
            self.graph(ui, "Memory", height, &lines, &scale, |bytes| {
                format::bytes(bytes as u64)
            });
        }
        if gpu.temperature.is_some() {
            let height = heights.take(1.0, SMALL);
            let series = Series::GpuTemperature(gpu.id);
            self.degrees(ui, height, series, GPU, gpu_heat(gpu));
        }
    }

    fn power_name(&self, battery: &Battery) -> &'static str {
        let discharging = |battery: &&Battery| is_discharging(battery);
        let only = self.snapshot.batteries.iter().filter(discharging).count() == 1;
        match battery.status.as_deref() {
            // It feeds everything, so this is what the whole computer uses.
            Some("Discharging") if only => "Computer uses",
            Some("Discharging") => "Supplies",
            Some("Charging") => "Charging with",
            _ => "Power",
        }
    }

    fn about_battery(&self, battery: &Battery) -> About {
        let power = format::optional(battery.power, 1, "W");
        About {
            title: "Battery".into(),
            product: Some(battery.name.clone()),
            values: vec![
                value("Charge", format::optional(battery.percent, 0, "%")).line(BATTERY),
                value("Status", battery_status(battery).into()),
                value(self.power_name(battery), power),
                value("Health", format::optional(battery.health, 0, "%")),
            ],
            ..About::default()
        }
    }
}

/// The upper edge of a graph of graphics memory is at least here.
const LEAST_GPU_MEMORY: f64 = 256.0 * 1024.0 * 1024.0;

fn about_disk(disk: &Disk) -> About {
    About {
        title: format!("Disk ({})", disk.name),
        product: disk.model.clone(),
        values: vec![
            value("Active time", format::optional(disk.busy, 0, "%")),
            value("Read speed", speed(disk.read)).line(DISK),
            value("Write speed", speed(disk.written)).line(SECOND),
        ],
        details: vec![
            ("Read since start", size(disk.total_read)),
            ("Written since start", size(disk.total_written)),
        ],
        ..About::default()
    }
}

fn about_network(network: &Network) -> About {
    About {
        title: network_kind(network).into(),
        product: Some(network.name.clone()),
        values: vec![
            value("Receive", speed(network.received)).line(NETWORK),
            value("Send", speed(network.sent)).line(SECOND),
        ],
        details: vec![
            ("Received since start", size(network.total_received)),
            ("Sent since start", size(network.total_sent)),
        ],
        ..About::default()
    }
}

fn about_gpu(gpu: &Gpu, ui: &Ui) -> About {
    let mut about = About {
        title: "GPU".into(),
        product: Some(gpu_name(gpu).to_owned()),
        ..About::default()
    };
    if gpu.asleep {
        return about;
    }
    let fan = match gpu.fan_rpm {
        Some(rpm) => format::optional(Some(rpm), 0, "rpm"),
        None => format::optional(gpu.fan, 0, "%"),
    };
    if hides_load(gpu) {
        about
            .hints
            .push("Intel's driver shows the utilization only to administrators.");
    } else {
        let load = format::optional(gpu.load, 0, "%");
        about.values.push(value("Utilization", load).line(GPU));
        if gpu.maker == GpuMaker::Intel {
            about.hints.push(
                "Added up from your own programs. What the system itself does on the graphics \
                 card is only shown to administrators.",
            );
        }
    }
    if let Some(video) = gpu.video {
        let video = format::optional(Some(video), 0, "%");
        about.values.push(value("Video", video).line(SECOND));
    }
    about
        .values
        .push(value("Speed", clock(gpu.mhz.map(f64::from))));
    if let Some(used) = gpu.memory_used {
        let text = match gpu.memory_total {
            Some(total) => used_of(used, total),
            None => format::bytes(used),
        };
        about.values.push(value("Memory", text).line(MEMORY));
    }
    about.values.extend([
        value("Temperature", degrees_of(gpu)).heat(gpu_heat(gpu), ui),
        value("Power", format::optional(gpu.power, 1, "W")),
        value("Fan", fan),
    ]);
    about.details.push(("Address", gpu.id.to_string()));
    about
}

impl About {
    fn show(&self, ui: &mut Ui) {
        /// Of one number. Long ones get the place of two.
        const WIDTH: f32 = 96.0;
        const HEIGHT: f32 = 42.0;
        /// Room for the coloured mark.
        const MARK: f32 = 9.0;
        let per_row = ((ui.available_width() / WIDTH) as usize).max(1);
        let long = |value: &Value| value.text.len() > 9;
        let mut rows: Vec<Vec<(usize, &Value)>> = Vec::new();
        let mut place = per_row;
        for value in &self.values {
            let need = if long(value) { per_row.min(2) } else { 1 };
            if place + need > per_row {
                rows.push(Vec::new());
                place = 0;
            }
            if let Some(row) = rows.last_mut() {
                row.push((place, value));
            }
            place += need;
        }
        ui.spacing_mut().item_spacing.y = 7.0;
        for row in rows {
            let size = vec2(ui.available_width(), HEIGHT);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            for (place, value) in row {
                let start = rect.min + vec2(place as f32 * WIDTH, 0.0);
                if let Some(color) = value.line {
                    let mark = Rect::from_min_size(start, vec2(3.0, HEIGHT - 6.0));
                    ui.painter().rect_filled(mark, 0.0, color);
                }
                let cell = Rect::from_min_max(start + vec2(MARK, 0.0), rect.max);
                let color = value.color.unwrap_or(ui.visuals().strong_text_color());
                let cell = egui::UiBuilder::new().max_rect(cell);
                ui.scope_builder(cell, |ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.weak(RichText::new(value.name).size(look::SMALL));
                    ui.label(RichText::new(&value.text).heading().color(color));
                });
            }
        }
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(4.0);
        let width = ui.available_width().min(2.0 * WIDTH);
        for (name, text) in &self.details {
            let (rect, _) = ui.allocate_exact_size(vec2(width, 15.0), Sense::hover());
            let rect = rect.with_min_x(rect.left() + MARK);
            let small = |text: &str| RichText::new(text).size(look::SMALL);
            let left = egui::Layout::left_to_right(egui::Align::Center);
            let right = egui::Layout::right_to_left(egui::Align::Center);
            let place = |layout| egui::UiBuilder::new().max_rect(rect).layout(layout);
            ui.scope_builder(place(left), |ui| ui.weak(small(name)));
            ui.scope_builder(place(right), |ui| ui.label(small(text).strong()));
        }
        for hint in &self.hints {
            ui.add_space(4.0);
            let hint = egui::Label::new(RichText::new(*hint).size(look::SMALL).weak());
            let margin = egui::Margin {
                left: MARK as i8,
                ..Default::default()
            };
            Frame::new()
                .inner_margin(margin)
                .show(ui, |ui| ui.add(hint.wrap()));
        }
        ui.add_space(6.0);
    }
}

fn line(series: Series, color: Color32, name: &str) -> Line {
    Line {
        series,
        color,
        name: name.to_owned(),
    }
}

/// Clearly different colours for many lines.
fn rainbow(place: usize, count: usize) -> Color32 {
    let hue = place as f32 / count.max(1) as f32;
    // Neighbours differ in brightness as well.
    let light = if place.is_multiple_of(2) { 0.95 } else { 0.72 };
    Hsva::new(hue, 0.62, light, 1.0).into()
}

struct Ring {
    name: String,
    part: Option<f32>,
    text: String,
    color: Color32,
}

fn ring(name: &str, value: Option<f32>, unit: &str, color: Color32) -> Ring {
    Ring {
        name: name.to_owned(),
        // 100 degrees are a full ring, too.
        part: value.map(|value| (value / 100.0).clamp(0.0, 1.0)),
        text: format::optional(value, 0, unit),
        color,
    }
}

fn rings_row(ui: &mut Ui, rings: &[Ring]) {
    use egui::{Align2, FontId, Shape, Stroke};
    const SIZE: egui::Vec2 = vec2(94.0, 92.0);
    ui.horizontal_wrapped(|ui| {
        for ring in rings {
            let (rect, response) = ui.allocate_exact_size(SIZE, Sense::hover());
            let label = format!("{} {}", ring.name, ring.text);
            response
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label.as_str()));
            let center = rect.center_top() + vec2(0.0, 38.0);
            // Open at the bottom, like the dial of a car.
            let arc = |part: f32, color| {
                let points = (0..=60u8).map(|step| {
                    let angle = 0.75 + 1.5 * part * f32::from(step) / 60.0;
                    center + 32.0 * egui::Vec2::angled(angle * std::f32::consts::PI)
                });
                Shape::line(points.collect(), Stroke::new(6.0, color))
            };
            ui.painter().add(arc(1.0, look::HOVERED));
            if let Some(part) = ring.part.filter(|part| *part > 0.0) {
                ui.painter().add(arc(part, ring.color));
            }
            let strong = ui.visuals().strong_text_color();
            let font = look::title_font(look::HEADING);
            let (middle, text) = (Align2::CENTER_CENTER, &ring.text);
            ui.painter().text(center, middle, text, font, strong);
            let below = rect.center_bottom() - vec2(0.0, 12.0);
            let font = FontId::proportional(look::SMALL);
            let weak = ui.visuals().text_color();
            ui.painter().text(below, middle, &ring.name, font, weak);
        }
    });
    ui.add_space(4.0);
}

/// Says below a graph which colour is what.
fn legends(ui: &mut Ui, legend: &[(Color32, String)]) {
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = vec2(14.0, 2.0);
        ui.horizontal_wrapped(|ui| {
            for (color, text) in legend {
                const BOX: f32 = 9.0;
                let font = egui::FontId::proportional(look::SMALL);
                let light = ui.visuals().text_color();
                let words = ui.painter().layout_no_wrap(text.clone(), font, light);
                // In one piece, so that a line never ends between the box and its text.
                let size = vec2(BOX + 5.0 + words.size().x, words.size().y);
                let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, text.as_str())
                });
                let middle = rect.left_center() + vec2(BOX / 2.0, 0.0);
                let square = Rect::from_center_size(middle, egui::Vec2::splat(BOX));
                ui.painter().rect_filled(square, 0.0, *color);
                let place = rect.min + vec2(BOX + 5.0, 0.0);
                ui.painter().galley(place, words, light);
            }
        });
    });
    ui.add_space(6.0);
}

fn title(ui: &mut Ui, name: &str, product: Option<&str>) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(name).heading().strong());
        if let Some(product) = product {
            ui.add(egui::Label::new(RichText::new(product).size(look::TITLE).weak()).truncate());
        }
    });
    ui.add_space(4.0);
}

/// Small text at both ends of a line.
fn ends(ui: &mut Ui, left: &str, right: &str) {
    ui.horizontal(|ui| {
        ui.weak(RichText::new(left).size(look::SMALL));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(egui::Label::new(RichText::new(right).size(look::SMALL).weak()).truncate());
        });
    });
}

fn size(bytes: Option<u64>) -> String {
    bytes.map_or(format::MISSING.into(), format::bytes)
}
