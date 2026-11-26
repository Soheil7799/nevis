#!/usr/bin/env bash
# A picture of a test window, in a headless gamescope of its own (never on the desktop).
# Usage: shot.sh out.png [env VAR=value...] -- command [args...]
set -euo pipefail
out=$1; shift
envs=()
while [[ $# -gt 0 && $1 != -- ]]; do envs+=("$1"); shift; done
shift
gamescope --backend headless --expose-wayland -W 900 -H 1000 -w 900 -h 1000 -r 60 -- \
  env NEVIS_APP_ID=dev.shirvani.NevisLook "${envs[@]}" "$@" &
pid=$!
sleep "${SHOT_WAIT:-4}"
display=$(ls -t "/run/user/$(id -u)" | grep -E '^gamescope-[0-9]+$' | head -1)
GAMESCOPE_WAYLAND_DISPLAY=$display gamescopectl screenshot "$out" >/dev/null 2>&1 || true
sleep 1
kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
ls -la "$out"
