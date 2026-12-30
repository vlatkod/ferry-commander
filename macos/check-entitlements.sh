#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Compares what an app may do with the list in this script.
#
#   macos/check-entitlements.sh <app> <entitlements file>   the App Store version
#   macos/check-entitlements.sh <app>                       the Homebrew version, which needs none

set -euo pipefail

fail() {
  echo "error: $*" >&2
  exit 1
}

# What the App Sandbox lets the app do. Anything more needs a reason, and a line here.
in_app_store="com.apple.security.app-sandbox
com.apple.security.device.usb
com.apple.security.files.user-selected.read-write
com.apple.security.network.client
com.apple.security.network.server"

# The names of the entitlements that are switched on, one per line. Everything else makes this
# fail, so that a value of another kind isn't overlooked.
rights() {
  python3 -I -c '
import plistlib, sys
data = sys.stdin.buffer.read()
for name, value in sorted((plistlib.loads(data) if data else {}).items()):
    # Apple adds these to every app with a profile, and Xcode the last one to test builds.
    if name in ("com.apple.application-identifier", "com.apple.developer.team-identifier",
                "com.apple.security.get-task-allow"):
        continue
    if value is not True:
        sys.exit(f"{name} is {value!r}")
    print(name)'
}

app=$1
expected=
if [[ $# -gt 1 ]]; then
  expected=$in_app_store
  project=$(rights <"$2") || fail "$2 can't be read."
  [[ $project == "$expected" ]] || fail "$2 isn't the list in this script."
fi
# Test builds aren't signed, or only by the linker, and then they have none.
signature=$(codesign --display --verbose "$app" 2>&1) || {
  [[ $signature == *"not signed at all"* ]] && exit
  fail "$app has a signature that can't be read: $signature"
}
[[ $signature == *linker-signed* ]] && exit
codesign --verify "$app" || fail "the signature of $app is broken."
found=$(codesign --display --entitlements - --xml "$app" 2>/dev/null | rights) ||
  fail "the entitlements of $app can't be read."
[[ $found == "$expected" ]] || fail "$app may do something else than expected: $found"
