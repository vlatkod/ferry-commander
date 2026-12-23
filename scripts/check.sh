#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs the checks of .github/workflows/ on this Mac. If you change one, change the other.
#
#   scripts/check.sh         everything
#   scripts/check.sh rust    without the Mac app: enough for tui/ and hardware-kit/
#   scripts/check.sh mac     only the Mac app
#
# Stops at the first problem. It checks the files as they are, also what isn't committed.
# Only GitHub runs the tests on Linux. This looks for errors and warnings there, but
# can't start the tests.

set -euo pipefail

cd "$(dirname "$0")/.."

fail() {
  echo "error: $1" >&2
  exit 1
}

step() {
  echo
  echo "== $1"
}

what=${1:-all}
[[ $# -le 1 && ($what == all || $what == rust || $what == mac) ]] || fail "usage: scripts/check.sh [rust|mac]"

PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
command -v cargo >/dev/null || fail "Rust is missing. Install it from https://rustup.rs."
command -v cargo-deny >/dev/null || fail "cargo-deny is missing. CONTRIBUTING.md says how to install it."
[[ $(uname) == Darwin ]] || fail "this needs a Mac."

# GitHub checks a pull request together with the newest main. Two changes that are fine alone
# can be broken together, even if Git merges them without a conflict.
if git rev-parse --verify --quiet origin/main >/dev/null && ! git merge-base --is-ancestor origin/main HEAD; then
  fail "this branch doesn't have the newest origin/main. Rebase it first."
fi

# As in macos/build-core.sh, so that it can use what the tests compiled.
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_INCREMENTAL=0

check_rust() {
  step "Format"
  cargo fmt --check

  step "Dependencies"
  cargo-deny --config deny.toml --locked check

  step "Links in the website"
  python3 -I .github/scripts/check_site_links.py site --base-url https://vlatkod.github.io/tether-commander/

  step "Lint for the Mac"
  cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

  step "Lint for Linux"
  rustup target add x86_64-unknown-linux-gnu
  cargo clippy --locked --workspace --all-targets --all-features --target x86_64-unknown-linux-gnu -- -D warnings

  step "Rust tests, Apple silicon and Intel"
  cargo test --locked --workspace --target aarch64-apple-darwin --target x86_64-apple-darwin

  step "Build without the virtual phone"
  cargo check --locked --workspace

  step "Hardware tests with a virtual phone"
  hardware-kit/start.sh check
}

catalogs() {
  find macos/Tether -name '*.xcstrings' -exec shasum {} + | sort
}

app() {
  xcodebuild "$@" -quiet -project macos/Tether.xcodeproj -derivedDataPath build \
    CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES
}

check_mac() {
  step "Tests of the Mac app, Homebrew version"
  app test -scheme Tether-Homebrew -destination "platform=macOS,arch=$(uname -m)"

  step "Text for translators"
  local before
  before=$(catalogs)
  macos/sync-text.sh
  [[ $(catalogs) == "$before" ]] || fail "the String Catalogs were out of date. They are updated now: commit them."

  local version program wrong
  step "Both versions of the Mac app as released"
  for version in AppStore Homebrew; do
    app build -scheme "Tether-$version" -configuration "Release-$version" -destination 'generic/platform=macOS'
  done

  step "What the released apps contain"
  local products=build/Build/Products
  grep -q VirtualPhone "$products/Debug-Homebrew/TetherTests.xctest/Contents/MacOS/TetherTests" ||
    fail "the virtual phone has another name by now. Correct this script."
  for version in AppStore Homebrew; do
    program="$products/Release-$version/Tether.app/Contents/MacOS/Tether"
    [[ -f $program ]] || fail "there is no app at $program."
    if grep -q -e VirtualPhone -e virtual_device "$program"; then
      fail "the virtual phone is in the released app ($version)."
    fi
  done
  local homebrew="$products/Release-Homebrew/Tether.app"
  macos/check-app-store.sh "$products/Release-AppStore/Tether.app" "$homebrew"
  for wrong in "$products/missing/Tether.app" "$homebrew"; do
    if macos/check-app-store.sh "$wrong" "$homebrew" 2>/dev/null; then
      fail "check-app-store.sh accepts $wrong."
    fi
  done
}

# Not "check_rust || …" or "if check_rust": bash would then go on after an error inside.
if [[ $what != mac ]]; then check_rust; fi
if [[ $what != rust ]]; then check_mac; fi

echo
case $what in
  all) echo "Everything passed." ;;
  rust) echo "Everything passed. The Mac app was not checked." ;;
  mac) echo "The Mac app passed. The rest was not checked." ;;
esac
