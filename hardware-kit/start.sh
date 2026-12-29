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
#   hardware-kit/start.sh check        everything with a virtual phone, for CI. Never looks at USB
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
  cargo build --locked --quiet --package ferry-hardware-kit --target-dir target "$@" ||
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
  mv -f "$app/Contents/MacOS/new" "$app/Contents/MacOS/ferry-hardware-kit"
  cat >"$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleExecutable</key>
	<string>ferry-hardware-kit</string>
	<key>CFBundleIdentifier</key>
	<string>$identifier</string>
	<key>CFBundleName</key>
	<string>$name</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>1.0.0</string>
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
  program="$root/$app/Contents/MacOS/ferry-hardware-kit"
}

# Runs the packaged tool, `$program`. macOS keeps the files of sandboxed apps where nobody
# looks for them, so the tool also writes its report into a file that this opens for it.
#
# If it could never use the phone, the sandbox can be the reason. `outside`, the build
# without it, finds that out, and its report goes on top of the other one.
run_sandboxed() {
  local folder="$HOME/Freight Commander Hardware Test" number=1 status=0 checked=
  mkdir -p "$folder"
  while [[ -e "$folder/report-sandboxed-$number.md" ]]; do number=$((number + 1)); done
  local name="report-sandboxed-$number.md"
  # Only a complete report gets the final name.
  local new="$folder/.$name.new"
  # The tilde is only shown to people, so it isn't expanded.
  # shellcheck disable=SC2088
  FERRY_KIT_COPY="~/Freight Commander Hardware Test/$name" "$program" "$@" 3>"$new" || status=$?
  # 3 means that it never used the phone. From 101 on, it crashed or macOS ended it, except
  # for 130, which is Ctrl+C.
  if [[ $status == 3 ]] || ((status >= 101 && status != 130)); then
    echo
    echo "The sandboxed build couldn't use the phone. Now this finds out whether the sandbox is why."
    checked=$("${outside[@]}" sandbox-check "$program") || checked=
    if [[ -n $checked ]]; then
      {
        echo "$checked"
        if [[ -s $new ]]; then
          printf '\n---\n\n%s\n%s\n\n' \
            "The report of the run itself follows. The answers above replace its answers to test 1." \
            "If test 1 failed above, its answers to test 2 say nothing about the phone."
          cat "$new"
        fi
      } >"$new.2" && mv -f "$new.2" "$new"
      rm -f "$new.2"
      echo "The result is on top of the report ~/Freight Commander Hardware Test/$name"
    fi
  fi
  if [[ -s $new ]]; then
    mv "$new" "$folder/$name"
  else
    rm -f "$new"
  fi
  return "$status"
}

# Whether `run_sandboxed` reports the right thing, with stand-ins for the sandboxed build. The
# arguments: what that prints when it is asked again, its first exit status, what is in the
# report, and options for the build without the sandbox.
check_stand_in() {
  local answer=$1 first=$2 expected=$3 report
  outside=(scripts/without-usb.sh target/debug/ferry-hardware-kit --virtual "${@:4}")
  program="$HOME/stand-in"
  cat >"$program" <<SCRIPT
#!/bin/bash
if [[ \$1 == can-connect ]]; then echo "$answer"; exit; fi
[[ $first == 137 ]] || echo "report of the run" >&3
exit $first
SCRIPT
  chmod +x "$program"
  rm -rf "$HOME/Freight Commander Hardware Test"
  run_sandboxed --only 1 && [[ $first != 0 ]] && fail "the exit status was lost."
  report=$(cat "$HOME/Freight Commander Hardware Test/report-sandboxed-1.md") || fail "there is no report."
  grep -qF "$expected" <<<"$report" || fail "\"$expected\" is not in this report: $report"
  [[ $first == 137 ]] || grep -q "^report of the run$" <<<"$report" || fail "the first report is gone."
  if [[ $first != 0 ]]; then
    head -1 <<<"$report" | grep -q "VIRTUAL PHONE" || fail "the report is not marked."
  elif [[ $report != "report of the run" ]]; then
    fail "a report was changed without need."
  fi
  [[ $(ls -A "$HOME/Freight Commander Hardware Test") == report-sandboxed-1.md ]] || fail "something is left."
}

identifier=$(sed -n 's/^PRODUCT_BUNDLE_IDENTIFIER = //p' macos/Config/Shared.xcconfig).hardware-test
mode=${1:-}
case $mode in
  sandboxed)
    shift
    announce
    build --release
    package target/release/ferry-hardware-kit "Freight Commander Hardware Test" "$identifier"
    [[ " $*" == *" --only"* ]] || set -- --only 0,1,2,11 "$@"
    stay_awake
    outside=(target/release/ferry-hardware-kit)
    run_sandboxed "$@"
    ;;
  second-app)
    if [[ ! -x target/release/ferry-hardware-kit ]]; then
      announce >&2
      build --release
    fi
    exec target/release/ferry-hardware-kit second-app
    ;;
  check)
    build --features virtual-phone
    # This build has no code that looks at USB. To be sure, macOS ends it if it does. Only the
    # runs inside the App Sandbox have to do without that, because the two can't be combined.
    report=$(scripts/without-usb.sh target/debug/ferry-hardware-kit --virtual) || fail "the run failed: $report"
    echo "$report"
    grep -q '^Passed: .* Failed: 0,' <<<"$report" || fail "a test failed."
    package target/debug/ferry-hardware-kit "Freight Commander Hardware Test Check" "$identifier-check"
    copy=$(mktemp)
    report=$(FERRY_KIT_COPY="the copy" "$program" --virtual --only 0,1 3>"$copy") ||
      fail "the sandboxed build failed: $report"
    echo "$report"
    grep -q '^| App Sandbox | on |$' "$copy" || fail "the report was not copied out of the sandbox."
    rm -f "$copy"
    grep -q '^Passed: .* Failed: 0,' <<<"$report" || fail "a test failed inside the sandbox."
    # Both questions of test 1, and the sandbox was really on.
    grep -q '^| App Sandbox | on |$' <<<"$report" || fail "the sandbox was not on."
    [[ $(grep -c '^| 1\. .* | Passed (virtual phone) |' <<<"$report") == 2 ]] ||
      fail "test 1 did not pass inside the sandbox."
    # Its answer when it is asked again, from inside the sandbox.
    [[ $("$program" --virtual can-connect) == "sandbox on: connected" ]] ||
      fail "the sandboxed build doesn't answer."

    # What happens if the sandboxed build can't use the phone.
    HOME=$(mktemp -d)
    failed='| Failed (virtual phone) | a build without the sandbox could use the phone, this one'
    undecided='| Not decided (virtual phone) |'
    check_stand_in "" 0 "report of the run"
    check_stand_in "sandbox on: not ready" 3 "$failed couldn't: not ready |"
    check_stand_in "sandbox on: macOS lists no phone" 137 "$failed couldn't: macOS lists no phone |"
    check_stand_in "sandbox on: connected" 3 "$undecided the sandboxed build could use the phone when"
    check_stand_in "sandbox on: not ready" 3 "$undecided a build without the sandbox couldn't" --unplugged
    rm -rf "$HOME"
    echo "Everything works with the virtual phone."
    ;;
  *)
    announce
    build --release
    stay_awake
    exec target/release/ferry-hardware-kit "$@"
    ;;
esac
