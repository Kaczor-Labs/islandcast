#!/usr/bin/env bash
set -euo pipefail

archive=${1:-target/debug/libislandcast_core.a}
if [[ ${archive##*/} != libislandcast_core.a || ! -f $archive ]]; then
    echo "Expected a static archive named libislandcast_core.a: $archive" >&2
    exit 1
fi

expected=$(cat <<'SYMBOLS'
ic_abi_version
ic_buf_free
ic_call
ic_chord_decide
ic_core_close
ic_core_open
ic_drain
ic_gesture_decide
SYMBOLS
)
if [[ $(uname -s) == Darwin ]]; then
    # Inspect the native archive members without reading Rust's embedded bitcode.
    nm_flags=(--no-llvm-bc -gU -P)
    macho=1
else
    nm_flags=(--defined-only --extern-only --format=posix)
    macho=0
fi
actual=$(nm "${nm_flags[@]}" "$archive" | awk -v macho="$macho" '
    NF >= 3 {
        if (macho) sub(/^_/, "", $1)
        if ($1 ~ /^ic_/) print $1
    }
' | LC_ALL=C sort)
diff -u <(printf '%s\n' "$expected") <(printf '%s\n' "$actual")
