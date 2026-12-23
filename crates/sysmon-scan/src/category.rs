//! Rough file types, taken from the file extension.

use std::ffi::OsStr;
use std::path::Path;

/// What kind of content a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    /// Films and clips.
    Video,
    /// Photos and drawings.
    Image,
    /// Music and recordings.
    Audio,
    /// Packed files and packages.
    Archive,
    /// CD images and disks of virtual machines.
    DiskImage,
    /// Texts, tables and books.
    Document,
    /// Source code and data for programs.
    Code,
    /// Programs and libraries.
    Program,
    /// Everything else.
    Other,
}

impl Category {
    /// All categories, in the order of the legend.
    pub const ALL: [Self; 9] = [
        Self::Video,
        Self::Image,
        Self::Audio,
        Self::Archive,
        Self::DiskImage,
        Self::Document,
        Self::Code,
        Self::Program,
        Self::Other,
    ];

    /// The category of a file with this name.
    pub fn of(name: &OsStr) -> Self {
        // Libraries often have a version at the end, for example `libc.so.6`.
        if name.to_string_lossy().contains(".so.") {
            return Self::Program;
        }
        let Some(extension) = Path::new(name).extension().and_then(OsStr::to_str) else {
            return Self::Other;
        };
        match extension.to_ascii_lowercase().as_str() {
            "mp4" | "mkv" | "avi" | "mov" | "webm" | "wmv" | "m4v" | "mpg" | "mpeg" | "flv" => {
                Self::Video
            }
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "svg" | "heic"
            | "avif" | "raw" | "cr2" | "nef" | "arw" | "psd" | "xcf" | "kra" => Self::Image,
            "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "aif" | "aiff" | "mid" => {
                Self::Audio
            }
            "zip" | "gz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "tar" | "tgz" | "deb" | "rpm"
            | "jar" | "apk" => Self::Archive,
            "iso" | "img" | "qcow2" | "vdi" | "vmdk" | "vhd" | "vhdx" => Self::DiskImage,
            "pdf" | "txt" | "md" | "doc" | "docx" | "odt" | "xls" | "xlsx" | "ods" | "csv"
            | "ppt" | "pptx" | "odp" | "epub" => Self::Document,
            "rs" | "c" | "h" | "cpp" | "hpp" | "cs" | "py" | "js" | "ts" | "java" | "go" | "sh"
            | "html" | "css" | "json" | "toml" | "yaml" | "yml" | "xml" | "sql" => Self::Code,
            "so" | "o" | "a" | "rlib" | "rmeta" | "exe" | "dll" | "appimage" | "wasm" | "pyc" => {
                Self::Program
            }
            _ => Self::Other,
        }
    }
}

/// Folders that programs fill by themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Special {
    /// Copies that programs keep to be faster.
    Cache,
    /// What the Rust compiler has built.
    RustTarget,
    /// Packages of JavaScript projects.
    NodeModules,
    /// Deleted files.
    Trash,
}

impl Special {
    /// All kinds, in the order of the window.
    pub const ALL: [Self; 4] = [
        Self::Cache,
        Self::RustTarget,
        Self::NodeModules,
        Self::Trash,
    ];

    /// The kind of a folder, as far as its name tells.
    pub(crate) fn of(name: &OsStr) -> Option<Self> {
        match name.to_str()? {
            ".cache" | "cache" | "Cache" | "Code Cache" | "GPUCache" | "__pycache__" => {
                Some(Self::Cache)
            }
            "node_modules" => Some(Self::NodeModules),
            "Trash" => Some(Self::Trash),
            name if name.starts_with(".Trash-") => Some(Self::Trash),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_the_last_extension_in_any_case() {
        let of = |name: &str| Category::of(OsStr::new(name));
        assert_eq!(of("Film.MKV"), Category::Video);
        assert_eq!(of("backup.tar.gz"), Category::Archive);
        assert_eq!(of("ubuntu.iso"), Category::DiskImage);
        assert_eq!(of("libLLVM.so.20.1"), Category::Program);
        assert_eq!(of("README"), Category::Other);
        assert_eq!(of(".mp4"), Category::Other, "a hidden file, not a film");
    }
}
