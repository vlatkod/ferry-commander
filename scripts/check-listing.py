#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Check the App Store texts in docs/app-store against the limits of App Store Connect.

https://developer.apple.com/help/app-store-connect/reference/app-information/
"""

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "docs/app-store"
# The most characters. Keywords and the review notes are counted in bytes.
LIMITS = {"Name": 30, "Subtitle": 30, "Promotional Text": 170, "Keywords": 100, "Description": 4000}
NOTES = 4000


def check_listing(name, text):
    parts = re.split(r"^## (.+)\n", text, flags=re.M)
    if parts[0].strip():
        yield f"{name}: there is text before the first field"
    fields = {title: body.strip() for title, body in zip(parts[1::2], parts[2::2])}
    if parts[1::2] != list(LIMITS):
        yield f"{name}: the fields have to be {', '.join(LIMITS)}"
        return
    for title, limit in LIMITS.items():
        value = fields[title]
        in_bytes = title == "Keywords"
        size = len(value.encode()) if in_bytes else len(value)
        if not value:
            yield f"{name}: {title} is empty"
        if size > limit:
            yield f"{name}: {title} has {size} {'bytes' if in_bytes else 'characters'}, {limit} are allowed"
        if title != "Description" and "\n" in value:
            yield f"{name}: {title} has more than one line"
    words = fields["Keywords"].split(",")
    for word in words:
        if word != word.strip() or len(word) < 3:
            yield f"{name}: the keyword “{word}” is too short or has spaces around it"
    if re.search("[，、،;]", fields["Keywords"]):
        yield f"{name}: keywords are separated by a plain comma"
    if len(set(words)) != len(words):
        yield f"{name}: a keyword is there twice"


def main():
    problems = []
    catalog = json.loads((ROOT / "macos/Tether/Localizable.xcstrings").read_text(encoding="utf-8"))
    wanted = {"en"}.union(*(entry.get("localizations", {}) for entry in catalog["strings"].values()))
    files = {path.stem: path for path in (FOLDER / "listing").glob("*.md")}
    if set(files) != wanted:
        problems.append(f"the languages of the app and the listing differ: {', '.join(sorted(set(files) ^ wanted))}")
    for name, path in sorted(files.items()):
        problems += check_listing(name, path.read_text(encoding="utf-8"))
    _, line, notes = (FOLDER / "review-notes.md").read_text(encoding="utf-8").partition("\n---\n")
    size = len(notes.strip().encode())
    if not line or not size or size > NOTES:
        problems.append(f"review-notes.md: the notes have {size} bytes, 1 to {NOTES} are allowed")
    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if not problems:
        print(f"{len(files)} languages and the review notes fit.")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
