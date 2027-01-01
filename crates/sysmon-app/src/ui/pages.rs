//! The pages of the hardware tab: graphs over the whole height, the numbers to their right.

use std::cell::Cell;
use std::collections::{BTreeSet, HashSet};
use std::net::IpAddr;

use egui::containers::menu::{MenuButton, MenuConfig};
use egui::ecolor::Hsva;
use egui::{
    CentralPanel, Color32, Frame, Id, Panel, PopupCloseBehavior, Rect, Response, RichText,
    ScrollArea, Sense, Ui, vec2,
};
use sysmon_sensors::{
    Battery, Core, Cpu, Disk, Gpu, GpuMaker, Memory, Network, Process, Sensor, SensorKind, Snapshot,
};

use super::graph::{Graph, Line, Scale};
use super::hardware::*;
use super::look::{self, ACCENT, HOT, WARM};
use super::{heat_color, menu, sensors};
use crate::drives::DriveInfo;
use crate::handbook;
use crate::heat::device;
use crate::history::{Series, cpu_clock, cpu_temperature, sum};
use crate::processes::{Choice, Program, Sorting, Uses, biggest, programs};
use crate::state::{Action, Heat, Kinds, Page, State, Tab, gpu_heat, sensor_heat};
use crate::system::Section;
use crate::{format, graphs};

/// Lowest height of the most important graph of a page, and of the others.
const BIG: f32 = 170.0;
const SMALL: f32 = 100.0;
/// Lowest height of the graphs that show everything at a glance.
const GLANCE: f32 = 170.0;
/// Smaller graphs stand side by side if each gets this width.
const COLUMN: f32 = 260.0;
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

/// A graph before it is drawn.
struct Chart {
    name: String,
    lines: Vec<Line>,
    scale: Scale,
    /// Writes a value with its unit.
    label: fn(f64) -> String,
}

fn chart(name: &str, lines: Vec<Line>, scale: Scale, label: fn(f64) -> String) -> Chart {
    Chart {
        name: name.to_owned(),
        lines,
        scale,
        label,
    }
}

fn percent(name: &str, lines: Vec<Line>) -> Chart {
    chart(name, lines, Scale::Fixed(100.0), |value| {
        format::optional(Some(value), 0, "%")
    })
}

/// One line for reading or receiving, one for writing or sending.
fn speeds(name: &str, lines: Vec<Line>) -> Chart {
    let scale = Scale::Highest(LEAST_SPEED);
    chart(name, lines, scale, |value| speed(Some(value)))
}

fn degrees(name: &str, lines: Vec<Line>) -> Chart {
    chart(name, lines, Scale::Fixed(100.0), |value| {
        format::degrees(Some(value))
    })
}

fn clocks(name: &str, lines: Vec<Line>) -> Chart {
    let scale = Scale::Highest(LEAST_CLOCK);
    chart(name, lines, scale, |value| clock(Some(value)))
}

fn watts(name: &str, lines: Vec<Line>) -> Chart {
    chart(name, lines, Scale::Highest(5.0), |value| {
        format::optional(Some(value), 1, "W")
    })
}

fn milliseconds(value: f64) -> String {
    let digits = if value < 10.0 { 2 } else { 0 };
    format::optional(Some(value), digits, "ms")
}

fn turns(name: &str, lines: Vec<Line>) -> Chart {
    chart(name, lines, Scale::Highest(1000.0), |value| {
        format::optional(Some(value), 0, "rpm")
    })
}

fn memory(name: &str, lines: Vec<Line>, scale: Scale) -> Chart {
    chart(name, lines, scale, |bytes| format::bytes(bytes as u64))
}

/// One line for each of these sensors that has this kind.
fn sensor_lines<'a>(sensors: impl Iterator<Item = &'a Sensor>, kind: SensorKind) -> Vec<Line> {
    let sensors: Vec<_> = sensors.filter(|sensor| sensor.kind == kind).collect();
    let line = |(place, sensor): (usize, &&Sensor)| Line {
        series: Series::Sensor(sensor.id.clone()),
        color: rainbow(place, sensors.len()),
        name: sensor.label.clone(),
    };
    sensors.iter().enumerate().map(line).collect()
}

