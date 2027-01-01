#!/bin/sh
# Makes the key that signs the released Android app, once, and gives it to GitHub: sh android/key.sh
# Phones only update an app that is signed with the same key, so keep a copy of the folder somewhere safe.
set -eu
umask 077
repo=XooTB/Audo
dir=${AUDO_KEY_DIR:-$HOME/.local/share/audo-release-key}

secrets=$(gh secret list -R $repo)
if [ ! -e "$dir/key.p12" ]; then
    if printf '%s\n' "$secrets" | grep -q '^ANDROID_KEY[[:space:]]'; then
        echo "GitHub already has a key, but it isn't in $dir. Put your copy there; a new one would end all updates." >&2
        exit 1
    fi
    mkdir -p "$dir"
    PASSWORD=$(openssl rand -hex 24)
    export PASSWORD
    printf %s "$PASSWORD" > "$dir/password"
    keytool -genkeypair -keystore "$dir/new.p12" -storetype PKCS12 -storepass:env PASSWORD -alias audo \
        -keyalg RSA -keysize 4096 -validity 20000 -dname CN=Audo
    mv "$dir/new.p12" "$dir/key.p12"
fi
base64 -w0 "$dir/key.p12" | gh secret set ANDROID_KEY -R $repo
gh secret set ANDROID_KEY_PASSWORD -R $repo < "$dir/password"
echo "GitHub can sign releases now. Keep a copy of $dir somewhere safe: without it, no phone can update."
