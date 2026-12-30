#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs the core's tests for the phone's own files on Android, in a running emulator.
#
# Once in a normal folder, and once in the shared storage, where Android checks every access,
# ignores upper and lower case, and has no links and no extended attributes.

set -euo pipefail
cd "$(dirname "$0")/.."

sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' android/local.properties)}
adb="$sdk/platform-tools/adb"
if [[ $("$adb" shell getprop ro.kernel.qemu | tr -d '\r') != 1 ]]; then
  echo "This needs exactly one emulator. It never runs on a phone with somebody's files." >&2
  exit 1
fi
case $("$adb" shell getprop ro.product.cpu.abi | tr -d '\r') in
  arm64-v8a) target=aarch64-linux-android ;;
  x86_64) target=x86_64-linux-android ;;
  *) echo "Unknown processor." >&2 && exit 1 ;;
esac
rustup target add "$target"
ndk=$(sed -n 's/.*ndkVersion = "\(.*\)"/\1/p' android/app/build.gradle.kts)
compilers=$(echo "$sdk/ndk/$ndk"/toolchains/llvm/prebuilt/*/bin)
linker="CARGO_TARGET_$(tr 'a-z-' 'A-Z_' <<<"$target")_LINKER"
export "$linker=$compilers/${target}30-clang"

program=$(CARGO_PROFILE_DEV_DEBUG=0 cargo test --locked --package ferry-core --lib --no-run \
  --target "$target" --target-dir target/android --message-format json |
  sed -n 's/.*"executable":"\([^"]*\)".*/\1/p' | tail -1)
work=/data/local/tmp/freight-test
shared=/sdcard/freight-test
trap '"$adb" shell "rm -rf $work $shared"' EXIT
"$adb" shell "rm -rf $work $shared; mkdir -p $work $shared"
"$adb" push "$program" "$work/tests" >/dev/null
"$adb" shell "TMPDIR=$work $work/tests phone_files local"
"$adb" shell "TMPDIR=$shared $work/tests phone_files local"
