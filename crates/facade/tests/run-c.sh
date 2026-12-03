#!/usr/bin/env bash
set -euo pipefail

archive=${1:-target/debug/libislandcast_core.a}
consumer=${2:-target/debug/facade-c-test}
facade=$(cd "$(dirname "$0")/.." && pwd)
flags=(-std=c11 -Wall -Wextra -Werror)
if [[ ${IC_ASAN:-0} == 1 ]]; then
    flags+=(-fsanitize=address -fno-omit-frame-pointer)
fi
case $(uname -s) in
    Linux) flags+=(-ldl -lpthread -lm) ;;
    # The C consumer does not call the macOS speech services in the archive.
    Darwin) flags+=(-Wl,-dead_strip) ;;
esac

"${CC:-cc}" -I "$facade/include" \
    "$facade/tests/consumer.c" "$archive" "${flags[@]}" -o "$consumer"
"$consumer"
