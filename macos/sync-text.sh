#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Brings the String Catalogs up to date with the text in the code, as Xcode does when
# it builds. Run it after the tests of the Homebrew version, the only one with all text.

set -euo pipefail
cd "$(dirname "$0")/.."

objects=build/Build/Intermediates.noindex/Tether.build/Debug-Homebrew/Tether.build/Objects-normal
for catalog in macos/Tether/Localizable.xcstrings macos/Tether/FixConnection/FixConnection.xcstrings; do
  xcrun xcstringstool sync "$catalog" --stringsdata "$objects/$(uname -m)"/*.stringsdata
done
