//! SysMon: disk space and hardware monitor for Linux.

mod app;
mod apps;
mod archive;
mod autostart;
mod background;
mod cli;
mod control;
mod drives;
mod dump;
#[cfg(test)]
mod fake;
mod files;
mod format;
mod graphs;
mod handbook;
mod headless;
mod heat;
mod history;
mod launch;
mod mini;
mod monitor;
mod overlay;
mod package;
mod peaks;
mod picker;
mod processes;
mod raster;
mod services;
mod settings;
mod shortcut;
mod state;
mod system;
mod table;
mod trace;
mod trash;
mod tray;
mod ui;
mod update;
mod usage;
mod users;
mod warnings;
mod window;

use std::process::ExitCode;

fn main() -> ExitCode {
    match cli::run(std::env::args_os().skip(1)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("Error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
