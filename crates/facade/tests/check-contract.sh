#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/../../.."
lock_pins=$(awk -F '"' '
    $1 == "name = " { name = $2 }
    $1 == "version = " && (name == "libsqlite3-sys" || name == "rusqlite") { print name, $2 }
' Cargo.lock)
expected=$'libsqlite3-sys 0.40.0\nrusqlite 0.43.0'
diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$lock_pins")
features=$(cargo tree --locked -p islandcast-facade -e features -i libsqlite3-sys)
grep -Fq 'libsqlite3-sys feature "bundled"' <<< "$features"

# ABI edits must update this contract and raise IC_ABI_VERSION in Rust and C.
cd crates/facade
shasum -a 256 -c tests/header.sha256
