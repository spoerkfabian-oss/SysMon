//! Which file systems are mounted where.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

/// The mounted file systems, from `/proc/self/mountinfo`.
#[derive(Debug, Default)]
pub(crate) struct Mounts(Vec<Mount>);

/// One mounted file system.
#[derive(Debug)]
pub(crate) struct Mount {
    /// The numbers of the device, like `8:1`.
    pub(crate) device: String,
    /// The folder of the file system that is visible at `point`, normally `/`.
    pub(crate) root: PathBuf,
    pub(crate) point: PathBuf,
    /// The part of the drive that `root` belongs to: a subvolume on btrfs, else `/`.
    pub(crate) part: PathBuf,
    pub(crate) kind: String,
    pub(crate) source: String,
}

impl Mounts {
    /// Reads the content of `/proc/self/mountinfo`. Lines that make no sense are left out.
    pub(crate) fn parse(text: &[u8]) -> Self {
        let lines = text.split(|byte| *byte == b'\n');
        Self(lines.filter_map(parse_line).collect())
    }

    /// All mount points below `root`, without `root` itself.
    pub(crate) fn below(&self, root: &Path) -> HashSet<PathBuf> {
        let points = self.0.iter().map(|mount| &mount.point);
        points
            .filter(|point| *point != root && point.starts_with(root))
            .cloned()
            .collect()
    }

    /// The type of the file system that contains `path`, for example `ext4`.
    pub(crate) fn file_system(&self, path: &Path) -> Option<&str> {
        // With several mounts on the same point, the last one is visible.
        let around = self.0.iter().filter(|mount| path.starts_with(&mount.point));
        let nearest = around.max_by_key(|mount| mount.point.components().count());
        nearest.map(|mount| mount.kind.as_str())
    }

    /// All mounts that are not hidden by a later one at the same point.
    pub(crate) fn visible(&self) -> impl Iterator<Item = &Mount> {
        let last: HashMap<_, _> = self.0.iter().map(|mount| (&mount.point, mount)).collect();
        let is_last = move |mount: &&Mount| std::ptr::eq(last[&mount.point], *mount);
        self.0.iter().filter(is_last)
    }
}

/// Every folder where something is mounted.
pub fn mount_points() -> std::io::Result<Vec<PathBuf>> {
    let mounts = Mounts::parse(&std::fs::read("/proc/self/mountinfo")?);
    Ok(mounts.0.into_iter().map(|mount| mount.point).collect())
}

fn parse_line(line: &[u8]) -> Option<Mount> {
    let text = |field: &[u8]| unescape(field).to_string_lossy().into_owned();
    let mut fields = line.split(|byte| *byte == b' ');
    let device = text(fields.nth(2)?);
    let root = unescape(fields.next()?);
    let point = unescape(fields.next()?);
    // A varying number of optional fields ends with a single "-".
    let mut after = fields.skip_while(|field| *field != b"-").skip(1);
    let kind = text(after.next()?);
    let source = after.next().map(text).unwrap_or_default();
    let part = if kind == "btrfs" {
        let mut options = after.next().unwrap_or_default().split(|byte| *byte == b',');
        let subvolume = options.find_map(|option| option.strip_prefix(b"subvol="));
        subvolume.map_or_else(|| root.clone(), unescape)
    } else {
        "/".into()
    };
    Some(Mount {
        device,
        root,
        point,
        part,
        kind,
        source,
    })
}

/// The kernel writes spaces and other special characters as `\` and three octal digits.
fn unescape(field: &[u8]) -> PathBuf {
    let mut bytes = Vec::with_capacity(field.len());
    let mut rest = field;
    while let Some((first, tail)) = rest.split_first() {
        let octal = |digits: &[u8]| {
            let value = digits.iter().try_fold(0u32, |sum, digit| {
                (b'0'..=b'7')
                    .contains(digit)
                    .then(|| sum * 8 + u32::from(digit - b'0'))
            })?;
            u8::try_from(value).ok()
        };
        match tail.split_at_checked(3) {
            Some((digits, after)) if *first == b'\\' && octal(digits).is_some() => {
                bytes.extend(octal(digits));
                rest = after;
            }
            _ => {
                bytes.push(*first);
                rest = tail;
            }
        }
    }
    let path = PathBuf::from(OsString::from_vec(bytes));
    debug_assert!(path.as_os_str().as_bytes().len() <= field.len());
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    const MOUNTINFO: &[u8] =
        br"24 30 0:22 / /sys rw,nosuid,nodev,noexec,relatime shared:7 - sysfs sysfs rw
25 30 0:23 / /proc rw,nosuid,nodev,noexec,relatime shared:12 - proc proc rw
30 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw,errors=remount-ro
98 30 259:1 / /boot/efi rw,relatime shared:47 - vfat /dev/nvme0n1p1 rw,fmask=0077
301 30 8:17 / /media/user/My\040Disk rw,nosuid,nodev,relatime - btrfs /dev/sdb1 rw
broken line";

    #[test]
    fn reads_points_and_types() {
        let mounts = Mounts::parse(MOUNTINFO);
        assert_eq!(mounts.0.len(), 5);
        assert_eq!(mounts.file_system(Path::new("/home/user")), Some("ext4"));
        assert_eq!(
            mounts.file_system(Path::new("/media/user/My Disk/a")),
            Some("btrfs")
        );
    }

    #[test]
    fn finds_only_mounts_below_the_root() {
        let mounts = Mounts::parse(MOUNTINFO);
        assert_eq!(mounts.below(Path::new("/")).len(), 4);
        let media = mounts.below(Path::new("/media"));
        assert_eq!(media, HashSet::from([PathBuf::from("/media/user/My Disk")]));
        assert!(mounts.below(Path::new("/media/user/My Disk")).is_empty());
        assert!(mounts.below(Path::new("/pro")).is_empty());
    }

    #[test]
    fn a_backslash_without_digits_stays() {
        assert_eq!(unescape(br"/a\b\0"), PathBuf::from(r"/a\b\0"));
        assert_eq!(unescape(br"/a\134b"), PathBuf::from(r"/a\b"));
    }
}
