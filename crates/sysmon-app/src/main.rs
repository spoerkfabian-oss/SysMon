//! SysMon: disk space and hardware monitor for Linux.

mod app;
mod cli;
mod drives;
mod files;
mod format;
mod headless;
mod history;
mod monitor;
mod picker;
mod processes;
mod raster;
mod state;
mod trash;
mod ui;
mod update;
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
