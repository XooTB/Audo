#!/bin/sh
# Starts the server, with a running backup if one is set up. An empty disk is filled from the backup first.
set -eu
# A volume belongs to root when it is new.
if [ "$(id -u)" = 0 ]; then
    chown audo "$(dirname "$AUDO_DB")"
    exec setpriv --reuid audo --regid audo --clear-groups sh "$0"
fi
if [ -z "${BACKUP_BUCKET:-}" ]; then
    exec audo-server
fi
if [ ! -e "$AUDO_DB" ]; then
    # Under another name until it is ready, in case this is interrupted.
    new=$AUDO_DB.restoring
    rm -f -- "$new" "$new-wal" "$new-shm"
    litestream restore -if-replica-exists -o "$new" "$AUDO_DB"
    if [ -e "$new" ]; then
        AUDO_DB=$new audo-server restored # devices then send again what the backup may have missed
        mv -- "$new" "$AUDO_DB"
    fi
fi
exec litestream replicate -exec audo-server
