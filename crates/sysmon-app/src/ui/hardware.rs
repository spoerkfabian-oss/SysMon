//! The tab for hardware values: all parts on the left, the chosen one with its graphs on the right.

use std::time::Duration;

use egui::{
    Align2, CentralPanel, Color32, FontId, Panel, ProgressBar, Rect, RichText, ScrollArea, Sense,
    Stroke, Ui, pos2, vec2,
};
use sysmon_sensors::{Battery, Cpu, Disk, Gpu, GpuMaker, Memory, Network, Sensor, Snapshot};

use super::graph::{Graph, Scale};
use super::look::{self, ACCENT, HOT, WARM};
use super::{heat_color, processes, sensors};
use crate::format;
use crate::history::{Series, cpu_clock, cpu_temperature};
use crate::state::{Action, Heat, Page, State, gpu_heat, sensor_heat};

const MEMORY: Color32 = Color32::from_rgb(178, 124, 240);
const DISK: Color32 = Color32::from_rgb(98, 196, 98);
const NETWORK: Color32 = Color32::from_rgb(232, 150, 72);
const GPU: Color32 = Color32::from_rgb(60, 196, 200);
const BATTERY: Color32 = Color32::from_rgb(214, 200, 84);

/// Height of the most important graph of a page.
const BIG: f32 = 190.0;
const SMALL: f32 = 84.0;
/// Lower speeds must not look like a lot.
const LEAST_SPEED: f64 = 100.0 * 1024.0;

pub(super) fn show(state: &State, ui: &mut Ui, actions: &mut Vec<Action>) {
    let Some(snapshot) = &state.snapshot else {
        CentralPanel::default().frame(look::area()).show(ui, |ui| {
            ui.centered_and_justified(|ui| ui.label("Reading the sensors …"));
        });
        return;
    };
    let entries = entries(snapshot);
    // The chosen part can be gone, for example an unplugged disk.
    let page = match entries.iter().any(|entry| entry.page == state.page) {
        true => &state.page,
        false => &Page::Cpu,
    };
    Panel::left("parts")
        .default_size(250.0)
        .size_range(190.0..=380.0)
        .show_separator_line(false)
        .frame(look::area())
        .show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                for entry in &entries {
                    if entry.show(state, snapshot.time, entry.page == *page, ui) {
                        actions.push(Action::SelectPage(entry.page.clone()));
                    }
                }
            });
        });
    CentralPanel::default().frame(look::area()).show(ui, |ui| {
        let hot = hot_parts(snapshot);
        if !hot.is_empty() {
            let text = format!("Hot: {}", hot.join(", "));
            ui.colored_label(HOT, RichText::new(text).strong())
                .on_hover_text("Check that the fans are running and free of dust.");
        }
        if *page == Page::Processes {
            processes::show(&state.processes, &snapshot.processes, ui, actions);
            return;
        }
        ScrollArea::vertical()
            .id_salt(page)
            .auto_shrink(false)
            .show(ui, |ui| {
                let view = View {
                    state,
                    snapshot,
                    now: snapshot.time,
                };
                view.page(page, ui, actions);
            });
    });
}

/// Everything that is too hot, each device once with its hottest sensor.
pub(super) fn hot_parts(snapshot: &Snapshot) -> Vec<String> {
    let mut hottest: Vec<&Sensor> = Vec::new();
    for sensor in &snapshot.sensors {
        if sensor_heat(sensor) != Heat::Hot {
            continue;
        }
        let known = hottest
            .iter_mut()
            .find(|other| other.id.chip() == sensor.id.chip());
        match known {
            Some(other) if other.value < sensor.value => *other = sensor,
            Some(_) => {}
            None => hottest.push(sensor),
        }
    }
    let text = |sensor: &Sensor| {
        let value = format::sensor(sensor.kind, sensor.value);
        format!("{} ({value})", sensors::device(sensor))
    };
    let mut hot: Vec<_> = hottest.into_iter().map(text).collect();
    // Cards of AMD and Intel are already there as sensors.
    let gpus = snapshot.gpus.iter();
    let gpus = gpus.filter(|gpu| gpu.maker == GpuMaker::Nvidia && gpu_heat(gpu) == Heat::Hot);
    hot.extend(gpus.map(|gpu| {
        let value = format::optional(gpu.temperature, 0, "°C");
        format!("Graphics card ({value})")
    }));
    hot
}

