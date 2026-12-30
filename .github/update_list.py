#!/usr/bin/env python3
"""Writes the list that Maximus reads to update itself: the version, what is new, and the downloads
with their checksums. release.yml signs it and attaches it to the release.

  update_list.py VERSION DATE NOTES DOWNLOAD... > update.json

DATE is like 2026-12-28, and NOTES a file with the text of the release from release-please.
"""

import datetime
import hashlib
import json
import pathlib
import re
import sys

TITLES = {
    "features": "New",
    "bug fixes": "Fixed",
    "performance improvements": "Faster",
    "⚠ breaking changes": "Works differently now",
}


def notes(text):
    """The headings and points of a release, without links to commits and issues."""
    groups = []
    for line in text.splitlines():
        if heading := re.match(r"#{3,}\s+(.*)", line):
            title = heading[1].strip()
            groups.append({"title": TITLES.get(title.lower(), title), "items": []})
        elif (point := re.match(r"\s*[*-]\s+(.*)", line)) and groups:
            item = re.sub(r",? closes .*$", "", point[1])
            item = re.sub(r"\s*\(\[[^\]]*\]\([^)]*\)\)", "", item)
            item = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", item)
            item = item.replace("**", "").replace("`", "").strip()
            groups[-1]["items"].append(item[:1].upper() + item[1:])
    return [group for group in groups if group["items"]]


def main(version, date, notes_file, *downloads):
    root = pathlib.Path(__file__).parent.parent
    source = (root / "src/document.rs").read_text(encoding="utf-8")
    scenes = re.search(r"^pub const VERSION: u32 = (\d+);", source, re.MULTILINE)
    day = datetime.date.fromisoformat(date)
    files = {}
    for path in map(pathlib.Path, downloads):
        content = path.read_bytes()
        name = path.name.removesuffix(".tar.gz").removeprefix("maximus-")
        files[name] = {
            "name": path.name,
            "size": len(content),
            "sha256": hashlib.sha256(content).hexdigest(),
        }
    release = {
        "version": version.removeprefix("v"),
        "date": f"{day.day} {day:%B %Y}",
        "notes": notes(pathlib.Path(notes_file).read_text(encoding="utf-8")),
        "scenes": int(scenes[1]),
        "files": files,
    }
    print(json.dumps(release, indent=1, ensure_ascii=False))


if __name__ == "__main__":
    main(*sys.argv[1:])
