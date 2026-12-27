//! The mini window (`--mini`): every part of the computer in a small list, on top of other windows.
//!
//! It is a process of its own, so that it stays when the big window is closed. It runs as an X11
//! program where that is possible, because Wayland lets no program stay on top.

use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::PathBuf;
use std::thread;

use anyhow::{Context as _, Result};
use egui::{ViewportBuilder, ViewportCommand, WindowLevel, vec2};

use crate::background;
use crate::settings::Settings;
use crate::window;

pub(crate) const OPTION: &str = "--mini";
/// The smallest useful size.
pub(crate) const LEAST_SIZE: egui::Vec2 = vec2(200.0, 130.0);

/// Shows the window until it is closed. If there is one already, that one comes to the front.
pub(crate) fn run() -> Result<()> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let runtime = runtime.context("there is no desktop (XDG_RUNTIME_DIR is missing)")?;
    // A name without a file, so nothing is left behind.
    let name = runtime.join("sysmon-mini");
    let door = SocketAddr::from_abstract_name(name.as_os_str().as_bytes())?;
    let Some(_only) = background::lock(&runtime.join("sysmon-mini.lock"))? else {
        UnixDatagram::unbound()?.send_to_addr(b"show", &door)?;
        return Ok(());
    };
    window::mini(UnixDatagram::bind_addr(&door)?)
}

/// Brings the window to the front each time somebody knocks.
pub(crate) fn listen(door: UnixDatagram, ctx: egui::Context) {
    thread::spawn(move || {
        while door.recv(&mut [0; 8]).is_ok() {
            for command in [ViewportCommand::Minimized(false), ViewportCommand::Focus] {
                ctx.send_viewport_cmd(command);
            }
            ctx.request_repaint();
        }
    });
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
