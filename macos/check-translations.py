#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails if a text of the Mac app isn't translated into every language, or not correctly.

Usage: python3 -I macos/check-translations.py [CATALOG…]

It finds missing and outdated texts, missing plural forms, and variables that a translation
doesn't have or that have another type, which could crash the app. Only people can tell
whether a translation is good.
"""

import json
import re
import sys
from pathlib import Path

# Spanish, French and Portuguese also have "many", for numbers such as a million. Without it,
# macOS takes "other".
PLURALS = {
    "ar": {"zero", "one", "two", "few", "many", "other"},
    "de": {"one", "other"},
    "es": {"one", "other"},
    "fr": {"one", "other"},
    "ja": {"other"},
    "pt-BR": {"one", "other"},
    "zh-Hans": {"other"},
}
# An Arabic text that starts like this.
WRONG_WAY = re.compile(r"[A-Za-z0-9%].*[\u0600-\u06ff]", re.DOTALL)
VARIABLE = re.compile(r"%(?:(\d+)\$)?(@|lld|llu|%)")


def variables(text):
    """The type of each variable, by its position. None if something else follows a "%"."""
    if "%" in VARIABLE.sub("", text):
        return None
    found, place = {}, 0
    for position, kind in VARIABLE.findall(text):
        if kind != "%":
            place += 1
            found[int(position or place)] = kind
    return found


def texts(localization):
    """All forms of a text, with the name of the plural form, or None if it has none."""
    forms = localization.get("variations", {}).get("plural")
    if forms is None:
        return {None: localization.get("stringUnit", {})}
    return {name: form.get("stringUnit", {}) for name, form in forms.items()}


def problems(catalog):
    for key, entry in catalog["strings"].items():
        if entry.get("extractionState") == "stale":
            yield f"{key!r} is not in the code any more"
        if entry.get("shouldTranslate") is False:
            continue
        there = entry.get("localizations", {})
        for language in sorted(there.keys() - PLURALS.keys() - {catalog["sourceLanguage"]}):
            yield f"{key!r} has the unknown language {language}"
        expected = variables(key)
        has_forms = "variations" in there.get(catalog["sourceLanguage"], {})
        for language, plurals in PLURALS.items():
            if language not in there:
                yield f"{key!r} is not translated: {language}"
                continue
            forms = texts(there[language])
            if (has_forms or None not in forms) and forms.keys() != plurals:
                yield f"{key!r} needs other plural forms in {language}: {', '.join(sorted(plurals))}"
            for form, unit in forms.items():
                where = f"{language}, {form}" if form else language
                if unit.get("state") != "translated" or not unit.get("value", "").strip():
                    yield f"{key!r} is not translated: {where}"
                    continue
                if language == "ar" and WRONG_WAY.match(unit["value"]):
                    yield f"{key!r} needs U+200F at the start, or the line runs left to right: {where}"
                found = variables(unit["value"])
                # "one item" doesn't need the number.
                may_lack = form in ("zero", "one", "two")
                lacks = {} if found is None else dict(expected.items() - found.items())
                if found is None or found.items() - expected.items():
                    yield f"{key!r} has wrong variables: {where}"
                elif lacks and not (may_lack and set(lacks.values()) <= {"lld", "llu"}):
                    yield f"{key!r} lacks a variable: {where}"


def main(paths):
    paths = paths or sorted((Path(__file__).resolve().parent / "Tether").rglob("*.xcstrings"))
    if not paths:
        sys.exit("error: there are no String Catalogs.")
    count = 0
    for path in paths:
        with open(path, encoding="utf-8") as file:
            for problem in problems(json.load(file)):
                print(f"error: {Path(path).name}: {problem}", file=sys.stderr)
                count += 1
    if count:
        sys.exit(1)
    print(f"All texts are there in {len(PLURALS) + 1} languages.")


if __name__ == "__main__":
    main(sys.argv[1:])
