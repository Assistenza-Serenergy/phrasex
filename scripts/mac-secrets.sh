#!/bin/sh
# Gives GitHub what it needs to build Phrase X for Windows and to publish (Git Bash). Once, and again only when one of these files changes.
# Uploads to the repository's Actions secrets (encrypted, nobody can read them back): the Google sign-in files and the key that
# signs the updates. The certificate of the Mac app isn't needed there: that app is built on the Mac (scripts/mac-build.sh).
set -e
cd "$(dirname "$0")/.."
repo=Assistenza-Serenergy/phrasex
gh secret set GOOGLE_OAUTH_JSON --repo "$repo" < app/src-tauri/google-oauth.json
gh secret set FIREBASE_JSON --repo "$repo" < app/src-tauri/firebase.json
gh secret set UPDATER_KEY --repo "$repo" < "$USERPROFILE/.tauri/phrasex-updater.key"
