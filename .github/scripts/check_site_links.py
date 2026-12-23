# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Check the links, images and #anchors in the static site.

Usage: python3 -I check_site_links.py SITE_DIR [--base-url URL]

Every page must work from a subfolder (WEB-5), so a URL that starts with "/"
is an error: it would point at the root of the Mac's own domain, not at the
site. Absolute URLs are checked only when they start with --base-url, which
is how the site's own address is written in the pages. Other absolute URLs
are not fetched, so the check needs no network and cannot be made to fail by
a remote site.

Standard library only, so that it runs on a bare runner with no installs and
no extra dependencies to audit.
"""

import argparse
import os
import sys
from html.parser import HTMLParser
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


class PageParser(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.ids = set()
        self.links = []  # (line, attribute, value)

    def handle_starttag(self, tag, attrs):
        line, _ = self.getpos()
        values = dict(attrs)
        if values.get("id"):
            self.ids.add(values["id"])
        if values.get("name") and tag == "a":
            self.ids.add(values["name"])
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


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("site_dir")
    parser.add_argument("--base-url", default="",
                        help="the public address of the site; absolute URLs under it are checked locally")
    args = parser.parse_args()

    site = os.path.realpath(args.site_dir)
    base = args.base_url.rstrip("/") + "/" if args.base_url else ""

    pages = {}  # path relative to site -> (ids, links)
    for root, _, files in os.walk(site):
        for name in files:
            if not name.endswith(".html"):
                continue
            path = os.path.join(root, name)
            with open(path, encoding="utf-8") as handle:
                page = PageParser()
                page.feed(handle.read())
                page.close()
            pages[os.path.relpath(path, site)] = (page.ids, page.links)

    if not pages:
        print(f"error: no .html files in {args.site_dir}", file=sys.stderr)
        return 1

    problems = []
    for page, (_, links) in sorted(pages.items()):
        page_dir = os.path.dirname(page)
        for line, attribute, value in links:
            value = value.strip()
            where = f"{page}:{line}: {attribute}=\"{value}\""
            if value.startswith("/"):
                problems.append(f"{where}: absolute path, use a path relative to the page")
                continue
            if base and value.startswith(base):
                # The site's own address: map it onto the files it was built from.
                value = value[len(base):] or "index.html"
                start_dir = ""
            else:
                parts = urlsplit(value)
                if parts.scheme or parts.netloc:
                    # External links (https, mailto, tel and so on) are not fetched.
                    continue
                start_dir = page_dir

            target, _, fragment = value.partition("#")
            target = unquote(target.split("?", 1)[0])
            if target == "":
                target_page = page
            else:
                target_page = os.path.normpath(os.path.join(start_dir, target))
                if target_page == ".." or target_page.startswith("../"):
                    problems.append(f"{where}: points outside the site")
                    continue
                if os.path.isdir(os.path.join(site, target_page)):
                    target_page = os.path.join(target_page, "index.html")
                if not os.path.isfile(os.path.join(site, target_page)):
                    problems.append(f"{where}: file not found")
                    continue

            # Anchors can be checked only in HTML pages. Other files are opaque here.
            if fragment and target_page in pages:
                if unquote(fragment) not in pages[target_page][0]:
                    problems.append(f"{where}: no element with id \"{fragment}\" in {target_page}")

    for problem in problems:
        print(f"error: {problem}", file=sys.stderr)
    if problems:
        print(f"{len(problems)} broken link(s) in {args.site_dir}", file=sys.stderr)
        return 1
    print(f"{len(pages)} page(s) checked, no broken links")
    return 0


if __name__ == "__main__":
    sys.exit(main())
