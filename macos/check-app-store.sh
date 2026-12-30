#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Looks for "Fix Connection" in the App Store version, and compares what both versions may do and
# what they say about the local network.
#
#   macos/check-app-store.sh <App Store app> <Homebrew app>
#
# This proves that the app has none of the names, texts and paths below, and doesn't link
# the usual ways to end another process: signals, starting a tool such as killall, and
# NSRunningApplication. It doesn't prove that there is no other way. The Rust library, for
# example, can look up a function by its name (dlsym). What protects people in the end is
# the App Sandbox.

set -euo pipefail

fail() {
  echo "error: $1" >&2
  exit 1
}

[[ $# == 2 ]] || fail "usage: $0 <App Store app> <Homebrew app>"
app_store=$1
homebrew=$2
# The bash of macOS goes on after a failed [[ … ]], also with "set -e".
for app in "$app_store" "$homebrew"; do
  [[ -f "$app/Contents/MacOS/Freight Commander" ]] || fail "there is no app at $app."
done

# Whether a file in the app has this text. Names of functions and types are in there too.
contains() {
  local result=0
  LC_ALL=C grep -rqF -e "$2" "$1" || result=$?
  ((result < 2)) || fail "$1 can't be read."
  return "$result"
}

# The functions and classes that the program takes from macOS, one per line.
imports() {
  nm -u "$1/Contents/MacOS/Freight Commander" | sed 's/^ *//' | sort -u
}

result=0
wrong() {
  echo "error: $1" >&2
  result=1
}

# The Homebrew version has to contain each of these. Otherwise it is called differently by
# now, and looking for it proves nothing.
for text in \
  FixConnection "Fix Connection" "macOS service" ptpcamerad UsbExclusiveOwner \
  proc_signal_with_audittoken SecCodeCopyGuestWithAttributes task_name_for_pid
do
  contains "$homebrew" "$text" || wrong "the Homebrew version doesn't contain \"$text\". Correct this script."
  if contains "$app_store" "$text"; then wrong "the App Store version contains \"$text\"."; fi
done
if contains "$app_store" forceTerminate; then wrong "the App Store version contains \"forceTerminate\"."; fi

store_imports=$(imports "$app_store") || fail "nm can't read the App Store version."
homebrew_imports=$(imports "$homebrew") || fail "nm can't read the Homebrew version."
class='_OBJC_CLASS_$_'
grep -qxF "${class}NSRunningApplication" <<<"$homebrew_imports" ||
  wrong "nm doesn't list what the Homebrew version uses. Correct this script."
for name in \
  _kill _killpg _proc_signal_with_audittoken _proc_terminate _proc_terminate_with_audittoken \
  _posix_spawn _posix_spawnp _execve _system "${class}NSTask" "${class}NSRunningApplication"
do
  if grep -qxF -- "$name" <<<"$store_imports"; then wrong "the App Store version uses $name."; fi
done

# What the App Sandbox lets the app do. Anything more needs a reason, and a line here.
expected="com.apple.security.app-sandbox
com.apple.security.device.usb
com.apple.security.files.user-selected.read-write
com.apple.security.network.client
com.apple.security.network.server"
# The names of the entitlements that are switched on, one per line. Everything else makes this
# fail, so that a value of another kind isn't overlooked.
rights() {
  python3 -I -c '
import plistlib, sys
data = sys.stdin.buffer.read()
for name, value in sorted((plistlib.loads(data) if data else {}).items()):
    # Apple adds these to every app with a profile, and Xcode the last one to test builds.
    if name in ("com.apple.application-identifier", "com.apple.developer.team-identifier",
                "com.apple.security.get-task-allow"):
        continue
    if value is not True:
        sys.exit(f"{name} is {value!r}")
    print(name)'
}
project=$(rights <"$(dirname "$0")/Config/AppStore.entitlements") || fail "the entitlements can't be read."
[[ $project == "$expected" ]] || wrong "AppStore.entitlements isn't the list in this script."
is_signed() { codesign --verify "$1" 2>/dev/null; }
# Test builds aren't signed, and then they have none.
if is_signed "$app_store"; then
  found=$(codesign --display --entitlements - --xml "$app_store" 2>/dev/null | rights) ||
    fail "the entitlements of the App Store version can't be read."
  [[ $found == "$expected" ]] || wrong "the App Store version may do this: $found"
fi
if is_signed "$homebrew"; then
  found=$(codesign --display --entitlements - --xml "$homebrew" 2>/dev/null | rights) ||
    fail "the entitlements of the Homebrew version can't be read."
  [[ -z $found ]] || wrong "the Homebrew version should need no entitlements, but has: $found"
fi

# Without the first two, macOS refuses the local network. Without the texts, it asks in English.
reason=NSLocalNetworkUsageDescription
for app in "$app_store" "$homebrew"; do
  contents="$app/Contents"
  services=$(plutil -extract NSBonjourServices json -o - "$contents/Info.plist" 2>/dev/null) || services=
  [[ $services == '["_freightcmdr._tcp"]' ]] || wrong "$app lists other Bonjour services: $services"
  plutil -extract $reason raw "$contents/Info.plist" >/dev/null 2>&1 || wrong "$app doesn't say why it needs the network."
  for folder in "$contents"/Resources/*.lproj; do
    plutil -extract $reason raw "$folder/InfoPlist.strings" >/dev/null 2>&1 ||
      wrong "$(basename "$folder") doesn't say why the app needs the network."
  done
done
exit $result
