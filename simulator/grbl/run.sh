#!/usr/bin/env bash
# Creates a private virtual environment, installs requirements.txt, then runs the simulator.
# Any arguments are passed through, e.g. ./run.sh --link /tmp/etchray-grbl --name "GRBL 2".
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
python="${PYTHON:-python3}"

if ! command -v "$python" >/dev/null 2>&1; then
    echo "error: $python not found; install Python 3.10+ or set PYTHON to the interpreter" >&2
    exit 1
fi

if [ ! -x "$here/.venv/bin/python" ]; then
    echo "Creating $here/.venv ..."
    "$python" -m venv "$here/.venv"
fi

# shellcheck disable=SC1091
source "$here/.venv/bin/activate"
python -m pip install --disable-pip-version-check --quiet -r "$here/requirements.txt"

exec python "$here/grbl_sim.py" "$@"
