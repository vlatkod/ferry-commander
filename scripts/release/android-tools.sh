#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Prints the folder with the newest build tools of the Android SDK. They come with the SDK, so
# none of them is downloaded for a release.

set -euo pipefail

cd "$(dirname "$0")/../.."
sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' android/local.properties)}
# Without versions such as 37.0.0-rc1.
tools=$(find "$sdk/build-tools" -mindepth 1 -maxdepth 1 | grep -E '/[0-9.]+$' | sort -V | tail -1)
[[ -x $tools/aapt2 && -x $tools/apksigner && -x $tools/zipalign ]] || {
  echo "error: there are no build tools in $sdk." >&2
  exit 1
}
echo "$tools"
