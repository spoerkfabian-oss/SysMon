//! The mini window (`--mini`): every part of the computer in a small list, on top of other windows.
//!
//! It is a process of its own, so that it stays when the big window is closed. It runs as an X11
//! program where that is possible, because Wayland lets no program stay on top.

use std::path::PathBuf;

use anyhow::{Context as _, Result};
use egui::{ViewportBuilder, WindowLevel, vec2};

use crate::background;
use crate::settings::Settings;
use crate::window;

pub(crate) const OPTION: &str = "--mini";
/// The smallest useful size.
pub(crate) const LEAST_SIZE: egui::Vec2 = vec2(200.0, 130.0);

/// Shows the window until it is closed. A second one ends at once.
pub(crate) fn run() -> Result<()> {
    background::without_wayland(OPTION)?;
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.context("there is no desktop (XDG_RUNTIME_DIR is missing)")?;
    let Some(_only) = background::lock(&runtime.join("sysmon-mini.lock"))? else {
        return Ok(());
    };
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
    window::mini(!wayland)
}

/// How the window looks at the start.
pub(crate) fn viewport(settings: Settings) -> ViewportBuilder {
    ViewportBuilder::default()
        .with_title("SysMon mini")
        .with_inner_size(vec2(250.0, 330.0))
        .with_min_inner_size(LEAST_SIZE)
        .with_decorations(settings.system_bar)
}

/// Whether other windows can cover it.
pub(crate) fn level(settings: Settings) -> WindowLevel {
    match settings.mini_on_top {
        true => WindowLevel::AlwaysOnTop,
        false => WindowLevel::Normal,
    }
}
