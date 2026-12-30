#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds one download for Apple silicon and Intel, and checks it. It needs no keys: this
# compiles code of many other projects, which must never run next to a key. package.sh signs.
#
#   scripts/release/build.sh homebrew    build/release/unsigned/homebrew/Freight Commander.app
#   scripts/release/build.sh cli         build/release/unsigned/freight
#   scripts/release/build.sh app-store   build/release/unsigned/app-store/Freight Commander.app
#                                        (after homebrew, which it is compared with)
#   scripts/release/build.sh pack        build/release/unsigned.tar.gz with all of these, for
#                                        "release.py unpack", and symbols.tar.gz, which makes
#                                        crash reports readable

set -euo pipefail

cd "$(dirname "$0")/../.."
release=build/release
out="$release/unsigned"

fail() {
  echo "error: $1" >&2
  exit 1
}

PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
# As in macos/build-core.sh, so that both can use what the other compiled.
MACOSX_DEPLOYMENT_TARGET=$(sed -n 's/^MACOSX_DEPLOYMENT_TARGET = //p' macos/Config/Shared.xcconfig)
export MACOSX_DEPLOYMENT_TARGET CARGO_INCREMENTAL=0
versions=$(python3 -I scripts/release/release.py info)
read -r version marketing number <<<"$versions"
mkdir -p "$out"

check_program() {
  [[ -f $1 ]] || fail "there is no program at $1."
  [[ $(lipo -archs "$1") == "x86_64 arm64" ]] || fail "$1 is not for Apple silicon and Intel."
  local oldest
  oldest=$(vtool -show-build "$1" | awk '$1 == "minos" { print $2 }' | sort -u)
  [[ $oldest == "$MACOSX_DEPLOYMENT_TARGET" ]] || fail "$1 needs macOS $oldest."
  # mtp-rs mentions its virtual phone by the second name.
  if LC_ALL=C grep -q -e VirtualPhone -e virtual_device "$1"; then
    fail "the virtual phone for tests is in $1."
  fi
}

archive() {
  local archive="$release/archives/Ferry-$1.xcarchive"
  rm -rf "$archive" "${out:?}/$2"
  # Not "build", which adds an entitlement for debuggers that Apple refuses.
  # Signed for this Mac only, which keeps the entitlements and needs no key.
  xcodebuild archive -quiet -project macos/Ferry.xcodeproj -scheme "Ferry-$1" \
    -destination 'generic/platform=macOS' -derivedDataPath build -archivePath "$archive" \
    CURRENT_PROJECT_VERSION="$number" CODE_SIGN_IDENTITY=- SWIFT_TREAT_WARNINGS_AS_ERRORS=YES
  app="$archive/Products/Applications/Freight Commander.app"
  check_program "$app/Contents/MacOS/Freight Commander"
  [[ $(ls "$archive/Products") == Applications ]] || fail "$archive has more in it than the app."
  # package.sh signs only the app itself.
  [[ ! -e $app/Contents/Frameworks && ! -e $app/Contents/PlugIns ]] ||
    fail "the app contains other code by now. package.sh has to sign that first."

  local key expected
  while read -r key expected; do
    [[ $(plutil -extract "$key" raw "$app/Contents/Info.plist") == "$expected" ]] ||
      fail "$key in Info.plist is not $expected."
  done <<END
CFBundleShortVersionString $marketing
CFBundleVersion $number
LSMinimumSystemVersion $MACOSX_DEPLOYMENT_TARGET
NSBonjourServices.0 _freightcmdr._tcp
END
  # The app encrypts by itself, so Apple has to ask about it.
  if plutil -extract ITSAppUsesNonExemptEncryption raw "$app/Contents/Info.plist" >/dev/null; then
    fail "Info.plist says something about encryption, but only the owner can answer that."
  fi
  plutil -extract NSHumanReadableCopyright raw "$app/Contents/Info.plist" >/dev/null ||
    fail "Info.plist has no copyright."

  entitlements=$(codesign --display --entitlements - --xml "$app" 2>/dev/null)
  [[ $entitlements != *get-task-allow* ]] || fail "the app lets debuggers in."
  mkdir "$out/$2"
  ditto "$app" "$out/$2/Freight Commander.app"
}

case ${1:-} in
  homebrew)
    archive Homebrew homebrew
    [[ $entitlements != *"<key>"* ]] || fail "the Homebrew version should have no entitlements."
    ;;
  app-store)
    archive AppStore app-store
    [[ $entitlements == *com.apple.security.app-sandbox* ]] || fail "the app isn't sandboxed."
    macos/check-app-store.sh "$app" "$out/homebrew/Freight Commander.app"
    ;;
  cli)
    cargo build --locked --release --package ferry-cli --target-dir target \
      --target aarch64-apple-darwin --target x86_64-apple-darwin
    lipo -create target/{x86_64,aarch64}-apple-darwin/release/freight -output "$out/freight"
    check_program "$out/freight"
    # Not in package.sh, where the keys are.
    for processor in arm64 x86_64; do
      [[ $(arch "-$processor" "$out/freight" --version) == "freight $version" ]] ||
        fail "the program for $processor doesn't start, or has another version."
    done
    ;;
  pack)
    # Without the extra files that macOS adds for attributes.
    export COPYFILE_DISABLE=1
    cd "$release"
    tar --no-xattrs -czf unsigned.tar.gz unsigned
    tar --no-xattrs -czf symbols.tar.gz archives/*/dSYMs
    exit
    ;;
  *) fail "usage: scripts/release/build.sh homebrew|cli|app-store|pack" ;;
esac
echo "Built $1, version $version, build $number."
