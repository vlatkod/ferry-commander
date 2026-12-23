#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Makes sure that the App Store version has nothing of "Fix Connection": no code, no
# text and no call that could stop another process.
#
#   macos/check-app-store.sh <App Store Tether.app> <Homebrew Tether.app>
#
# The Homebrew version has to contain every one of these. Otherwise the search would
# look for something that is called differently by now, and prove nothing.

set -euo pipefail

app_store=$1
homebrew=$2

# Whether a file in the app has this text. Names of functions and types are in there too.
contains() {
  LC_ALL=C grep -rqF -e "$2" "$1"
}

# The program itself, so that a wrong path can't pass.
[[ -f $app_store/Contents/MacOS/Tether && -f $homebrew/Contents/MacOS/Tether ]]

result=0
for text in \
  FixConnection "Fix Connection" "macOS service" /usr/libexec/ptpcamerad com.apple.ptpcamerad \
  UsbExclusiveOwner proc_signal_with_audittoken SecCodeCopyGuestWithAttributes task_name_for_pid
do
  if ! contains "$homebrew" "$text"; then
    echo "error: the Homebrew version doesn't contain \"$text\". Correct this script." >&2
    result=1
  fi
  if contains "$app_store" "$text"; then
    echo "error: the App Store version contains \"$text\"." >&2
    result=1
  fi
done
exit $result
