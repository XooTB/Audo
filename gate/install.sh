#!/bin/sh
# Sets up the commit gate: a repository under its own system account that only accepts
# commits passing .githooks/check, and is the only thing allowed to publish to GitHub.
# Safe to run again, for example to update the check or add the GitHub address.
#
#   sudo sh gate/install.sh [git@github.com:OWNER/REPO.git]
set -eu
[ "$(id -u)" = 0 ] && [ -n "${SUDO_USER:-}" ] || { echo "Run this with sudo from your own account." >&2; exit 1; }

src=$(dirname "$(realpath "$0")")
home=/var/lib/audogate
repo=$home/audo.git
hooks=/usr/local/lib/audogate
as_gate() { sudo -H -u audogate "$@"; }

id audogate >/dev/null 2>&1 || useradd --system --user-group --home-dir "$home" --shell /usr/bin/nologin audogate
install -d -o audogate -g audogate -m 755 "$home"
install -d -o root -g root -m 755 "$hooks"
install -o root -g root -m 755 "$src/../.githooks/check" "$src/pre-receive" "$src/post-receive" "$hooks/"

cd "$home"
[ -d "$repo" ] || as_gate git init --quiet --bare --initial-branch=main "$repo"
as_gate git -C "$repo" config core.hooksPath "$hooks"

# The owner's account may push to and fetch from the gate, and nothing else.
rule=$(mktemp)
echo "$SUDO_USER ALL=(audogate) NOPASSWD: /usr/bin/git-receive-pack $repo, /usr/bin/git-upload-pack $repo" > "$rule"
visudo -cqf "$rule"
install -o root -g root -m 440 "$rule" /etc/sudoers.d/audogate
rm "$rule"

if [ -n "${1:-}" ]; then
  [ -f "$home/.ssh/id_ed25519" ] || { as_gate mkdir -p -m 700 "$home/.ssh"; as_gate ssh-keygen -q -t ed25519 -N '' -C audogate -f "$home/.ssh/id_ed25519"; }
  as_gate git -C "$repo" config remote.github.url "$1"
  as_gate git -C "$repo" config core.sshCommand 'ssh -o StrictHostKeyChecking=accept-new'
  echo "Add this to the GitHub repository as a deploy key with write access:"
  cat "$home/.ssh/id_ed25519.pub"
fi
echo "Gate ready. In the project folder, run: sh gate/connect.sh"
