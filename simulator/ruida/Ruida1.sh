#!/usr/bin/env bash
# Ruida simulator instance 1.
# Extra arguments are passed through, e.g. ./Ruida1.sh --verbose
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
self="$here/$(basename "${BASH_SOURCE[0]}")"

# If not running in a terminal (e.g. double-clicked), re-launch in a new one.
if [ ! -t 1 ] && [ -z "${RUIDA_IN_TERM:-}" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
    export RUIDA_IN_TERM=1
    # Quote args safely for the inner shell; keep the window open afterwards.
    cmd="$(printf '%q ' "$self" "$@"); echo; read -rp 'Finished. Press Enter to close...'"
    if   command -v gnome-terminal >/dev/null; then exec gnome-terminal -- bash -c "$cmd"
    elif command -v konsole        >/dev/null; then exec konsole -e bash -c "$cmd"
    elif command -v xfce4-terminal >/dev/null; then exec xfce4-terminal -e "bash -c $(printf '%q' "$cmd")"
    elif command -v kitty          >/dev/null; then exec kitty bash -c "$cmd"
    elif command -v alacritty      >/dev/null; then exec alacritty -e bash -c "$cmd"
    elif command -v x-terminal-emulator >/dev/null; then exec x-terminal-emulator -e bash -c "$cmd"
    elif command -v xterm          >/dev/null; then exec xterm -e bash -c "$cmd"
    fi
    # No terminal emulator found: fall through and run with logging only.
fi

# Single instance: this number always owns its loopback address and port.
existing="$(ps -eww -o pid=,args= | awk -v script="$here/ruida_sim.py" -v host="--host 127.0.0.1 " 'index($0, script) && ($2 ~ /python$/) && index($0, host) { print $1 }')"
if [ -n "$existing" ]; then
    echo "Ruida 1 is already running (PID $existing)." >&2
    echo "Stop it with ./stop.sh 1 first." >&2
    exit 1
fi

# Keep a log even when started without a terminal (for example by double-clicking).
# In a terminal the output is shown live *and* appended to the log.
log_dir="/tmp/etchray-sim"
mkdir -p "$log_dir"
log="$log_dir/Ruida1.log"
if [ -t 1 ]; then
    exec > >(tee -a "$log") 2>&1
else
    exec >> "$log" 2>&1
fi

exec "$here/run.sh" --host 127.0.0.1 --name "Ruida 1" "$@"
