//! The real window.

use std::path::PathBuf;

use anyhow::{Result, anyhow};
use egui::vec2;

use crate::app::App;
use crate::drives;
use crate::monitor;
use crate::state::{Action, Tab};

const TITLE: &str = "SysMon";

/// Opens the window and returns when it is closed.
pub(crate) fn run(folder: Option<PathBuf>, tab: Tab) -> Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        // Must be the name of the desktop file, so that the system finds the icon.
        .with_app_id("sysmon-desktop")
        .with_inner_size(vec2(1280.0, 800.0))
        .with_min_inner_size(vec2(640.0, 400.0));
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let start = eframe::run_native(
        TITLE,
        options,
        Box::new(move |creation| {
            let mut app = App::new(&creation.egui_ctx);
            app.watch(monitor::start(creation.egui_ctx.clone()));
            app.watch_drives(drives::start(creation.egui_ctx.clone()));
            app.act(Action::SelectTab(tab));
            if let Some(folder) = folder {
                app.scan(&folder);
            }
            app.start_updates();
            Ok(Box::new(Window(app)))
        }),
    );
    start.map_err(|error| {
        // This error cannot be sent to other threads, which `anyhow` needs.
        anyhow!("{error}; the graphics driver may be missing or too old")
    })
}

struct Window(App);

impl eframe::App for Window {
    /// Also runs while the window is hidden, so that the samples do not pile up.
    fn logic(&mut self, _: &egui::Context, _: &mut eframe::Frame) {
        self.0.news();
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        self.0.ui(ui);
    }
}
