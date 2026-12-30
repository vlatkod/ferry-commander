#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the Android app and runs its tests.
#
#   scripts/check-android-app.sh            as in CI: all processors, lint, the released app
#   scripts/check-android-app.sh emulator   the tests in a running emulator or on a phone
#
# Needs a JDK (17 or later) and the Android SDK, with ANDROID_HOME or android/local.properties.

set -euo pipefail
cd "$(dirname "$0")/../android"

if [[ ${1:-} == emulator ]]; then
  results=app/build/outputs/androidTest-results/connected/debug
  rm -rf "$results"
  if ./gradlew :app:connectedDebugAndroidTest; then
    # Gradle is also content if the app can't be installed and nothing ran.
    grep -qs '<testcase ' "$results"/*.xml && exit
    echo "No test ran." >&2
    exit 1
  fi
  # Gradle says only that something failed.
  python3 -I - "$results" <<'END'
import sys
from pathlib import Path
from xml.etree import ElementTree

for file in sorted(Path(sys.argv[1]).glob("*.xml")):
    for test in ElementTree.parse(file).iter("testcase"):
        for failure in test.findall("failure"):
            print(f"\n{test.get('classname')}.{test.get('name')}")
            print("\n".join((failure.text or "").splitlines()[:15]))
END
  exit 1
fi

python3 -I check-translations.py

rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./gradlew :app:check :app:assembleRelease :app:assembleDebugAndroidTest

sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' local.properties)}
tools=$(find "$sdk/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -1)
ndk="$sdk/ndk/$(sed -n 's/.*ndkVersion = "\(.*\)"/\1/p' app/build.gradle.kts)"
readelf=$(find "$ndk/toolchains/llvm/prebuilt" -name llvm-readelf)
[[ -x $readelf ]]
app=app/build/outputs/apk/release/app-release-unsigned.apk

# Phones whose memory pages have 16 KB can't load a library that is made for 4 KB.
"$tools/zipalign" -c -P 16 4 "$app"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unzip -q "$app" 'lib/*' -d "$work"
for abi in arm64-v8a armeabi-v7a x86_64; do
  test -f "$work/lib/$abi/libferry_android.so"
  test -f "$work/lib/$abi/libjnidispatch.so"
done
# All of them, because a new version of a library can bring its own.
for file in "$work"/lib/{arm64-v8a,x86_64}/*.so; do
  # In a variable, so that a failure ends the script.
  headers=$("$readelf" -lW "$file")
  if ! awk '$1 == "LOAD" { n++; if (number($NF) < 16384) bad = 1 } END { exit bad || !n }
    function number(text,   i, value) {
      for (i = 3; i <= length(text); i++) value = value * 16 + index("0123456789abcdef", tolower(substr(text, i, 1))) - 1
      return value
    }' <<<"$headers"; then
    echo "${file#"$work/lib/"} isn't made for pages of 16 KB." >&2
    exit 1
  fi
done
# Only the interface may be visible from outside.
symbols=$("$readelf" --dyn-syms -W "$work/lib/arm64-v8a/libferry_android.so")
visible=$(awk '$7 != "UND" && ($5 == "GLOBAL" || $5 == "WEAK") { print $8 }' <<<"$symbols")
grep -q '^uniffi_' <<<"$visible"
if grep -vE '^(ffi_|uniffi_|UNIFFI_)' <<<"$visible"; then
  echo "The library shows more than its interface." >&2
  exit 1
fi
echo "The Android app is fine: $(wc -c <"$app" | tr -d ' ') bytes."
