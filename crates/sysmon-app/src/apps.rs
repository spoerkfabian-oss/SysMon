//! The installed apps: their names and icons, from the files that the menu of the desktop uses.
//! Finding them reads many files, so it never happens in the thread of the window.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Cursor};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use egui::ColorImage;
use resvg::{tiny_skia, usvg};
use sysmon_sensors::Process;
use tiny_skia::{FilterQuality, IntSize, Pixmap, PixmapPaint, Transform};
use usvg::roxmltree;

/// Width and height of the icons. Twice as fine as they are shown, for sharp screens.
const SIZE: u32 = 40;
/// Bigger files are no icons.
const MOST_BYTES: u64 = 4 * 1024 * 1024;
/// Bigger pictures would need too much memory.
const MOST_PIXELS: u32 = 2048;
/// Parts of a drawing inside each other, and definitions that can use each other. With more, a small
/// file could use up the stack, which ends the whole program.
const MOST_DEPTH: u32 = 64;
const MOST_DEFINITIONS: usize = 500;
/// Enough for both limits together. Only what is used takes up memory.
const STACK: usize = 256 << 20;

/// An app that is in the menu of the desktop.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct InstalledApp {
    pub(crate) name: String,
    pub(crate) icon: Option<ColorImage>,
    /// Its `.desktop` file, which also says how to open it.
    pub(crate) file: PathBuf,
}

/// All apps in the menu, by the names of their `.desktop` files.
#[derive(Debug, Default)]
pub(crate) struct Apps {
    apps: HashMap<String, InstalledApp>,
    /// The name of a program and the app that it belongs to.
    programs: HashMap<String, String>,
}

impl Apps {
    pub(crate) fn get(&self, id: &str) -> Option<&InstalledApp> {
        self.apps.get(id)
    }

    /// The app that this process belongs to. Only the user's own processes belong to apps.
    pub(crate) fn of(&self, process: &Process) -> Option<&str> {
        let own = process.own.then_some(process)?;
        self.find(own.app.as_deref(), &own.name, own.runner)
    }

    /// The app of a program of the user. `told` is what the desktop says, `runner` is as in
    /// `Process`.
    pub(crate) fn find(&self, told: Option<&str>, name: &str, runner: bool) -> Option<&str> {
        // The desktop knows it best, but not every desktop tells it.
        let told = told.and_then(|id| self.apps.get_key_value(id));
        if let Some((id, _)) = told {
            return Some(id);
        }
        if runner {
            return None;
        }
        // `gnome-terminal` only starts `gnome-terminal-server`.
        let short = name.strip_suffix("-server");
        let names = [Some(name), short];
        let mut names = names.into_iter().flatten();
        names
            .find_map(|name| self.programs.get(name))
            .map(String::as_str)
    }

    #[cfg(test)]
    pub(crate) fn with(id: &str, program: &str, name: &str) -> Self {
        let app = InstalledApp {
            name: name.into(),
            icon: Some(ColorImage::filled([2, 2], egui::Color32::RED)),
            file: format!("/apps/{id}.desktop").into(),
        };
        Self {
            apps: [(id.to_owned(), app)].into(),
            programs: [(program.to_owned(), id.to_owned())].into(),
        }
    }
}

/// Looks for all apps of this user.
pub(crate) fn find() -> Apps {
    let theme = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.interface", "icon-theme"])
        .stdin(Stdio::null())
        .output();
    let theme = theme.ok().filter(|answer| answer.status.success());
    let theme = theme.map(|answer| String::from_utf8_lossy(&answer.stdout).into_owned());
    let theme = theme.unwrap_or_default();
    find_in(&folders(), theme.trim().trim_matches('\''))
}

