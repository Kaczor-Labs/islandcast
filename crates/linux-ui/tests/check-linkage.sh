#!/usr/bin/env bash
set -euo pipefail

if [[ $# -ne 1 ]]; then
  echo "usage: $0 <islandcast-ui-binary>" >&2
  exit 2
fi

bin=$1

needed=$(readelf -d "$bin" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')
grep -qx 'libgtk4-layer-shell.so.0' <<<"$needed"
! grep -q '^libwayland-client' <<<"$needed"

order=$(LD_DEBUG=libs "$bin" --version 2>&1 | sed -n 's/.*find library=\(lib[a-z0-9-]*\).*/\1/p')
ls_line=$(grep -n -m1 '^libgtk4-layer-shell$' <<<"$order" | cut -d: -f1)
wl_line=$(grep -n -m1 '^libwayland-client$' <<<"$order" | cut -d: -f1)
if [[ -z $ls_line || -z $wl_line || $ls_line -ge $wl_line ]]; then
  echo "check-linkage: expected libgtk4-layer-shell ($ls_line) before libwayland-client ($wl_line)" >&2
  exit 1
fi

tree=${CHECK_LINKAGE_TREE:-$(cargo tree --locked -p islandcast-linux-ui --features gtk -e features)}
forbidden=$(grep -E 'wayland-backend feature "client_system"|wayland-sys feature "|wayland-client feature "system"|gdk4-wayland feature "wayland_crate"' <<<"$tree" | grep -Fv 'wayland-sys feature "default"' || true)
if [[ -n $forbidden ]]; then
  echo "check-linkage: forbidden C-Wayland feature enabled in dependency graph:" >&2
  echo "$forbidden" >&2
  exit 1
fi

echo "check-linkage: OK ($bin)"
