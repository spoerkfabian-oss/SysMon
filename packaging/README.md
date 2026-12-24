# Packaging

What the Linux packages contain besides the program. `scripts/package.sh` puts them together.

- `sysmon-desktop.svg` is the icon; the `.png` files are pictures of it.
- `sysmon-desktop.desktop` is the menu entry. The window has the same name (`app_id`), so that the
  system finds the icon.
- `io.github.spoerkfabian_oss.sysmon.metainfo.xml` is the entry for software centres.
- `README.txt` lies in the `.tar.gz`.

The package is called `sysmon-desktop`, and so is the command, because Microsoft already has a
`sysmon` for Linux.