/// The folders with `applications` and `icons` in them, the most important first.
fn folders() -> Vec<PathBuf> {
    let absolute = |path: &PathBuf| path.is_absolute();
    let home = std::env::var_os("HOME").map(PathBuf::from).filter(absolute);
    let own = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from);
    let own = own.filter(absolute);
    let own = own.or_else(|| Some(home.as_ref()?.join(".local/share")));
    let shared = std::env::var_os("XDG_DATA_DIRS").filter(|dirs| !dirs.is_empty());
    let shared = shared.unwrap_or(OsString::from("/usr/local/share:/usr/share"));
    let mut folders: Vec<PathBuf> = own.iter().cloned().collect();
    folders.extend(own.map(|own| own.join("flatpak/exports/share")));
    folders.extend(std::env::split_paths(&shared).filter(absolute));
    // They are missing in the list if the desktop was not started anew since the first such app.
    folders.push("/var/lib/flatpak/exports/share".into());
    folders.push("/var/lib/snapd/desktop".into());
    let mut known = HashSet::new();
    folders.retain(|folder| known.insert(folder.clone()));
    folders
}

pub(crate) fn find_in(folders: &[PathBuf], theme: &str) -> Apps {
    let mut entries: HashMap<String, Option<(Entry, PathBuf)>> = HashMap::new();
    for folder in folders {
        let folder = folder.join("applications");
        let mut files = Vec::new();
        desktop_files(&folder, 0, &mut files);
        for file in files {
            let Some(id) = file.strip_prefix(&folder).ok().and_then(Path::to_str) else {
                continue;
            };
            let id = id.trim_end_matches(".desktop").replace('/', "-");
            // The first one counts, also if it hides the app.
            entries.entry(id).or_insert_with(|| {
                let entry = desktop_entry(&read_text(&file)?)?;
                Some((entry, file))
            });
        }
    }
    let mut entries: Vec<_> = entries
        .into_iter()
        .filter_map(|(id, entry)| Some((id, entry?)))
        .collect();
    // Several can start the same program. The one without anything special is the app itself.
    entries.sort_by(|(a, (x, _)), (b, (y, _))| (x.arguments, a).cmp(&(y.arguments, b)));
    let icons = Icons::new(folders, theme);
    let mut apps = Apps::default();
    for (id, (entry, file)) in entries {
        if let Some(program) = entry.program {
            apps.programs.entry(program).or_insert_with(|| id.clone());
        }
        let icon = entry.icon.and_then(|name| icons.load(&name));
        let name = entry.name;
        apps.apps.insert(id, InstalledApp { name, icon, file });
    }
    apps
}

fn desktop_files(folder: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        // Links to folders are not followed, but links to files are usual here.
        if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            if depth < 3 {
                desktop_files(&path, depth + 1, files);
            }
        } else if path.extension().is_some_and(|end| end == "desktop") {
            files.push(path);
        }
    }
}

