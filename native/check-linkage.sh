#!/bin/bash
set -euo pipefail
export LC_ALL=C

binary="$1/Contents/MacOS/islandcast"
map_prefix="$2"
archs=$(xcrun lipo -archs "$binary")

for arch in $archs; do
    dependencies=$(xcrun otool -arch "$arch" -L "$binary" | tail -n +2)
    symbols=$(xcrun nm -arch "$arch" --no-llvm-bc -P "$binary")
    map="${map_prefix}-${arch}.txt"
    map_entries=$(sed -E '/^# Path:/d; s@^(\[[[:space:]]*[0-9]+\][[:space:]]+).*/@\1@' "$map")
    if grep -Eiq '/(lib)?(gpui|objc2)([_.-]|[[:space:]])' <<< "$dependencies" ||
       grep -Eiq '(^|[[:space:](])([Ll]ib)?gpui[_.-]' <<< "$map_entries" ||
       grep -Eiq '(_[0-9]+gpui)([_0-9]|[[:space:]])' <<< "$symbols"; then
        echo "$arch: found GPUI or dynamically linked objc2" >&2
        exit 1
    fi
    if ! grep -Eq 'libislandcast_core[.]a\(islandcast_core[.-][^)]*[.]o\)' "$map"; then
        echo "$arch: link map is missing libislandcast_core.a facade objects" >&2
        exit 1
    fi
    for symbol in ic_abi_version ic_core_open ic_native_update ic_push_frame ic_worker_run ic_speech_open; do
        if ! grep -Eq "^_${symbol} [Tt] " <<< "$symbols" ||
           ! awk -v sym="_$symbol" '
               /^# Symbols:/ { live = 1 }
               /^# Dead Stripped Symbols:/ { live = 0 }
               live && $NF == sym { found = 1 }
               END { exit !found }
           ' "$map"; then
            echo "$arch: missing live facade symbol $symbol" >&2
            exit 1
        fi
    done
    echo "$arch: Rust facade is statically linked without GPUI"
done
