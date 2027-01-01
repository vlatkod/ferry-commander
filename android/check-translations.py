#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails if a text of the Android app isn't translated into every language, or not correctly.

Usage: python3 -I android/check-translations.py [RES FOLDER]

It finds missing, left-over and untranslated texts, missing plural forms, variables that a
translation doesn't have, a sign that would crash the app, and Arabic that would read in the wrong
order. It also compares the languages with those that the build puts into the app. Only people can tell whether a translation is
good. Languages that no native speaker has read yet are named at the end.
"""

import re
import sys
from collections import Counter
from pathlib import Path
from xml.etree import ElementTree

# Spanish has "many" for numbers such as a million.
PLURALS = {
    "ar": {"zero", "one", "two", "few", "many", "other"},
    "de": {"one", "other"},
    "es": {"one", "many", "other"},
    "ja": {"other"},
}
# These are about exactly one number, so the word can say it.
EXACT = {"ar": {"zero", "one", "two"}}
VARIABLE = re.compile(r"%(?:\d+\$)?[a-zA-Z]")
# These have their variables in another order than in English, on purpose.
OTHER_ORDER = {("ja", name) for name in ("copy_bytes", "copy_count", "copy_speed", "storage_free")}
# These are the same as in English, on purpose.
SAME = {(language, name) for language in ("ar", "de", "es", "ja") for name in ("mac_action", "mac_unnamed")} | {
    ("de", name) for name in ("details", "macs", "name", "shortcut_downloads", "shortcut_screenshots", "sort_name", "version", "video")
}
ISOLATED = re.compile("[\u2066\u2068][^\u2069]*\u2069")
ARABIC = "[\u0600-\u06ff]"
UNREAD = "Not read by a native speaker yet"


def read(file):
    """The text of each key and plural form, and the keys that aren't translated."""
    texts, kept = {}, set()
    for element in ElementTree.parse(file).getroot():
        name = element.get("name")
        if element.get("translatable") == "false":
            kept.add(name)
        elif element.tag == "plurals":
            texts[name] = {item.get("quantity"): item.text or "" for item in element}
        else:
            texts[name] = {None: element.text or ""}
    return texts, kept


def problems_of_arabic(text):
    outside = ISOLATED.sub("", text)
    if re.search(r"%\d\$s", outside):
        yield "has a name or size that isn't between U+2068 and U+2069"
    if re.search(r"\d[.:]\d", outside):
        yield "has an address that isn't between U+2066 and U+2069"
    if re.search("[\u2066-\u2069]", outside):
        yield "has a U+2066 to U+2069 without its other half"
    if not re.search(ARABIC, text):
        return
    # Android takes the direction from the first letter, for example in a notification.
    first = re.search(f"\u200f|{ARABIC}|[A-Za-z]|%", outside)
    if not first or not re.match(f"\u200f|{ARABIC}", first.group()):
        yield "would run left to right: begin it with U+200F"


def problems(language, english, translated, kept):
    for name in sorted(english.keys() - translated.keys()):
        yield name, "is missing"
    for name in sorted(translated.keys() - english.keys()):
        yield name, "must not be translated" if name in kept else "isn't in English any more"
    for name in sorted(english.keys() & translated.keys()):
        forms = translated[name]
        is_plural = None not in english[name]
        wanted = PLURALS[language] if is_plural else {None}
        if forms.keys() != wanted:
            yield name, f"has other plural forms: {sorted(map(str, forms.keys() ^ wanted))}"
        original = english[name]["other" if is_plural else None]
        variables = VARIABLE.findall(original)
        if is_plural and english[name].keys() != {"one", "other"}:
            yield name, "has other plural forms in English than one and other"
        for form, text in forms.items():
            here = VARIABLE.findall(text)
            wanted, found = Counter(variables), Counter(here)
            if form in EXACT.get(language, ()) and "%1$d" not in here:
                del wanted["%1$d"]
            if wanted != found:
                yield name, f"has other variables: {sorted(((wanted - found) + (found - wanted)))}"
            elif len(here) > 1 and here != variables and (language, name) not in OTHER_ORDER:
                yield name, "has its variables in another order. If that is right, add it to OTHER_ORDER"
            # Android would take it for the beginning of a variable, and stop the app.
            if "%" in VARIABLE.sub("", text.replace("%%", "")) and variables:
                yield name, "has a single %, which has to be %%"
            if text == original and (language, name) not in SAME:
                yield name, "is still in English. If that is right, add it to SAME"
            if not text.strip() or text != text.strip():
                yield name, "is empty, or has a space at an end"
            if re.search(r"(?<!\\)['\"]", text):
                yield name, "has a quote that Android would leave out"
            if language == "ar":
                for problem in problems_of_arabic(text):
                    yield name, problem
                if not re.search(ARABIC, text) and (language, name) not in SAME:
                    yield name, "isn't in Arabic"


def main():
    default = Path(__file__).parent / "app/src/main/res"
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else default
    english, kept = read(folder / "values/strings.xml")
    failed = False
    unread = []
    build = Path(__file__).parent / "app/build.gradle.kts"
    filters = re.search(r"localeFilters \+= listOf\((.*)\)", build.read_text(encoding="utf-8"))
    if not filters or set(re.findall(r'"(\w+)"', filters[1])) != {"en", *PLURALS}:
        print("The languages in build.gradle.kts are not those of this check.")
        failed = True
    found = {file.parent.name.removeprefix("values-") for file in folder.glob("values-*/strings.xml")}
    for language in sorted(found ^ PLURALS.keys()):
        print(f"{language}: is not in both the app and this check")
        failed = True
    for language in sorted(found & PLURALS.keys()):
        file = folder / f"values-{language}/strings.xml"
        if UNREAD in file.read_text(encoding="utf-8"):
            unread.append(language)
        for name, problem in problems(language, english, read(file)[0], kept):
            print(f"{language}: {name} {problem}")
            failed = True
    if failed:
        sys.exit(1)
    print(f"{len(english)} texts in {len(found) + 1} languages.")
    if unread:
        print(f"Not read by a native speaker yet: {', '.join(unread)}")


if __name__ == "__main__":
    main()
