#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Measures the Wi-Fi between a phone and this Mac, with and without encryption. It takes about
# five minutes. docs/hardware-tests.md says what to do with the result.
#
#   scripts/measure-connection.sh          # the Mac's address in the Wi-Fi is found by itself
#   scripts/measure-connection.sh 10.0.0.5
#
# The phone needs USB debugging. One program is copied to its folder for temporary files, and
# deleted in the end. It reads nothing on the phone, and sends only generated data.

set -euo pipefail
cd "$(dirname "$0")/.."

source scripts/android-compilers.sh
adb="$sdk/platform-tools/adb"
quick=()
if [[ ${1:-} == --quick ]]; then
  quick=(--quick)
  shift
fi
if [[ $("$adb" devices | grep -c 'device$') != 1 && -z ${ANDROID_SERIAL:-} ]]; then
  echo "Connect one phone with USB debugging, or choose one with ANDROID_SERIAL." >&2
  exit 1
fi
address=${1:-}
listen=$address
if [[ ${#quick[@]} != 0 ]]; then listen=0.0.0.0; fi
if [[ -z $address ]]; then
  wifi=$(networksetup -listallhardwareports | awk '/Wi-Fi/ { getline; print $2 }')
  address=$(ipconfig getifaddr "$wifi") || {
    echo "This Mac isn't on a Wi-Fi. Give its address in the network of the phone." >&2
    exit 1
  }
  listen=${listen:-$address}
fi
case $("$adb" shell getprop ro.product.cpu.abi | tr -d '\r') in
  arm64-v8a) target=aarch64-linux-android ;;
  armeabi-v7a) target=armv7-linux-androideabi ;;
  x86_64) target=x86_64-linux-android ;;
  *) echo "Unknown processor." >&2 && exit 1 ;;
esac

# Without optimising, it would measure the encryption and not the network.
build=(cargo build --locked --quiet --release --package ferry-link --example measure-connection)
"${build[@]}"
"${build[@]}" --target "$target"
folder=${CARGO_TARGET_DIR:-target}
program=/data/local/tmp/freight-measure
port=50710
ready=$(mktemp)
trap 'kill "$mac" 2>/dev/null || true; rm -f "$ready"; "$adb" shell rm -f "$program"' EXIT
"$folder/release/examples/measure-connection" mac "$listen" "$port" >"$ready" &
mac=$!
# It ends by the kill above, and the shell would report that.
disown "$mac"
# macOS checks a new program before it runs.
for ((tries = 0; tries < 60; tries++)); do
  if grep -q Ready "$ready"; then break; fi
  kill -0 "$mac" 2>/dev/null || exit 1
  sleep 0.5
done
if ! grep -q Ready "$ready"; then
  echo "The program on this Mac didn't start." >&2
  exit 1
fi
"$adb" push "$folder/$target/release/examples/measure-connection" "$program" >/dev/null
echo "$("$adb" shell getprop ro.product.manufacturer) $("$adb" shell getprop ro.product.model)," \
  "Android $("$adb" shell getprop ro.build.version.release)" | tr -d '\r'
"$adb" shell "$program phone $address $port ${quick[*]:-}"
echo "adb is still running, and can disturb Freight Commander over a cable. Stop it with: $adb kill-server" >&2
