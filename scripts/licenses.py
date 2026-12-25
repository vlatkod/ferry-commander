#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Collects the licences of everything that is compiled into Tether (REL-3).

Usage: python3 -I scripts/licenses.py          writes macos/Tether/About/Licenses.txt
       python3 -I scripts/licenses.py --check  fails if it is out of date

The Mac app shows the file, and the terminal app comes with it. Both use nearly the same
code, so there is one file for both. deny.toml says which licences are allowed.
"""

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
OUTPUT = ROOT / "macos/Tether/About/Licenses.txt"
TARGETS = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
# With a choice, the first one of these is used.
PREFERRED = ["MIT", "Apache-2.0", "MPL-2.0", "Unicode-3.0", "Zlib"]
FILES = {
    "MIT": ["LICENSE-MIT*", "license-mit*", "LICENSE.MIT*", "LICENSE*MIT*", "LICENSE*", "LICENCE*", "license*", "COPYING"],
    "Apache-2.0": ["LICENSE-APACHE*", "LICENSE*", "license*"],
    "Unicode-3.0": ["LICENSE-UNICODE*", "LICENSE*UNICODE*"],
    "Zlib": ["LICENSE-ZLIB*", "LICENSE*"],
}
# How to recognise the texts.
PHRASES = {
    "MIT": "without restriction",
    "Apache-2.0": "Apache License",
    "Unicode-3.0": "UNICODE LICENSE",
    "Zlib": "as-is",
}
MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in
all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
THE SOFTWARE."""


def cargo(*arguments):
    result = subprocess.run(["cargo", *arguments], cwd=ROOT, capture_output=True, text=True)
    if result.returncode != 0:
        sys.exit(f"error: cargo {arguments[0]} failed: {result.stderr.strip()}")
    return result.stdout


def used():
    """Name and version of every package in the released programs."""
    found = set()
    for target in TARGETS:
        tree = cargo(
            "tree", "--locked", "-p", "tether-ffi", "-p", "tether-cli", "--target", target,
            "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}",
        )  # fmt: skip
        found |= {tuple(re.match(r"(\S+) v(\S+)", line).groups()) for line in tree.splitlines() if line}
    return found


def chosen(expression):
    """The licences that apply, from an expression such as "(MIT OR Apache-2.0) AND Unicode-3.0"."""
    parts = []
    for part in expression.replace("/", " OR ").split(" AND "):
        choices = re.split(r"\s+OR\s+", part.strip().strip("()"))
        name = next((name for name in PREFERRED if name in choices), None)
        if name is None:
            sys.exit(f"error: no known licence in {expression!r}. Add it to scripts/licenses.py.")
        parts.append(name)
    return parts


def text(package, licence):
    folder = Path(package["manifest_path"]).parent
    if licence == "MPL-2.0":
        # The same text as that of Tether, at the end.
        return "Mozilla Public License 2.0, see the end. The source code is at the address above."
    for pattern in FILES[licence]:
        for path in sorted(folder.glob(pattern)):
            content = path.read_text(encoding="utf-8", errors="replace")
            if path.is_file() and PHRASES[licence].lower() in " ".join(content.split()).lower():
                return "\n".join(line.rstrip() for line in content.strip().splitlines())
    if licence == "MIT":
        # Some packages only name their licence.
        authors = ", ".join(re.sub(r"\s*<.*?>", "", name) for name in package["authors"])
        return f"MIT License\n\nCopyright (c) {authors or 'the authors of ' + package['name']}\n\n{MIT}"
    sys.exit(f"error: {package['name']} has no text of its licence {licence}.")


def document():
    wanted = used()
    packages = json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]
    parts = [
        "Tether is free software under the Mozilla Public License 2.0. Its source code is at\n"
        "https://github.com/vlatkod/tether-commander\n\n"
        "It contains the following software of others."
    ]
    for package in sorted(packages, key=lambda one: (one["name"], one["version"])):
        if (package["name"], package["version"]) not in wanted or package["source"] is None:
            continue
        licences = chosen(package["license"] or "")
        lines = [f"{package['name']} {package['version']}", package["repository"] or package["homepage"] or ""]
        parts.append("\n".join(filter(None, lines)) + "\n\n" + "\n\n".join(text(package, one) for one in licences))
    parts.append(
        "The standard library of Rust\nhttps://github.com/rust-lang/rust\n\n"
        f"MIT License\n\nCopyright (c) The Rust Project Contributors\n\n{MIT}"
    )
    parts.append((ROOT / "LICENSE").read_text(encoding="utf-8").strip())
    return ("\n\n" + "-" * 60 + "\n\n").join(parts) + "\n"


def main(arguments):
    if arguments not in ([], ["--check"]):
        sys.exit(__doc__)
    new = document()
    if not arguments:
        OUTPUT.write_text(new, encoding="utf-8")
    elif not OUTPUT.exists() or OUTPUT.read_text(encoding="utf-8") != new:
        sys.exit("error: the licences are out of date. Run: python3 -I scripts/licenses.py")


if __name__ == "__main__":
    main(sys.argv[1:])
