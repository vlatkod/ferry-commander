#!/bin/bash
# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

# Lets libFuzzer look for input that breaks the code that reads messages.
#
#   scripts/fuzz.sh [seconds]    60 if left out
#
# What it finds is written to messages/fuzz/artifacts/. To repeat it, call the program that it
# names with that file. Every find also becomes a test in messages/src/tests.rs.

set -euo pipefail
cd "$(dirname "$0")/../messages/fuzz"

# What cargo-fuzz does, without installing it and without an unstable compiler. The code has no
# "unsafe", so there is nothing for the sanitizers to find.
export RUSTFLAGS="--cfg fuzzing -Cpasses=sancov-module \
  -Cllvm-args=-sanitizer-coverage-level=4 \
  -Cllvm-args=-sanitizer-coverage-inline-8bit-counters \
  -Cllvm-args=-sanitizer-coverage-pc-table \
  -Cllvm-args=-sanitizer-coverage-trace-compares -Ccodegen-units=1"
host=$(rustc -vV | sed -n 's/^host: //p')
mkdir -p artifacts corpus
# With a target, build scripts don't get these flags.
cargo build --locked --release --target "$host"
# Starts with one of every message.
python3 -I - <<'EOF'
import pathlib
for number, line in enumerate(pathlib.Path("../tests/version-1.txt").read_text().splitlines()):
    side, _, text = line.partition(" ")
    if side != "hello":
        body = bytes.fromhex(text)
        pathlib.Path(f"corpus/start-{number}").write_bytes(b"\x08" + len(body).to_bytes(4, "big") + body)
EOF
status=0
"target/$host/release/messages" corpus -max_total_time="${1:-60}" -max_len=4096 \
  -rss_limit_mb=512 -timeout=5 -artifact_prefix=artifacts/ -print_final_stats=1 || status=$?
if [[ $status != 0 ]]; then
  # On GitHub, the files are gone afterwards. To get one back: base64 -d
  for find in artifacts/*; do
    [[ -f $find ]] || continue
    echo "$find:"
    base64 <"$find"
  done
fi
exit "$status"
