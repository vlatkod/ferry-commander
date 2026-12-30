#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds and packs every download as a release does, without keys. Nothing is uploaded.
# The results are in build/release/. The cask and formula there show the checksums of
# these files, so they can't be used to install anything.
#
#   scripts/release/dry-run.sh            everything for the Mac
#   scripts/release/dry-run.sh android    the Android app

set -euo pipefail

cd "$(dirname "$0")/../.."
if [[ ${1:-} == android ]]; then
  scripts/release/build-android.sh
  UNSIGNED="$PWD/build/release/android/unsigned" scripts/release/sign-android.sh
  exit
fi
rm -rf build/release
for what in homebrew cli app-store; do
  echo
  echo "== Build: $what"
  scripts/release/build.sh "$what"
done

# As on GitHub, where another machine signs.
echo
echo "== Pass on"
temporary=$(mktemp -d "${TMPDIR:-/tmp}/ferry.XXXXXX")
trap 'rm -rf "$temporary"' EXIT
scripts/release/build.sh pack
python3 -I scripts/release/release.py unpack build/release/unsigned.tar.gz "$temporary/files"
export UNSIGNED="$temporary/files/unsigned"

for what in homebrew cli app-store; do
  echo
  echo "== Package: $what"
  scripts/release/package.sh "$what"
done

echo
echo "== Cask and formula"
python3 -I scripts/release/release.py render build/release/downloads
ruby -c build/release/downloads/freight-commander.rb build/release/downloads/freight-cli.rb
echo
echo "Everything was built, but nothing is signed for other Macs, notarised or uploaded."
