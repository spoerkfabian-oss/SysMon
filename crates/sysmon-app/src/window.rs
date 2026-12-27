//! The real window.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Result, anyhow};
use egui::vec2;
use trace_client::{frame_mark, zone};

use crate::app::{App, LEAST_SIZE};
use crate::drives;
use crate::monitor;
use crate::settings::Settings;
use crate::state::{Action, Asked, Tab};
use crate::trace::Traced;
use crate::update;

const TITLE: &str = "SysMon";

/// Opens the window and returns when it is closed.
pub(crate) fn run(
    folder: Option<PathBuf>,
    tab: Option<Tab>,
    update_result: Option<i32>,
) -> Result<()> {
    let file = Settings::file();
    // Already now, so that the window does not appear with the wrong frame.
    let settings = file.as_deref().map(Settings::load).unwrap_or_default();
    let viewport = egui::ViewportBuilder::default()
        .with_decorations(settings.system_bar)
        .with_title(TITLE)
        // Must be the name of the desktop file, so that the system finds the icon.
        .with_app_id("sysmon")
        .with_inner_size(vec2(1280.0, 800.0))
        .with_min_inner_size(LEAST_SIZE);
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let start = eframe::run_native(
        TITLE,
        options,
        Box::new(move |creation| {
            let mut app = App::new(&creation.egui_ctx);
            let tracer = app.tracer();
            app.watch(monitor::start(
                creation.egui_ctx.clone(),
                app.wishes(),
                Traced::new(Arc::clone(&tracer), "Sensors"),
            ));
            app.watch_drives(drives::start(creation.egui_ctx.clone()));
            app.act(Action::SelectTab(tab.unwrap_or(settings.first)));
            app.state.origin = update::origin();
            app.use_settings(file);
            app.act(Action::CheckUpdate(Asked::Automatically));
            if let Some(code) = update_result {
                app.act(Action::UpdateEnded(code));
            }
            if let Some(folder) = folder {
                app.scan(&folder);
            }
            app.start_tracer();
            let traced = Traced::new(tracer, "Window");
            Ok(Box::new(Window(app, traced)))
        }),
    );
    start.map_err(|error| {
        // This error cannot be sent to other threads, which `anyhow` needs.
        anyhow!("{error}; the graphics driver may be missing or too old")
    })
}

struct Window(App, Traced);

impl eframe::App for Window {
    /// Also runs while the window is hidden, so that the samples do not pile up.
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.1.follow();
        self.0.news();
        if ctx.input(|input| input.viewport().close_requested()) {
            self.0.close_requested();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        {
            zone!("Draw the window");
            self.0.ui(ui);
        }
        frame_mark!();
    }
}
