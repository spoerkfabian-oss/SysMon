//! The drives that a user knows: disks, sticks and network folders, without the many file systems
//! that Linux uses for itself.

use std::io;
use std::path::{Path, PathBuf};

use crate::mounts::{Mount, Mounts};

/// A mounted drive.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Drive {
    /// The folder where its content is.
    pub point: PathBuf,
    /// The type of the file system, for example `ext4`.
    pub kind: String,
    /// The device or the network address, for example `/dev/sda1`.
    pub source: String,
}

/// How full a drive is, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Space {
    /// The size of the drive.
    pub total: u64,
    /// What is taken.
    pub used: u64,
    /// What a normal user can still fill. Some space is kept for the system.
    pub available: u64,
    /// Whether nobody can write on it, for example a DVD.
    pub read_only: bool,
}

const NETWORK: [&str; 6] = ["nfs", "nfs4", "cifs", "smb3", "fuse.sshfs", "fuse.rclone"];
const LOCAL: [&str; 14] = [
    "ext2", "ext3", "ext4", "btrfs", "xfs", "f2fs", "zfs", "jfs", "vfat", "exfat", "ntfs", "ntfs3",
    "fuseblk", "hfsplus",
];

impl Drive {
    /// Whether it is on another computer.
    pub fn is_network(&self) -> bool {
        NETWORK.contains(&self.kind.as_str())
    }
}

/// The drives in the content of `/proc/self/mountinfo`, `/` first.
pub fn drives(mountinfo: &[u8]) -> Vec<Drive> {
    let mounts = Mounts::parse(mountinfo);
    let mut found: Vec<&Mount> = Vec::new();
    let known = |mount: &&Mount| {
        let kind = mount.kind.as_str();
        let system = mount.point == Path::new("/");
        // The boot partition of the computer's firmware has nothing for users.
        let firmware = mount.point.starts_with("/boot/efi") || mount.point.starts_with("/efi");
        system || (!firmware && (LOCAL.contains(&kind) || NETWORK.contains(&kind)))
    };
    for mount in mounts.visible().filter(known) {
        // The same drive can be mounted at several places. Parts of a btrfs drive are different
        // content, though.
        let same = |other: &&mut &Mount| other.device == mount.device && other.part == mount.part;
        match found.iter_mut().find(same) {
            Some(other) if rank(mount) < rank(other) => *other = mount,
            Some(_) => {}
            None => found.push(mount),
        }
    }
    found.sort_by_key(|mount| (mount.point != Path::new("/"), mount.point.clone()));
    let drive = |mount: &Mount| Drive {
        point: mount.point.clone(),
        kind: mount.kind.clone(),
        source: mount.source.clone(),
    };
    found.into_iter().map(drive).collect()
}

/// Which of several places of the same drive to show; the lowest wins.
fn rank(mount: &Mount) -> (bool, bool, usize) {
    let whole = mount.root == mount.part;
    let depth = mount.point.components().count();
    (mount.point != Path::new("/"), !whole, depth)
}

/// Asks how full a drive is. Can hang for a long time if the server of a network folder is gone.
pub fn space(point: &Path) -> io::Result<Space> {
    let data = rustix::fs::statvfs(point)?;
    let bytes = |blocks: u64| blocks.saturating_mul(data.f_frsize);
    Ok(Space {
        total: bytes(data.f_blocks),
        used: bytes(data.f_blocks.saturating_sub(data.f_bfree)),
        available: bytes(data.f_bavail),
        read_only: data.f_flag.contains(rustix::fs::StatVfsMountFlags::RDONLY),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(mountinfo: &[u8]) -> Vec<PathBuf> {
        let drives = drives(mountinfo).into_iter();
        drives.map(|drive| drive.point).collect()
    }

    #[test]
    fn shows_only_drives_for_users() {
        let text = br"25 30 0:23 / /proc rw shared:12 - proc proc rw
31 30 0:26 / /run rw shared:5 - tmpfs tmpfs rw
98 30 259:1 / /boot/efi rw shared:47 - vfat /dev/nvme0n1p1 rw
40 30 7:1 / /snap/core22/1 ro shared:9 - squashfs /dev/loop1 ro
301 30 8:17 / /media/user/My\040Disk rw shared:80 - exfat /dev/sdb1 rw
302 30 0:60 / /mnt/nas rw shared:81 - nfs4 nas:/data rw
30 1 259:2 / / rw shared:1 - ext4 /dev/nvme0n1p2 rw";
        assert_eq!(
            points(text),
            ["/", "/media/user/My Disk", "/mnt/nas"].map(PathBuf::from)
        );
        let drives = drives(text);
        assert_eq!(drives[1].source, "/dev/sdb1");
        assert!(drives[2].is_network() && !drives[1].is_network());
    }

    #[test]
    fn a_drive_at_several_places_is_shown_once() {
        let text = b"50 30 8:1 /docs /home/me/a rw - ext4 /dev/sda1 rw
51 30 8:1 / /mnt/data/deep rw - ext4 /dev/sda1 rw
30 1 259:2 / / rw - ext4 /dev/nvme0n1p2 rw
52 30 259:2 /var/x /x rw - ext4 /dev/nvme0n1p2 rw";
        assert_eq!(points(text), ["/", "/mnt/data/deep"].map(PathBuf::from));
    }

    #[test]
    fn parts_of_a_btrfs_drive_stay_apart() {
        let text = b"30 1 0:30 /@ / rw - btrfs /dev/sda2 rw
31 30 0:30 /@home /home rw - btrfs /dev/sda2 rw";
        assert_eq!(points(text), ["/", "/home"].map(PathBuf::from));
    }

    #[test]
    fn a_folder_of_a_btrfs_drive_shown_elsewhere_is_no_drive() {
        let text = b"30 1 0:30 /@ / rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
31 30 0:30 /@home /home rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home
32 30 0:30 /@/usr/share/hunspell /var/snap/x rw - btrfs /dev/sda2 rw,subvolid=256,subvol=/@
33 30 0:30 /@home/me/docs /a rw - btrfs /dev/sda2 rw,subvolid=257,subvol=/@home";
        assert_eq!(points(text), ["/", "/home"].map(PathBuf::from));
    }

    #[test]
    fn only_the_topmost_of_several_mounts_counts() {
        let text = b"30 1 8:1 / /mnt rw - ext4 /dev/sda1 rw
31 30 0:40 / /mnt rw - tmpfs tmpfs rw";
        assert!(points(text).is_empty());
    }

    #[test]
    fn asks_for_the_space() {
        let space = space(Path::new("/")).unwrap();
        assert!(space.total > 0 && space.used <= space.total);
        assert!(super::space(Path::new("/no/such/folder")).is_err());
    }
}