/// One part of the computer in the list on the left.
struct Entry {
    page: Page,
    title: String,
    /// The most important values.
    lines: [String; 2],
    hot: bool,
    color: Color32,
    graph: Option<(Series, Scale)>,
}

fn entries(snapshot: &Snapshot) -> Vec<Entry> {
    let percent = |value: Option<f32>| format::optional(value, 0, "%");
    let cpu = &snapshot.cpu;
    let temperature = cpu_temperature(&snapshot.sensors);
    let degrees = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
    let mut entries = vec![Entry {
        page: Page::Cpu,
        title: "CPU".into(),
        lines: [
            format!("{}   {}", percent(cpu.load), clock(cpu_clock(cpu))),
            degrees.unwrap_or_default(),
        ],
        hot: temperature.is_some_and(|sensor| sensor_heat(sensor) == Heat::Hot),
        color: ACCENT,
        graph: Some((Series::CpuLoad, Scale::Fixed(100.0))),
    }];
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
    entries.push(Entry {
        page: Page::Processes,
        title: "Processes".into(),
        lines: ["Which programs are busy".into(), String::new()],
        hot: false,
        color: Color32::GRAY,
        graph: None,
    });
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
            hot: gpu_heat(gpu) == Heat::Hot,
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
    let (count, hot) = (snapshot.sensors.len(), hot_parts(snapshot).len());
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
    fn show(&self, state: &State, now: Duration, chosen: bool, ui: &mut Ui) -> bool {
        const HEIGHT: f32 = 62.0;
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
            let lines = [(series.clone(), self.color)];
            Graph::new(&state.history, now, &lines, scale).paint(&painter, picture, (1, 1));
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

/// What is needed for the pages.
struct View<'a> {
    state: &'a State,
    snapshot: &'a Snapshot,
    now: Duration,
}

impl View<'_> {
    fn page(&self, page: &Page, ui: &mut Ui, actions: &mut Vec<Action>) {
        let snapshot = self.snapshot;
        let mut belongs: Vec<&Sensor> = Vec::new();
        match page {
            Page::Cpu => {
                self.cpu(&snapshot.cpu, ui);
                let sensors = snapshot.sensors.iter();
                belongs.extend(sensors.filter(|sensor| sensors::device(sensor) == "CPU"));
            }
            Page::Memory => {
                if let Some(memory) = &snapshot.memory {
                    self.memory(memory, ui);
                }
            }
            Page::Disk(name) => {
                if let Some(disk) = snapshot.disks.iter().find(|disk| disk.name == *name) {
                    self.disk(disk, ui);
                    belongs = sensors::of_disk(disk, snapshot);
                }
            }
            Page::Network(name) => {
                let mut networks = snapshot.networks.iter();
                if let Some(network) = networks.find(|network| network.name == *name) {
                    self.network(network, ui);
                }
            }
            Page::Gpu(id) => {
                if let Some(gpu) = snapshot.gpus.iter().find(|gpu| gpu.id == *id) {
                    self.gpu(gpu, ui);
                    let address = format!("/{id}/");
                    let sensors = snapshot.sensors.iter();
                    belongs.extend(sensors.filter(|sensor| sensor.id.chip().contains(&address)));
                }
            }
            Page::Battery(name) => {
                let mut batteries = snapshot.batteries.iter();
                if let Some(battery) = batteries.find(|battery| battery.name == *name) {
                    self.battery(battery, ui);
                }
            }
            // Has its own place, because it scrolls by itself.
            Page::Processes => {}
            Page::Sensors => {
                title(ui, "All sensors", None);
                sensors::all(self.state, &snapshot.sensors, ui, actions);
            }
        }
        if !belongs.is_empty() {
            ui.add_space(10.0);
            sensors::table(self.state, &belongs, ui, actions);
        }
        if *page == Page::Cpu && !sensors::shows_cpu_power(&snapshot.sensors) {
            ui.add_space(4.0);
            ui.weak("Linux shows the power of the CPU only to administrators.");
        }
    }

    /// A graph with its name and its highest value above it.
    fn graph(
        &self,
        ui: &mut Ui,
        (name, height): (&str, f32),
        lines: &[(Series, Color32)],
        scale: &Scale,
        label: impl Fn(f64) -> String,
    ) {
        let graph = Graph::new(&self.state.history, self.now, lines, scale);
        ui.spacing_mut().item_spacing.y = 3.0;
        ends(ui, name, &label(graph.top));
        let size = vec2(ui.available_width(), height);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        if ui.is_rect_visible(rect) {
            graph.paint(ui.painter(), rect, (12, if height > 100.0 { 5 } else { 2 }));
        }
        if height > 100.0 {
            ends(ui, "60 seconds", "now");
        }
        ui.add_space(6.0);
    }

    fn percent(&self, ui: &mut Ui, name: (&str, f32), series: Series, color: Color32) {
        let lines = [(series, color)];
        self.graph(ui, name, &lines, &Scale::Fixed(100.0), |top| {
            format::optional(Some(top), 0, "%")
        });
    }

    fn degrees(&self, ui: &mut Ui, series: Series, color: Color32, heat: Heat) {
        let color = match heat {
            Heat::Normal => color,
            Heat::Warm => WARM,
            Heat::Hot => HOT,
        };
        let name = ("Temperature", SMALL);
        self.graph(ui, name, &[(series, color)], &Scale::Fixed(100.0), |top| {
            format::optional(Some(top), 0, "°C")
        });
    }

    fn clock(&self, ui: &mut Ui, height: f32, series: Series, color: Color32) {
        let scale = Scale::Highest(LEAST_CLOCK);
        let lines = [(series, color)];
        self.graph(ui, ("Speed", height), &lines, &scale, |top| {
            clock(Some(top))
        });
    }

    fn cpu(&self, cpu: &Cpu, ui: &mut Ui) {
        title(ui, "CPU", cpu.name.as_deref());
        self.percent(ui, ("Utilization", BIG), Series::CpuLoad, ACCENT);
        let temperature = cpu_temperature(&self.snapshot.sensors);
        let heat = temperature.map_or(Heat::Normal, sensor_heat);
        let degrees = temperature.map(|sensor| format::sensor(sensor.kind, sensor.value));
        let color = (heat != Heat::Normal).then(|| heat_color(heat, ui));
        stats(
            ui,
            &[
                ("Utilization", format::optional(cpu.load, 0, "%"), None),
                ("Speed", clock(cpu_clock(cpu)), None),
                (
                    "Temperature",
                    degrees.unwrap_or(format::MISSING.into()),
                    color,
                ),
                ("Logical processors", cpu.cores.len().to_string(), None),
            ],
        );
        // An empty graph would only show its scale, which looks like a value.
        match (cpu_clock(cpu), temperature) {
            (Some(_), Some(_)) => ui.columns(2, |columns| {
                if let [left, right] = columns {
                    self.clock(left, SMALL, Series::CpuClock, ACCENT);
                    self.degrees(right, Series::CpuTemperature, ACCENT, heat);
                }
            }),
            (Some(_), None) => self.clock(ui, SMALL, Series::CpuClock, ACCENT),
            (None, Some(_)) => self.degrees(ui, Series::CpuTemperature, ACCENT, heat),
            (None, None) => {}
        }
        const WIDTH: f32 = 150.0;
        let count = ((ui.available_width() / WIDTH) as usize).clamp(1, 8);
        for cores in cpu.cores.chunks(count) {
            ui.columns(count, |columns| {
                for (ui, core) in columns.iter_mut().zip(cores) {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let load = format::optional(core.load, 0, "%");
                    let text = format!("{load}  {}", clock(core.mhz.map(f64::from)));
                    ends(ui, &format!("Core {}", core.number), &text);
                    let size = vec2(ui.available_width(), 34.0);
                    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
                    if ui.is_rect_visible(rect) {
                        let lines = [(Series::Core(core.number), ACCENT)];
                        let scale = Scale::Fixed(100.0);
                        let graph = Graph::new(&self.state.history, self.now, &lines, &scale);
                        graph.paint(ui.painter(), rect, (1, 1));
                    }
                }
            });
        }
    }

    fn memory(&self, memory: &Memory, ui: &mut Ui) {
        title(ui, "Memory", Some(&format::bytes(memory.total)));
        self.percent(ui, ("Memory usage", BIG), Series::Memory, MEMORY);
        let used = memory.used();
        stats(
            ui,
            &[
                ("In use", format::bytes(used), None),
                ("Available", format::bytes(memory.available), None),
                (
                    "Usage",
                    format::optional(part(used, memory.total), 0, "%"),
                    None,
                ),
            ],
        );
        if memory.swap_total > 0 {
            let used = memory.swap_used();
            let text = format!("Swap: {}", used_of(used, memory.swap_total));
            bar(ui, part(used, memory.swap_total), text, MEMORY);
        } else {
            ui.weak("No swap is set up.");
        }
    }

    fn disk(&self, disk: &Disk, ui: &mut Ui) {
        title(ui, &format!("Disk ({})", disk.name), disk.model.as_deref());
        let busy = Series::DiskBusy(disk.name.clone());
        self.percent(ui, ("Active time", BIG), busy, DISK);
        self.speeds(
            ui,
            ("Transfer rate", SMALL),
            Series::DiskRead(disk.name.clone()),
            Series::DiskWrite(disk.name.clone()),
            DISK,
        );
        stats(
            ui,
            &[
                ("Active time", format::optional(disk.busy, 0, "%"), None),
                ("Read speed", speed(disk.read), Some(DISK)),
                ("Write speed", speed(disk.written), Some(SECOND)),
            ],
        );
    }

    /// One line for reading or receiving, one for writing or sending.
    fn speeds(&self, ui: &mut Ui, name: (&str, f32), into: Series, out: Series, color: Color32) {
        let lines = [(into, color), (out, SECOND)];
        self.graph(ui, name, &lines, &Scale::Highest(LEAST_SPEED), |top| {
            speed(Some(top))
        });
    }

    fn network(&self, network: &Network, ui: &mut Ui) {
        title(ui, network_kind(network), Some(&network.name));
        self.speeds(
            ui,
            ("Throughput", BIG),
            Series::NetIn(network.name.clone()),
            Series::NetOut(network.name.clone()),
            NETWORK,
        );
        stats(
            ui,
            &[
                ("Receive", speed(network.received), Some(NETWORK)),
                ("Send", speed(network.sent), Some(SECOND)),
            ],
        );
    }

    fn gpu(&self, gpu: &Gpu, ui: &mut Ui) {
        title(ui, "GPU", Some(gpu_name(gpu)));
        if gpu.asleep {
            ui.weak("Asleep right now to save power.");
            return;
        }
        if hides_load(gpu) {
            self.clock(ui, BIG, Series::GpuClock(gpu.id), GPU);
            ui.weak("Intel's driver shows the utilization only to administrators.");
        } else {
            self.percent(ui, ("Utilization", BIG), Series::GpuLoad(gpu.id), GPU);
        }
        let heat = gpu_heat(gpu);
        let color = (heat != Heat::Normal).then(|| heat_color(heat, ui));
        let fan = match gpu.fan_rpm {
            Some(rpm) => format::optional(Some(rpm), 0, "rpm"),
            None => format::optional(gpu.fan, 0, "%"),
        };
        let mut values = vec![
            ("Speed", clock(gpu.mhz.map(f64::from)), None),
            ("Temperature", degrees_of(gpu), color),
            ("Power", format::optional(gpu.power, 1, "W"), None),
            ("Fan", fan, None),
        ];
        if !hides_load(gpu) {
            let load = format::optional(gpu.load, 0, "%");
            values.insert(0, ("Utilization", load, None));
        }
        stats(ui, &values);
        if let (Some(used), Some(total)) = (gpu.memory_used, gpu.memory_total) {
            let text = format!("Memory: {}", used_of(used, total));
            bar(ui, part(used, total), text, GPU);
            ui.add_space(6.0);
        }
        if gpu.temperature.is_some() {
            self.degrees(ui, Series::GpuTemperature(gpu.id), GPU, heat);
        }
    }

    fn battery(&self, battery: &Battery, ui: &mut Ui) {
        title(ui, "Battery", Some(&battery.name));
        let charge = Series::Charge(battery.name.clone());
        self.percent(ui, ("Charge", BIG), charge, BATTERY);
        let discharging = |battery: &&Battery| is_discharging(battery);
        let only = self.snapshot.batteries.iter().filter(discharging).count() == 1;
        let power = match battery.status.as_deref() {
            // It feeds everything, so this is what the whole computer uses.
            Some("Discharging") if only => "Computer uses",
            Some("Discharging") => "Supplies",
            Some("Charging") => "Charging with",
            _ => "Power",
        };
        stats(
            ui,
            &[
                ("Charge", format::optional(battery.percent, 0, "%"), None),
                ("Status", battery_status(battery).into(), None),
                (power, format::optional(battery.power, 1, "W"), None),
                ("Health", format::optional(battery.health, 0, "%"), None),
            ],
        );
        let series = Series::BatteryPower(battery.name.clone());
        let lines = [(series, BATTERY)];
        self.graph(ui, (power, SMALL), &lines, &Scale::Highest(5.0), |top| {
            format::optional(Some(top), 1, "W")
        });
    }
}

