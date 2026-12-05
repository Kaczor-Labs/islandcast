#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <output-dir>" >&2
  exit 2
fi

out=$1
run=$(mktemp -d)
trap 'kill "${weston:-}" 2>/dev/null || true; rm -rf "$run"' EXIT
chmod 700 "$run"

export XDG_RUNTIME_DIR="$run"
export XDG_CONFIG_HOME="$run/config"
export HOME="$run/home"
mkdir -p "$XDG_CONFIG_HOME" "$HOME" "$out"

export GSK_RENDERER=cairo
export GTK_A11Y=none
export LC_ALL=C.UTF-8
export TZ=UTC
export WAYLAND_DISPLAY=ic-shots

weston --backend=headless --socket="$WAYLAND_DISPLAY" --width=1600 --height=1000 --scale=2 &
weston=$!

until [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; do
  kill -0 "$weston"
done

cargo run --locked -p islandcast-linux-ui --features gtk --example shots -- "$out"
