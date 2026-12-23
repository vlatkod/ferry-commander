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
# Anything after that goes to the tool, such as --only 3,4 or --small-files.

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

# Nobody should be surprised by a download over a slow or paid connection.
announce() {
  local channel
  channel=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
  if command -v rustup >/dev/null && ! rustup toolchain list | grep -q "^$channel-"; then
    echo "This first downloads Rust $channel (about 130 MB, 0.6 GB on the disk)."
  fi
  if [[ ! -d target/release ]]; then
    echo "The first time, this also downloads the libraries that the tool uses (about 10 MB)."
    echo "Building takes a few minutes and 0.3 GB. To stop, press Ctrl+C."
  fi
  echo "Building the tool."
}

# A Mac that goes to sleep interrupts copies. This ends together with this script, or with
# the tool that replaces it.
stay_awake() {
  caffeinate -i -w $$ &
  echo "The Mac stays awake until the tool ends. Leave its lid open."
}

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

# Runs the packaged tool. macOS keeps the files of sandboxed apps where nobody looks for
# them, so the tool also writes its report into a file that this opens for it.
run_sandboxed() {
  local folder="$HOME/Tether Hardware Test" number=1 status=0
  mkdir -p "$folder"
  while [[ -e "$folder/report-sandboxed-$number.md" ]]; do number=$((number + 1)); done
  local copy="$folder/report-sandboxed-$number.md"
  # The tilde is only shown to people, so it isn't expanded.
  # shellcheck disable=SC2088
  TETHER_KIT_COPY="~/Tether Hardware Test/report-sandboxed-$number.md" "$program" "$@" 3>"$copy" ||
    status=$?
  [[ -s $copy ]] || rm -f "$copy"
  return "$status"
}

identifier=$(sed -n 's/^PRODUCT_BUNDLE_IDENTIFIER = //p' macos/Config/Shared.xcconfig).hardware-test
mode=${1:-}
case $mode in
  sandboxed)
    shift
    announce
    build --release
    package target/release/tether-hardware-kit "Tether Hardware Test" "$identifier"
    [[ " $*" == *" --only"* ]] || set -- --only 0,1,2,11 "$@"
    stay_awake
    run_sandboxed "$@"
    ;;
  second-app)
    if [[ ! -x target/release/tether-hardware-kit ]]; then
      announce >&2
      build --release
    fi
    exec target/release/tether-hardware-kit second-app
    ;;
  check)
    build --features virtual-phone
    # Listing USB devices can't be avoided, because mtp-rs does it together with listing
    # the virtual one. This makes sure that none is opened. The App Sandbox can't be
    # combined with it.
    report=$(sandbox-exec -p '(version 1)(allow default)(deny iokit-open*)' \
      target/debug/tether-hardware-kit --virtual) || fail "the run failed: $report"
    echo "$report"
    grep -q '^Passed: .* Failed: 0,' <<<"$report" || fail "a test failed."
    package target/debug/tether-hardware-kit "Tether Hardware Test Check" "$identifier-check"
    copy=$(mktemp)
    report=$(TETHER_KIT_COPY="the copy" "$program" --virtual --only 0,1 3>"$copy") ||
      fail "the sandboxed build failed: $report"
    echo "$report"
    grep -q '^| App Sandbox | on |$' "$copy" || fail "the report was not copied out of the sandbox."
    rm -f "$copy"
    grep -q '^Passed: .* Failed: 0,' <<<"$report" || fail "a test failed inside the sandbox."
    # Both questions of test 1, and the sandbox was really on.
    grep -q '^| App Sandbox | on |$' <<<"$report" || fail "the sandbox was not on."
    [[ $(grep -c '^| 1\. .* | Passed (virtual phone) |' <<<"$report") == 2 ]] ||
      fail "test 1 did not pass inside the sandbox."
    ;;
  *)
    announce
    build --release
    stay_awake
    exec target/release/tether-hardware-kit "$@"
    ;;
esac
