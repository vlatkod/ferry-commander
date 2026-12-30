# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Looks into a finished Android app and its bundle for check-android.sh.

    python3 -I scripts/release/android_files.py manifest <ID> <version> <build number>
        reads what "aapt2 dump xmltree" prints, and writes it in the form of
        android/app/manifest.txt
    python3 -I scripts/release/android_files.py files <file.apk or .aab>
        refuses code in places where no code belongs

Both files come from a job that ran code of other projects. So whatever isn't exactly in the
known form is refused, and nothing is written to the disk.
"""

import re
import sys
import zipfile

ANDROID = "http://schemas.android.com/apk/res/android:"
ELEMENT = re.compile(r"( *)E: ([\w-]+) \(line=\d+\)")
# The number behind the name is what Android goes by.
ATTRIBUTE = re.compile(r" *A: ([\w:/.-]+(?:\(0x[0-9a-f]{8}\))?)=(.*)")
TEXT = re.compile(r'"([^"]*)" \(Raw: "([^"]*)"\)')
# A bundle also keeps how a number was written.
PLAIN = re.compile(r'([\w.-]+)(?: \(Raw: "[^"]*"\))?')
# "@0x7f0a001c" in the app and "@string/app_name" in the bundle.
REFERENCE = re.compile(r'@[\w/.:-]+(?: \(Raw: "[^"]*"\))?')
# Such as the spaces between the elements in a bundle.
NOTHING = re.compile(r" *(?:N: android=http://schemas\.android\.com/apk/res/android \(line=\d+\)|T: '(?:\\n|\s)*')")

# How a file begins that can run or hold more files.
CODE = (b"dex\n", b"cdex", b"\x7fELF", b"PK\x03\x04", b"PK\x05\x06", b"oat\n", b"vdex")
PLACES = {
    ".apk": re.compile(r"classes\d*\.dex|lib/[\w-]+/lib[\w.]+\.so"),
    ".aab": re.compile(
        r"base/dex/classes\d*\.dex|base/lib/[\w-]+/lib[\w.]+\.so"
        # For the reports of Google Play. Phones never get it.
        r"|BUNDLE-METADATA/com\.android\.tools\.build\.debugsymbols/[\w-]+/lib[\w.]+\.so\.(?:dbg|sym)"
    ),
}
# A bundle can have more modules, which phones install as well.
BUNDLE = re.compile(r"(?:base|BUNDLE-METADATA|META-INF)/.*|BundleConfig\.pb")


class Refused(Exception):
    """The file isn't what it should be."""


def value(written: str) -> str:
    if text := TEXT.fullmatch(written):
        if text[1] == text[2]:
            return f'"{text[1]}"'
    elif REFERENCE.fullmatch(written):
        return "@"
    elif plain := PLAIN.fullmatch(written):
        return plain[1]
    raise Refused(f"the manifest has an unknown value: {written!r}")


def manifest(dump: str, application: str, version: str, build: str) -> str:
    """The whole manifest in the form of android/app/manifest.txt."""
    elements: list[tuple[str, list[str]]] = []
    # Only these characters end a line, unlike with splitlines().
    for line in dump.rstrip("\n").split("\n"):
        if element := ELEMENT.fullmatch(line):
            elements.append((element[1] + element[2], []))
        elif (attribute := ATTRIBUTE.fullmatch(line)) and elements:
            name, written = attribute.groups()
            name, written = name.removeprefix(ANDROID), value(written)
            if name == "versionCode(0x0101021b)" and written == build:
                written = "${build}"
            elif name == "versionName(0x0101021c)" and written == f'"{version}"':
                written = '"${version}"'
            elif written.startswith(f'"{application}'):
                written = '"${applicationId}' + written[len(application) + 1 :]
            elements[-1][1].append(f"{name}={written}")
        elif not NOTHING.fullmatch(line):
            raise Refused(f"the manifest has an unknown line: {line!r}")
    lines = []
    for element, attributes in elements:
        indent = " " * (len(element) - len(element.lstrip()) + 2)
        # An app and a bundle have them in another order.
        lines += [element, *(indent + attribute for attribute in sorted(attributes))]
    return "\n".join(lines) + "\n"


def check_files(path: str) -> None:
    places = PLACES[path[-4:]]
    with zipfile.ZipFile(path) as archive:
        names = archive.namelist()
        if len(set(names)) != len(names):
            raise Refused("the file has two files with the same name.")
        for name in names:
            if path.endswith(".aab") and not BUNDLE.fullmatch(name):
                raise Refused(f"the bundle has an unknown part: {name!r}")
            with archive.open(name) as file:
                start = file.read(4)
            if start.startswith(CODE) and not places.fullmatch(name):
                raise Refused(f"there is code where none belongs: {name!r}")


def main() -> None:
    try:
        match sys.argv[1:]:
            case ["manifest", application, version, build]:
                sys.stdout.write(manifest(sys.stdin.read(), application, version, build))
            case ["files", path]:
                check_files(path)
            case _:
                raise SystemExit(__doc__)
    except (Refused, zipfile.BadZipFile) as error:
        raise SystemExit(f"error: {error}") from None


if __name__ == "__main__":
    main()
