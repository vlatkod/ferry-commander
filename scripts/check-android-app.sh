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
  exec ./gradlew :app:connectedDebugAndroidTest
fi

rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./gradlew :app:check :app:assembleRelease :app:assembleDebugAndroidTest

sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' local.properties)}
tools=$(find "$sdk/build-tools" -mindepth 1 -maxdepth 1 | sort -V | tail -1)
ndk="$sdk/ndk/$(sed -n 's/.*ndkVersion = "\(.*\)"/\1/p' app/build.gradle.kts)"
readelf=$(find "$ndk/toolchains/llvm/prebuilt" -name llvm-readelf)
app=app/build/outputs/apk/release/app-release-unsigned.apk

# Phones whose memory pages have 16 KB can't load a library that is made for 4 KB.
"$tools/zipalign" -c -P 16 4 "$app"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
unzip -q "$app" 'lib/*' -d "$work"
for abi in arm64-v8a armeabi-v7a x86_64; do
  for library in libferry_android.so libjnidispatch.so; do
    file="$work/lib/$abi/$library"
    test -f "$file"
    [[ $abi == armeabi-v7a ]] && continue
    if "$readelf" -lW "$file" | awk '$1 == "LOAD" { n++; if (strtonum16($NF) < 16384) bad = 1 } END { exit !(bad || !n) }
      function strtonum16(text,   i, value) {
        for (i = 3; i <= length(text); i++) value = value * 16 + index("0123456789abcdef", tolower(substr(text, i, 1))) - 1
        return value
      }'; then
      echo "$abi/$library isn't made for pages of 16 KB." >&2
      exit 1
    fi
  done
done
# Only the interface may be visible from outside.
if "$readelf" --dyn-syms -W "$work/lib/arm64-v8a/libferry_android.so" |
  awk '$7 != "UND" && $5 == "GLOBAL" { print $8 }' | grep -vE '^(ffi_|uniffi_|UNIFFI_)' | grep .; then
  echo "The library shows more than its interface." >&2
  exit 1
fi
echo "The Android app is fine: $(wc -c <"$app" | tr -d ' ') bytes."
