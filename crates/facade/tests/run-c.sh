#!/usr/bin/env bash
set -euo pipefail

archive=${1:-target/debug/libislandcast_core.a}
consumer=${2:-target/debug/facade-c-test}
facade=$(cd "$(dirname "$0")/.." && pwd)
flags=(-std=c11 -Wall -Wextra -Werror)
if [[ ${IC_ASAN:-0} == 1 ]]; then
    flags+=(-fsanitize=address -fno-omit-frame-pointer)
fi
if [[ $(uname -s) == Linux ]]; then
    flags+=(-ldl -lpthread -lm)
else
    flags+=(-Wl,-dead_strip -lAppleArchive)
    for framework in AppKit Foundation ApplicationServices Carbon ColorSync CoreAudio CoreFoundation CoreGraphics IOKit QuartzCore; do
        flags+=(-framework "$framework")
    done
fi

"${CC:-cc}" -I "$facade/include" \
    "$facade/tests/consumer.c" "$archive" "${flags[@]}" -o "$consumer"
"$consumer"
