#!/bin/sh
# Gives GitHub what it needs to build the real Phrase X for Windows and Mac (Git Bash). Once, and again only when one of these files changes.
# Uploads to the repository's Actions secrets (encrypted, nobody can read them back): the Google sign-in files, the key that
# signs the updates, and the certificate that signs the app. The certificate is free and made here. Keep a backup of %USERPROFILE%\.tauri\phrasex-mac.p12:
# with another one every Mac would ask for the permission again after the next update.
set -e
cd "$(dirname "$0")/.."
repo=Assistenza-Serenergy/phrasex
cert="$USERPROFILE/.tauri/phrasex-mac.p12"
[ -f "$cert" ] || sh scripts/mac-cert.sh "$cert"
base64 -w0 "$cert" | gh secret set MAC_CERT_P12 --repo "$repo"
gh secret set GOOGLE_OAUTH_JSON --repo "$repo" < app/src-tauri/google-oauth.json
gh secret set FIREBASE_JSON --repo "$repo" < app/src-tauri/firebase.json
gh secret set UPDATER_KEY --repo "$repo" < "$USERPROFILE/.tauri/phrasex-updater.key"
