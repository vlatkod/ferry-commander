#!/usr/bin/env python3
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Fails if a text of the Android app isn't translated into every language, or not correctly.

Usage: python3 -I android/check-translations.py [RES FOLDER]

It finds missing and left-over texts, missing plural forms, variables that a translation doesn't
have, and Arabic that would read in the wrong order. Only people can tell whether a translation is
good. Languages that no native speaker has read yet are named at the end.
"""

import re
import sys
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
    if not re.search(ARABIC, text) and not VARIABLE.search(text):
        return
    outside = ISOLATED.sub("", text)
    if re.search(r"%\d\$s", outside):
        yield "a name or size isn't between U+2068 and U+2069"
    # Android takes the direction from the first letter, for example in a notification.
    first = re.search(f"\u200f|{ARABIC}|[A-Za-z]|%", outside)
    if not first or not re.match(f"\u200f|{ARABIC}", first.group()):
        yield "it would run left to right: begin it with U+200F"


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
        variables = set(VARIABLE.findall(english[name]["other" if is_plural else None]))
        for form, text in forms.items():
            missing = variables ^ set(VARIABLE.findall(text))
            if form in EXACT.get(language, ()):
                missing.discard("%1$d")
            if missing:
                yield name, f"has other variables: {sorted(missing)}"
            if not text.strip() or text != text.strip():
                yield name, "is empty, or has a space at an end"
            if re.search(r"(?<!\\)['\"]", text):
                yield name, "has a quote that Android would leave out"
            if language == "ar":
                for problem in problems_of_arabic(text):
                    yield name, problem


def main():
    default = Path(__file__).parent / "app/src/main/res"
    folder = Path(sys.argv[1]) if len(sys.argv) > 1 else default
    english, kept = read(folder / "values/strings.xml")
    failed = False
    unread = []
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
