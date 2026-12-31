#!/bin/sh
# Installs the built app, by default for this user only:
#   cargo build --release -p audo-linux && sh linux/install.sh
# To take it off again: sh linux/install.sh remove
set -eu
prefix=${PREFIX:-$HOME/.local}
built=${CARGO_TARGET_DIR:-target}/release/audo
id=dev.audo.Audo
cd "$(dirname "$0")/.."

put() { # source, target, mode
    case ${action:-install} in
        remove) rm -f -- "$prefix/$2" ;;
        *) install -Dm"$3" -- "$1" "$prefix/$2" ;;
    esac
}
action=${1:-install}
put "$built" bin/audo 755
put linux/data/$id.desktop share/applications/$id.desktop 644
put linux/data/$id.metainfo.xml share/metainfo/$id.metainfo.xml 644
put linux/data/$id.svg share/icons/hicolor/scalable/apps/$id.svg 644
