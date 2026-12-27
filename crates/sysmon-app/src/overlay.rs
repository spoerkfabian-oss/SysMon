//! The small display over other windows and games (`--overlay`).
//!
//! It is a process of its own, so that it stays when the window is closed or minimized. It always
//! runs as an X11 program, because Wayland lets no program put itself on top or choose its place.
//! It lies above everything, takes no clicks and never gets the keyboard.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use anyhow::{Context as _, Result, anyhow};
use egui::{Color32, Pos2, RichText, Vec2, ViewportCommand, vec2};
use sysmon_sensors::Snapshot;

use crate::background;
use crate::history::cpu_temperature;
use crate::settings::{Corner, Settings};
use crate::state::{Heat, gpu_heat, sensor_heat};
use crate::trace::Traced;
use crate::{format, monitor, ui};

pub(crate) const OPTION: &str = "--overlay";
/// Distance to the edges of the screen.
const MARGIN: f32 = 12.0;
const SETTINGS_INTERVAL: Duration = Duration::from_millis(500);

/// Shows the display. The new process ends at once if there is one already.
pub(crate) fn start() -> io::Result<()> {
    if std::env::var_os("DISPLAY").is_none_or(|display| display.is_empty()) {
        return Err(io::Error::other("your desktop has no X11 or Xwayland"));
    }
    background::spawn(OPTION, |command| {
        command
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("WAYLAND_SOCKET");
    })
}

/// One line of the display.
#[derive(Debug, PartialEq)]
struct Line {
    name: String,
    load: String,
    temperature: String,
    heat: Heat,
}

fn lines(snapshot: &Snapshot, heat_limit: Option<u8>) -> Vec<Line> {
    let percent = |value: Option<f32>| format::optional(value, 0, "%");
    let sensor = cpu_temperature(&snapshot.sensors);
    let mut lines = vec![Line {
        name: "CPU".into(),
        load: percent(snapshot.cpu.load),
        temperature: format::degrees(sensor.map(|sensor| sensor.value)),
        heat: sensor.map_or(Heat::Normal, |sensor| sensor_heat(sensor, heat_limit)),
    }];
    for (number, gpu) in snapshot.gpus.iter().enumerate() {
        lines.push(Line {
            name: match snapshot.gpus.len() {
                1 => "GPU".into(),
                _ => format!("GPU {number}"),
            },
            load: match gpu.asleep {
                true => "asleep".into(),
                false => percent(gpu.load),
            },
            temperature: format::degrees(gpu.temperature),
            heat: gpu_heat(gpu, heat_limit),
        });
    }
    if let Some(memory) = snapshot.memory.filter(|memory| memory.total > 0) {
        let part = memory.used() as f32 / memory.total as f32 * 100.0;
        lines.push(Line {
            name: "RAM".into(),
            load: percent(Some(part)),
            temperature: String::new(),
            heat: Heat::Normal,
        });
    }
    lines
}

/// The upper left corner of a window on a screen.
fn place(corner: Corner, screen: (Pos2, Vec2), size: Vec2) -> Pos2 {
    let (start, screen) = screen;
    let far = start + screen - size - Vec2::splat(MARGIN);
    let near = start + Vec2::splat(MARGIN);
    match corner {
        Corner::TopLeft => near,
        Corner::TopRight => Pos2::new(far.x, near.y),
        Corner::BottomLeft => Pos2::new(near.x, far.y),
        Corner::BottomRight => far,
    }
}