fn temperature_color(heat: Heat, usual: Color32) -> Color32 {
    match heat {
        Heat::Normal => usual,
        Heat::Warm => WARM,
        Heat::Hot => HOT,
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
    pub(super) page: &'a Page,
}

impl View<'_> {
    pub(super) fn show(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let page = self.page;
        let about = self.about(page, ui);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                let help = ui.small_button("?").on_hover_text("What does this mean?");
                if help.clicked() {
                    actions.push(Action::SearchHandbook(String::new()));
                    actions.push(Action::ReadChapter(handbook::about(page)));
                }
                self.choice_of_graphs(ui, actions);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Min), |ui| {
                    title(ui, &about.title, about.product.as_deref());
                });
            });
        });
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

    /// A menu with a tick for each graph that can be hidden.
    fn choice_of_graphs(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let mut names = graphs::names(self.page).peekable();
        if names.peek().is_none() {
            return;
        }
        // Open until a click beside it, so that several can be changed.
        let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let button = egui::Button::new(RichText::new("Graphs …").size(look::SMALL)).small();
        MenuButton::from_button(button).config(config).ui(ui, |ui| {
            for name in names {
                let mut shown = self.shows(name);
                if ui.checkbox(&mut shown, name).changed() {
                    actions.push(Action::ShowGraph(self.page.clone(), name, shown));
                }
            }
        });
    }

    fn about(&self, page: &Page, ui: &Ui) -> About {
        let snapshot = self.snapshot;
        let about = match page {
            Page::Overview => None,
            Page::Cpu => Some(self.about_cpu(&snapshot.cpu, ui)),
            Page::Memory => snapshot.memory.as_ref().map(|m| self.about_memory(m)),
            Page::Disk(name) => self.disk(name).map(about_disk),
            Page::Network(name) => self.network(name).map(|network| {
                let news = self.state.connections.as_ref();
                about_network(network, news.map_or(&[][..], |news| &news.addresses))
            }),
            Page::Gpu(id) => {
                let gpu = snapshot.gpus.iter().find(|gpu| gpu.id == *id);
                gpu.map(|gpu| about_gpu(gpu, self.heat_limit(), ui))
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
                self.cpu(&snapshot.cpu, heights, ui, actions);
                let sensors = snapshot.sensors.iter();
                belongs.extend(sensors.filter(|sensor| device(sensor) == "CPU"));
            }
            Page::Memory => {
                if let Some(memory) = &snapshot.memory {
                    self.memory(memory, heights, ui, actions);
                }
            }
            Page::Disk(name) => {
                let busy = vec![line(Series::DiskBusy(name.clone()), DISK, "Active time")];
                self.big(ui, heights, &percent("Active time", busy));
                if let Some(disk) = self.disk(name) {
                    self.drives_of(disk, ui);
                    belongs = sensors::of_disk(disk, snapshot);
                }
                let title = "Your programs that read and write the most, on all disks";
                self.top(ui, (title, Sorting::Disk, DISK), None, actions);
                let read = || line(Series::DiskRead(name.clone()), DISK, "Read");
                let write = || line(Series::DiskWrite(name.clone()), SECOND, "Write");
                let answer = line(Series::DiskAnswer(name.clone()), DISK, "Answer time");
                let accesses = line(Series::DiskAccesses(name.clone()), DISK, "Accesses");
                let sensors = belongs.iter().copied();
                let temperatures = sensor_lines(sensors, SensorKind::Temperature);
                let charts = [
                    speeds("Transfer rate", vec![read(), write()]),
                    degrees("Temperature", temperatures),
                    speeds("Read", vec![read()]),
                    speeds("Write", vec![write()]),
                    chart(
                        "Answer time",
                        vec![answer],
                        Scale::Highest(1.0),
                        milliseconds,
                    ),
                    chart(
                        "Accesses per second",
                        vec![accesses],
                        Scale::Highest(10.0),
                        |count| format::count(count.round() as u64),
                    ),
                ];
                self.grid(ui, heights, &charts);
            }
            Page::Network(name) => {
                let receive = || line(Series::NetIn(name.clone()), NETWORK, "Receive");
                let send = || line(Series::NetOut(name.clone()), SECOND, "Send");
                self.big(ui, heights, &speeds("Throughput", vec![receive(), send()]));
                let charts = [
                    speeds("Receive", vec![receive()]),
                    speeds("Send", vec![send()]),
                ];
                self.grid(ui, heights, &charts);
                self.connected(ui, actions);
            }
            Page::Gpu(id) => {
                if let Some(gpu) = snapshot.gpus.iter().find(|gpu| gpu.id == *id) {
                    self.gpu(gpu, heights, ui, actions);
                    let address = format!("/{id}/");
                    let sensors = snapshot.sensors.iter();
                    belongs.extend(sensors.filter(|sensor| sensor.id.chip().contains(&address)));
                }
            }
            Page::Battery(name) => {
                let charge = vec![line(Series::Charge(name.clone()), BATTERY, "Charge")];
                self.big(ui, heights, &percent("Charge", charge));
                if let Some(battery) = self.battery(name) {
                    let power = self.power_name(battery);
                    let line = line(Series::BatteryPower(name.clone()), BATTERY, power);
                    let sensors = snapshot.sensors.iter();
                    let sensors = sensors.filter(|sensor| sensor.chip == *name);
                    let voltage = sensor_lines(sensors, SensorKind::Voltage);
                    let volts = |value| format::sensor(SensorKind::Voltage, value);
                    let voltage = chart("Voltage", voltage, Scale::Highest(5.0), volts);
                    self.grid(ui, heights, &[watts(power, vec![line]), voltage]);
                }
            }
            Page::Sensors => {
                let lines = |kind| sensor_lines(snapshot.sensors.iter(), kind);
                let charts = [
                    degrees("Temperatures", lines(SensorKind::Temperature)),
                    turns("Fans", lines(SensorKind::Fan)),
                    watts("Power", lines(SensorKind::Power)),
                ];
                self.grid(ui, heights, &charts);
                sensors::all(self.state, &snapshot.sensors, ui, actions);
            }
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
    fn graph(&self, ui: &mut Ui, height: f32, chart: &Chart) {
        let (now, lines) = (self.snapshot.time, &chart.lines);
        let graph = Graph::new(&self.state.history, now, lines, &chart.scale);
        ui.spacing_mut().item_spacing.y = 3.0;
        ends(ui, &chart.name, &(chart.label)(graph.top));
        let size = vec2(ui.available_width(), height);
        let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
        if ui.is_rect_visible(rect) {
            let columns = if size.x > 400.0 { 12 } else { 6 };
            graph.paint(ui.painter(), rect, (columns, 4));
            graph.axes(ui.painter(), rect, chart.label);
            graph.explain(ui, &response, chart.label);
        }
        ui.add_space(6.0);
    }

    /// The most important graph of a page.
    fn big(&self, ui: &mut Ui, heights: &Heights, chart: &Chart) {
        self.graph(ui, heights.take(2.0, BIG), chart);
    }

    /// Smaller graphs side by side. Those without any value are left out, because their scale alone
    /// would look like a value.
    fn grid(&self, ui: &mut Ui, heights: &Heights, charts: &[Chart]) {
        let history = &self.state.history;
        let known = |chart: &&Chart| chart.lines.iter().any(|line| history.knows(&line.series));
        let charts = charts.iter().filter(|chart| self.shows(&chart.name));
        let charts: Vec<_> = charts.filter(known).collect();
        let most = ((ui.available_width() / COLUMN) as usize).clamp(1, 3);
        // Three in a row only if that fills all rows.
        let count = match charts.len() {
            4 => most.min(2),
            _ => most,
        };
        for row in charts.chunks(count) {
            let height = heights.take(1.0, SMALL);
            ui.columns(row.len(), |columns| {
                for (ui, chart) in columns.iter_mut().zip(row) {
                    self.graph(ui, height, chart);
                }
            });
        }
    }

    fn heat_limit(&self) -> Option<u8> {
        self.state.settings.heat_limit
    }

    /// Whether the user wants this graph.
    fn shows(&self, name: &str) -> bool {
        self.state.settings.hidden.shows(self.page, name)
    }

    /// A wide graph with the numbers of its lines below it.
    fn glance(&self, ui: &mut Ui, heights: &Heights, chart: &Chart, legend: &[(Color32, String)]) {
        self.graph(ui, heights.take(1.0, GLANCE), chart);
        legends(ui, legend);
    }

    /// Everything at one glance.
    fn overview(&self, heights: &Heights, ui: &mut Ui) {
        let snapshot = self.snapshot;
        let memory = snapshot.memory.unwrap_or_default();
        let sensor = cpu_temperature(&snapshot.sensors);
        let mut tiles = vec![meter("CPU", snapshot.cpu.load, "%", ACCENT)];
        if let Some(sensor) = sensor {
            let color = temperature_color(sensor_heat(sensor, self.heat_limit()), ACCENT);
            tiles.push(Meter {
                text: format::degrees(Some(sensor.value)),
                ..meter("CPU temperature", Some(sensor.value as f32), "", color)
            });
        }
        tiles.push(meter(
            "Memory",
            part(memory.used(), memory.total),
            "%",
            MEMORY,
        ));
        if memory.swap_total > 0 {
            let used = part(memory.swap_used(), memory.swap_total);
            tiles.push(meter("Swap", used, "%", SWAP));
        }
        for gpu in snapshot.gpus.iter().filter(|gpu| gpu.load.is_some()) {
            tiles.push(meter("GPU", gpu.load, "%", GPU));
        }
        for disk in &snapshot.disks {
            tiles.push(meter(&disk.name, disk.busy, "%", DISK));
        }
        meters(ui, &tiles);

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
        if self.shows("CPU, every core") {
            self.glance(ui, heights, &percent("CPU, every core", cores), &legend);
        }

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
        if self.shows("Memory and swap") {
            self.glance(ui, heights, &percent("Memory and swap", lines), &legend);
        }

        let networks = &snapshot.networks;
        let lines = vec![
            line(Series::AllReceived, NETWORK, "Receive"),
            line(Series::AllSent, SECOND, "Send"),
        ];
        let chart = speeds("Network", lines);
        let text = |name: &str, now: Option<f64>, all: Option<u64>| {
            format!("{name}  {}, {} in total", speed(now), size(all))
        };
        let received = sum(networks.iter().map(|n| n.received));
        let sent = sum(networks.iter().map(|n| n.sent));
        let all_received = sum(networks.iter().map(|n| n.total_received));
        let all_sent = sum(networks.iter().map(|n| n.total_sent));
        let legend = [
            (NETWORK, text("Receive", received, all_received)),
            (SECOND, text("Send", sent, all_sent)),
        ];
        if self.shows("Network") {
            self.glance(ui, heights, &chart, &legend);
        }

        let disks = &snapshot.disks;
        let lines = vec![
            line(Series::AllRead, DISK, "Read"),
            line(Series::AllWritten, SECOND, "Write"),
        ];
        let chart = speeds("Disks", lines);
        let read = sum(disks.iter().map(|d| d.read));
        let written = sum(disks.iter().map(|d| d.written));
        let all_read = sum(disks.iter().map(|d| d.total_read));
        let all_written = sum(disks.iter().map(|d| d.total_written));
        let legend = [
            (DISK, text("Read", read, all_read)),
            (SECOND, text("Write", written, all_written)),
        ];
        if self.shows("Disks") {
            self.glance(ui, heights, &chart, &legend);
        }
        if self.shows("GPU") {
            self.overview_of_gpus(heights, ui);
        }
        if self.shows("Temperatures") {
            self.overview_of_temperatures(heights, ui);
        }
    }

    fn overview_of_gpus(&self, heights: &Heights, ui: &mut Ui) {
        let several = self.snapshot.gpus.len() > 1;
        for gpu in &self.snapshot.gpus {
            if gpu.load.is_none() {
                continue;
            }
            let name = match several {
                true => format!("GPU ({})", gpu_name(gpu)),
                false => "GPU".to_owned(),
            };
            let load = format::optional(gpu.load, 0, "%");
            let mut lines = vec![line(Series::GpuLoad(gpu.id), GPU, "Utilization")];
            let mut legend = vec![(GPU, format!("Utilization  {load}"))];
            if gpu.video.is_some() {
                lines.push(line(Series::GpuVideo(gpu.id), SECOND, "Video"));
                let video = format::optional(gpu.video, 0, "%");
                legend.push((SECOND, format!("Video  {video}")));
            }
            self.glance(ui, heights, &percent(&name, lines), &legend);
        }
    }

    /// One line for each part of the computer, not for each of its sensors.
    fn overview_of_temperatures(&self, heights: &Heights, ui: &mut Ui) {
        let snapshot = self.snapshot;
        let mut parts = Vec::new();
        if let Some(sensor) = cpu_temperature(&snapshot.sensors) {
            parts.push((Series::CpuTemperature, "CPU".to_owned(), sensor.value));
        }
        for gpu in &snapshot.gpus {
            if let Some(degrees) = gpu.temperature {
                let name = gpu_name(gpu).to_owned();
                parts.push((Series::GpuTemperature(gpu.id), name, degrees.into()));
            }
        }
        for disk in &snapshot.disks {
            let mut sensors = sensors::of_disk(disk, snapshot).into_iter();
            // The first one stands for the whole disk.
            if let Some(sensor) = sensors.find(|sensor| sensor.kind == SensorKind::Temperature) {
                let series = Series::Sensor(sensor.id.clone());
                parts.push((series, disk.name.clone(), sensor.value));
            }
        }
        if parts.is_empty() {
            return;
        }
        let count = parts.len();
        let mut lines = Vec::new();
        let mut legend = Vec::new();
        for (place, (series, name, value)) in parts.into_iter().enumerate() {
            let color = rainbow(place, count);
            let value = format::sensor(SensorKind::Temperature, value);
            legend.push((color, format!("{name}  {value}")));
            lines.push(line(series, color, &name));
        }
        self.glance(ui, heights, &degrees("Temperatures", lines), &legend);
    }

    fn about_cpu(&self, cpu: &Cpu, ui: &Ui) -> About {
        let temperature = cpu_temperature(&self.snapshot.sensors);
        let heat = temperature.map_or(Heat::Normal, |s| sensor_heat(s, self.heat_limit()));
        let degrees = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
        let mut hints = Vec::new();
        if !sensors::shows_cpu_power(&self.snapshot.sensors) {
            hints.push("Linux shows the power of the CPU only to administrators.");
        }
        let facts = &cpu.facts;
        let mut details = Vec::new();
        details.extend(facts.cores.map(|cores| ("Cores", cores.to_string())));
        details.push(("Logical processors", cpu.cores.len().to_string()));
        let most = facts.most_mhz.map(|mhz| clock(Some(f64::from(mhz))));
        details.extend(most.map(|most| ("Highest speed", most)));
        let names = ["L1 cache", "L2 cache", "L3 cache", "L4 cache"];
        for (name, bytes) in names.into_iter().zip(facts.caches) {
            details.extend(bytes.map(|bytes| (name, format::bytes(bytes))));
        }
        let processes = self.snapshot.processes.len();
        if processes > 0 {
            details.push(("Processes", format::count(processes as u64)));
        }
        let threads = cpu.threads.map(|count| format::count(count.into()));
        details.extend(threads.map(|count| ("Threads", count)));
        let running = self.snapshot.running.map(format::long);
        details.extend(running.map(|time| ("Running for", time)));
        hints.push("System is the part of the utilization that Linux itself needs.");
        if cpu.waiting.is_some() {
            hints.push("Waiting is how much of the time programs had to wait for a free core.");
        }
        About {
            title: "CPU".into(),
            product: cpu.name.clone(),
            values: vec![
                value("Utilization", format::optional(cpu.load, 0, "%")).line(ACCENT),
                value("System", format::optional(cpu.system, 0, "%")).line(SECOND),
                value("Speed", clock(cpu_clock(cpu))),
                value("Temperature", degrees.unwrap_or(format::MISSING.into())).heat(heat, ui),
                value("Waiting", format::optional(cpu.waiting, 1, "%")),
            ],
            details,
            hints,
        }
    }

    fn cpu(&self, cpu: &Cpu, heights: &Heights, ui: &mut Ui, actions: &mut Vec<Action>) {
        let load = vec![
            line(Series::CpuLoad, ACCENT, "Utilization"),
            line(Series::CpuSystem, SECOND, "System"),
        ];
        self.big(ui, heights, &percent("Utilization", load));
        let title = ("Programs that work the most", Sorting::Load, ACCENT);
        self.top(ui, title, Some(100.0), actions);
        let sensors = &self.snapshot.sensors;
        let heat = cpu_temperature(sensors);
        let heat = heat.map_or(Heat::Normal, |s| sensor_heat(s, self.heat_limit()));
        let color = temperature_color(heat, ACCENT);
        let clock_of = |(place, core): (usize, &Core)| {
            let color = rainbow(place, cpu.cores.len());
            let name = format!("Core {}", core.number);
            line(Series::CoreClock(core.number), color, &name)
        };
        let own = |kind| sensor_lines(sensors.iter().filter(|s| device(s) == "CPU"), kind);
        let temperature = line(Series::CpuTemperature, color, "Temperature");
        let speed = line(Series::CpuClock, ACCENT, "Speed");
        let speeds = cpu.cores.iter().enumerate().map(clock_of).collect();
        let charts = [
            clocks("Speed", vec![speed]),
            degrees("Temperature", vec![temperature]),
            clocks("Speed of every core", speeds),
            degrees("All temperatures", own(SensorKind::Temperature)),
            watts("Power", own(SensorKind::Power)),
            turns("Fans", sensor_lines(sensors.iter(), SensorKind::Fan)),
        ];
        self.grid(ui, heights, &charts);
        if !self.shows("Utilization of every core") {
            return;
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
            value("Free", size(memory.free)),
            value("System", size(memory.system)),
            value("Shared", size(memory.shared)),
            value("Not written yet", size(memory.unwritten)),
        ];
        if let Some(waiting) = memory.waiting {
            let text = format::optional(Some(waiting), 1, "%");
            values.push(value("Waiting", text));
        }
        let mut hints = Vec::new();
        if memory.swap_total > 0 {
            values.push(value("Swap in use", format::bytes(memory.swap_used())).line(SWAP));
            values.push(value("Swap free", format::bytes(memory.swap_free)));
        } else {
            hints.push("No swap is set up.");
        }
        hints.push("Reserved is what programs have asked for. They rarely use all of it.");
        hints.push("Not written yet are changed files on their way to the disk.");
        if memory.waiting.is_some() {
            hints.push(
                "Waiting is how much of the time programs had to wait for memory. If it is often \
                 above 0, the computer needs more.",
            );
        }
        let mut details = Vec::new();
        if let Some(modules) = &self.snapshot.memory_modules {
            let used = modules.modules.len();
            let slots = match modules.slots {
                Some(slots) => format!("{used} of {slots}"),
                None => used.to_string(),
            };
            details.extend(modules.kind.clone().map(|kind| ("Type", kind)));
            let speed = modules.speed.map(|speed| format!("{speed} MT/s"));
            details.extend(speed.map(|speed| ("Speed", speed)));
            details.extend(modules.form.clone().map(|form| ("Form", form)));
            details.push(("Slots used", slots));
            details.extend(
                modules
                    .most
                    .map(|most| ("Most that fits", format::bytes(most))),
            );
        }
        About {
            title: "Memory".into(),
            product: Some(format::bytes(memory.total)),
            values,
            details,
            hints,
        }
    }

    fn memory(&self, memory: &Memory, heights: &Heights, ui: &mut Ui, actions: &mut Vec<Action>) {
        let used = vec![line(Series::Memory, MEMORY, "Memory")];
        self.big(ui, heights, &percent("Memory usage", used));
        parts_of_memory(memory, ui);
        let title = ("Programs with the most memory", Sorting::Memory, MEMORY);
        self.top(ui, title, Some(memory.total as f64), actions);
        let mut charts = Vec::new();
        if memory.swap_total > 0 {
            charts.push(percent(
                "Swap usage",
                vec![line(Series::Swap, SWAP, "Swap")],
            ));
            let lines = vec![
                line(Series::SwappedIn, SWAP, "Back from swap"),
                line(Series::SwappedOut, SECOND, "To swap"),
            ];
            charts.push(speeds("Swap traffic", lines));
        }
        for (series, name) in [
            (Series::Cached, "Cached files"),
            (Series::Free, "Free"),
            (Series::Reserved, "Reserved"),
        ] {
            let lines = vec![line(series, MEMORY, name)];
            // More than there is can be reserved.
            let scale = Scale::Highest(memory.total as f64);
            charts.push(self::memory(name, lines, scale));
        }
        // These are small, so each has its own scale.
        for (series, name) in [
            (Series::System, "System"),
            (Series::Shared, "Shared"),
            (Series::Unwritten, "Not written yet"),
        ] {
            let lines = vec![line(series, MEMORY, name)];
            charts.push(self::memory(name, lines, Scale::Highest(LEAST_MEMORY)));
        }
        let waiting = line(Series::WaitingForMemory, MEMORY, "Waiting");
        // Even a little is bad, so it must be seen.
        let scale = Scale::Highest(5.0);
        let name = "Programs wait for memory";
        charts.push(chart(name, vec![waiting], scale, |value| {
            format::optional(Some(value), 1, "%")
        }));
        self.grid(ui, heights, &charts);
        self.modules(ui);
    }

    /// The programs that use the most of something, each with a bar that is full at `whole`, or else
    /// at the biggest value.
    fn top(
        &self,
        ui: &mut Ui,
        (title, sorting, color): (&str, Sorting, Color32),
        whole: Option<f64>,
        actions: &mut Vec<Action>,
    ) {
        const COUNT: usize = 6;
        const HEIGHT: f32 = 20.0;
        let processes = &self.snapshot.processes;
        // Loads are known after two samples. Until then the lines are empty, so that nothing jumps.
        let measured = processes.iter().any(|process| process.load.is_some());
        let known = |process: &Process| Uses::of([process]).amount(sorting).is_some();
        if measured && !processes.iter().any(known) {
            return;
        }
        let programs = biggest(processes, &self.state.processes.apps, sorting, COUNT);
        let amount = |program: &Program| program.uses.amount(sorting).unwrap_or(0.0);
        let most = whole.or_else(|| programs.first().map(amount));
        ui.horizontal(|ui| {
            ui.weak(RichText::new(title).size(look::SMALL));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Show all programs").clicked() {
                    // First, so that the tab does not open with another list and read that.
                    actions.push(Action::ShowSection(Section::Programs));
                    actions.push(Action::SelectTab(Tab::Processes));
                    actions.push(Action::SortProcesses(sorting));
                    actions.push(Action::SearchProcesses(String::new()));
                    actions.push(Action::ShowPrograms(Kinds::All));
                }
            });
        });
        for program in &programs {
            let amount = amount(program);
            let part = amount / most.unwrap_or(1.0).max(1.0);
            let numbers = match sorting {
                Sorting::Memory => {
                    let percent = format::optional(Some(part * 100.0), 1, "%");
                    format!("{}  {percent}", format::bytes(amount as u64))
                }
                Sorting::Disk => speed(Some(amount)),
                _ => format::optional(Some(amount), 1, "%"),
            };
            let response = bar(ui, HEIGHT, program.name, &numbers, (part as f32, color));
            if menu::wanted(&response) {
                let choice = Choice::Program(program.key.clone());
                actions.push(Action::OpenMenu(choice));
            }
        }
        // So that the graphs below stay where they are.
        for _ in programs.len()..COUNT {
            let size = vec2(ui.available_width(), HEIGHT);
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            ui.painter().rect_filled(rect, 0.0, look::SUNKEN);
        }
        ui.add_space(8.0);
    }

    /// The user's own programs that are connected to other computers.
    fn connected(&self, ui: &mut Ui, actions: &mut Vec<Action>) {
        const MOST: usize = 10;
        let Some(news) = &self.state.connections else {
            return;
        };
        let list = &self.state.processes;
        let programs = programs(&self.snapshot.processes, &list.apps, "", Sorting::Name);
        let remote = |program: &Program| {
            let processes = program.processes.iter();
            let connections = processes.filter_map(|process| news.connections.get(&process.id));
            // Several processes can hold the same one.
            let connections: BTreeSet<_> = connections.flatten().collect();
            let remote = connections
                .iter()
                .filter_map(|connection| connection.remote);
            let remote = remote.filter(|address| !address.ip().is_loopback());
            remote.count()
        };
        let mut lines: Vec<_> = programs.iter().map(|p| (p, remote(p))).collect();
        lines.retain(|(_, remote)| *remote > 0);
        lines.sort_by_key(|(_, remote)| std::cmp::Reverse(*remote));
        ends(
            ui,
            "Your programs that are connected to other computers",
            "Connections",
        );
        if lines.is_empty() {
            ui.weak("None right now.");
        }
        let most = lines.first().map_or(1, |(_, remote)| *remote);
        for (program, remote) in lines.iter().take(MOST) {
            let part = *remote as f32 / most as f32;
            let numbers = remote.to_string();
            let response = bar(ui, 20.0, program.name, &numbers, (part, NETWORK));
            if menu::wanted(&response) {
                let choice = Choice::Program(program.key.clone());
                actions.push(Action::OpenMenu(choice));
            }
        }
        if lines.len() > MOST {
            ui.weak(format!("… and {} more", lines.len() - MOST));
        }
        ui.add_space(8.0);
    }

    /// How full the drives on a disk are.
    fn drives_of(&self, disk: &Disk, ui: &mut Ui) {
        let on_disk = |info: &&DriveInfo| {
            let device = info.drive.source.strip_prefix("/dev/");
            device.is_some_and(|device| disk.parts.iter().any(|part| part == device))
        };
        let drives = self.state.drives.iter().filter(on_disk);
        let drives: Vec<_> = drives
            .filter_map(|info| Some((info, info.space?)))
            .collect();
        // Parts of one btrfs share their space, so they count once.
        let mut seen = HashSet::new();
        let drives: Vec<_> = drives
            .into_iter()
            .filter(|(info, _)| seen.insert(&info.drive.source))
            .collect();
        if drives.is_empty() {
            return;
        }
        ends(ui, "Drives on this disk", "");
        for (info, space) in drives {
            let part = space.used as f32 / space.total.max(1) as f32;
            let name = format!("{}  ({})", info.drive.point.display(), info.drive.kind);
            let numbers = format!(
                "{} free of {}",
                format::bytes(space.available),
                format::bytes(space.total)
            );
            bar(ui, 20.0, &name, &numbers, (part, DISK));
        }
        ui.add_space(8.0);
    }

    /// The memory that is plugged in, piece by piece.
    fn modules(&self, ui: &mut Ui) {
        let Some(modules) = &self.snapshot.memory_modules else {
            return;
        };
        ends(ui, "Memory modules", "");
        let text = |text: &Option<String>| text.clone().unwrap_or(format::MISSING.into());
        let grid = egui::Grid::new("memory modules").spacing(vec2(24.0, 4.0));
        grid.striped(true).show(ui, |ui| {
            for name in ["Slot", "Size", "Maker", "Part number"] {
                ui.weak(name);
            }
            ui.end_row();
            for module in &modules.modules {
                ui.label(text(&module.place));
                ui.label(format::bytes(module.size));
                ui.label(text(&module.maker));
                ui.label(text(&module.part));
                ui.end_row();
            }
        });
        ui.add_space(8.0);
    }

    fn gpu(&self, gpu: &Gpu, heights: &Heights, ui: &mut Ui, actions: &mut Vec<Action>) {
        if gpu.asleep {
            ui.weak("Asleep right now to save power.");
            return;
        }
        if gpu.silent {
            ui.label(
                "The driver of this card does not answer. SysMon goes on as soon as it does. If this \
                 stays so, restart the computer.",
            );
            return;
        }
        let speed = clocks("Speed", vec![line(Series::GpuClock(gpu.id), GPU, "Speed")]);
        let mut charts = Vec::new();
        if hides_load(gpu) {
            self.big(ui, heights, &speed);
        } else {
            let load = vec![line(Series::GpuLoad(gpu.id), GPU, "Utilization")];
            self.big(ui, heights, &percent("Utilization", load));
            charts.push(speed);
        }
        // With several cards, the programs of another one would be wrong here.
        // The driver of NVIDIA does not tell about programs.
        if self.snapshot.gpus.len() == 1 && gpu.maker != GpuMaker::Nvidia {
            let title = "Your programs that use the graphics card the most";
            self.top(ui, (title, Sorting::Gpu, GPU), Some(100.0), actions);
        }
        let video = vec![line(Series::GpuVideo(gpu.id), SECOND, "Video")];
        let used = vec![line(Series::GpuMemory(gpu.id), MEMORY, "Memory")];
        let scale = match gpu.memory_total {
            Some(total) => Scale::Fixed(total as f64),
            None => Scale::Highest(LEAST_GPU_MEMORY),
        };
        let color = temperature_color(gpu_heat(gpu, self.heat_limit()), GPU);
        let temperature = line(Series::GpuTemperature(gpu.id), color, "Temperature");
        let fan = vec![line(Series::GpuFan(gpu.id), GPU, "Fan")];
        charts.extend([
            percent("Watching and recording video", video),
            memory("Memory", used, scale),
            degrees("Temperature", vec![temperature]),
            watts("Power", vec![line(Series::GpuPower(gpu.id), GPU, "Power")]),
            match gpu.fan_rpm {
                Some(_) => turns("Fan", fan),
                None => percent("Fan", fan),
            },
        ]);
        self.grid(ui, heights, &charts);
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
        let left = battery.left.map(|left| match is_discharging(battery) {
            true => value("Empty in about", format::long(left)),
            false => value("Full in about", format::long(left)),
        });
        let mut details = Vec::new();
        details.extend(
            battery
                .cycles
                .map(|count| ("Charge cycles", count.to_string())),
        );
        let energy = |energy| format::optional(Some(energy), 1, "Wh");
        details.extend(battery.full.map(|full| ("Holds now", energy(full))));
        details.extend(battery.new.map(|new| ("Held when new", energy(new))));
        About {
            title: "Battery".into(),
            product: Some(battery.name.clone()),
            values: vec![
                value("Charge", format::optional(battery.percent, 0, "%")).line(BATTERY),
                value("Status", battery_status(battery).into()),
                value(self.power_name(battery), power),
                value("Health", format::optional(battery.health, 0, "%")),
            ]
            .into_iter()
            .chain(left)
            .collect(),
            details,
            hints: vec!["Health is how much it still holds compared to when it was new."],
        }
    }
}

