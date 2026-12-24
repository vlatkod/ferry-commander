#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Brings the String Catalogs up to date with the text in the code, as Xcode does when
# it builds. Run it after the tests of the Homebrew version, the only one with all text.

set -euo pipefail
cd "$(dirname "$0")/.."

objects=build/Build/Intermediates.noindex/Tether.build/Debug-Homebrew/Tether.build/Objects-normal
sync() {
  xcrun xcstringstool sync "$1" --stringsdata "$objects/$(uname -m)"/*.stringsdata
}

sync macos/Tether/Localizable.xcstrings

# The App Store version leaves out the code of "Fix Connection". When Xcode builds it, it
# would take these texts for unused and remove them all, unless they are marked as "manual".
# But nothing updates such texts, so the mark is taken off for a moment.
mark() {
  python3 -I - "$1" macos/Tether/FixConnection/FixConnection.xcstrings <<'PYTHON'
import json, sys

mark, path = sys.argv[1:]
with open(path, encoding="utf-8") as file:
    catalog = json.load(file)
for key, text in catalog["strings"].items():
    if mark == "off" and text.get("extractionState") == "manual":
        del text["extractionState"]
    # Any other state, such as "stale", is for people to see.
    elif mark == "on":
        text.setdefault("extractionState", "manual")
    catalog["strings"][key] = dict(sorted(text.items()))
# Written as Xcode does it, so that it has nothing to change.
with open(path, "w", encoding="utf-8") as file:
    json.dump(catalog, file, ensure_ascii=False, indent=2, separators=(",", " : "))
PYTHON
}
mark off
# Also after an error: without the mark, the texts would be at risk.
trap 'mark on' EXIT
sync macos/Tether/FixConnection/FixConnection.xcstrings
