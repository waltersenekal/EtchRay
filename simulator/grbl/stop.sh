#!/usr/bin/env bash
# Stops GRBL simulator instances started from this folder.
#   ./stop.sh      stop all of them
#   ./stop.sh 3    stop only instance 3 (Grbl3.sh)
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
log_dir="/tmp/etchray-sim"

if [ "$#" -ge 1 ]; then
    number="$1"
    case "$number" in
        1|2|3|4|5) ;;
        *) echo "usage: $0 [1-5]" >&2; exit 2 ;;
    esac
    link="/tmp/etchray-grbl"
    [ "$number" -gt 1 ] && link="/tmp/etchray-grbl-$number"
    match="--link $link "
    pids="$(ps -eww -o pid=,args= | awk -v script="$here/grbl_sim.py" -v linkarg="$match" 'index($0, script) && ($2 ~ /python$/) && index($0, linkarg) { print $1 }')"
    label="GRBL $number"
    log="$log_dir/Grbl$number.log"
else
    pids="$(ps -eww -o pid=,args= | awk -v script="$here/grbl_sim.py" 'index($0, script) && ($2 ~ /python$/) { print $1 }')"
    label="GRBL simulators"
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
    left="$(ps -eww -o pid=,args= | awk -v script="$here/grbl_sim.py" -v linkarg="--link $link " 'index($0, script) && ($2 ~ /python$/) && index($0, linkarg) { print $1 }')"
else
    left="$(ps -eww -o pid=,args= | awk -v script="$here/grbl_sim.py" 'index($0, script) && ($2 ~ /python$/) { print $1 }')"
fi
if [ -n "$left" ]; then
    echo "Still running, forcing: $(echo "$left" | tr '\n' ' ')"
    kill -9 $left 2>/dev/null || true
fi
echo "Logs: $log"