/// The upper edge of a graph of graphics memory is at least here.
const LEAST_GPU_MEMORY: f64 = 256.0 * 1024.0 * 1024.0;
/// The same for the small parts of the main memory.
const LEAST_MEMORY: f64 = 16.0 * 1024.0 * 1024.0;

fn about_disk(disk: &Disk) -> About {
    let kind = disk.turning.map(|turning| match turning {
        true => "Hard disk",
        false => "SSD",
    });
    let mut details = Vec::new();
    details.extend(disk.size.map(|bytes| ("Size", format::bytes(bytes))));
    details.extend(kind.map(|kind| ("Kind", kind.to_owned())));
    details.push(("Read since start", size(disk.total_read)));
    details.push(("Written since start", size(disk.total_written)));
    About {
        title: format!("Disk ({})", disk.name),
        product: disk.model.clone(),
        values: vec![
            value("Active time", format::optional(disk.busy, 0, "%")),
            value(
                "Answer time",
                disk.answer.map_or(format::MISSING.into(), milliseconds),
            ),
            value("Read speed", speed(disk.read)).line(DISK),
            value("Write speed", speed(disk.written)).line(SECOND),
            value(
                "Accesses/s",
                disk.accesses.map_or(format::MISSING.into(), |count| {
                    format::count(count.round() as u64)
                }),
            ),
        ],
        details,
        ..About::default()
    }
}

