#!/usr/bin/env bash
# Run a command against a private, headless display so GTK tests never touch the
# real desktop session (no windows popping up, no clipboard writes).
# Uses xvfb-run when available (CI), otherwise a throwaway gtk4-broadwayd.
set -euo pipefail

if [ "$#" -eq 0 ]; then
    echo "Usage: scripts/headless.sh <command> [args...]" >&2
    exit 2
fi

export BUBBLEGUM_HEADLESS_TEST=1
export GSK_RENDERER=cairo
export GTK_A11Y=none
# Any GTK critical warning fails the test run instead of scrolling by.
export G_DEBUG=fatal-criticals
unset WAYLAND_DISPLAY

if command -v xvfb-run >/dev/null 2>&1; then
    export GDK_BACKEND=x11
    exec xvfb-run --auto-servernum --server-args="-screen 0 1280x1024x24" "$@"
fi

if ! command -v gtk4-broadwayd >/dev/null 2>&1; then
    echo "error: need xvfb-run or gtk4-broadwayd for headless GTK tests" >&2
    exit 1
fi

# Find a free broadway display number.
num=$(( (RANDOM % 500) + 100 ))
while [ -e "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/broadway$((num + 1)).socket" ]; do
    num=$((num + 1))
done

gtk4-broadwayd ":$num" >/dev/null 2>&1 &
broadway_pid=$!
trap 'kill "$broadway_pid" 2>/dev/null || true' EXIT
for _ in $(seq 1 50); do
    [ -e "${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/broadway$((num + 1)).socket" ] && break
    sleep 0.1
done

export GDK_BACKEND=broadway
export BROADWAY_DISPLAY=":$num"
unset DISPLAY
"$@"
