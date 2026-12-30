#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs the checks of .github/workflows/ on this Mac. If you change one, change the other.
#
#   scripts/check.sh         everything
#   scripts/check.sh rust    without the Mac app: enough if only tui/, hardware-kit/, site/,
#                            docs/ or design/ changed
#   scripts/check.sh mac     only the Mac app
#
# Stops at the first problem. It checks the files as they are, but only passes if all of
# them are committed, because only commits are merged.
#
# Two things are different on GitHub. The Rust tests also run on Linux, where this only looks
# for errors and warnings, and not in link/, which needs a C compiler for Linux. And ci.yml chooses the version of Xcode, while this uses the one
# that is selected on this Mac.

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
[[ $(uname) == Darwin ]] || fail "this needs a Mac."
deny=$(sed -n 's/^ *VERSION: \([0-9.]*\)$/\1/p' .github/workflows/ci.yml)
[[ -n $deny ]] || fail "ci.yml doesn't name the version of cargo-deny any more. Correct this script."
[[ $(cargo-deny --version 2>/dev/null) == "cargo-deny $deny" ]] ||
  fail "cargo-deny $deny is needed. Run: cargo install --locked cargo-deny@$deny"

# GitHub checks a pull request together with the newest main. Two changes that are fine alone
# can be broken together, even if Git merges them without a conflict.
# In a clone of a fork, "origin" is the fork, so this looks for the remote by its address.
repository=vlatkod/freight-commander
remote=$(git remote -v | awk -v end="[:/]$repository([.]git)?$" '$2 ~ end { name = $1 } END { print name }')
git fetch --quiet "${remote:-https://github.com/$repository.git}" main ||
  fail "the newest main of $repository can't be fetched."
git merge-base --is-ancestor FETCH_HEAD HEAD ||
  fail "this branch doesn't have the newest main of $repository. Rebase it first."

commit=$(git rev-parse --short HEAD)
changes() {
  git status --porcelain
}
[[ -z $(changes) ]] || echo "Some changes aren't committed. This run can find problems, but it can't pass."

# As in macos/build-core.sh, so that it can use what the tests compiled.
export MACOSX_DEPLOYMENT_TARGET=14.0
export CARGO_INCREMENTAL=0

check_rust() {
  step "Format"
  cargo fmt --check
  cargo fmt --check --manifest-path messages/fuzz/Cargo.toml

  step "Dependencies"
  cargo-deny --config deny.toml --locked check
  cargo-deny --manifest-path messages/fuzz/Cargo.toml --config deny.toml --locked check advisories sources

  step "Licences in the About window"
  python3 -I scripts/licenses.py --check

  step "App Store texts"
  python3 -I scripts/check-listing.py

  step "Links in the website"
  python3 -I .github/scripts/check_site_links.py site --base-url https://vlatkod.github.io/freight-commander/

  step "Lint for the Mac"
  cargo clippy --locked --workspace --all-targets --all-features -- -D warnings

  step "Lint for Linux"
  rustup target add x86_64-unknown-linux-gnu
  # The encryption contains C code. Nothing is linked, so the headers of the NDK are good enough.
  ndk=$(ls -d "${ANDROID_HOME:-$HOME/Library/Android/sdk}"/ndk/*/toolchains/llvm/prebuilt/darwin-x86_64 | tail -1)
  CC_x86_64_unknown_linux_gnu=$ndk/bin/clang AR_x86_64_unknown_linux_gnu=$ndk/bin/llvm-ar \
    CFLAGS_x86_64_unknown_linux_gnu="--sysroot=$ndk/sysroot -isystem $ndk/sysroot/usr/include/x86_64-linux-android" \
    cargo clippy --locked --workspace --all-targets --all-features --target x86_64-unknown-linux-gnu -- -D warnings

  step "The core for Android"
  scripts/check-android-core.sh

  step "Look for input that breaks the reading of messages"
  scripts/fuzz.sh 60

  step "Rust tests, Apple silicon and Intel"
  scripts/without-usb.sh \
    cargo test --no-fail-fast --locked --workspace --target aarch64-apple-darwin --target x86_64-apple-darwin

  # Only builds without the virtual phone have the code for real ones. So this also finds
  # mistakes that the steps above can't see.
  step "Lint as released, without the virtual phone"
  cargo clippy --locked --workspace --release -- -D warnings

  # A release with it would ignore real phones.
  step "The virtual phone is refused in releases"
  local refusal
  if refusal=$(cargo check --locked --release --package ferry-core --features stand-ins 2>&1); then
    fail "ferry-core can be built as a release that ignores real phones."
  fi
  grep -q "^error: a build with stand-ins is only for tests" <<<"$refusal" ||
    fail "ferry-core could not be built for another reason: $refusal"
  echo "The compiler refuses it."

  step "Hardware tests with a virtual phone"
  hardware-kit/start.sh check
}

catalogs() {
  find macos/Ferry -name '*.xcstrings' -exec shasum {} + | sort
}

app() {
  xcodebuild "$@" -quiet -project macos/Ferry.xcodeproj -derivedDataPath build \
    CODE_SIGNING_ALLOWED=NO SWIFT_TREAT_WARNINGS_AS_ERRORS=YES
}

check_mac() {
  step "Release scripts"
  python3 -I scripts/release/test_release.py

  step "Tests of the Mac app, Homebrew version"
  xcodebuild -version
  app test -scheme Ferry-Homebrew -destination "platform=macOS,arch=$(uname -m)"

  step "Text for translators"
  python3 -I macos/check-translations.py
  local before
  before=$(catalogs)
  macos/sync-text.sh
  [[ $(catalogs) == "$before" ]] || fail "the String Catalogs were out of date. They are updated now: commit them."

  local version program wrong
  step "Both versions of the Mac app as released"
  for version in AppStore Homebrew; do
    app build -scheme "Ferry-$version" -configuration "Release-$version" -destination 'generic/platform=macOS'
  done

  step "What the released apps contain"
  local products=build/Build/Products
  grep -q VirtualPhone "$products/Debug-Homebrew/FerryTests.xctest/Contents/MacOS/FerryTests" ||
    fail "the virtual phone has another name by now. Correct this script."
  for version in AppStore Homebrew; do
    program="$products/Release-$version/Freight Commander.app/Contents/MacOS/Freight Commander"
    [[ -f $program ]] || fail "there is no app at $program."
    if grep -q -e VirtualPhone -e virtual_device "$program"; then
      fail "the virtual phone is in the released app ($version)."
    fi
  done
  local homebrew="$products/Release-Homebrew/Freight Commander.app"
  macos/check-app-store.sh "$products/Release-AppStore/Freight Commander.app" "$homebrew"
  for wrong in "$products/missing/Freight Commander.app" "$homebrew"; do
    if macos/check-app-store.sh "$wrong" "$homebrew" 2>/dev/null; then
      fail "check-app-store.sh accepts $wrong."
    fi
  done
}

# Not "check_rust || …" or "if check_rust": bash would then go on after an error inside.
if [[ $what != mac ]]; then check_rust; fi
if [[ $what != rust ]]; then check_mac; fi

echo
[[ -z $(changes) && $(git rev-parse --short HEAD) == "$commit" ]] ||
  fail "no problem was found, but not everything is committed. Commit it and run this again."
case $what in
  all) echo "Everything passed for commit $commit." ;;
  rust) echo "Passed for commit $commit. The Mac app was not checked." ;;
  mac) echo "The Mac app passed for commit $commit. The rest was not checked." ;;
esac