/// The second line in a graph.
const SECOND: Color32 = Color32::from_rgb(120, 170, 255);
/// The upper edge of a clock graph is at least here, in MHz.
const LEAST_CLOCK: f64 = 1000.0;

/// Big values with their names above, in as many rows as needed.
fn stats(ui: &mut Ui, values: &[(&str, String, Option<Color32>)]) {
    const WIDTH: f32 = 118.0;
    let count = (ui.available_width() / WIDTH) as usize;
    for values in values.chunks(count.max(1)) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (name, value, color) in values {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    ui.set_width(WIDTH);
                    ui.weak(*name);
                    let color = color.unwrap_or(ui.visuals().strong_text_color());
                    ui.label(RichText::new(value).heading().color(color));
                });
            }
        });
    }
    ui.add_space(8.0);
}

pub(super) fn title(ui: &mut Ui, name: &str, product: Option<&str>) {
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

/// A bar with text in it. Without a value it is empty.
fn bar(ui: &mut Ui, percent: Option<f32>, text: String, color: Color32) {
    let color = match percent {
        Some(percent) if percent >= 95.0 => HOT,
        Some(percent) if percent >= 80.0 => WARM,
        _ => color,
    };
    let bar = ProgressBar::new(percent.unwrap_or(0.0) / 100.0);
    let text = RichText::new(text).color(Color32::WHITE);
    ui.add(
        bar.fill(color.gamma_multiply(0.6))
            .corner_radius(0.0)
            .text(text),
    );
}

fn speed(value: Option<f64>) -> String {
    value.map_or(format::MISSING.into(), |value| {
        format!("{}/s", format::bytes(value as u64))
    })
}

fn clock(mhz: Option<f64>) -> String {
    format::optional(mhz.map(|mhz| mhz / 1000.0), 2, "GHz")
}

fn part(used: u64, total: u64) -> Option<f32> {
    (total > 0).then(|| (used as f64 / total as f64 * 100.0) as f32)
}

fn used_of(used: u64, total: u64) -> String {
    format!("{} of {}", format::bytes(used), format::bytes(total))
}

fn network_kind(network: &Network) -> &'static str {
    if network.wireless {
        "Wi-Fi"
    } else {
        "Ethernet"
    }
}

fn gpu_name(gpu: &Gpu) -> &str {
    gpu.name.as_deref().unwrap_or(match gpu.maker {
        GpuMaker::Nvidia => "NVIDIA",
        GpuMaker::Amd => "AMD",
        GpuMaker::Intel => "Intel",
    })
}

/// Intel's driver does not tell the load.
fn hides_load(gpu: &Gpu) -> bool {
    gpu.load.is_none() && gpu.maker == GpuMaker::Intel
}

fn degrees_of(gpu: &Gpu) -> String {
    format::optional(gpu.temperature, 0, "°C")
}

fn is_discharging(battery: &Battery) -> bool {
    battery.status.as_deref() == Some("Discharging")
}

fn battery_status(battery: &Battery) -> &'static str {
    match battery.status.as_deref() {
        Some("Charging") => "Charging",
        Some("Discharging") => "On battery",
        Some("Full") => "Full",
        Some("Not charging") => "Not charging",
        _ => "Unknown",
    }
}
