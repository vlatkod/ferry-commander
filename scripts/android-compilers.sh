#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# For other scripts, to be read with `source` in the folder of the project: sets the compilers for
# all processors of phones, because the encryption contains C code.

# Phones with 64 and 32 bits, and the emulator on Intel computers.
targets=(aarch64-linux-android armv7-linux-androideabi x86_64-linux-android)

sdk=${ANDROID_HOME:-$(sed -n 's/^sdk.dir=//p' android/local.properties 2>/dev/null || true)}
sdk=${sdk:-$HOME/Library/Android/sdk}
ndk=$(sed -n 's/.*ndkVersion = "\(.*\)"/\1/p' android/app/build.gradle.kts)
compilers=$(echo "$sdk/ndk/$ndk"/toolchains/llvm/prebuilt/*/bin)
if [[ ! -d $compilers ]]; then
  echo "Install the Android NDK $ndk first." >&2
  exit 1
fi

for target in "${targets[@]}"; do
  name=${target//-/_}
  compiler=$compilers/${target/armv7-/armv7a-}30-clang
  export "CARGO_TARGET_$(tr a-z A-Z <<<"$name")_LINKER=$compiler" "CC_$name=$compiler" \
    "AR_$name=$compilers/llvm-ar"
done
rustup target add "${targets[@]}"
