//! The command line. Without arguments the window opens.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use egui::{ColorImage, Vec2, vec2};

use crate::headless::Headless;
use crate::state::{Action, Tab};
use crate::{background, control, drives, dump, mini, monitor, overlay, update, window};

const HELP: &str = "\
SysMon shows what takes up disk space and how the hardware is doing.

  sysmon [FOLDER]             open the window and scan the folder
  sysmon --screenshot FILE    save a picture (PNG) without a screen
      --tab disk|hardware|processes|handbook
                              what the window or the picture shows first
      --size WIDTHxHEIGHT     size of the picture, for example 1280x800
  sysmon --background         only warn and keep values, without a window, until you log out
  sysmon --overlay            the small display over other windows, as chosen in the settings
  sysmon --mini               a small window with all loads, on top of other windows
  sysmon --version            show the version";

#[derive(Debug, PartialEq)]
struct Arguments {
    folder: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    /// The user's own first page if nothing else is wanted.
    tab: Option<Tab>,
    size: Vec2,
    /// How the installation of an update ended; given by `packaging/run-update`.
    update_result: Option<i32>,
}

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> Result<()> {
    let arguments: Vec<_> = arguments.collect();
    if arguments.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--version") {
        println!("SysMon {}", version());
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--background") {
        return background::run();
    }
    if arguments.iter().any(|a| a == overlay::OPTION) {
        return overlay::run();
    }
    if arguments.iter().any(|a| a == mini::OPTION) {
        return mini::run();
    }
    // Only started by SysMon itself, after the password.
    if let [option, id] = arguments.as_slice()
        && option == dump::OPTION
    {
        return dump::send(id);
    }
    if let [option, ids @ ..] = arguments.as_slice()
        && option == control::OPTION
    {
        return control::usual_priority(ids);
    }
    let arguments = parse(arguments)?;
    match &arguments.screenshot {
        Some(path) => screenshot(&arguments, path),
        None => window::run(arguments.folder, arguments.tab, arguments.update_result),
    }
}

/// The same as the version of the package.
fn version() -> String {
    let version = env!("CARGO_PKG_VERSION");
    match update::build() {
        Some(build) => format!("{version}.{build}"),
        None => format!("{version} (local build)"),
    }
}

fn parse(arguments: Vec<OsString>) -> Result<Arguments> {
    let mut result = Arguments {
        folder: None,
        screenshot: None,
        tab: None,
        size: vec2(1280.0, 800.0),
        update_result: None,
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            let name = argument.to_string_lossy();
            arguments
                .next()
                .with_context(|| format!("{name} needs a value"))
        };
        match argument.to_str() {
            Some("--screenshot") => result.screenshot = Some(value()?.into()),
            Some("--tab") => {
                let tab = match value()?.to_str() {
                    Some("disk") => Tab::Disk,
                    Some("hardware") => Tab::Hardware,
                    Some("processes") => Tab::Processes,
                    Some("handbook") => Tab::Handbook,
                    _ => bail!("--tab knows only disk, hardware, processes and handbook"),
                };
                result.tab = Some(tab);
            }
            Some("--size") => {
                let value = value()?;
                let sides = value.to_str().and_then(|text| text.split_once('x'));
                let side = |text: &str| {
                    text.parse::<u16>()
                        .ok()
                        .filter(|s| (100..=8000).contains(s))
                };
                let size = sides.and_then(|(width, height)| Some((side(width)?, side(height)?)));
                let (width, height) = size.context("--size needs something like 1280x800")?;
                result.size = vec2(width.into(), height.into());
            }
            Some("--update-result") => {
                let code = value()?.to_str().and_then(|text| text.parse().ok());
                result.update_result = Some(code.context("--update-result needs a number")?);
            }
            Some(option) if option.starts_with("--") => {
                bail!("unknown option {option}; sysmon --help lists all")
            }
            _ if result.folder.is_some() => bail!("please give only one folder"),
            _ => result.folder = Some(argument.into()),
        }
    }
    Ok(result)
}

fn screenshot(arguments: &Arguments, path: &Path) -> Result<()> {
    let mut program = Headless::new(arguments.size, 1.0);
    let tab = arguments.tab.unwrap_or(Tab::Disk);
    program.app.act(Action::SelectTab(tab));
    if matches!(tab, Tab::Hardware | Tab::Processes) {
        for snapshot in monitor::two_samples() {
            program.app.act(Action::Sample(Box::new(snapshot)));
        }
    }
    program.app.act(Action::Drives(drives::once()));
    if let Some(folder) = &arguments.folder {
        program.app.scan(folder);
    }
    program.app.finish_jobs();
    program.wait();
    save(&program.screenshot(), path)
}

pub(crate) fn save(image: &ColorImage, path: &Path) -> Result<()> {
    // Never overwrites a file.
    let file =
        File::create_new(path).with_context(|| format!("{} cannot be created", path.display()))?;
    let [width, height] = image.resolution();
    let mut encoder = png::Encoder::new(file, width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    // The picture has no transparent parts, so the kind of transparency does not matter.
    writer.write_image_data(image.as_raw())?;
    writer.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_words(text: &str) -> Result<Arguments> {
        parse(text.split_whitespace().map(OsString::from).collect())
    }

    #[test]
    fn reads_all_options() {
        let words = "--screenshot a.png --tab hardware --size 640x480 --update-result 126 /usr";
        let all = parse_words(words).unwrap();
        assert_eq!(all.update_result, Some(126));
        assert_eq!(all.folder, Some("/usr".into()));
        assert_eq!(all.screenshot, Some("a.png".into()));
        assert_eq!(
            (all.tab, all.size),
            (Some(Tab::Hardware), vec2(640.0, 480.0))
        );
    }

    #[test]
    fn wrong_options_give_an_error() {
        for text in [
            "--tab",
            "--tab x",
            "--size 5",
            "--size 1x99999",
            "--what",
            "--update-result x",
            "a b",
        ] {
            assert!(parse_words(text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_screenshot_never_overwrites_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        let image = ColorImage::filled([2, 2], egui::Color32::RED);
        save(&image, &path).unwrap();
        assert!(save(&image, &path).is_err());
    }
}
