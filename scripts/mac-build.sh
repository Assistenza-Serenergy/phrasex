#!/bin/sh
# Builds Phrase X on the user's Mac, with the real signature and the Google sign-in, to try it at once. Only for this Mac's
# processor, so it is quicker; the app for everybody is still the universal one of the "Mac" action.
# Three files are needed, never in the repository and never printed (the originals are on the Windows PC, same names):
#   ~/.tauri/phrasex-mac.p12 (only until it is in the keychain), app/src-tauri/google-oauth.json, app/src-tauri/firebase.json
set -e
cd "$(dirname "$0")/.."
[ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"
cert="$HOME/.tauri/phrasex-mac.p12"
# without -v, which leaves out a certificate that isn't Apple's
signs() { security find-identity -p codesigning | grep -q '"Phrase X"'; }

missing=
signs || [ -f "$cert" ] || missing="$cert"
for file in google-oauth.json firebase.json; do
  [ -f "app/src-tauri/$file" ] || missing="$missing app/src-tauri/$file"
done
[ -z "$missing" ] || { echo "Missing: $missing" >&2; exit 1; }
# the password is no secret (see mac-cert.sh)
signs || security import "$cert" -k "$HOME/Library/Keychains/login.keychain-db" -P phrasex -T /usr/bin/codesign

cd app
[ -d node_modules ] || npm ci
APPLE_SIGNING_IDENTITY="Phrase X" node node_modules/@tauri-apps/cli/tauri.js build
cd ..

new="$PWD/target/release/bundle/macos/Phrase X.app"
old="/Applications/Phrase X.app"
codesign --verify --strict "$new"
# another certificate with the same name would make macOS ask for the permission again
rule() { codesign -d -r- "$1" 2> /dev/null; }
if [ -d "$old" ] && [ "$(rule "$new")" != "$(rule "$old")" ]; then
  echo "Not the certificate of the installed Phrase X: don't install this one" >&2
  exit 1
fi
echo "Built: $new"
