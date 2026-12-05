#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <output-dir>" >&2
  exit 2
fi

out=$1
dir=$(cd "$(dirname "$0")" && pwd)
run=$(mktemp -d)
trap 'rm -rf "$run"' EXIT
chmod 700 "$run"

export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export XDG_CONFIG_HOME="$run/config"
export HOME="$run/home"
mkdir -p "$XDG_CONFIG_HOME" "$HOME" "$out"

export GSK_RENDERER=cairo
export GTK_A11Y=none
export LC_ALL=C.UTF-8
export TZ=UTC

bash "$dir/with-weston.sh" \
  cargo run --locked -p islandcast-linux-ui --features gtk --example shots -- "$out"
