#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Collects the licences of everything that is compiled into Freight Commander (REL-3).

Usage: python3 -I scripts/licenses.py          writes the files in PRODUCTS below
       python3 -I scripts/licenses.py --check  fails if it is out of date
       python3 -I scripts/licenses.py --rust   first writes scripts/rust-licenses.txt again, from
                                               the documentation that comes with Rust. Do this
                                               after an update of Rust.

The Mac app shows its file, and the terminal app comes with it. Both use nearly the same
code, so there is one file for both. The Android app has a file of its own, which also has the
libraries that Gradle adds. deny.toml says which licences are allowed.
"""

import html
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RUST = ROOT / "scripts/rust-licenses.txt"
# The libraries of others inside the standard library, as lib/rustlib/*/lib/*.rlib shows them.
IN_RUST = [
    "addr2line", "adler2", "cfg-if", "gimli", "hashbrown", "libc", "memchr", "miniz_oxide", "object", "rustc-demangle",
]  # fmt: skip
# File, packages, targets, and the list of the libraries that Gradle adds.
PRODUCTS = [
    (ROOT / "macos/Ferry/About/Licenses.txt", ["ferry-ffi", "ferry-cli"], ["aarch64-apple-darwin", "x86_64-apple-darwin"], None),
    (
        ROOT / "android/app/src/main/assets/licenses.txt", ["ferry-android"],
        ["aarch64-linux-android", "armv7-linux-androideabi", "x86_64-linux-android"], ROOT / "android/app/libraries.txt",
    ),
]  # fmt: skip
# Whose libraries Gradle may add, with where their source code is. All but the ones in GRADLE_MIT are
# under the Apache License 2.0. JNA lets people choose between that and the LGPL.
GRADLE = {
    "androidx.": ("Android Jetpack", "Copyright The Android Open Source Project", "https://github.com/androidx/androidx"),
    "org.jetbrains": ("Kotlin and its libraries", "Copyright JetBrains s.r.o. and Kotlin contributors", "https://github.com/JetBrains/kotlin"),
    "org.jspecify": ("JSpecify", "Copyright The JSpecify Authors", "https://github.com/jspecify/jspecify"),
    "com.google.auto.value": ("AutoValue", "Copyright Google LLC", "https://github.com/google/auto"),
    "com.google.code.findbugs": ("JSR 305 annotations", "Copyright The FindBugs project", "https://code.google.com/archive/p/jsr-305"),
    "com.google.dagger": ("Dagger", "Copyright The Dagger Authors", "https://github.com/google/dagger"),
    "com.google.errorprone": ("Error Prone annotations", "Copyright The Error Prone Authors", "https://github.com/google/error-prone"),
    "com.google.zxing": ("ZXing", "Copyright ZXing authors", "https://github.com/zxing/zxing"),
    "jakarta.inject": ("Jakarta Dependency Injection", "Copyright The Jakarta Dependency Injection authors", "https://github.com/jakartaee/inject"),
    "javax.inject": ("JSR 330", "Copyright The JSR-330 Expert Group", "https://github.com/javax-inject/javax-inject"),
    "org.checkerframework": (
        "Checker Framework qualifiers", "Copyright 2004-present by the Checker Framework developers",
        "https://github.com/typetools/checker-framework",
    ),
    "com.google.guava": ("Guava", "Copyright The Guava Authors", "https://github.com/google/guava"),
    "net.java.dev.jna": ("Java Native Access (JNA)", "Copyright Timothy Wall and others", "https://github.com/java-native-access/jna"),
}  # fmt: skip
GRADLE_MIT = ["org.checkerframework"]
# In android/app/src/main/res/drawable.
ICONS = "Material Symbols\nhttps://github.com/google/material-design-icons"
# CameraX contains it, but its files don't have the notice.
LIBYUV = ROOT / "scripts/libyuv-license.txt"
LIBFFI = "libffi, in JNA\nhttps://github.com/libffi/libffi\n\nMIT License\n\nCopyright (c) 1996-2025 Anthony Green, Red Hat, Inc and others."
# With a choice, the first one of these is used.
PREFERRED = ["MIT", "Apache-2.0", "MPL-2.0", "Unicode-3.0", "Zlib", "ISC", "BSD-3-Clause"]
# One file with everything, because they contain code of many others.
WHOLE = ["aws-lc-rs", "aws-lc-sys"]
FILES = {
    "MIT": ["LICENSE-MIT*", "license-mit*", "LICENSE.MIT*", "LICENSE*MIT*", "LICENSE*", "LICENCE*", "license*", "COPYING"],
    "Apache-2.0": ["LICENSE-APACHE*", "LICENSE*", "license*"],
    "Unicode-3.0": ["LICENSE-UNICODE*", "LICENSE*UNICODE*"],
    "Zlib": ["LICENSE-ZLIB*", "LICENSE*"],
    "ISC": ["LICENSE*"],
    "BSD-3-Clause": ["LICENSE*"],
}
LINE = "\n\n" + "-" * 60 + "\n\n"
# How to recognise the texts.
PHRASES = {
    "MIT": "without restriction",
    "Apache-2.0": "Apache License",
    "Unicode-3.0": "UNICODE LICENSE",
    "Zlib": "as-is",
    "ISC": "Permission to use, copy, modify, and/or distribute this software",
    "BSD-3-Clause": "Redistribution and use in source and binary forms",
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


def used(names, targets):
    """Name and version of every package in the released programs."""
    found = set()
    chosen = [part for name in names for part in ("-p", name)]
    for target in targets:
        tree = cargo(
            "tree", "--locked", *chosen, "--target", target,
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
        # The same text as that of Freight Commander, at the end.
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


def texts(package):
    if package["name"] in WHOLE:
        content = (Path(package["manifest_path"]).parent / "LICENSE").read_text(encoding="utf-8")
        return ["\n".join(line.rstrip() for line in content.strip().splitlines())]
    return [text(package, one) for one in chosen(package["license"] or "")]


def rust_version():
    return re.search(r'channel = "(.+?)"', (ROOT / "rust-toolchain.toml").read_text(encoding="utf-8")).group(1)


def rust_document():
    """The notices of the standard library. Only some installations of Rust have them, so the result is kept."""
    root = subprocess.run(["rustc", "--print", "sysroot"], cwd=ROOT, capture_output=True, text=True, check=True)
    folder = Path(root.stdout.strip()) / "share/doc/rust"
    # Not COPYRIGHT-library.html, which lacks some of them.
    page = (folder / "COPYRIGHT.html").read_text(encoding="utf-8")
    parts = [
        f"The standard library of Rust {rust_version()}\nhttps://github.com/rust-lang/rust\n\n"
        f"MIT License\n\nCopyright (c) The Rust Project Contributors\n\n{MIT}"
    ]
    for name, title in (("Unicode-3.0", "Tables of Unicode in the standard library"), ("Apache-2.0", "Code of LLVM in the standard library")):
        body = (folder / "licenses" / f"{name}.txt").read_text(encoding="utf-8").strip()
        if name == "Apache-2.0":
            body = "Copyright 2003-2019 University of Illinois at Urbana-Champaign\n\n" + body
            body += "\n\n" + (folder / "licenses/LLVM-exception.txt").read_text(encoding="utf-8").strip()
        parts.append(f"{title}\n\n{body}")
    for name in IN_RUST:
        texts = []
        for block in re.findall(rf"<h3>📦 {re.escape(name)}-\d.*?(?=<h3>📦|\Z)", page, re.DOTALL):
            for file, body in re.findall(r"<summary><code>(.*?)</code></summary>\s*<pre>(.*?)</pre>", block, re.DOTALL):
                body = "\n".join(line.rstrip() for line in html.unescape(body).strip().splitlines())
                if "MIT" in file and body not in texts:
                    texts.append(body)
        if not texts:
            sys.exit(f"error: Rust has no notice for {name}.")
        parts.append(f"{name}, in the standard library of Rust\nhttps://crates.io/crates/{name}\n\n" + "\n\n".join(texts))
    return LINE.join(parts) + "\n"


def gradle(file, packages):
    """One part for each project, because their files hold only the licence itself."""
    found = {}
    for library in file.read_text(encoding="utf-8").split():
        start = next((start for start in GRADLE if library.startswith(start)), None)
        if start is None:
            sys.exit(f"error: {library} is new. Look at its licence and add it to scripts/licenses.py.")
        found.setdefault(start, []).append(library)
    apache = text(next(one for one in packages if one["name"] == "serde"), "Apache-2.0")
    parts = []
    for start, libraries in found.items():
        title, copyright, address = GRADLE[start]
        licence = f"MIT License\n\n{copyright}\n\n{MIT}" if start in GRADLE_MIT else f"{copyright}\n\nApache License 2.0, see below."
        parts.append("\n".join([title, address, *libraries]) + f"\n\n{licence}")
        if any(library.startswith("androidx.camera:") for library in libraries):
            notice = LIBYUV.read_text(encoding="utf-8").strip()
            parts.append(f"libyuv, in CameraX\nhttps://chromium.googlesource.com/libyuv/libyuv\n\n{notice}")
        if start == "net.java.dev.jna":
            parts.append(f"{LIBFFI}\n\n{MIT}")
    parts.append(f"{ICONS}\n\nCopyright Google LLC\n\nApache License 2.0, see below.")
    return [*parts, apache]


def document(names, targets, libraries, packages):
    wanted = used(names, targets)
    parts = [
        "Freight Commander is free software under the Mozilla Public License 2.0. Its source code is at\n"
        "https://github.com/vlatkod/freight-commander\n\n"
        "It contains the following software of others."
    ]
    for package in sorted(packages, key=lambda one: (one["name"], one["version"])):
        if (package["name"], package["version"]) not in wanted or package["source"] is None:
            continue
        lines = [f"{package['name']} {package['version']}", package["repository"] or package["homepage"] or ""]
        parts.append("\n".join(filter(None, lines)) + "\n\n" + "\n\n".join(texts(package)))
    if libraries:
        parts += gradle(libraries, packages)
    rust = RUST.read_text(encoding="utf-8").strip()
    if not rust.startswith(f"The standard library of Rust {rust_version()}\n"):
        sys.exit("error: scripts/rust-licenses.txt is about another version of Rust. Run: python3 -I scripts/licenses.py --rust")
    parts.append(rust)
    parts.append((ROOT / "LICENSE").read_text(encoding="utf-8").strip())
    return LINE.join(parts) + "\n"


def main(arguments):
    if arguments not in ([], ["--check"], ["--rust"]):
        sys.exit(__doc__)
    if arguments == ["--rust"]:
        RUST.write_text(rust_document(), encoding="utf-8")
        arguments = []
    packages = json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]
    for output, *product in PRODUCTS:
        new = document(*product, packages)
        if not arguments:
            output.write_text(new, encoding="utf-8")
        elif not output.exists() or output.read_text(encoding="utf-8") != new:
            sys.exit("error: the licences are out of date. Run: python3 -I scripts/licenses.py")


if __name__ == "__main__":
    main(sys.argv[1:])
