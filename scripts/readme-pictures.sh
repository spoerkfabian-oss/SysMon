#!/bin/sh
# Makes the pictures in docs/images anew, only with example data. Needs about 1 GB in /tmp for a moment.
set -eu
cd "$(dirname "$0")/.."
demo=/tmp/Example
if [ -e "$demo" ]; then
    echo "$demo exists already. Please move it away first." >&2
    exit 1
fi
trap 'rm -r "$demo"' EXIT
file() {
    mkdir -p "$demo/$(dirname "$2")"
    fallocate -l "$1" "$demo/$2"
    # Each has another content, except the two that are called backup.
    case "$2" in
        *backup*) ;;
        *) printf '%s' "$2" | dd of="$demo/$2" conv=notrunc status=none ;;
    esac
}
file 170M "Videos/Holiday.mp4"
file 95M "Videos/Birthday.mp4"
file 48M "Videos/Clips/Beach.mkv"
file 31M "Videos/Clips/Mountains.mkv"
file 120M "Downloads/linux.iso"
file 42M "Downloads/backup.zip"
file 42M "Downloads/backup (1).zip"
mkdir -p "$demo/Projects/old"
cp "$demo/Videos/Clips/Beach.mkv" "$demo/Projects/old/Beach copy.mkv"
file 18M "Downloads/fonts.tar.gz"
file 64M "Projects/game/target/debug/game"
file 27M "Projects/game/target/debug/deps/libengine.rlib"
file 12M "Projects/game/assets/music.flac"
file 9M "Documents/Manual.pdf"
file 5M "Documents/Report.odt"
file 23M ".cache/browser/data.bin"
number=1
while [ "$number" -le 24 ]; do
    file "$((number + 2))M" "Pictures/Album/Photo $number.jpg"
    [ "$number" -gt 12 ] || file "$((number + 4))M" "Music/Song $number.mp3"
    [ "$number" -gt 16 ] || file "$((number * 90))K" "Projects/game/src/part$number.rs"
    number=$((number + 1))
done
DEMO="$demo" PICTURES="$PWD/docs/images" cargo test -q -p sysmon-app -- --ignored readme_pictures
