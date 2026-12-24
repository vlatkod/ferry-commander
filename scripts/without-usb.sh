#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Runs a command on a Mac, and ends every program in it that lists or opens USB devices:
#
#   scripts/without-usb.sh cargo test
#
# The tests have no code that does this. This is the second protection for the phone of
# whoever runs them, for a test that goes around the first one. The program is killed
# (signal 9) before it gets an answer. The system log says why:
#
#   /usr/bin/log show --last 5m --predicate 'sender == "Sandbox" AND eventMessage CONTAINS "iokit"'
#
# A test that starts such a program itself has to check how it ended. Otherwise it can pass.
#
# A program in an App Sandbox of its own can't be run like this. Apple's ioreg is also killed.

set -euo pipefail

[[ $# -gt 0 ]] || {
  echo "usage: $0 command" >&2
  exit 2
}

# nusb, the library below mtp-rs, asks each USB device for its "idVendor" to list it.
exec sandbox-exec -p '(version 1)
(allow default)
(deny iokit-open* (with send-signal SIGKILL))
(deny iokit-get-properties (iokit-property "idVendor") (with send-signal SIGKILL))' "$@"
