#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Signs what build-android.sh has built:
#
#   scripts/release/sign-android.sh
#       build/release/downloads/Freight-Commander-1.2.3.apk     for the GitHub Release
#       build/release/google-play/Freight-Commander-1.2.3.aab   to upload by hand
#
# UNSIGNED is the absolute path of the folder with the build. What is in it comes from code of
# other projects, so nothing in there is ever started.
#
# Without anything else this is a dry run, with a key that is thrown away. An app signed like
# this can be tried, but never updated.
#
# With SIGN=release it needs the secrets in docs/releasing.md, and runs only on GitHub.
# With KEYSTORE=/path/of/the/file it signs with a key on this computer, and asks for the password.

set -euo pipefail

# First of all, so that no other program gets them. Some of them read files from other code.
secret_keys=${ANDROID_KEYSTORE:-} secret_password=${ANDROID_KEYSTORE_PASSWORD:-}
unset ANDROID_KEYSTORE ANDROID_KEYSTORE_PASSWORD

cd "$(dirname "$0")/../.."
unsigned=${UNSIGNED:-}

fail() {
  echo "error: $1" >&2
  exit 1
}

property() {
  sed -n "s/^freight\.$1=//p" android/gradle.properties
}

sign=${SIGN:-dry-run}
[[ $sign == dry-run || $sign == release ]] || fail "SIGN can only be release."
[[ $sign == dry-run || ${GITHUB_ACTIONS:-} == true ]] || fail "SIGN=release works only on GitHub."
[[ $sign == dry-run || -z ${KEYSTORE:-} ]] || fail "KEYSTORE is only for a key on this computer."
[[ -z ${KEYSTORE:-} ]] || sign=own
[[ -z ${KEYSTORE:-} || $KEYSTORE == /* ]] || fail "KEYSTORE has to be an absolute path."
[[ $unsigned == /* && -d $unsigned ]] || fail "UNSIGNED has to be the folder with the build."
versions=$(python3 -I scripts/release/release.py info)
read -r version _ number <<<"$versions"
id=${APPLICATION_ID:-$(property applicationId)}
certificate=$(property certificate)
[[ $sign != release || -n $certificate ]] || fail "android/gradle.properties names no certificate."
tools=$(scripts/release/android-tools.sh)

umask 077
temporary=$(mktemp -d "${TMPDIR:-/tmp}/freight.XXXXXX")
# Also after an error or when the job is cancelled.
trap 'rm -rf "$temporary"' EXIT
trap 'exit 1' INT TERM HUP

name="Freight-Commander-$version"
# Nobody should take files from an earlier try for the result of this one.
rm -f "build/release/downloads/$name.apk" "build/release/google-play/$name.aab"
for file in "$name.apk" "$name.aab"; do
  [[ -f $unsigned/$file && ! -L $unsigned/$file ]] || fail "the build has no $file."
  cp "$unsigned/$file" "$temporary/$file"
done
# Before the key is in a file.
scripts/release/check-android.sh "$temporary/$name.apk" "$id" "$version" "$number"

keys="$temporary/keys.p12"
password="$temporary/password"
case $sign in
  release)
    [[ -n $secret_keys && -n $secret_password ]] ||
      fail "the secrets for the Android app are missing. See docs/releasing.md."
    base64 --decode <<<"$secret_keys" >"$keys"
    printf '%s\n' "$secret_password" >"$password"
    ;;
  own)
    keys=$KEYSTORE
    IFS= read -rsp "Password of $KEYSTORE: " answer
    echo
    printf '%s\n' "$answer" >"$password"
    unset answer
    ;;
  dry-run)
    openssl rand -hex 24 >"$password"
    keytool -genkeypair -keystore "$keys" -storetype pkcs12 -storepass:file "$password" \
      -alias dry-run -dname "CN=Dry run" -keyalg RSA -keysize 2048 -validity 1 2>/dev/null
    ;;
esac
unset secret_keys secret_password
list=$(LC_ALL=C keytool -J-Duser.language=en -list -v -keystore "$keys" -storepass:file "$password" 2>&1) ||
  fail "the file with the key can't be opened. Is the password right?"
alias=$(sed -n 's/^Alias name: //p' <<<"$list")
[[ -n $alias && $alias != *$'\n'* && $(grep -c '^Entry type: PrivateKeyEntry$' <<<"$list") == 1 ]] || fail "there has to be exactly one key in the file."

mkdir "$temporary/signed"
signed="$temporary/signed/$name"
"$tools/apksigner" sign --ks "$keys" --ks-key-alias "$alias" --ks-pass "file:$password" \
  --v4-signing-enabled false --out "$signed.apk" "$temporary/$name.apk"
jarsigner -keystore "$keys" -storepass:file "$password" -sigalg SHA256withRSA -digestalg SHA-256 \
  -signedjar "$signed.aab" "$temporary/$name.aab" "$alias" >/dev/null 2>&1 || fail "the bundle can't be signed."
# The key isn't needed any more.
rm -f "$temporary/keys.p12" "$password"

# Look at both like somebody who gets them.
scripts/release/check-android.sh "$signed.apk" "$id" "$version" "$number"
facts=$("$tools/apksigner" verify --verbose --print-certs "$signed.apk")
grep -q '^Verified using v3 scheme (APK Signature Scheme v3): true$' <<<"$facts" || fail "the signature is too old."
used=$(sed -n 's/^.*certificate SHA-256 digest: \([0-9a-f]*\)$/\1/p' <<<"$facts" | sort -u)
bundled=$(LC_ALL=C keytool -J-Duser.language=en -printcert -jarfile "$signed.aab" |
  sed -n 's/^.*SHA256: \([0-9A-F:]*\)$/\1/p' | tr -d : | tr A-F a-f | sort -u)
[[ $used =~ ^[0-9a-f]{64}$ && $bundled == "$used" ]] || fail "there has to be exactly one signature."
LC_ALL=C jarsigner -J-Duser.language=en -verify "$signed.aab" | grep -q '^jar verified\.$' ||
  fail "the signature of the bundle is wrong."
# Android refuses an update that is signed with another key, and nobody can repair that later.
[[ $sign == dry-run || -z $certificate || $used == "$certificate" ]] ||
  fail "this is another key than the one in android/gradle.properties."

mkdir -p build/release/downloads build/release/google-play
cp "$signed.apk" build/release/downloads/
cp "$signed.aab" build/release/google-play/
chmod 644 "build/release/downloads/$name.apk" "build/release/google-play/$name.aab"
echo "Signed $id, version $version, build $number, with the certificate $used"
