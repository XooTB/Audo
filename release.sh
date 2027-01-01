#!/bin/sh
# Makes the next version: sh release.sh 0.2.0 ["What is new, for the people who use it"]
# Sets the version of all apps, commits and tags it. Nothing is published until you push, as it says at the end.
# Without a text, the notes list the commits since the version before.
set -eu
cd "$(dirname "$0")"
stop() { echo "$1" >&2; exit 1; }

now=$(sed -n 's/^version = "\([0-9.]*\)".*/\1/p' Cargo.toml)
last=$(git describe --tags --abbrev=0 --match 'v*' 2>/dev/null || true)
new=${1:-}
[ -n "$new" ] || stop "Which version? Cargo.toml says $now, the last release is ${last:-none}. For example: sh release.sh 0.2.0"
# Android counts versions with two digits for each part.
printf '%s\n' "$new" | grep -qxE '(0|[1-9][0-9]?)(\.(0|[1-9][0-9]?)){2}' || stop "$new isn't a version like 0.2.0, with parts up to 99"
[ "$(git branch --show-current)" = main ] || stop "Releases are made on main"
[ -z "$(git status --porcelain)" ] || stop "There are changes that aren't committed"
if [ -n "$last" ]; then
    [ "v$new" != "$last" ] && [ "$(printf '%s\n' "${last#v}" "$new" | sort -V | tail -1)" = "$new" ] || stop "$new isn't newer than $last"
fi
if secrets=$(gh secret list -R XooTB/Audo 2>/dev/null); then
    for name in ANDROID_KEY ANDROID_KEY_PASSWORD; do
        printf '%s\n' "$secrets" | grep -q "^${name}[[:space:]]" || stop "GitHub can't sign the Android app yet. Run first: sh android/key.sh"
    done
fi

notes=${2:-}
if [ -z "$notes" ]; then
    notes="The first beta."
    [ -z "$last" ] || notes=$(git log --reverse --no-merges --format='- %s' "$last..HEAD")
fi
[ -n "$notes" ] || stop "Nothing has changed since $last"

info=linux/data/dev.audo.Audo.metainfo.xml
trap 'git checkout -q HEAD -- Cargo.toml Cargo.lock $info' EXIT
sed -i "s/^version = \"$now\"/version = \"$new\"/" Cargo.toml
cargo update --quiet --offline --workspace
sed -i "s|^  <releases>\$|&\n    <release version=\"$new\" date=\"$(date +%F)\" type=\"development\"/>|" $info
grep -q "version=\"$new\"" $info || stop "$info has no list of releases"
git commit -q -m "Release $new" -- Cargo.toml Cargo.lock $info
trap - EXIT
git tag -a --cleanup=whitespace -m "$notes" "v$new" || { git reset -q --keep HEAD~1; exit 1; }

printf 'Version %s is ready, with these notes:\n\n%s\n\nTo publish it:  git push --atomic origin main v%s\nTo undo it:     git tag -d v%s && git reset --keep HEAD~1\n' "$new" "$notes" "$new" "$new"