/// `addresses` are those of all devices.
fn about_network(network: &Network, addresses: &[(String, IpAddr)]) -> About {
    let mut details = Vec::new();
    let own = addresses.iter().filter(|(name, _)| *name == network.name);
    // The new long ones change all the time and nobody types them.
    let four = own.filter(|(_, address)| address.is_ipv4());
    details.extend(four.map(|(_, address)| ("IP address", address.to_string())));
    let link = network.link.map(|speed| match speed {
        1000.. => format!("{} Gbit/s", f64::from(speed) / 1000.0),
        _ => format!("{speed} Mbit/s"),
    });
    details.extend(link.map(|link| ("Speed of the cable", link)));
    let signal = network.signal.map(|dbm| format!("{dbm:.0} dBm"));
    let mut hints = Vec::new();
    if let Some(signal) = signal {
        details.push(("Signal", signal));
        hints.push("The closer the signal is to 0, the better. Below -75 it gets slow.");
    }
    if let Some((lost, all)) = network.lost.filter(|(_, all)| *all > 0) {
        let part = 100.0 * lost as f64 / (lost + all) as f64;
        let part = match lost > 0 && part < 0.01 {
            true => "under 0.01%".to_owned(),
            false => format::optional(Some(part), 2, "%"),
        };
        details.push(("Lost packets", part));
    }
    details.push(("Received since start", size(network.total_received)));
    details.push(("Sent since start", size(network.total_sent)));
    About {
        title: network_kind(network).into(),
        product: Some(network.name.clone()),
        values: vec![
            value("Receive", speed(network.received)).line(NETWORK),
            value("Send", speed(network.sent)).line(SECOND),
        ],
        details,
        hints,
    }
}

