#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Checks that the core compiles for Android, and that nothing for USB is in it there.

set -euo pipefail
cd "$(dirname "$0")/.."

# Phones with 64 and 32 bits, and the emulator on Intel computers.
targets=(aarch64-linux-android armv7-linux-androideabi x86_64-linux-android)
rustup target add "${targets[@]}"

for target in "${targets[@]}"; do
  cargo clippy --locked --package ferry-core --lib --target "$target" -- -D warnings
  packages=$(cargo tree --locked --package ferry-core --edges normal --prefix none --target "$target")
  # Makes sure that the next check looks at the right list.
  grep -q "^ferry-core " <<<"$packages"
  if grep -E "^(mtp-rs|nusb) " <<<"$packages"; then
    echo "The core for $target contains code for USB." >&2
    exit 1
  fi
done
