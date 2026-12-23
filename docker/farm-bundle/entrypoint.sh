#!/bin/sh
# Container entrypoint: make the data volume usable, then run as the service user.
#
# A fresh named volume is created root-owned by Docker, while the server runs as uid 1000. Only
# the directory itself is handed over: everything inside is created by the server and already
# belongs to it. Bind-mounted data written by its host owner is left alone.
set -eu

if [ -d /data ]; then
    if ! setpriv --reuid=etchray --regid=etchray --init-groups test -w /data; then
        chown etchray:etchray /data
    fi
fi

exec setpriv --reuid=etchray --regid=etchray --init-groups /usr/local/bin/etchrayd "$@"
