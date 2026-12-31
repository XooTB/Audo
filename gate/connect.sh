#!/bin/sh
# Points this clone at the gate and turns the local check on.
set -eu
git config core.hooksPath .githooks
git remote get-url origin >/dev/null 2>&1 || git remote add origin /var/lib/audogate/audo.git
git remote set-url origin /var/lib/audogate/audo.git
git config remote.origin.receivepack 'sudo -n -H -u audogate git-receive-pack'
git config remote.origin.uploadpack 'sudo -n -H -u audogate git-upload-pack'
