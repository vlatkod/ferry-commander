#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds and packs every download as a release does, without keys. Nothing is uploaded.
# The results are in build/release/. The cask and formula there show the checksums of
# these files, so they can't be used to install anything.

set -euo pipefail

cd "$(dirname "$0")/../.."
rm -rf build/release
for what in homebrew cli app-store; do
  echo
  echo "== $what"
  scripts/release/build.sh "$what"
  scripts/release/package.sh "$what"
done

echo
echo "== Cask and formula"
python3 -I scripts/release/release.py render build/release/downloads
ruby -c build/release/downloads/tether.rb build/release/downloads/tether-cli.rb
echo
echo "Everything was built, but nothing is signed for other Macs, notarised or uploaded."
