//! The command line. Without arguments the window opens.

use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result, bail};
use egui::{ColorImage, Vec2, vec2};

use crate::headless::Headless;
use crate::state::{Action, Tab};
use crate::{drives, monitor, window};

const HELP: &str = "\
SysMon zeigt, was den Speicherplatz belegt und wie es der Hardware geht.

  sysmon [ORDNER]             Fenster öffnen und den Ordner gleich scannen
  sysmon --screenshot BILD    Bild (PNG) ohne Bildschirm speichern
      --tab disk|hardware     welcher Tab im Bild ist
      --size BREITExHÖHE      Größe des Bildes, zum Beispiel 1280x800
  sysmon --version            Version anzeigen";

#[derive(Debug, PartialEq)]
struct Arguments {
    folder: Option<PathBuf>,
    screenshot: Option<PathBuf>,
    tab: Tab,
    size: Vec2,
}

pub(crate) fn run(arguments: impl Iterator<Item = OsString>) -> Result<()> {
    let arguments: Vec<_> = arguments.collect();
    if arguments.iter().any(|a| a == "--help" || a == "-h") {
        println!("{HELP}");
        return Ok(());
    }
    if arguments.iter().any(|a| a == "--version") {
        println!("SysMon {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let arguments = parse(arguments)?;
    match &arguments.screenshot {
        Some(path) => screenshot(&arguments, path),
        None => window::run(arguments.folder, arguments.tab),
    }
}

fn parse(arguments: Vec<OsString>) -> Result<Arguments> {
    let mut result = Arguments {
        folder: None,
        screenshot: None,
        tab: Tab::Disk,
        size: vec2(1280.0, 800.0),
    };
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let mut value = || {
            let name = argument.to_string_lossy();
            arguments
                .next()
                .with_context(|| format!("nach {name} fehlt eine Angabe"))
        };
        match argument.to_str() {
            Some("--screenshot") => result.screenshot = Some(value()?.into()),
            Some("--tab") => {
                result.tab = match value()?.to_str() {
                    Some("disk") => Tab::Disk,
                    Some("hardware") => Tab::Hardware,
                    _ => bail!("--tab kennt nur disk und hardware"),
                }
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
                let (width, height) = size.context("--size braucht etwas wie 1280x800")?;
                result.size = vec2(width.into(), height.into());
            }
            Some(option) if option.starts_with("--") => {
                bail!("unbekannte Option {option}; sysmon --help zeigt alle")
            }
            _ if result.folder.is_some() => bail!("bitte nur einen Ordner angeben"),
            _ => result.folder = Some(argument.into()),
        }
    }
    Ok(result)
}

fn screenshot(arguments: &Arguments, path: &Path) -> Result<()> {
    let mut program = Headless::new(arguments.size, 1.0);
    program.app.act(Action::SelectTab(arguments.tab));
    if arguments.tab == Tab::Hardware {
        for snapshot in monitor::two_samples() {
            program.app.act(Action::Sample(snapshot));
        }
    }
    program.app.act(Action::Drives(drives::once()));
    if let Some(folder) = &arguments.folder {
        program.app.scan(folder);
    }
    program.wait();
    save(&program.screenshot(), path)
}

pub(crate) fn save(image: &ColorImage, path: &Path) -> Result<()> {
    // Never overwrites a file.
    let file = File::create_new(path)
        .with_context(|| format!("{} kann nicht angelegt werden", path.display()))?;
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
        let all = parse_words("--screenshot a.png --tab hardware --size 640x480 /usr").unwrap();
        assert_eq!(all.folder, Some("/usr".into()));
        assert_eq!(all.screenshot, Some("a.png".into()));
        assert_eq!((all.tab, all.size), (Tab::Hardware, vec2(640.0, 480.0)));
    }

    #[test]
    fn wrong_options_give_an_error() {
        for text in [
            "--tab",
            "--tab x",
            "--size 5",
            "--size 1x99999",
            "--what",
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
