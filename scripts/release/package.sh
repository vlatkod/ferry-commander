#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Signs what build.sh has built, has it notarised, and packs it for people.
#
#   scripts/release/package.sh homebrew    build/release/downloads/Freight-Commander-1.2.3.dmg
#   scripts/release/package.sh cli         build/release/downloads/freight-cli-1.2.3.zip
#   scripts/release/package.sh app-store   build/release/app-store/Freight-Commander-1.2.3.pkg
#
# UNSIGNED is the absolute path of the folder that "release.py unpack" has made. What is in it
# comes from code of other projects, so with keys nearby nothing in there is ever started.
#
# Without SIGN this is a dry run: signed for this Mac only and not notarised, so
# that it needs no keys. With SIGN=release it needs the secrets in docs/releasing.md, and
# runs only on GitHub: it never touches the keychains of a Mac that somebody uses.

set -euo pipefail

cd "$(dirname "$0")/../.."
unsigned=${UNSIGNED:-}
downloads=build/release/downloads

fail() {
  echo "error: $1" >&2
  exit 1
}

what=${1:-}
sign=${SIGN:-dry-run}
[[ $sign == dry-run || $sign == release ]] || fail "SIGN can only be release."
[[ $sign == dry-run || ${GITHUB_ACTIONS:-} == true ]] || fail "SIGN=release works only on GitHub."
[[ $unsigned == /* && -d $unsigned ]] || fail "UNSIGNED has to be the folder with the build."
case "$(cd "$unsigned" && pwd -P)/" in
  "$(pwd -P)"/*) fail "UNSIGNED must not be in the folder with the scripts." ;;
esac
versions=$(python3 -I scripts/release/release.py info)
read -r version marketing number <<<"$versions"
bundle=$(sed -n 's/^PRODUCT_BUNDLE_IDENTIFIER = //p' macos/Config/Shared.xcconfig)

# Without a pattern, mktemp ignores TMPDIR.
temporary=$(mktemp -d "${TMPDIR:-/tmp}/ferry.XXXXXX")
keychain="$temporary/release.keychain-db"
mounted=
delete_keychain() {
  [[ ! -f $keychain ]] || security delete-keychain "$keychain"
}
clean_up() {
  local result=$?
  [[ -z $mounted ]] || hdiutil detach -quiet -force "$mounted" || true
  delete_keychain || result=1
  rm -rf "$temporary"
  exit "$result"
}
# Also after an error or when the job is cancelled.
trap clean_up EXIT
trap 'exit 1' INT TERM HUP

secret() {
  [[ -n ${!1:-} ]] || fail "the secret $1 is missing. See docs/releasing.md."
}

# Makes a keychain with one password, which nobody knows, and imports a .p12 file:
#   import_certificates <name of the secret with the file> <name of the one with its password>
import_certificates() {
  secret "$1"
  secret "$2"
  local password file="$temporary/certificates.p12"
  password=$(openssl rand -hex 24)
  security create-keychain -p "$password" "$keychain"
  # Locks after six hours. Without this, after five minutes.
  security set-keychain-settings -lut 21600 "$keychain"
  security unlock-keychain -p "$password" "$keychain"
  base64 --decode <<<"${!1}" >"$file"
  # "security" can take the password only like this. Nobody else is on this machine.
  security import "$file" -k "$keychain" -f pkcs12 -P "${!2}" \
    -T /usr/bin/codesign -T /usr/bin/productbuild >/dev/null
  rm "$file"
  # Otherwise macOS would ask in a window whether codesign may use the key.
  security set-key-partition-list -S apple-tool:,apple: -s -k "$password" "$keychain" >/dev/null
  # Only here can codesign find the certificates between ours and Apple's.
  security list-keychains -d user -s "$keychain" login.keychain-db
  # What runs from here on doesn't need them.
  unset "$1" "$2"
}

# Prints the fingerprint of the only certificate whose name begins like this.
identity() {
  local found
  found=$(security find-identity "$keychain" | awk -F'"' -v name="$1: " '
    index($2, name) == 1 { split($1, part, " "); print part[2] }' | sort -u)
  [[ -n $found && $found != *$'\n'* ]] || fail "there has to be exactly one certificate \"$1\"."
  echo "$found"
}

# sign_code <identity> <file or app> [more for codesign]
sign_code() {
  local identity=$1 code=$2
  shift 2
  if [[ $sign == release ]]; then
    codesign --force --timestamp --keychain "$keychain" --sign "$identity" "$@" "$code"
  else
    codesign --force --timestamp=none --sign - "$@" "$code"
  fi
  codesign --verify --strict "$code"
}

connect_key() {
  secret APP_STORE_CONNECT_KEY
  secret APP_STORE_CONNECT_KEY_ID
  secret APP_STORE_CONNECT_ISSUER_ID
  # altool looks for exactly this name.
  key="$temporary/AuthKey_$APP_STORE_CONNECT_KEY_ID.p8"
  (umask 077 && printf '%s\n' "$APP_STORE_CONNECT_KEY" >"$key")
  export API_PRIVATE_KEYS_DIR="$temporary"
  unset APP_STORE_CONNECT_KEY
}

notarise() {
  [[ $sign == release ]] || return 0
  local account=(--key "$key" --key-id "$APP_STORE_CONNECT_KEY_ID" --issuer "$APP_STORE_CONNECT_ISSUER_ID")
  local answer id
  # It can also end without an error although Apple has refused the file.
  answer=$(xcrun notarytool submit "$1" "${account[@]}" --wait --timeout 60m --output-format json) || true
  echo "$answer"
  [[ $(plutil -extract status raw -o - - <<<"$answer") == Accepted ]] || {
    if id=$(plutil -extract id raw -o - - <<<"$answer"); then
      xcrun notarytool log "$id" "${account[@]}" || true
    fi
    fail "$1 is not notarised. If Apple was only slow, run the job again."
  }
}

staple() {
  [[ $sign == release ]] || return 0
  xcrun stapler staple "$1"
}

# Hardened, and without an entitlement for debuggers. Otherwise Apple refuses it.
check_hardened() {
  local details
  details=$(codesign --display --verbose=2 "$1" 2>&1)
  [[ $details == *"(adhoc,runtime)"* || $details == *"(runtime)"* ]] || fail "$1 has no hardened runtime."
}

# copy_app <version> <folder>
copy_app() {
  local key expected
  ditto "$unsigned/$1/Freight Commander.app" "$2/Freight Commander.app"
  while read -r key expected; do
    [[ $(plutil -extract "$key" raw "$2/Freight Commander.app/Contents/Info.plist") == "$expected" ]] ||
      fail "$key in Info.plist is not $expected."
  done <<END
CFBundleIdentifier $bundle
CFBundleShortVersionString $marketing
CFBundleVersion $number
END
}

homebrew() {
  local certificate='' dmg="$downloads/Freight-Commander-$version.dmg" disk="$temporary/disk" try
  if [[ $sign == release ]]; then
    import_certificates DEVELOPER_ID_CERTIFICATE DEVELOPER_ID_CERTIFICATE_PASSWORD
    certificate=$(identity "Developer ID Application")
    connect_key
  fi
  mkdir -p "$disk" "$downloads"
  copy_app homebrew "$disk"
  sign_code "$certificate" "$disk/Freight Commander.app" --options runtime
  check_hardened "$disk/Freight Commander.app"
  # First the app, so that it carries its own proof after it is copied out of the disk image.
  ditto -c -k --keepParent "$disk/Freight Commander.app" "$temporary/Freight Commander.zip"
  notarise "$temporary/Freight Commander.zip"
  staple "$disk/Freight Commander.app"

  ln -s /Applications "$disk/Applications"
  # hdiutil sometimes says that the disk is busy, which passes.
  for try in 1 2 3; do
    if hdiutil create -quiet -ov -volname "Freight Commander" -srcfolder "$disk" -fs HFS+ -format UDZO "$dmg"; then break; fi
    ((try < 3)) || fail "the disk image could not be made."
    sleep 5
  done
  sign_code "$certificate" "$dmg" --identifier "$bundle.dmg"
  notarise "$dmg"
  staple "$dmg"

  # Look at it like somebody who downloaded it.
  mkdir "$temporary/mounted"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$temporary/mounted" "$dmg"
  mounted="$temporary/mounted"
  codesign --verify --strict "$mounted/Freight Commander.app"
  [[ $sign == dry-run ]] || xcrun stapler validate "$mounted/Freight Commander.app"
  hdiutil detach -quiet "$mounted"
  mounted=
  echo "$dmg"
}

cli() {
  local certificate='' name="freight-cli-$version" folder
  local zip="$downloads/$name.zip"
  if [[ $sign == release ]]; then
    import_certificates DEVELOPER_ID_CERTIFICATE DEVELOPER_ID_CERTIFICATE_PASSWORD
    certificate=$(identity "Developer ID Application")
    connect_key
  fi
  folder="$temporary/$name"
  mkdir -p "$folder" "$downloads"
  cp "$unsigned/freight" LICENSE macos/Ferry/About/Licenses.txt "$folder/"
  # From the repository, not from the build. A test compares them with the commands.
  mkdir "$folder/completions" "$folder/man"
  cp tui/generated/{_freight,freight.bash,freight.fish} "$folder/completions/"
  cp tui/generated/*.1 "$folder/man/"
  sign_code "$certificate" "$folder/freight" --options runtime --identifier "$bundle-cli"
  check_hardened "$folder/freight"
  rm -f "$zip"
  ditto -c -k --norsrc --noextattr --keepParent "$folder" "$zip"
  # The proof can't be attached to a plain program. macOS asks Apple for it.
  notarise "$zip"

  mkdir "$temporary/unpacked"
  ditto -x -k "$zip" "$temporary/unpacked"
  codesign --verify --strict "$temporary/unpacked/$name/freight"
  # build.sh has started it, for both processors. Here that would be next to the keys.
  if [[ $sign == dry-run ]]; then
    [[ $("$temporary/unpacked/$name/freight" --version) == "freight $version" ]] ||
      fail "the packed program doesn't start, or has another version."
  fi
  echo "$zip"
}

app_store() {
  local certificate='' installer='' folder=build/release/app-store
  local package="$folder/Freight-Commander-$version.pkg" app="$temporary/Freight Commander.app"
  local entitlements="$temporary/app.entitlements" with=()
  cp macos/Config/AppStore.entitlements "$entitlements"
  copy_app app-store "$temporary"
  if [[ $sign == release ]]; then
    import_certificates APP_STORE_CERTIFICATES APP_STORE_CERTIFICATES_PASSWORD
    certificate=$(identity "Apple Distribution")
    installer=$(identity "3rd Party Mac Developer Installer")
    connect_key
    secret APP_STORE_PROVISIONING_PROFILE
    local profile="$app/Contents/embedded.provisionprofile" facts="$temporary/profile.plist" team
    base64 --decode <<<"$APP_STORE_PROVISIONING_PROFILE" >"$profile"
    unset APP_STORE_PROVISIONING_PROFILE
    security cms -D -i "$profile" >"$facts"
    team=$(plutil -extract TeamIdentifier.0 raw "$facts")
    [[ $(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.application-identifier' "$facts") == "$team.$bundle" ]] ||
      fail "the provisioning profile is not for $bundle."
    # Xcode adds these two. TestFlight needs them.
    /usr/libexec/PlistBuddy -c "Add :com.apple.application-identifier string $team.$bundle" \
      -c "Add :com.apple.developer.team-identifier string $team" "$entitlements"
    with=(--sign "$installer" --keychain "$keychain")
  fi
  sign_code "$certificate" "$app" --options runtime --entitlements "$entitlements"
  check_hardened "$app"
  mkdir -p "$folder"
  productbuild --quiet ${with[@]+"${with[@]}"} --component "$app" /Applications "$package"

  # What Apple gets, compared with the Homebrew version again.
  pkgutil --expand-full "$package" "$temporary/expanded"
  local packed
  packed=$(find "$temporary/expanded" -type d -name "Freight Commander.app" -prune)
  codesign --verify --strict "$packed"
  macos/check-app-store.sh "$packed" "$unsigned/homebrew/Freight Commander.app"
  echo "$package (build $number)"
  if [[ $sign == release ]]; then
    # The upload needs only the API key.
    delete_keychain
    python3 -I scripts/release/release.py upload "$package"
  fi
}

case $what in
  homebrew) homebrew ;;
  cli) cli ;;
  app-store) app_store ;;
  *) fail "usage: scripts/release/package.sh homebrew|cli|app-store" ;;
esac
