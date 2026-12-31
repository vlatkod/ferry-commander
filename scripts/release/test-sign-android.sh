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
cp scripts/release/*.sh scripts/release/*.py "$work/copy/scripts/release/"
cp android/app/manifest.txt "$work/copy/android/app/"
[[ ! -f android/local.properties ]] || cp android/local.properties "$work/copy/android/"

# The same tools, but each of them stops if it could see the secrets.
mkdir "$work/tools"
for tool in aapt2 apksigner zipalign; do
  cat >"$work/tools/$tool" <<END
#!/bin/bash
if [[ -n \${ANDROID_KEYSTORE+x}\${ANDROID_KEYSTORE_PASSWORD+x} ]]; then
  echo "$tool sees the secrets" >&2
  exit 1
fi
exec "$tools/$tool" "\$@"
END
  chmod +x "$work/tools/$tool"
done
printf '#!/bin/bash\necho "%s"\n' "$work/tools" >"$work/copy/scripts/release/android-tools.sh"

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
refuses "another ID" "this isn't org.example.other" right APPLICATION_ID=org.example.other
certificate ""
refuses "no certificate in the settings" "names no certificate" right
certificate "$right"

mv "$build/$name.apk" "$build/real.apk"
ln -s real.apk "$build/$name.apk"
refuses "a link instead of the app" "has no $name.apk" right

# change <apk or aab> <file in it>: puts another file there, whose text is the next argument.
change() {
  rm -rf "${work:?}/change"
  mkdir -p "$work/change/$(dirname "$2")"
  if [[ -f $3 ]]; then cp "$3" "$work/change/$2"; else printf '%s' "$3" >"$work/change/$2"; fi
  (cd "$work/change" && zip -q -0 "$build/$name.$1" "$2")
}
# Libraries have to begin where a page of the memory does. That isn't what is tested here.
align() {
  "$tools/zipalign" -P 16 4 "$build/$name.apk" "$build/aligned.apk"
  mv "$build/aligned.apk" "$build/$name.apk"
}

fresh
change aab base/dex/classes.dex changed
refuses "a bundle with other code" "other code than the app" right
fresh
change aab base/dex/classes9.dex more
refuses "a bundle with more code" "other code than the app" right
fresh
change aab base/lib/arm64-v8a/libferry_android.so changed
refuses "a bundle with another library" "other libraries than the app" right
fresh
change aab more/dex/classes.dex more
refuses "a bundle with one more module" "unknown part: 'more/dex/classes.dex'" right
fresh
change aab base/assets/more.bin $'dex\n035'
refuses "a bundle with hidden code" "code where none belongs: 'base/assets/more.bin'" right
fresh
change apk assets/more.bin $'\x7fELF'
align
refuses "an app with a hidden library" "code where none belongs: 'assets/more.bin'" right
fresh
change apk lib/arm64-v8a/libmore.so more
align
refuses "an app with one more library" "other libraries than expected" right
fresh
change apk lib/arm64-v8a/libferry_android.so changed
"$tools/zipalign" -f 1 "$build/$name.apk" "$build/moved.apk"
mv "$build/moved.apk" "$build/$name.apk"
refuses "an app whose libraries lie anywhere" "aren't aligned" right

# In both, so that they agree with each other.
fresh
unzip -q -p "$build/$name.apk" classes.dex >"$work/classes.dex"
printf 'Lorg/junit/Test;' >>"$work/classes.dex"
change apk classes.dex "$work/classes.dex"
change aab base/dex/classes.dex "$work/classes.dex"
align
refuses "an app with code for tests" "code for tests" right

fresh
jarsigner -keystore "$work/other.p12" -storepass test-password "$build/$name.aab" other >/dev/null
refuses "a bundle that somebody else has signed too" "exactly one signature" right

# Manifests that say something else: android/app/manifest.txt has every line of the right one.
# What is noticed in them is in test_release.py.
sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' android/local.properties)}
platform=$(find "$sdk/platforms" -name android.jar | sort -V | tail -1)
cat >"$work/AndroidManifest.xml" <<'END'
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="org.example.freightcommander">
    <uses-permission android:name="android.permission.SEND_SMS" />
    <application android:debuggable="true" />
</manifest>
END
for format in "" --proto-format; do
  "$tools/aapt2" link ${format:+"$format"} -I "$platform" --manifest "$work/AndroidManifest.xml" \
    -o "$work/other$format.zip"
  unzip -q -p "$work/other$format.zip" AndroidManifest.xml >"$work/manifest$format"
done
fresh
change apk AndroidManifest.xml "$work/manifest"
align
refuses "an app with another manifest" "SEND_SMS" right
fresh
change aab base/manifest/AndroidManifest.xml "$work/manifest--proto-format"
refuses "a bundle with another manifest" "the bundle has another manifest" right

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
