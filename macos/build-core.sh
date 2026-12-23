#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Builds the Rust core for the Mac app, and the Swift code that calls it. Xcode
# runs this before every build. If nothing changed, it takes about a second and
# leaves the results alone, so that Xcode doesn't compile them again.
#
#   macos/build-core.sh app     build/core/app: an XCFramework for both processors
#   macos/build-core.sh tests   build/core/tests: for this Mac only, and with the
#                               virtual phone, which must never be in the app

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd -P)
flavour=${1:-}
out="$root/build/core/$flavour"

# Xcode shows a line that begins with "error:" in its list of problems.
fail() {
  echo "error: $1" >&2
  exit 1
}

# Apps started from the Dock don't get the PATH of the shell.
PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH:/opt/homebrew/opt/rustup/bin:/usr/local/opt/rustup/bin"
command -v cargo >/dev/null ||
  fail "Rust is missing. Install rustup from https://rustup.rs, then build again."

# Without the variables that Xcode sets, builds from Xcode and from a terminal are
# the same, and neither has to repeat the work of the other.
unset SDKROOT LIBRARY_PATH CPATH
MACOSX_DEPLOYMENT_TARGET=$(sed -n 's/^MACOSX_DEPLOYMENT_TARGET = //p' "$root/macos/Config/Shared.xcconfig")
export MACOSX_DEPLOYMENT_TARGET

cd "$root"

# Two builds at once would move the same files. The lock belongs to the open file, so
# it is gone as soon as the script and what it started are, however they ended. Cargo
# doesn't get it, because it could leave a helper running. It has a lock of its own.
mkdir -p build
exec 9>build/core.lock
/usr/bin/lockf -s -t 0 9 || {
  echo "Waiting for another build of the Rust core."
  /usr/bin/lockf -s 9
}

# Cargo doesn't notice when this changes, and would keep code made for the old version.
made_for=target/core-deployment-target
if [[ -f $made_for && $(<"$made_for") != "$MACOSX_DEPLOYMENT_TARGET" ]]; then
  rm -rf target/{aarch64,x86_64}-apple-darwin
fi

build() {
  local result=0
  cargo rustc --locked --quiet --package tether-ffi --lib --crate-type staticlib \
    --target-dir target "$@" 9>&- || result=$?
  # Also after a mistake, because a part was compiled. Cargo has made the folder.
  [[ ! -d target ]] || echo "$MACOSX_DEPLOYMENT_TARGET" >"$made_for"
  ((result == 0)) || fail "the Rust core could not be built. See the messages above."
}

case $flavour in
  app)
    build --release --target aarch64-apple-darwin
    build --release --target x86_64-apple-darwin
    libraries=(target/{aarch64,x86_64}-apple-darwin/release/libtether_ffi.a)
    lib="$out/TetherCore.xcframework/macos-arm64_x86_64"
    ;;
  tests)
    triple=$(rustc --version --verbose | sed -n 's/^host: //p')
    build --features virtual-phone --target "$triple"
    libraries=("target/$triple/debug/libtether_ffi.a")
    lib="$out/lib"
    ;;
  *)
    echo "usage: $0 app|tests" >&2
    exit 2
    ;;
esac

# Everything that the results depend on, apart from the generator, which only
# changes together with the libraries. Cargo replaces the files every time, but keeps
# their dates.
state=$(/usr/bin/stat -f '%N %m %z' "${libraries[@]}" ffi/uniffi.toml macos/build-core.sh)
if [[ -f $out/state && $(<"$out/state") == "$state" ]]; then
  exit 0
fi

# mtp-rs mentions its virtual phone by this name if it contains it.
if LC_ALL=C grep -q virtual_device "${libraries[@]}"; then
  [[ $flavour == tests ]] || fail "the virtual phone for tests is in the library for the app."
else
  [[ $flavour == app ]] || fail "the check for the virtual phone doesn't find it any more."
fi

new="$out.new"
rm -rf "$new"
mkdir -p "$new/Headers/TetherCoreFFI" "$out"
cargo run --locked --quiet --package tether-ffi --features bindgen --bin uniffi-bindgen-swift \
  --target-dir target -- "${libraries[0]}" "$new" --config ffi/uniffi.toml \
  --swift-sources --headers --modulemap \
  --module-name TetherCoreFFI --modulemap-filename module.modulemap 9>&- ||
  fail "the Swift code for the core could not be generated. See the messages above."
# In a folder of its own, so that it can't clash with another library's.
mv "$new/TetherCoreFFI.h" "$new/module.modulemap" "$new/Headers/TetherCoreFFI/"

rm -f "$out/state"
# Xcode goes by the dates of files. If only the inside of the core changed, the old
# files stay, so that it links the app again but doesn't compile the Swift code.
if diff -r "$new/Headers" "$lib/Headers" >/dev/null 2>&1; then
  mv "$lib/Headers" "$new/unchanged"
fi
cmp -s "$new/TetherCore.swift" "$out/TetherCore.swift" || mv "$new/TetherCore.swift" "$out/"

if [[ $flavour == app ]]; then
  lipo -create "${libraries[@]}" -output "$new/libtether_ffi.a"
  rm -rf "$out/TetherCore.xcframework"
  xcodebuild -create-xcframework -library "$new/libtether_ffi.a" -headers "$new/Headers" \
    -output "$out/TetherCore.xcframework" >/dev/null
else
  rm -rf "$lib"
  mkdir "$lib"
  cp "${libraries[0]}" "$lib/"
  cp -R "$new/Headers" "$lib/"
fi
if [[ -d $new/unchanged ]]; then
  rm -rf "$lib/Headers"
  mv "$new/unchanged" "$lib/Headers"
fi
rm -rf "$new"
echo "$state" >"$out/state"
