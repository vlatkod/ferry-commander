#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Measures copies with the real apps: the terminal app here, and the Android app on the phone.
# docs/hardware-tests.md says what to do with the result.
#
#   scripts/measure-copies.sh "Pixel 9 Pro" photos     2,000 files of 4 MB
#   scripts/measure-copies.sh "Pixel 9 Pro" large      one file of 4.5 GB
#   scripts/measure-copies.sh "Pixel 9 Pro" long       five files of 4 GB
#   scripts/measure-copies.sh "Pixel 9 Pro" small      10,000 files of 100 kB
#
# It makes files with random content, copies them to a new folder on the phone and back, and
# compares them. FREIGHT is the terminal app to use, if it isn't the installed one.

set -euo pipefail

freight=${FREIGHT:-freight}
phone=${1:-}
case ${2:-} in
  photos) count=2000 kilobytes=4000 ;;
  large) count=1 kilobytes=4500000 ;;
  long) count=5 kilobytes=4000000 ;;
  small) count=10000 kilobytes=100 ;;
  # To see whether it works at all.
  quick) count=3 kilobytes=100 ;;
  *) phone='' ;;
esac
if [[ -z $phone ]]; then
  sed -n 's/^#   //p' "$0" >&2
  exit 2
fi

work=$(mktemp -d "${TMPDIR:-/tmp}/freight-measure.XXXXXX")
name=$(basename "$work")
is_on_phone=''
clean() {
  rm -rf "$work"
  if [[ -n $is_on_phone ]]; then
    echo "Now delete the folder $name in Download on the phone." >&2
  fi
}
trap clean EXIT
total=$((count * kilobytes))
# The files, their copies, and a little more.
free=$(df -k "$work" | awk 'END { print $4 }')
if ((free < total * 2 + 5000000)); then
  echo "This needs $((total * 2 / 1000000 + 5)) GB of free space on this Mac." >&2
  exit 1
fi

echo "Making $count files…" >&2
mkdir "$work/$name" "$work/back"
for ((number = 1; number <= count; number++)); do
  dd if=/dev/urandom of="$work/$name/$(printf 'IMG_%05d.jpg' "$number")" \
    bs=100000 count=$((kilobytes / 100)) 2>"$work/problem" || {
    cat "$work/problem" >&2
    exit 1
  }
done

# Prints how long a copy took. If the connection is lost, the command and this script end.
measure() {
  local what=$1 start=$SECONDS
  shift
  # The Mac must not sleep, and the phone may take a while to connect.
  caffeinate -i "$freight" "$@" --wait >/dev/null
  local time=$((SECONDS - start))
  # Whole seconds, so short copies have no speed.
  if ((time < 5)); then time=0; fi
  awk -v what="$what" -v time="$time" -v size="$total" 'BEGIN {
    if (time) printf "| %s | %d s | %.1f |\n", what, time, size / 1000 / time
    else printf "| %s | under 5 s | |\n", what
  }'
}

echo "Files: $count of $((kilobytes / 1000)).$((kilobytes % 1000 / 100)) MB"
echo "| What | Time | MB/s |"
echo "|---|---|---|"
is_on_phone=yes
measure "Mac to phone" push "$work/$name" "$phone:/Download"
measure "Phone to Mac" pull "$phone:/Download/$name" "$work/back"
diff -r "$work/$name" "$work/back/$name" >/dev/null || {
  echo "The copies are not the same as the originals." >&2
  exit 1
}
echo "All files are the same as before." >&2
