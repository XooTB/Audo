#!/bin/sh
# Runs a command with a throwaway Postgres beside it, which is gone afterwards:
#   sh server/test-db.sh cargo test
# Needs initdb and pg_ctl, from PG_BIN, the PATH or an unpacked package in ~/.cache/audo-postgres.
set -eu
for bin in "${PG_BIN:-}" "$(dirname "$(command -v initdb || echo /none/x)")" /usr/lib/postgresql/*/bin "$HOME/.cache/audo-postgres/usr/bin"; do
    [ -x "$bin/initdb" ] && break
done
[ -x "$bin/initdb" ] || { echo "Postgres is missing: initdb isn't in PG_BIN, the PATH or ~/.cache/audo-postgres" >&2; exit 1; }
dir=$(mktemp -d "${TMPDIR:-/tmp}/audo-db.XXXXXX")
trap '"$bin/pg_ctl" -D "$dir/data" -m immediate stop >/dev/null 2>&1 || true; rm -rf -- "$dir"' EXIT
trap 'exit 130' INT TERM HUP
"$bin/initdb" -D "$dir/data" -U postgres -A trust --no-sync --locale=C -E UTF8 >"$dir/log"
# Only reachable through a file in its own folder. It never waits for the disk, as nothing here is kept.
options="-k $dir -c listen_addresses='' -c fsync=off -c synchronous_commit=off -c full_page_writes=off -c max_connections=600"
"$bin/pg_ctl" -D "$dir/data" -o "$options" -l "$dir/log" -w start >/dev/null || { cat "$dir/log" >&2; exit 1; }
AUDO_TEST_DB="host=$dir user=postgres" "$@"
