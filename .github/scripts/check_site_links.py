# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Check the links, images, CSS urls and #anchors in the static site.

Usage: python3 -I check_site_links.py SITE_DIR [--base-url URL]

Every page must work from a subfolder (WEB-5), so a URL that starts with "/"
is an error: it would point at the root of the Mac's own domain, not at the
site. Absolute URLs are checked only when they start with --base-url, which
is how the site's own address is written in the pages. Other absolute URLs
are not fetched, so the check needs no network and cannot be made to fail by
a remote site.

File names are compared exactly, so a wrong letter case fails here as it
would on the web server, even on a Mac whose file system ignores case.

Standard library only, so that it runs on a bare runner with no installs and
no extra dependencies to audit.
"""

import argparse
import os
import posixpath
import re
import sys
from html.parser import HTMLParser
from typing import NamedTuple
from urllib.parse import unquote, urlsplit

# Attributes that load or link to another file. Each is a URL.
URL_ATTRIBUTES = {
    "a": ("href",),
    "area": ("href",),
    "link": ("href",),
    "img": ("src", "srcset"),
    "source": ("src", "srcset"),
    "script": ("src",),
    "iframe": ("src",),
    "video": ("src", "poster"),
    "audio": ("src",),
}

# Meta tags whose content is a URL. Titles and descriptions are text, so they
# are not checked.
URL_META = {"og:image", "og:url", "twitter:image"}

# url(...) in CSS, with or without quotes.
CSS_URL = re.compile(r"""url\(\s*(['"]?)(.*?)\1\s*\)""", re.DOTALL)


class PageParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.ids = set()
        self.links = []   # (line, attribute, value)
        self.styles = []  # (line, CSS text) from style attributes and <style> blocks
        self._in_style = False

    def handle_starttag(self, tag, attrs):
        line, _ = self.getpos()
        values = dict(attrs)
        if values.get("id"):
            self.ids.add(values["id"])
        if values.get("name") and tag == "a":
            self.ids.add(values["name"])
        if values.get("style"):
            self.styles.append((line, values["style"]))
        if tag == "style":
            self._in_style = True
        if tag == "meta":
            key = values.get("property") or values.get("name") or ""
            if key in URL_META and values.get("content"):
                self.links.append((line, key, values["content"]))
            return
        for attribute in URL_ATTRIBUTES.get(tag, ()):
            value = values.get(attribute)
            if not value:
                continue
            if attribute == "srcset":
                # "a.png 1x, b.png 2x": each candidate is a URL followed by a descriptor.
                for candidate in value.split(","):
                    parts = candidate.split()
                    if parts:
                        self.links.append((line, attribute, parts[0]))
            else:
                self.links.append((line, attribute, value))

    def handle_endtag(self, tag):
        if tag == "style":
            self._in_style = False

    def handle_data(self, data):
        if self._in_style:
            line, _ = self.getpos()
            self.styles.append((line, data))


class Site(NamedTuple):
    files: set      # every file, as its exact name relative to the site root
    dirs: set       # every folder, relative to the site root ("." for the root)
    pages: dict     # HTML page name -> PageParser
    base: str       # the site's public address with a trailing slash, or ""


def scan(root, base):
    files, dirs, pages, styles = set(), set(), {}, {}
    for current, _, names in os.walk(root):
        rel_dir = posixpath.normpath(os.path.relpath(current, root).replace(os.sep, "/"))
        dirs.add(rel_dir)
        for name in names:
            rel = posixpath.normpath(posixpath.join(rel_dir, name))
            files.add(rel)
            if not name.endswith((".html", ".css")):
                continue
            with open(os.path.join(current, name), encoding="utf-8") as handle:
                text = handle.read()
            if name.endswith(".html"):
                parser = PageParser()
                parser.feed(text)
                parser.close()
                pages[rel] = parser
            else:
                styles[rel] = text
    return Site(files, dirs, pages, base), styles


def resolve(value, source_page, site):
    """Return a description of the problem with a reference, or None if it is fine."""
    value = value.strip()
    if value.startswith("/"):
        return "absolute path, use a path relative to the page"
    start_dir = posixpath.dirname(source_page)
    if site.base and value.startswith(site.base):
        # The site's own address: map it onto the files it was built from. A bare
        # address, or one with only a #anchor or ?query, means the front page.
        rest = value[len(site.base):]
        if rest == "" or rest[0] in "#?":
            rest = "index.html" + rest
        value = rest
        start_dir = ""
    elif urlsplit(value).scheme or urlsplit(value).netloc:
        # External links (https, mailto, data and so on) are not fetched.
        return None

    target, _, fragment = value.partition("#")
    target = unquote(target.split("?", 1)[0])
    if target:
        target_page = posixpath.normpath(posixpath.join(start_dir, target))
        if target_page == ".." or target_page.startswith("../"):
            return "points outside the site"
        if target_page in site.dirs:
            target_page = posixpath.normpath(posixpath.join(target_page, "index.html"))
        if target_page not in site.files:
            return "no such file (names are case-sensitive, as on the web server)"
    else:
        target_page = source_page

    # #top is valid on every page even without an element of that id.
    if fragment and fragment.lower() != "top" and target_page in site.pages:
        if unquote(fragment) not in site.pages[target_page].ids:
            return f"no element with id \"{fragment}\" in {target_page}"
    return None


def css_references(text):
    """Yield (line offset, url) for each url() in CSS text; the offset counts from 0."""
    for match in CSS_URL.finditer(text):
        value = match.group(2).strip()
        # data: URLs are inline, and url(#id) points at an SVG element in the same file.
        if not value or value.startswith("#") or value.lower().startswith("data:"):
            continue
        yield text.count("\n", 0, match.start()), value


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("site_dir")
    parser.add_argument("--base-url", default="",
                        help="the public address of the site; absolute URLs under it are checked locally")
    args = parser.parse_args()

    base = args.base_url.rstrip("/") + "/" if args.base_url else ""
    site, styles = scan(os.path.realpath(args.site_dir), base)
    if not site.pages:
        print(f"error: no .html files in {args.site_dir}", file=sys.stderr)
        return 1

    problems = []
    for page in sorted(site.pages):
        parser = site.pages[page]
        for line, attribute, value in parser.links:
            problem = resolve(value, page, site)
            if problem:
                problems.append(f"{page}:{line}: {attribute}=\"{value.strip()}\": {problem}")
        for line, text in parser.styles:
            for offset, value in css_references(text):
                problem = resolve(value, page, site)
                if problem:
                    problems.append(f"{page}:{line + offset}: url(\"{value}\"): {problem}")
    for css in sorted(styles):
        for offset, value in css_references(styles[css]):
            # A url() in a stylesheet is relative to the stylesheet, not to the page.
            problem = resolve(value, css, site)
            if problem:
                problems.append(f"{css}:{offset + 1}: url(\"{value}\"): {problem}")

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        print(f"{len(problems)} broken link(s) in {args.site_dir}", file=sys.stderr)
        return 1
    print(f"{len(site.pages)} page(s) and {len(styles)} stylesheet(s) checked, no broken links")
    return 0


if __name__ == "__main__":
    sys.exit(main())
