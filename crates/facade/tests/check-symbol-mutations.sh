#!/usr/bin/env bash
set -euo pipefail

archive=${1:-target/debug/libislandcast_core.a}
check=$(dirname "$0")/check-symbols.sh
probe=$(mktemp -d)
mutated="$probe/libislandcast_core.a"
object="$probe/islandcast_core-symbol_probe.rcgu.o"
trap 'rm -f "$mutated" "$object"; rmdir "$probe"' EXIT

for symbol in ic_extra islandcast_extra; do
    cp "$archive" "$mutated"
    printf 'void %s(void) {}\n' "$symbol" | "${CC:-cc}" -x c -c -o "$object" -
    ar -q "$mutated" "$object"
    status=0
    report=$(bash "$check" "$mutated" 2>&1) || status=$?
    if [[ $status != 1 ]] || ! grep -Fxq -- "+$symbol" <<< "$report"; then
        printf 'Expected the checker to reject %s, got exit %s\n%s\n' "$symbol" "$status" "$report" >&2
        exit 1
    fi
    printf '%s rejected (checker exit %s)\n' "$symbol" "$status"
done
