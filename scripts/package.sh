#!/usr/bin/env bash
# Builds the .deb and the .tar.gz: package.sh <program> <build number> <output folder>
set -euo pipefail
program=$(realpath "$1")
build=$2
mkdir -p "$3"
out=$(realpath "$3")
cd "$(dirname "$0")/.."
[[ $build =~ ^[0-9]+$ ]] || { echo "not a build number: $build" >&2; exit 1; }

name=sysmon-desktop
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1).$build
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
umask 022

# What is in both packages.
app=$work/app
mkdir "$app"
install -m755 "$program" "$app/sysmon"
echo "$build" > "$app/build.txt"
cp LICENSE "$app/"
scripts/licenses.py > "$app/THIRD-PARTY.txt"

root=$work/deb
mkdir -p "$root/opt" "$root/usr/bin" "$root/DEBIAN"
cp -r "$app" "$root/opt/$name"
ln -s "/opt/$name/sysmon" "$root/usr/bin/$name"
share=$root/usr/share
install -Dm644 packaging/$name.desktop -t "$share/applications"
install -Dm644 packaging/$name.svg "$share/icons/hicolor/scalable/apps/$name.svg"
for size in 48 256; do
  install -Dm644 "packaging/$name-$size.png" "$share/icons/hicolor/${size}x$size/apps/$name.png"
done
info=io.github.spoerkfabian_oss.sysmon.metainfo.xml
mkdir "$share/metainfo"
sed "s/@VERSION@/$version/; s/@DATE@/$(date -u +%F)/" "packaging/$info" > "$share/metainfo/$info"
install -Dm644 LICENSE "$share/doc/$name/copyright"
cat > "$root/DEBIAN/control" <<CONTROL
Package: $name
Version: $version
Architecture: amd64
Maintainer: spoerkfabian-oss <spoerkfabian-oss@users.noreply.github.com>
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libdbus-1-3, libegl1, libgl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcb1, libxcursor1, libxi6, libxrender1, libxkbcommon0, libxkbcommon-x11-0, libglib2.0-bin, xdg-utils, zenity | xdg-desktop-portal
Recommends: pkexec | policykit-1, pci.ids
Section: utils
Priority: optional
Homepage: https://github.com/spoerkfabian-oss/sysmon
Description: Disk space and hardware monitor
 Shows what fills up the disks, as a list and as a treemap, and how the
 hardware is doing: load, speed, temperatures, fans, network and battery.
CONTROL
dpkg-deb --root-owner-group -Zxz --build "$root" "$out/SysMon-linux-amd64.deb" > /dev/null

mv "$app" "$work/SysMon"
cp packaging/README.txt packaging/$name.svg "$work/SysMon/"
tar -C "$work" --owner=0 --group=0 -czf "$out/SysMon-linux-x86_64.tar.gz" SysMon
