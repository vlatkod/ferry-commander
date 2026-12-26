#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Check the App Store texts in docs/app-store against the limits of App Store Connect.

    scripts/check-listing.py                   only checks
    scripts/check-listing.py --write FOLDER    also writes them as files for fastlane

https://developer.apple.com/help/app-store-connect/reference/app-information/
"""

import json
import re
import shutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "docs/app-store"
# The most characters. Keywords and the review notes are counted in bytes.
LIMITS = {"Name": 30, "Subtitle": 30, "Promotional Text": 170, "Keywords": 100, "Description": 4000}
NOTES = 4000
# The names that App Store Connect has for the languages of the app.
LOCALES = {"ar": "ar-SA", "de": "de-DE", "en": "en-US", "es": "es-ES", "fr": "fr-FR"}
# Rows of the table in README.md that are the same in every language.
ADDRESSES = {
    "Privacy Policy URL": "privacy_url",
    "Support URL": "support_url",
    "Marketing URL": "marketing_url",
}
# In a folder that --write has made, so that it never empties another one.
MARK = ".written-by-check-listing"


def split(text):
    return re.split(r"^## (.+)\n", text, flags=re.M)


def fields_of(parts):
    return {title: body.strip() for title, body in zip(parts[1::2], parts[2::2])}


def check_listing(name, text):
    parts = split(text)
    if parts[0].strip():
        yield f"{name}: there is text before the first field"
    fields = fields_of(parts)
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


def shared():
    """What README.md says for all languages: the addresses, and the copyright."""
    table = (FOLDER / "README.md").read_text(encoding="utf-8")
    values = {}
    for title in (*ADDRESSES, "Copyright"):
        rows = re.findall(rf"^\| {title} \| `([^`]+)`", table, flags=re.M)
        if len(rows) != 1:
            raise SystemExit(f"error: README.md needs one row “{title}” with its value in backticks")
        values[title] = rows[0]
    return values


def write(folder, files, notes):
    if folder.exists():
        if not (folder / MARK).is_file():
            raise SystemExit(f"error: {folder} is there already and was not made by this script")
        shutil.rmtree(folder)
    folder.mkdir(parents=True)
    (folder / MARK).touch()
    values = shared()
    for name, path in files.items():
        language = folder / LOCALES.get(name, name)
        language.mkdir()
        for title, text in fields_of(split(path.read_text(encoding="utf-8"))).items():
            file = title.lower().replace(" ", "_")
            (language / f"{file}.txt").write_text(text, encoding="utf-8")
        for title, file in ADDRESSES.items():
            (language / f"{file}.txt").write_text(values[title], encoding="utf-8")
    (folder / "copyright.txt").write_text(values["Copyright"], encoding="utf-8")
    (folder / "review_notes.txt").write_text(notes, encoding="utf-8")
    print(f"Written to {folder}.")


def main():
    if len(sys.argv) not in (1, 3) or sys.argv[1:2] not in ([], ["--write"]):
        raise SystemExit("usage: scripts/check-listing.py [--write FOLDER]")
    problems = []
    catalog = json.loads((ROOT / "macos/Ferry/Localizable.xcstrings").read_text(encoding="utf-8"))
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
        if sys.argv[1:]:
            write(Path(sys.argv[2]), files, notes.strip())
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
