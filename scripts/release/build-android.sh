#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the Android app for all processors, and checks it. It needs no keys: this compiles
# code of many other projects, which must never run next to a key. sign-android.sh signs.
#
#   scripts/release/build-android.sh
#       build/release/android/unsigned/Freight-Commander-1.2.3.apk   for phones
#       build/release/android/unsigned/Freight-Commander-1.2.3.aab   the same for Google Play
#       build/release/android/symbols.tar.gz                         makes crash reports readable
#
# APPLICATION_ID replaces the one in android/gradle.properties.

set -euo pipefail

cd "$(dirname "$0")/../.."
out=build/release/android
versions=$(python3 -I scripts/release/release.py info)
read -r version _ number <<<"$versions"
id=${APPLICATION_ID:-$(sed -n 's/^freight\.applicationId=//p' android/gradle.properties)}

rm -rf "$out"
mkdir -p "$out/unsigned" "$out/symbols"
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
# The first two compare the permissions and the libraries with the lists in the repository.
(cd android && ./gradlew "-Pfreight.applicationId=$id" -Pfreight.abis=arm64-v8a,armeabi-v7a,x86_64 \
  :app:checkManifestRelease :app:checkLibraries :app:assembleRelease :app:bundleRelease)

built=android/app/build/outputs
apk="$out/unsigned/Freight-Commander-$version.apk"
cp "$built/apk/release/app-release-unsigned.apk" "$apk"
cp "$built/bundle/release/app-release.aab" "${apk%.apk}.aab"
scripts/release/check-android.sh "$apk" "$id" "$version" "$number"

cp "$built/mapping/release/mapping.txt" "$built/native-debug-symbols/release/native-debug-symbols.zip" \
  "$out/symbols/"
tar -czf "$out/symbols.tar.gz" -C "$out" symbols
echo "Built the Android app $id, version $version, build $number."
