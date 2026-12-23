#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the hardware tests and runs them on the connected phone. See
# docs/hardware-kit.md.
#
#   hardware-kit/start.sh              all tests, without the App Sandbox
#   hardware-kit/start.sh sandboxed    tests 0, 1, 2 and 11 inside the App Sandbox
#   hardware-kit/start.sh second-app   the second app of test 11, for a second window
#   hardware-kit/start.sh check        everything with a virtual phone, for CI
#
# Anything after that goes to the tool, such as --only 3,4.

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"

fail() {
  echo "error: $1" >&2
  exit 1
}

[[ $(uname) == Darwin ]] || fail "this needs a Mac."
PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH:/opt/homebrew/opt/rustup/bin:/usr/local/opt/rustup/bin"
xcode-select -p >/dev/null 2>&1 ||
  fail "Apple's command line tools are missing. Run: xcode-select --install"
command -v cargo >/dev/null ||
  fail "Rust is missing. Install it from https://rustup.rs, open a new Terminal window and try again."

build() {
  cargo build --locked --quiet --package tether-hardware-kit --target-dir target "$@" ||
    fail "the tool could not be built. See the messages above."
}

# Puts a program into an app with the permissions of the App Store version, signed for
# this Mac only. That needs no Apple account. Sets `program` to what is to be run.
package() {
  local built=$1 name=$2 identifier=$3
  local app="build/hardware-kit/$name.app"
  local entitlements=macos/Config/AppStore.entitlements
  mkdir -p "$app/Contents/MacOS"
  # Not copied over the old one, because macOS remembers its signature.
  cp "$built" "$app/Contents/MacOS/new"
  mv -f "$app/Contents/MacOS/new" "$app/Contents/MacOS/tether-hardware-kit"
  cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>tether-hardware-kit</string>
	<key>CFBundleIdentifier</key>
	<string>$identifier</string>
	<key>CFBundleName</key>
	<string>$name</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>0.1.0</string>
	<key>CFBundleVersion</key>
	<string>1</string>
	<key>LSBackgroundOnly</key>
	<true/>
</dict>
</plist>
PLIST
  codesign --force --sign - --options runtime --entitlements "$entitlements" "$app" 2>/dev/null ||
    fail "the sandboxed build could not be signed."
  codesign --verify --strict "$app" || fail "the signature of the sandboxed build is wrong."
  # A result without the right permissions would be worse than none.
  diff <(codesign --display --entitlements - --xml "$app" 2>/dev/null | plutil -convert json -r -o - -) \
    <(plutil -convert json -r -o - "$entitlements") >/dev/null ||
    fail "the sandboxed build doesn't have the permissions of the App Store version."
  program="$root/$app/Contents/MacOS/tether-hardware-kit"
}

identifier=$(sed -n 's/^PRODUCT_BUNDLE_IDENTIFIER = //p' macos/Config/Shared.xcconfig).hardware-test
mode=${1:-}
case $mode in
  sandboxed)
    shift
    echo "Building the tool. The first time takes a few minutes."
    build --release
    package target/release/tether-hardware-kit "Tether Hardware Test" "$identifier"
    [[ $# -gt 0 ]] || set -- --only 0,1,2,11
    exec "$program" "$@"
    ;;
  second-app)
    [[ -x target/release/tether-hardware-kit ]] || build --release
    exec target/release/tether-hardware-kit second-app
    ;;
  check)
    build --features virtual-phone
    target/debug/tether-hardware-kit --virtual
    package target/debug/tether-hardware-kit "Tether Hardware Test Check" "$identifier-check"
    report=$("$program" --virtual --only 0,1) || fail "the sandboxed build failed: $report"
    echo "$report"
    # Both questions of test 1, and the sandbox was really on.
    grep -q '^| App Sandbox | on |$' <<<"$report" || fail "the sandbox was not on."
    [[ $(grep -c '^| 1\. .* | Passed (virtual phone) |' <<<"$report") == 2 ]] ||
      fail "test 1 did not pass inside the sandbox."
    ;;
  *)
    echo "Building the tool. The first time takes a few minutes."
    build --release
    exec target/release/tether-hardware-kit "$@"
    ;;
esac
