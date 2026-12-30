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

facts=$("$tools/aapt2" dump badging "$apk")
package=$(grep '^package: ' <<<"$facts")
[[ $package == "package: name='$id' versionCode='$number' versionName='$version' "* ]] ||
  fail "the app is not $id, version $version, build $number: $package"
if grep -E "^application-debuggable|^testOnly" <<<"$facts"; then
  fail "the app is one for tests."
fi

# The build has compared everything that the manifest says. This finds another manifest.
wanted=$(awk '$1 ~ /permission/ { print $1, $2 }' android/app/permissions.txt |
  sed "s/\${applicationId}/$id/" | sort -u)
# Such as "uses-permission: name='a.b' maxSdkVersion='32'", but "permission: a.b".
found=$("$tools/aapt2" dump permissions "$apk" | grep -v '^package: ' |
  sed -e "s/name='//" -e "s/'.*//" -e 's/: / /' | sort -u)
[[ -n $found && $found == "$wanted" ]] ||
  fail "the permissions differ from android/app/permissions.txt: $(diff <(echo "$wanted") <(echo "$found") || true)"

manifest=$("$tools/aapt2" dump xmltree --file AndroidManifest.xml "$apk")
if grep -E "E: instrumentation|androidx\.activity\.ComponentActivity" <<<"$manifest"; then
  fail "the manifest has parts that only tests need."
fi

# Phones whose memory pages have 16 KB can't load a library that lies elsewhere in the file.
"$tools/zipalign" -c -P 16 4 "$apk" || fail "the libraries aren't aligned."

# Everything that can run, and nothing else, also in the bundle.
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
