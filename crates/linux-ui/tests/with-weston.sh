#!/usr/bin/env bash
set -euo pipefail

if [[ $# -eq 0 ]]; then
  echo "usage: $0 <command> [args...]" >&2
  exit 2
fi

if ! command -v weston >/dev/null 2>&1; then
  if [[ -n "${WAYLAND_DISPLAY:-}" ]]; then
    echo "with-weston.sh: weston not found; using existing WAYLAND_DISPLAY" >&2
    exec "$@"
  fi
  echo "with-weston.sh: weston not found and WAYLAND_DISPLAY is unset" >&2
  exit 1
fi

run=$(mktemp -d)
cleanup() {
  if [[ -n "${weston_pid:-}" ]]; then
    kill "$weston_pid" 2>/dev/null || true
    wait "$weston_pid" 2>/dev/null || true
  fi
  rm -rf "$run"
}
trap cleanup EXIT
chmod 700 "$run"

export XDG_RUNTIME_DIR="$run"
export WAYLAND_DISPLAY=ic-test
export GTK_A11Y=none
export GSK_RENDERER="${GSK_RENDERER:-cairo}"

weston --backend=headless --socket="$WAYLAND_DISPLAY" --width=1600 --height=1000 --scale=2 >/dev/null 2>&1 &
weston_pid=$!

ready=0
for _ in $(seq 1 200); do
  if [[ -S "$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY" ]]; then
    ready=1
    break
  fi
  if ! kill -0 "$weston_pid" 2>/dev/null; then
    echo "with-weston.sh: weston exited before socket became ready" >&2
    exit 1
  fi
  sleep 0.05
done

if [[ "$ready" -ne 1 ]]; then
  echo "with-weston.sh: timed out waiting for weston socket" >&2
  exit 1
fi

"$@"
