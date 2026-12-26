#!/usr/bin/env bash
# Builds the packages from target/release/sysmon into target/packages:
#   SysMon-linux-amd64.deb       (Zorin OS, Ubuntu, Debian)
#   SysMon-linux-x86_64.tar.gz   (folder for any distribution, does not update itself)
# Build the program with the same number first: SYSMON_BUILD=7 cargo build --release
# Usage: packaging/build.sh BUILD   (needs dpkg-deb)
set -euo pipefail
cd "$(dirname "$0")/.."
build="${1:?build number missing}"
[[ "$build" =~ ^[1-9][0-9]*$ ]] || { echo "not a build number: $build" >&2; exit 1; }
program="${SYSMON_PROGRAM:-target/release/sysmon}"
name=sysmon-desktop
version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n 1).$build"
[ "$("$program" --version)" = "SysMon $version" ] ||
    { echo "$program is not build $build" >&2; exit 1; }
out="${SYSMON_PACKAGES:-target/packages}"
mkdir -p "$out"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
umask 022

deb="$work/deb"
install -Dm755 "$program" "$deb/opt/$name/sysmon"
install -Dm755 packaging/install-update "$deb/opt/$name/install-update"
echo "$build" > "$deb/opt/$name/build.txt"
mkdir -p "$deb/usr/bin" "$deb/DEBIAN"
ln -s "/opt/$name/sysmon" "$deb/usr/bin/$name"
install -Dm644 packaging/sysmon.desktop "$deb/usr/share/applications/sysmon.desktop"
# Not listed as a file for the administrator to edit, because then an update could stop with a question.
install -Dm644 packaging/sysmon-autostart.desktop "$deb/etc/xdg/autostart/sysmon-desktop.desktop"
install -Dm644 packaging/sysmon.svg "$deb/usr/share/icons/hicolor/scalable/apps/$name.svg"
install -Dm644 packaging/sysmon.png "$deb/usr/share/icons/hicolor/256x256/apps/$name.png"
metainfo=io.github.spoerkfabian_oss.SysMon.metainfo.xml
install -Dm644 "packaging/$metainfo" "$deb/usr/share/metainfo/$metainfo"
install -Dm644 LICENSE "$deb/usr/share/doc/$name/copyright"
install -Dm644 crates/sysmon-app/assets/fonts/OFL.txt "$deb/usr/share/doc/$name/OFL-Inter.txt"
# Many of the libraries are only looked for when the window opens, so no tool finds them.
cat > "$deb/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Architecture: amd64
Maintainer: SysMon <sysmon@users.noreply.github.com>
Installed-Size: $(du -sk "$deb" | cut -f1)
Section: utils
Priority: optional
Homepage: https://github.com/spoerkfabian-oss/SysMon
Depends: libc6 (>= 2.35), libgcc-s1, libegl1, libgl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libwayland-egl1, libglib2.0-bin, pkexec | policykit-1, zenity | xdg-desktop-portal-gtk | xdg-desktop-portal-gnome | xdg-desktop-portal-kde
Recommends: pci.ids
Description: disk space and hardware monitor
 Shows what fills up a folder or drive as a map of coloured rectangles, and
 load, temperatures, fans, memory, disks, network and graphics cards live.
CONTROL
dpkg-deb -Zxz --root-owner-group --build "$deb" "$out/SysMon-linux-amd64.deb" > /dev/null

folder="$work/SysMon"
mkdir "$folder"
install -m755 "$program" "$folder/sysmon"
install -m644 packaging/sysmon.png LICENSE "$folder/"
install -m644 crates/sysmon-app/assets/fonts/OFL.txt "$folder/OFL-Inter.txt"
echo "$build" > "$folder/build.txt"
tar -czf "$out/SysMon-linux-x86_64.tar.gz" --owner=0 --group=0 --numeric-owner -C "$work" SysMon
ls -l "$out"
