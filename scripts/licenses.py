#!/usr/bin/env python3
"""Prints the licences of all libraries in the program. They ask for that in every copy."""
import json
import pathlib
import subprocess

TARGET = "x86_64-unknown-linux-gnu"
data = json.loads(
    subprocess.check_output(
        ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", TARGET]
    )
)
print("SysMon contains these libraries. Their licences follow.\n")
for package in sorted(data["packages"], key=lambda package: package["name"]):
    if package["source"] is None:
        continue
    print("=" * 80)
    print(package["name"], package["version"], "-", package["license"] or "see below")
    print(package["repository"] or "")
    folder = pathlib.Path(package["manifest_path"]).parent
    names = ("license", "licence", "copying", "notice", "unlicense", "ofl", "ufl")
    for file in sorted(folder.rglob("*")):
        if file.is_file() and file.name.lower().startswith(names) and file.suffix != ".rs":
            print(f"\n--- {file.relative_to(folder)}\n")
            print(file.read_text(encoding="utf-8", errors="replace").strip())
    print()
