# Packaging

- `build.sh BUILD`: makes the `.deb` and the `.tar.gz` from the finished program.
- `sysmon.desktop`, `sysmon.svg`, `sysmon.png`, `*.metainfo.xml`: menu entry, icon and description for
  the software centre. The `.png` is made from the `.svg` with
  `rsvg-convert -w 256 -h 256 sysmon.svg -o sysmon.png`.
- `sysmon-autostart.desktop`: starts the part that warns after the login (`.deb` only).
- `run-update`: waits for the end of SysMon, asks for the password and starts SysMon again. It is
  built into the program.
- `install-update`: checks the package as administrator and installs it. It is part of the `.deb`.
