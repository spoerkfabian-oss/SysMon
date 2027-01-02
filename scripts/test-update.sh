#!/usr/bin/env bash
# Plays through an update with real packages and a fake pkexec. Installs SysMon on this system, so
# use it only in a container or in CI.
# Usage: scripts/test-update.sh OLD.deb NEW.deb
set -euo pipefail
[ -n "${CI:-}" ] || [ "${1:-}" != "" -a "$(id -u)" = 0 ] ||
    { echo "only for containers and CI" >&2; exit 1; }
old="$(realpath "$1")"
new="$(realpath "$2")"
cd "$(dirname "$0")/.."
sudo=(); [ "$(id -u)" = 0 ] || sudo=(sudo)
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

version() { dpkg-query --show --showformat='${Version}' sysmon-desktop; }
program() { printf '#!/bin/sh\n%s\n' "$2" > "$work/$1"; chmod +x "$work/$1"; }
fail() { echo "FAILED: $1" >&2; cat "$work/log" >&2; exit 1; }
# Fails if SysMon is still open.
program allow "[ -e '$work/closed' ] || exit 99; shift
exec ${sudo[*]} \"\$@\" 2>> '$work/log'"
program cancel 'exit 126'
program sysmon "echo \"\$2\" > '$work/result'"

# update PKEXEC PACKAGE CHECKSUM RESULT VERSION: as the program does it.
update() {
    rm -f "$work/result" "$work/closed"; : > "$work/log"
    # The pipe ends after a moment, like when the old SysMon closes.
    { sleep 0.2; touch "$work/closed"; } | /bin/sh -c "$(cat packaging/run-update)" sysmon-update \
        "$work/$1" /opt/sysmon-desktop/install-update "$3" "$work/sysmon" 1<&0 0< "$2"
    [ "$(cat "$work/result")" = "$4" ] || fail "result $(cat "$work/result") instead of $4"
    [ "$(version)" = "$5" ] || fail "version $(version) instead of $5"
    echo "ok: result $4, version $5"
}
sum() { sha256sum "$1" | cut -d' ' -f1; }

"${sudo[@]}" apt-get install -y --allow-downgrades "$old" > /dev/null
before="$(version)"
after="$(dpkg-deb --field "$new" Version)"
mkdir -p "$work/other/DEBIAN"
printf 'Package: other\nVersion: 99\nArchitecture: all\nMaintainer: x <x@example.com>\nDescription: x\n' \
    > "$work/other/DEBIAN/control"
dpkg-deb --build "$work/other" "$work/other.deb" > /dev/null

update cancel "$new" "$(sum "$new")" 126 "$before"
update allow "$new" "$(sum "$old")" 3 "$before"
# More than a checksum, so that the line for the package would count as a comment.
update allow "$new" "$(sha256sum /etc/hostname)
#" 3 "$before"
update allow "$work/other.deb" "$(sum "$work/other.deb")" 4 "$before"
update allow "$old" "$(sum "$old")" 5 "$before"
update allow "$new" "$(sum "$new")" 0 "$after"
[ "$(sysmon-desktop --version)" = "SysMon $after" ] || fail "the new program does not start"
[ "SysMon ${after%.*}.$(cat /opt/sysmon-desktop/build.txt)" = "SysMon $after" ] || fail "build.txt"
[ -z "$(ls -d /var/tmp/sysmon-update.* 2>/dev/null)" ] || fail "files left behind"
echo "update from $before to $after works"
