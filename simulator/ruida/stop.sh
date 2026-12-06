#!/usr/bin/env bash
# Stops Ruida simulator instances started from this folder.
#   ./stop.sh      stop all of them
#   ./stop.sh 3    stop only instance 3 (Ruida3.sh)
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
log_dir="/tmp/etchray-sim"

if [ "$#" -ge 1 ]; then
    number="$1"
    case "$number" in
        1|2|3|4|5) ;;
        *) echo "usage: $0 [1-5]" >&2; exit 2 ;;
    esac
    host="--host 127.0.0.$number "
    pids="$(ps -eww -o pid=,args= | awk -v script="$here/ruida_sim.py" -v host="$host" 'index($0, script) && ($2 ~ /python$/) && index($0, host) { print $1 }')"
    label="Ruida $number"
    log="$log_dir/Ruida$number.log"
else
    pids="$(ps -eww -o pid=,args= | awk -v script="$here/ruida_sim.py" 'index($0, script) && ($2 ~ /python$/) { print $1 }')"
    label="Ruida simulators"
    log="$log_dir"
fi

if [ -z "$pids" ]; then
    echo "No $label running."
    echo "Logs: $log"
    exit 0
fi

echo "Stopping $label (PID $(echo "$pids" | tr '\n' ' '))"
kill $pids 2>/dev/null || true
sleep 0.5

if [ "$#" -ge 1 ]; then
    left="$(ps -eww -o pid=,args= | awk -v script="$here/ruida_sim.py" -v host="--host 127.0.0.$number " 'index($0, script) && ($2 ~ /python$/) && index($0, host) { print $1 }')"
else
    left="$(ps -eww -o pid=,args= | awk -v script="$here/ruida_sim.py" 'index($0, script) && ($2 ~ /python$/) { print $1 }')"
fi
if [ -n "$left" ]; then
    echo "Still running, forcing: $(echo "$left" | tr '\n' ' ')"
    kill -9 $left 2>/dev/null || true
fi
echo "Logs: $log"