/// Shows the display until it is switched off in the settings.
pub(crate) fn run() -> Result<()> {
    let settings = Settings::file().context("there is no home folder")?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.context("there is no desktop (XDG_RUNTIME_DIR is missing)")?;
    let Some(_only) = background::lock(&runtime.join("sysmon-overlay.lock"))? else {
        return Ok(());
    };
    if Settings::load(&settings).overlay.is_none() {
        return Ok(());
    }
    let viewport = egui::ViewportBuilder::default()
        .with_title("SysMon display")
        .with_app_id("sysmon")
        .with_inner_size(vec2(200.0, 80.0))
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_active(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_mouse_passthrough(true)
        // The window manager leaves it alone. Else a game in full screen would cover it.
        .with_override_redirect(true)
        .with_window_type(egui::X11WindowType::Notification);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let end = eframe::run_native(
        "SysMon display",
        options,
        Box::new(move |creation| {
            let ctx = &creation.egui_ctx;
            ui::apply(ctx);
            let traced = Traced::new(Arc::default(), "Sensors");
            Ok(Box::new(Overlay {
                samples: monitor::start(ctx.clone(), Arc::default(), traced),
                snapshot: None,
                settings,
                placed: None,
            }))
        }),
    );
    end.map_err(|error| anyhow!("{error}"))?;
    // After an update the new version goes on.
    background::replace(OPTION)
}

struct Overlay {
    samples: Receiver<Snapshot>,
    snapshot: Option<Snapshot>,
    settings: PathBuf,
    /// Place and size that the window was told last.
    placed: Option<(Pos2, Vec2)>,
}

impl eframe::App for Overlay {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if let Some(newest) = self.samples.try_iter().last() {
            self.snapshot = Some(newest);
        }
        ctx.request_repaint_after(SETTINGS_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let settings = Settings::load(&self.settings);
        format::use_fahrenheit(settings.fahrenheit);
        let corner = settings.overlay;
        let (Some(corner), false) = (corner, background::was_replaced()) else {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        let size = show(self.snapshot.as_ref(), settings.heat_limit, ui);
        let Some(window) = frame.winit_window() else {
            return;
        };
        let screen = window
            .primary_monitor()
            .or_else(|| window.current_monitor());
        let Some(screen) = screen else {
            return;
        };
        let scale = ctx.pixels_per_point();
        let (start, whole) = (screen.position(), screen.size());
        let start = Pos2::new(start.x as f32, start.y as f32) / scale;
        let whole = vec2(whole.width as f32, whole.height as f32) / scale;
        let wanted = (place(corner, (start, whole), size), size);
        if self.placed != Some(wanted) {
            self.placed = Some(wanted);
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(wanted.1));
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(wanted.0));
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }
}

/// Draws the values and returns the size that they need.
fn show(snapshot: Option<&Snapshot>, heat_limit: Option<u8>, ui: &mut egui::Ui) -> Vec2 {
    let lines = snapshot.map(|snapshot| lines(snapshot, heat_limit));
    let lines = lines.unwrap_or_default();
    let frame = egui::Frame::new()
        .fill(Color32::from_black_alpha(170))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 6));
    let response = frame.show(ui, |ui| {
        egui::Grid::new("values")
            .spacing(vec2(12.0, 2.0))
            .min_col_width(44.0)
            .show(ui, |ui| {
                for line in &lines {
                    ui.label(RichText::new(&line.name).color(Color32::from_gray(190)));
                    ui.label(RichText::new(&line.load).color(Color32::WHITE).strong());
                    let color = match line.heat {
                        Heat::Normal => Color32::WHITE,
                        heat => ui::heat_color(heat, ui),
                    };
                    ui.label(RichText::new(&line.temperature).color(color).strong());
                    ui.end_row();
                }
            });
    });
    response.response.rect.size().ceil()
}

#[cfg(test)]
mod tests {
    use sysmon_sensors::{Cpu, Gpu, Memory};

    use super::*;

    #[test]
    fn shows_what_matters_in_a_game() {
        let snapshot = Snapshot {
            cpu: Cpu {
                load: Some(41.6),
                ..Cpu::default()
            },
            memory: Some(Memory {
                total: 200,
                available: 50,
                swap_total: 0,
                swap_free: 0,
                ..Memory::default()
            }),
            gpus: vec![
                Gpu {
                    load: Some(98.0),
                    temperature: Some(95.0),
                    critical: Some(90.0),
                    ..Gpu::default()
                },
                Gpu {
                    asleep: true,
                    ..Gpu::default()
                },
            ],
            ..Snapshot::default()
        };
        let text: Vec<_> = lines(&snapshot, None)
            .iter()
            .map(|line| format!("{} {} {}", line.name, line.load, line.temperature))
            .collect();
        // A missing temperature is a dash, never 0.
        let expected = ["CPU 42% –", "GPU 0 98% 95 °C", "GPU 1 asleep –", "RAM 75% "];
        assert_eq!(text, expected);
        assert_eq!(lines(&snapshot, None)[1].heat, Heat::Hot);
    }

    #[test]
    fn lies_in_the_corner_of_its_own_screen() {
        let screen = (Pos2::new(1920.0, 100.0), vec2(1000.0, 800.0));
        let size = vec2(200.0, 80.0);
        let at = |corner| place(corner, screen, size);
        assert_eq!(at(Corner::TopLeft), Pos2::new(1932.0, 112.0));
        assert_eq!(at(Corner::TopRight), Pos2::new(2708.0, 112.0));
        assert_eq!(at(Corner::BottomLeft), Pos2::new(1932.0, 808.0));
        assert_eq!(at(Corner::BottomRight), Pos2::new(2708.0, 808.0));
    }
}