fn about_gpu(gpu: &Gpu, heat_limit: Option<u8>, ui: &Ui) -> About {
    let mut about = About {
        title: "GPU".into(),
        product: Some(gpu_name(gpu).to_owned()),
        ..About::default()
    };
    if gpu.asleep || gpu.silent {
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
        value("Temperature", degrees_of(gpu)).heat(gpu_heat(gpu, heat_limit), ui),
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
    // Starts with blue, because red alone looks like a warning.
    let hue = (0.55 + place as f32 / count.max(1) as f32).fract();
    // Neighbours differ in brightness as well.
    let light = if place.is_multiple_of(2) { 0.95 } else { 0.72 };
    Hsva::new(hue, 0.62, light, 1.0).into()
}

/// A number with a bar, for values from 0 to 100.
struct Meter {
    name: String,
    part: Option<f32>,
    text: String,
    color: Color32,
}

fn meter(name: &str, value: Option<f32>, unit: &str, color: Color32) -> Meter {
    Meter {
        name: name.to_owned(),
        // 100 degrees are a full bar, too.
        part: value.map(|value| (value / 100.0).clamp(0.0, 1.0)),
        text: format::optional(value, 0, unit),
        color,
    }
}

fn meters(ui: &mut Ui, meters: &[Meter]) {
    use egui::{Align2, FontId};
    const HEIGHT: f32 = 58.0;
    const LEAST: f32 = 118.0;
    const GAP: f32 = 6.0;
    /// Of the bar.
    const BLOCKS: u8 = 16;
    let width = ui.available_width();
    let per_row = (((width + GAP) / (LEAST + GAP)) as usize).max(1);
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    for row in meters.chunks(per_row) {
        // The last row has the same width of parts as the others.
        let count = meters.len().min(per_row) as f32;
        let size = vec2((width - GAP * (count - 1.0)) / count, HEIGHT);
        ui.horizontal(|ui| {
            for meter in row {
                let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
                let label = format!("{} {}", meter.name, meter.text);
                response.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::Label, true, label.as_str())
                });
                ui.painter().rect_filled(rect, 0.0, look::RAISED);
                let inner = rect.shrink2(vec2(8.0, 7.0));
                let painter = ui.painter().with_clip_rect(inner.intersect(ui.clip_rect()));
                let (top, small) = (inner.min, FontId::proportional(look::SMALL));
                let weak = ui.visuals().text_color();
                painter.text(top, Align2::LEFT_TOP, &meter.name, small, weak);
                let strong = ui.visuals().strong_text_color();
                let font = look::title_font(look::HEADING);
                let at = inner.left_center() + vec2(0.0, 2.0);
                painter.text(at, Align2::LEFT_CENTER, &meter.text, font, strong);
                let block = inner.width() / f32::from(BLOCKS);
                for number in 0..BLOCKS {
                    let left = inner.left() + block * f32::from(number);
                    let place = Rect::from_min_max(
                        egui::pos2(left, inner.bottom() - 6.0),
                        egui::pos2(left + block - 2.0, inner.bottom()),
                    );
                    // A value above 0 always lights the first block.
                    let from = f32::from(number) / f32::from(BLOCKS);
                    let lit = meter.part.is_some_and(|part| part > from);
                    let color = if lit { meter.color } else { look::HOVERED };
                    painter.rect_filled(place, 0.0, color);
                }
            }
        });
    }
    ui.add_space(4.0);
}

