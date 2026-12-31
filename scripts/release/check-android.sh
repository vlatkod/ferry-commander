#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks a finished Android app and the bundle next to it, without starting anything of them:
#
#   scripts/release/check-android.sh <file.apk> <application ID> <version> <build number>
#
# build-android.sh uses it, and sign-android.sh again, because there the files come from a job
# that ran code of other projects.

set -euo pipefail

cd "$(dirname "$0")/../.."
apk=$1 bundle=${1%.apk}.aab id=$2 version=$3 number=$4

fail() {
  echo "error: $1" >&2
  exit 1
}

tools=$(scripts/release/android-tools.sh)
work=$(mktemp -d "${TMPDIR:-/tmp}/freight.XXXXXX")
trap 'rm -rf "$work"' EXIT

# The whole manifest: what the app may do, what other apps reach, its version, and whether it is
# one for tests. The build looks at it too, but there other code could have changed the result.
manifest() {
  "$tools/aapt2" dump xmltree --file AndroidManifest.xml "$1" |
    python3 -I scripts/release/android_files.py manifest "$id" "$version" "$number"
}
manifest "$apk" >"$work/manifest" || fail "the manifest of the app can't be read."
if [[ -n ${WRITE_MANIFEST:-} ]]; then
  { sed -n '/^#/p' android/app/manifest.txt && cat "$work/manifest"; } >"$work/new"
  cp "$work/new" android/app/manifest.txt
fi
if ! diff <(grep -v '^#' android/app/manifest.txt) "$work/manifest" >&2; then
  fail "this isn't $id, version $version, build $number, or the manifest isn't the one in android/app/manifest.txt."
fi
# In a bundle, it lies elsewhere.
mkdir "$work/parts"
unzip -q -j "$bundle" base/manifest/AndroidManifest.xml base/resources.pb -d "$work/parts"
(cd "$work/parts" && zip -q "$work/parts.zip" AndroidManifest.xml resources.pb)
manifest "$work/parts.zip" >"$work/bundled" || fail "the manifest of the bundle can't be read."
diff "$work/manifest" "$work/bundled" >&2 || fail "the bundle has another manifest than the app."

# Phones whose memory pages have 16 KB can't load a library that lies elsewhere in the file.
"$tools/zipalign" -c -P 16 4 "$apk" || fail "the libraries aren't aligned."

# The code, which has to be the same in both, and none in other places.
python3 -I scripts/release/android_files.py files "$apk"
python3 -I scripts/release/android_files.py files "$bundle"
unzip -q "$apk" 'lib/*' '*.dex' -d "$work/apk"
unzip -q "$bundle" 'base/lib/*' 'base/dex/*' -d "$work/bundle"
for abi in arm64-v8a armeabi-v7a x86_64; do
  cat <<END
lib/$abi/libandroidx.graphics.path.so
lib/$abi/libferry_android.so
lib/$abi/libimage_processing_util_jni.so
lib/$abi/libjnidispatch.so
lib/$abi/libsurface_util_jni.so
END
done | sort >"$work/wanted"
(cd "$work/apk" && find lib -type f | sort) >"$work/found"
diff "$work/wanted" "$work/found" >&2 || fail "the app has other libraries than expected."
diff -r "$work/apk/lib" "$work/bundle/base/lib" >&2 || fail "the bundle has other libraries than the app."
mkdir "$work/dex"
mv "$work/apk"/*.dex "$work/dex/"
diff -r "$work/dex" "$work/bundle/base/dex" >&2 || fail "the bundle has other code than the app."
if LC_ALL=C grep -rlE 'Landroidx/compose/ui/test/|Landroidx/test/|Lorg/junit/|VirtualPhone|virtual_device' \
  "$work/dex" "$work/apk/lib"; then
  fail "code for tests is in the app."
fi
