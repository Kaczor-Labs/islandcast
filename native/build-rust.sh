#!/bin/bash
set -euo pipefail

# Cargo tracks Rust inputs on each Xcode build, including new or removed source files.
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PROJECT_TEMP_DIR/cargo}"
cd "$SRCROOT/.."

case "$CONFIGURATION" in
    Debug) profile=dev ;;
    Release) profile=release ;;
    *) echo "Unsupported configuration: $CONFIGURATION" >&2; exit 1 ;;
esac
archives=()
for arch in $ARCHS; do
    case "$arch" in
        arm64) target=aarch64-apple-darwin ;;
        x86_64) target=x86_64-apple-darwin ;;
        *) echo "Unsupported Rust architecture: $arch" >&2; exit 1 ;;
    esac
    cargo_command=(cargo)
    if command -v cargo-gc >/dev/null; then cargo_command+=(gc); fi
    "${cargo_command[@]}" build --locked -p islandcast-facade --target "$target" --profile "$profile"
    directory=$profile
    if [[ $profile == dev ]]; then directory=debug; fi
    archives+=("$CARGO_TARGET_DIR/$target/$directory/libislandcast_core.a")
done
output="$SCRIPT_OUTPUT_FILE_0"
mkdir -p "$(dirname "$output")"
temporary=$(mktemp "${output}.XXXXXX")
trap 'rm -f "$temporary"' EXIT
xcrun lipo -create "${archives[@]}" -output "$temporary"
if ! cmp -s "$temporary" "$output"; then
    mv -f "$temporary" "$output"
fi