/// A line with a name, a value at its right end, and a bar behind both.
fn bar(
    ui: &mut Ui,
    height: f32,
    name: &str,
    numbers: &str,
    (part, color): (f32, Color32),
) -> Response {
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    let text = format!("{name}  {numbers}");
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &text));
    let painter = ui.painter().with_clip_rect(rect);
    painter.rect_filled(rect, 0.0, look::SUNKEN);
    let filled = rect.with_max_x(rect.left() + rect.width() * part.clamp(0.0, 1.0));
    painter.rect_filled(filled, 0.0, color.gamma_multiply(0.45));
    let font = egui::FontId::proportional(look::BODY);
    let light = ui.visuals().text_color();
    let numbers = painter.layout_no_wrap(numbers.to_owned(), font.clone(), light);
    let corner = rect.right_center() - vec2(numbers.size().x + 6.0, numbers.size().y / 2.0);
    // A long name ends before the numbers.
    let room = rect.with_max_x(corner.x - 8.0);
    let left = rect.left_center() + vec2(6.0, 0.0);
    let middle = egui::Align2::LEFT_CENTER;
    let names = painter.with_clip_rect(room);
    names.text(left, middle, name, font, light);
    painter.galley(corner, numbers, light);
    response
}

/// A bar that shows what the memory is used for.
fn parts_of_memory(memory: &Memory, ui: &mut Ui) {
    let Some(free) = memory.free.filter(|free| *free <= memory.available) else {
        return;
    };
    ends(ui, "What the memory is used for", "");
    let system = memory.system.unwrap_or(0).min(memory.used());
    let parts = [
        (
            "Programs",
            memory.used() - system,
            MEMORY.gamma_multiply(0.75),
        ),
        ("System", system, SECOND.gamma_multiply(0.6)),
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