/// Reads a small file, but nothing that is no usual file or far too big. A pipe would block forever.
pub(crate) fn read_small(path: &Path) -> io::Result<Vec<u8>> {
    let facts = fs::metadata(path)?;
    // Links to this one are the usual way to switch something off.
    let nothing = facts.file_type().is_char_device() && facts.rdev() == rustix::fs::makedev(1, 3);
    match facts.is_file() && facts.len() <= MOST_BYTES {
        true => fs::read(path),
        false if nothing => Ok(Vec::new()),
        false => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn read_text(path: &Path) -> Option<String> {
    String::from_utf8(read_small(path).ok()?).ok()
}

/// What a `.desktop` file says about an app.
#[derive(Debug, PartialEq)]
struct Entry {
    name: String,
    /// Name of the program file, unless it is only a helper that starts something else.
    program: Option<String>,
    /// How many words follow the name of the program.
    arguments: usize,
    icon: Option<String>,
}

/// The main part of a `.desktop` file.
pub(crate) fn desktop_values(text: &str) -> HashMap<&str, &str> {
    let lines = text.lines().map(str::trim);
    let lines = lines.skip_while(|line| *line != "[Desktop Entry]").skip(1);
    lines
        .take_while(|line| !line.starts_with('['))
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect()
}

/// Reads a `.desktop` file. `None` if it is not for the menu.
fn desktop_entry(text: &str) -> Option<Entry> {
    let values = desktop_values(text);
    let is = |key, wanted| values.get(key) == Some(&wanted);
    if !is("Type", "Application") || is("NoDisplay", "true") || is("Hidden", "true") {
        return None;
    }
    // Places for files and the like, for example `%U`, are not special.
    let words = command_words(values.get("Exec").copied().unwrap_or_default());
    let words = words.into_iter().filter(|word| !word.starts_with('%'));
    let mut words = words.peekable();
    if words.next_if(|word| word == "env").is_some() {
        while words.next_if(|word| word.contains('=')).is_some() {}
    }
    let program = words.next();
    let program = program.as_deref().and_then(|path| path.rsplit('/').next());
    Some(Entry {
        name: (*values.get("Name")?).to_owned(),
        program: program.filter(|name| !is_helper(name)).map(str::to_owned),
        arguments: words.count(),
        icon: values.get("Icon").map(|name| (*name).to_owned()),
    })
}

/// The words of a command. Inside of quotes, a space does not end a word.
fn command_words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quoted = false;
    let mut letters = command.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                quoted = !quoted;
                word.get_or_insert_default();
            }
            '\\' => word.get_or_insert_default().extend(letters.next()),
            letter if letter.is_whitespace() && !quoted => words.extend(word.take()),
            letter => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

/// Whether this program only starts others, so that its name does not tell the app.
fn is_helper(program: &str) -> bool {
    const HELPERS: [&str; 14] = [
        "",
        "bash",
        "env",
        "flatpak",
        "gapplication",
        "gio",
        "gjs",
        "java",
        "perl",
        "pkexec",
        "sh",
        "snap",
        "sudo",
        "xdg-open",
    ];
    HELPERS.contains(&program) || program.starts_with("python")
}

/// Where to look for icons, the best places first.
struct Icons {
    places: Vec<PathBuf>,
}

impl Icons {
    fn new(folders: &[PathBuf], theme: &str) -> Self {
        let mut places = Vec::new();
        let mut waiting = vec![theme.to_owned()];
        let mut known = HashSet::new();
        // Every theme names those that help out. This one always comes last.
        for last in [false, true] {
            if last {
                waiting = vec!["hicolor".to_owned()];
            }
            while !waiting.is_empty() {
                let name = waiting.remove(0);
                let odd = name.is_empty() || name.contains('/') || name.starts_with('.');
                if odd || (name == "hicolor" && !last) || !known.insert(name.clone()) {
                    continue;
                }
                let homes = folders
                    .iter()
                    .map(|folder| folder.join("icons").join(&name));
                let homes: Vec<_> = homes.filter(|home| home.is_dir()).collect();
                let mut indexes = homes.iter().map(|home| home.join("index.theme"));
                let Some(index) = indexes.find_map(|file| read_text(&file)) else {
                    continue;
                };
                let (parents, inside) = theme_index(&index);
                waiting.extend(parents);
                for folder in inside {
                    let folders = homes.iter().map(|home| home.join(&folder));
                    places.extend(folders.filter(|folder| folder.is_dir()));
                }
            }
        }
        places.extend(folders.iter().map(|folder| folder.join("icons")));
        places.extend(folders.iter().map(|folder| folder.join("pixmaps")));
        Self { places }
    }

    /// The icon with this name or in this file.
    fn load(&self, name: &str) -> Option<ColorImage> {
        if Path::new(name).is_absolute() {
            return picture(Path::new(name));
        }
        if name.contains('/') {
            return None;
        }
        let ends = ["svg", "png"];
        let known = ends
            .iter()
            .find_map(|end| name.strip_suffix(&format!(".{end}")));
        let name = known.unwrap_or(name);
        let files = self.places.iter().flat_map(|place| {
            // Not `with_extension`, because names contain dots.
            ends.map(|end| place.join(format!("{name}.{end}")))
        });
        files
            .filter(|file| file.is_file())
            .find_map(|file| picture(&file))
    }
}

/// Reads `index.theme`: the themes that help out, and the folders with pictures of apps, those with
/// the most suitable size first.
fn theme_index(text: &str) -> (Vec<String>, Vec<String>) {
    let mut parents = Vec::new();
    let mut folders = Vec::new();
    for part in text.split("\n[").map(|part| part.trim_start_matches('[')) {
        let Some((name, lines)) = part.split_once(']') else {
            continue;
        };
        let value = |key: &str| {
            let mut lines = lines.lines().filter_map(|line| line.split_once('='));
            let (_, value) = lines.find(|(found, _)| found.trim() == key)?;
            Some(value.trim())
        };
        if name == "Icon Theme" {
            let list = value("Inherits").unwrap_or_default().split(',');
            parents = list.map(|name| name.trim().to_owned()).collect();
            continue;
        }
        let kind = value("Context").unwrap_or_default().to_lowercase();
        let fits = [
            "",
            "applications",
            "apps",
            "categories",
            "devices",
            "legacy",
        ];
        let odd = name.contains("..") || name.starts_with('/') || name.contains("symbolic");
        if odd || !fits.contains(&kind.as_str()) {
            continue;
        }
        let number = |key| value(key).and_then(|value| value.parse::<u32>().ok());
        let size = number("Size").unwrap_or(0);
        let size = size.saturating_mul(number("Scale").unwrap_or(1));
        // Too small ones are blurred. Of the others the smallest is the fastest to read.
        let order = match size >= SIZE {
            true => (0, size),
            false if value("Type") == Some("Scalable") => (0, SIZE),
            false => (1, u32::MAX - size),
        };
        folders.push((order, name.to_owned()));
    }
    folders.sort();
    (parents, folders.into_iter().map(|(_, name)| name).collect())
}

/// Reads a picture and brings it to the right size.
fn picture(path: &Path) -> Option<ColorImage> {
    let data = read_small(path).ok()?;
    let end = path.extension()?.to_str()?;
    // The library for drawings panics with some damaged files. One of them must not take all other
    // apps away.
    let small = std::panic::catch_unwind(|| match end {
        "svg" => std::thread::scope(|scope| {
            let own = std::thread::Builder::new().stack_size(STACK);
            let thread = own.spawn_scoped(scope, || draw_svg(&data)).ok()?;
            thread.join().ok()?
        }),
        "png" => shrink(read_png(&data)?),
        _ => None,
    });
    let small = small.ok().flatten()?;
    // For example a drawing around a photo, which is not supported.
    if small.data().iter().all(|part| *part == 0) {
        return None;
    }
    let size = [SIZE as usize; 2];
    Some(ColorImage::from_rgba_premultiplied(size, small.data()))
}

/// A picture that belongs to SysMon itself.
pub(crate) fn draw(svg: &[u8]) -> Option<ColorImage> {
    let picture = draw_svg(svg)?;
    let size = [picture.width() as usize, picture.height() as usize];
    Some(ColorImage::from_rgba_premultiplied(size, picture.data()))
}

fn draw_svg(data: &[u8]) -> Option<Pixmap> {
    let mut resolvers = usvg::Resolvers::default();
    // A picture must not make the program read other files.
    resolvers.image_href.resolve_string = Box::new(|_, _, _| None);
    // One inside it would be read without the limits below.
    resolvers.image_href.resolve_data = Box::new(|_, _, _, _| None);
    let options = usvg::Options {
        max_depth: MOST_DEPTH,
        ..usvg::Options::default()
    };
    // Not packed, because a small packed file can be a huge one.
    let text = std::str::from_utf8(data).ok()?;
    let parsing = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let text = roxmltree::Document::parse_with_options(text, parsing).ok()?;
    let definitions = ["pattern", "mask", "clipPath", "marker", "filter"];
    let elements = text.descendants().filter(|node| node.is_element());
    let count = elements.filter(|node| definitions.contains(&node.tag_name().name()));
    // The library does not count the depth of texts.
    let deep = |node: roxmltree::Node| node.ancestors().nth(MOST_DEPTH as usize + 2).is_some();
    if count.count() > MOST_DEFINITIONS || text.descendants().any(deep) {
        return None;
    }
    let tree = usvg::Tree::from_xmltree(&text, &options, &resolvers).ok()?;
    let mut target = Pixmap::new(SIZE, SIZE)?;
    let transform = fit(tree.size().width(), tree.size().height());
    resvg::render(&tree, transform, &mut target.as_mut());
    Some(target)
}

/// Puts something of this size into the middle of an icon.
fn fit(width: f32, height: f32) -> Transform {
    let size = SIZE as f32;
    let scale = size / width.max(height);
    let gap = |length: f32| (size - length * scale) / 2.0;
    Transform::from_scale(scale, scale).post_translate(gap(width), gap(height))
}

fn read_png(data: &[u8]) -> Option<Pixmap> {
    let mut decoder = png::Decoder::new(Cursor::new(data));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().ok()?;
    let (width, height) = reader.info().size();
    if width.max(height) > MOST_PIXELS {
        return None;
    }
    let mut buffer = vec![0; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let step = frame.color_type.samples();
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for pixel in buffer.get(..frame.buffer_size())?.chunks_exact(step) {
        let (red, green, blue, alpha) = match *pixel {
            [gray] => (gray, gray, gray, 255),
            [gray, alpha] => (gray, gray, gray, alpha),
            [red, green, blue] => (red, green, blue, 255),
            [red, green, blue, alpha] => (red, green, blue, alpha),
            _ => return None,
        };
        let color = tiny_skia::ColorU8::from_rgba(red, green, blue, alpha).premultiply();
        pixels.extend([color.red(), color.green(), color.blue(), color.alpha()]);
    }
    Pixmap::from_vec(pixels, IntSize::from_wh(width, height)?)
}

fn shrink(mut picture: Pixmap) -> Option<Pixmap> {
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    // Halving again and again uses every pixel, one big step would skip most of them.
    while picture.width().min(picture.height()) >= 2 * SIZE {
        let mut half = Pixmap::new(picture.width() / 2, picture.height() / 2)?;
        let scale = Transform::from_scale(0.5, 0.5);
        half.draw_pixmap(0, 0, picture.as_ref(), &paint, scale, None);
        picture = half;
    }
    let mut target = Pixmap::new(SIZE, SIZE)?;
    let transform = fit(picture.width() as f32, picture.height() as f32);
    target.draw_pixmap(0, 0, picture.as_ref(), &paint, transform, None);
    Some(target)
}

#[cfg(test)]
mod tests {
    use egui::Color32;

    use super::*;

    fn write(folder: &Path, name: &str, data: impl AsRef<[u8]>) {
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, data).unwrap();
    }

    fn png(size: u32, color: [u8; 4]) -> Vec<u8> {
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, size, size);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().unwrap();
        let pixels = color.repeat((size * size) as usize);
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        file
    }

    fn middle(app: &InstalledApp) -> Color32 {
        let icon = app.icon.as_ref().unwrap();
        assert_eq!(icon.resolution(), [SIZE as usize; 2]);
        icon[(SIZE as usize / 2, SIZE as usize / 2)]
    }

    const BLUE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16"><rect width="16" height="16" fill="#0000ff"/></svg>"##;

    #[test]
    fn a_desktop_file_is_read() {
        let text = "# Comment\n[Desktop Entry]\nType=Application\nName=Files\nName[de]=Dateien\n\
                    Exec=env A=1 /usr/bin/nautilus --new-window %U\nIcon=org.gnome.Nautilus\n\
                    [Desktop Action new]\nName=New Window\nExec=other\n";
        let entry = desktop_entry(text).unwrap();
        assert_eq!(entry.name, "Files");
        assert_eq!(entry.program.as_deref(), Some("nautilus"));
        assert_eq!(entry.arguments, 1);
        assert_eq!(entry.icon.as_deref(), Some("org.gnome.Nautilus"));
        assert!(desktop_entry(&text.replace("Name=Files", "NoDisplay=true")).is_none());
        assert!(desktop_entry(&text.replace("Application", "Link")).is_none());
        let flatpak = desktop_entry(&text.replace("/usr/bin/nautilus", "/usr/bin/flatpak run"));
        assert_eq!(flatpak.unwrap().program, None);
    }

    #[test]
    fn the_program_of_an_app_may_have_spaces() {
        for (command, program, arguments) in [
            (r#""/opt/My App/my app" --new %U"#, Some("my app"), 1),
            (r#"env A="b c" "/opt/x/app""#, Some("app"), 0),
            (r"/opt/My\ App/tool", Some("tool"), 0),
            (r#"sh -c "a b""#, None, 2),
            (r#""/opt/open end"#, Some("open end"), 0),
            ("", None, 0),
        ] {
            let text = format!("[Desktop Entry]\nType=Application\nName=A\nExec={command}\n");
            let entry = desktop_entry(&text).unwrap();
            assert_eq!(entry.program.as_deref(), program, "{command}");
            assert_eq!(entry.arguments, arguments, "{command}");
        }
    }

    #[test]
    fn a_picture_that_breaks_the_library_is_left_out() {
        // Found by damaging real icons. The library for drawings panics with it.
        let svg = r##"<svg width="24" height="24" xmlns="http://www.w3.org/2000/svg"><g transform="translate(0,8)"><path d="m13.817 7.8399c-1.5684 1.5557-4.1011 1.5454-5.6568-0.0229871e38-1.5557-1.5684-1.5454-4.1011 0.022987-5.6568 0.059448-0.058968 0.12073-0.11605 0.18377-0.17117l2.6331 3.0111 2.8169 2.8399zm-4.8169 0.1601-1-1-5 5 1 1 5-5z" style="fill:#969696"/></g></svg>"##;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "a.svg", svg);
        assert_eq!(picture(&dir.path().join("a.svg")), None);
    }

    #[test]
    fn apps_have_names_and_icons_of_the_theme() {
        let dirs = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
        let [own, shared] = [dirs[0].path(), dirs[1].path()];
        let entry = |name: &str, rest: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\n{rest}\n")
        };
        let app = |folder, id: &str, text: String| {
            write(folder, &format!("applications/{id}.desktop"), text);
        };
        app(
            shared,
            "a.Web.App",
            entry("Web app", "Exec=web --app=1\nIcon=red"),
        );
        app(shared, "org.Web", entry("Web", "Exec=web %u\nIcon=org.Web"));
        app(
            shared,
            "kde/tool",
            entry("Tool", "Exec=python3 tool\nIcon=../red"),
        );
        app(shared, "gone", entry("Gone", "Exec=gone"));
        app(own, "gone", entry("Gone", "Exec=gone\nHidden=true"));
        write(
            shared,
            "icons/Mine/index.theme",
            "[Icon Theme]\nInherits=Helper,hicolor\n",
        );
        let index = "[Icon Theme]\n[16/apps]\nSize=16\nContext=Applications\n[s/apps]\nSize=16\n\
                     Type=Scalable\n[48/actions]\nSize=48\nContext=Actions\n";
        write(shared, "icons/Helper/index.theme", index);
        write(
            shared,
            "icons/Helper/16/apps/org.Web.png",
            png(16, [255, 0, 0, 255]),
        );
        write(shared, "icons/Helper/s/apps/org.Web.svg", BLUE);
        write(shared, "pixmaps/red.png", png(200, [255, 0, 0, 255]));

        let apps = find_in(&[own.into(), shared.into()], "Mine");
        assert_eq!(apps.apps.len(), 3, "{:?}", apps.apps.keys());
        let web = apps.get("org.Web").unwrap();
        assert_eq!((web.name.as_str(), middle(web)), ("Web", Color32::BLUE));
        assert_eq!(middle(apps.get("a.Web.App").unwrap()), Color32::RED);
        assert_eq!(apps.get("kde-tool").unwrap().icon, None);
        assert_eq!(apps.programs, [("web".into(), "org.Web".into())].into());
    }

    #[test]
    fn damaged_pictures_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let mut cut = png(64, [1, 2, 3, 255]);
        cut.truncate(60);
        for (name, data) in [
            ("a.png", cut.as_slice()),
            ("b.png", b"no picture"),
            ("c.svg", b"<svg"),
            ("d.gif", b"GIF"),
            ("e.svg", BLUE.replace("#0000ff", "none").as_bytes()),
        ] {
            write(dir.path(), name, data);
            assert_eq!(picture(&dir.path().join(name)), None, "{name}");
        }
        assert_eq!(picture(dir.path()), None);
    }

    #[test]
    #[ignore = "measures the speed with the apps of this computer"]
    fn speed_on_this_computer() {
        let start = std::time::Instant::now();
        let apps = find();
        let icons = apps.apps.values().filter(|app| app.icon.is_some()).count();
        let time = start.elapsed();
        println!("{} apps, {icons} icons in {time:?}", apps.apps.len());
    }

    /// A crash here would end the whole program, so it cannot be caught.
    #[test]
    fn hostile_drawings_do_no_harm() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("icon.svg");
        let svg = |inside: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' \
                 xmlns:xlink='http://www.w3.org/1999/xlink' width='64' height='64'>{inside}</svg>"
            )
        };
        let rect = "<rect width='9' height='9'/>";
        let deep = |count: usize| {
            let (start, end) = ("<g>".repeat(count), "</g>".repeat(count));
            format!("{start}{rect}{end}")
        };
        const MANY: usize = MOST_DEFINITIONS + 1;
        // Each one uses the one before.
        let chain = |tag: &str, by: &str, count: usize| -> String {
            let part = |n: usize| {
                let (start, end) = ("<g opacity='.9'>".repeat(40), "</g>".repeat(40));
                let before = n - 1;
                format!(
                    "<{tag} id='c{n}' width='9' height='9'>{start}<rect width='9' height='9' \
                     {by}='url(#c{before})'/>{end}</{tag}>"
                )
            };
            let parts: String = (1..=count).map(part).collect();
            svg(&format!(
                "{rect}{parts}<rect width='64' height='64' {by}='url(#c{count})'/>"
            ))
        };
        let doubled: String = (1..40)
            .map(|n| {
                let before = format!("<use xlink:href='#a{}'/>", n - 1);
                format!("<g id='a{n}'>{before}{before}</g>")
            })
            .collect();
        let entities: String = (1..30)
            .map(|n| format!("<!ENTITY e{n} '&e{0};&e{0};&e{0};&e{0};'>", n - 1))
            .collect();
        // A drawing inside a picture inside the drawing.
        let inside = |text: &str| {
            let text = text
                .replace('%', "%25")
                .replace('<', "%3C")
                .replace('>', "%3E");
            let text = text.replace('#', "%23").replace('\'', "%27");
            svg(&format!(
                "<image width='9' height='9' href='data:image/svg+xml,{text}'/>"
            ))
        };
        for text in [
            svg(&deep(900)),
            svg(&deep(100_000)),
            chain("pattern", "fill", MOST_DEFINITIONS),
            chain("mask", "mask", MOST_DEFINITIONS),
            chain("clipPath", "clip-path", MOST_DEFINITIONS),
            chain("marker", "marker-start", MOST_DEFINITIONS),
            svg(&format!("<g id='a0'>{rect}</g>{doubled}")),
            svg("<g id='a'><use xlink:href='#a'/></g>"),
            format!(
                "<!DOCTYPE svg [<!ENTITY e0 'aaaa'>{entities}]>{}",
                svg("<text>&e29;</text>")
            ),
            "<svg xmlns='http://www.w3.org/2000/svg' width='1e30' height='1e-30'>\
             <rect width='1e38' height='1e38'/></svg>"
                .into(),
            svg(
                "<filter id='f' x='-1e9' y='-1e9' width='1e18' height='1e18'>\
                 <feGaussianBlur stdDeviation='1e9'/></filter>\
                 <rect width='9' height='9' filter='url(#f)'/>",
            ),
            svg(
                "<pattern id='p' width='1e-9' height='1e-9' patternUnits='userSpaceOnUse'>\
                 <rect width='1' height='1'/></pattern>\
                 <rect width='64' height='64' fill='url(#p)'/>",
            ),
            svg("<path d='M0 0L1e9 1e9' stroke='red' stroke-dasharray='1e-6'/>"),
        ] {
            fs::write(&file, text).unwrap();
            picture(&file);
        }
        // All of these would show the small rectangle if they were not refused.
        for (number, text) in [
            chain("pattern", "fill", MANY),
            // The same with another way to write the names.
            chain("pattern", "fill", MANY)
                .replace("<pattern", "<s:pattern")
                .replace("</pattern", "</s:pattern")
                .replacen("<svg", "<svg xmlns:s='http://www.w3.org/2000/svg'", 1),
            svg(&format!("{rect}{}", deep(MOST_DEPTH as usize + 2))),
            svg(&format!(
                "{rect}<text>{}a{}</text>",
                "<tspan>".repeat(900),
                "</tspan>".repeat(900)
            )),
            inside(&svg(rect)),
        ]
        .into_iter()
        .enumerate()
        {
            assert!(text.len() as u64 <= MOST_BYTES);
            fs::write(&file, text).unwrap();
            assert!(picture(&file).is_none(), "drawing {number}");
        }
        // A usual one still works afterwards.
        fs::write(&file, svg(&deep(20))).unwrap();
        assert!(picture(&file).is_some());
    }
}
