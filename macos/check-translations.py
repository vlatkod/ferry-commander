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
# Such as %@, %2$lld and %.1f. "%%" is a plain percent sign.
VARIABLE = re.compile(r"%(?:(\d+)\$)?(@|(?:\.\d+)?f|d|lld|llu|%)")
NUMBERS = {"d", "lld", "llu"}
# Texts with a number that read the same for one, or are never about one.
WITHOUT_PLURAL = {
    "%lld items selected",
    "Items you dragged to the Finder will be canceled (%lld). The originals stay on the phone.",
    "The first one is “%@”. Your answer is for all %lld files.",
    "Unfinished transfers will be canceled (%lld). The originals stay where they are.",
    "Unfinished transfers will stop (%lld). Freight Commander saves the list and continues next time you open it.",
    "and %lld more",
}


def runs_wrong_way(text):
    """Whether an Arabic text would run left to right, because its first letter is Latin."""
    if not re.search(r"[\u0600-\u06ff]", text):
        return False
    # A variable can be anything. A name in it is isolated and doesn't count, but a size isn't.
    first = re.search(r"[A-Za-z\u0600-\u06ff\u200e\u200f]|" + VARIABLE.pattern, text)
    return first.group()[0] not in "\u200f" and not re.match(r"[\u0600-\u06ff]", first.group())


def variables(text):
    """The type of each variable, by its position. A "%" before something else is only a sign."""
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
        if sum(kind in NUMBERS for kind in expected.values()) == 1 and not has_forms and key not in WITHOUT_PLURAL:
            yield f"{key!r} needs plural forms, also in English"
        if has_forms and texts(there[catalog["sourceLanguage"]]).keys() != {"one", "other"}:
            yield f"{key!r} needs the English forms one and other"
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
                if language == "ar" and runs_wrong_way(unit["value"]):
                    yield f"{key!r} needs U+200F at the start, or the line runs left to right: {where}"
                found = variables(unit["value"])
                # "one item" doesn't need the number.
                may_lack = form in ("zero", "one", "two")
                lacks = dict(expected.items() - found.items())
                if found.items() - expected.items():
                    yield f"{key!r} has wrong variables: {where}"
                elif lacks and not (may_lack and set(lacks.values()) <= NUMBERS):
                    yield f"{key!r} lacks a variable: {where}"


def main(paths):
    paths = paths or sorted((Path(__file__).resolve().parent / "Ferry").rglob("*.xcstrings"))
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
