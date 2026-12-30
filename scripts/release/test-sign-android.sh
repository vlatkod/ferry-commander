#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Tests what sign-android.sh accepts and refuses, and that it leaves no key behind. It uses what
# build-android.sh has built, and keys that are made here and thrown away:
#
#   scripts/release/test-sign-android.sh
#
# It works on a copy of the repository, so that the real settings stay as they are.

set -euo pipefail

cd "$(dirname "$0")/../.."
work=$(mktemp -d "${TMPDIR:-/tmp}/freight-test.XXXXXX")
trap 'rm -rf "${work:?}"' EXIT
built="$PWD/build/release/android/unsigned"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
name="Freight-Commander-$version"
tools=$(scripts/release/android-tools.sh)

git clone --quiet --no-hardlinks . "$work/copy"
cp scripts/release/*.sh scripts/release/release.py "$work/copy/scripts/release/"
cp android/app/permissions.txt "$work/copy/android/app/"
[[ ! -f android/local.properties ]] || cp android/local.properties "$work/copy/android/"

make_key() {
  keytool -genkeypair -keystore "$work/$1.p12" -storetype pkcs12 -storepass test-password \
    -alias "$2" -dname "CN=Test" -keyalg RSA -keysize 2048 -validity 1 2>/dev/null
}
make_key right right
make_key other other
make_key two one
make_key two two
# As docs/releasing.md says.
right=$(keytool -exportcert -keystore "$work/right.p12" -storepass test-password -alias right 2>/dev/null |
  openssl dgst -sha256 -r | cut -d' ' -f1)
certificate() {
  sed "s/^freight\.certificate=.*/freight.certificate=$1/" android/gradle.properties \
    >"$work/copy/android/gradle.properties"
}

# A new folder with the build for each change to it.
count=0
fresh() {
  count=$((count + 1))
  build="$work/build$count"
  mkdir "$build"
  cp "$built/$name.apk" "$built/$name.aab" "$build/"
}

# run <key> [more variables]: signs like the job of a release.
run() {
  local key=$1
  shift
  count=$((count + 1))
  temporary="$work/tmp$count"
  mkdir "$temporary"
  env TMPDIR="$temporary" GITHUB_ACTIONS=true SIGN=release UNSIGNED="$build" \
    ANDROID_KEYSTORE="$(base64 <"$work/$key.p12")" ANDROID_KEYSTORE_PASSWORD=test-password "$@" \
    "$work/copy/scripts/release/sign-android.sh" >"$work/output" 2>&1
}

leaves_nothing() {
  if [[ -n $(ls -A "$temporary") ]]; then
    echo "Something was left behind: $(ls "$temporary")" >&2
    exit 1
  fi
  if grep -q test-password "$work/output"; then
    echo "The password is in the output." >&2
    exit 1
  fi
}

# refuses <what> <text of the message> <key> [more variables]
refuses() {
  local what=$1 message=$2
  shift 2
  if run "$@"; then
    echo "Not refused: $what" >&2
    exit 1
  fi
  if ! grep -qE "$message" "$work/output"; then
    echo "Refused for another reason: $what" >&2
    cat "$work/output" >&2
    exit 1
  fi
  leaves_nothing
  if [[ -e $work/copy/build ]]; then
    echo "Something was signed: $what" >&2
    exit 1
  fi
  echo "Refused: $what"
}

fresh
certificate "$right"
refuses "another key" "this is another key" other
refuses "two keys" "exactly one key" two
refuses "a wrong password" "password" right ANDROID_KEYSTORE_PASSWORD=wrong
refuses "no secret" "secrets for the Android app are missing" right ANDROID_KEYSTORE=
refuses "a release outside GitHub" "only on GitHub" right GITHUB_ACTIONS=
refuses "another ID" "the app is not" right APPLICATION_ID=org.example.other
certificate ""
refuses "no certificate in the settings" "names no certificate" right
certificate "$right"

mv "$build/$name.apk" "$build/real.apk"
ln -s real.apk "$build/$name.apk"
refuses "a link instead of the app" "has no $name.apk" right

fresh
mkdir -p "$work/change/base/dex" "$work/change/lib/arm64-v8a"
echo changed >"$work/change/base/dex/classes.dex"
echo more >"$work/change/lib/arm64-v8a/libmore.so"
(cd "$work/change" && zip -q "$build/$name.aab" base/dex/classes.dex)
refuses "a bundle with other code" "other code than the app" right

fresh
(cd "$work/change" && zip -q "$build/$name.apk" lib/arm64-v8a/libmore.so)
refuses "an app with one more library" "other libraries|aren't aligned" right

fresh
certificate "$right"
run right || {
  cat "$work/output" >&2
  exit 1
}
leaves_nothing
certificates=$("$tools/apksigner" verify --print-certs "$work/copy/build/release/downloads/$name.apk")
grep -q "$right" <<<"$certificates"
echo "Signed with the right key."
