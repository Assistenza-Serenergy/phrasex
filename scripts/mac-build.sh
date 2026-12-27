#!/bin/sh
# Builds Phrase X on the user's Mac, with the real signature and the Google sign-in. GitHub doesn't build the Mac app.
#   sh scripts/mac-build.sh             only for this Mac's processor, quicker: to try it
#   sh scripts/mac-build.sh --publish   for every Mac: also runs the tests and leaves the app in a draft release, which nobody
#                                       sees until the "Release" action publishes it
# Three files are needed, never in the repository and never printed (the originals are on the Windows PC, same names):
#   ~/.tauri/phrasex-mac.p12 (only until it is in the keychain), app/src-tauri/google-oauth.json, app/src-tauri/firebase.json
set -e
cd "$(dirname "$0")/.."
[ ! -f "$HOME/.cargo/env" ] || . "$HOME/.cargo/env"
[ ! -d /opt/homebrew/opt/rustup/bin ] || PATH="/opt/homebrew/opt/rustup/bin:$PATH" # Rust from Homebrew
repo=Assistenza-Serenergy/phrasex
target=
cert="$HOME/.tauri/phrasex-mac.p12"
# fingerprint of that certificate, the one in every published app: with another one macOS would ask everybody for the permission again
print=67ad5880ee0435c2789f00ef87221933de15383d
# without -v, which leaves out a certificate that isn't Apple's
signs() { security find-identity -p codesigning | grep -qi "$print"; }

missing=
signs || [ -f "$cert" ] || missing="$cert"
for file in google-oauth.json firebase.json; do
  [ -f "app/src-tauri/$file" ] || missing="$missing app/src-tauri/$file"
done
[ -z "$missing" ] || { echo "Missing: $missing" >&2; exit 1; }

if [ "$1" = --publish ]; then
  git fetch -q origin main
  commit=$(git rev-parse HEAD)
  [ -z "$(git status --porcelain)" ] && [ "$commit" = "$(git rev-parse origin/main)" ] ||
    { echo "Commit and push on main first: what is published must be what is on GitHub" >&2; exit 1; }
  version=$(sed -n 's/.*"version": "\([0-9.]*\)".*/\1/p' app/src-tauri/tauri.conf.json)
  # true: a draft from before; false: published; nothing: not there yet
  draft=$(gh release view "v$version" --repo "$repo" --json isDraft --jq .isDraft 2> /dev/null || true)
  [ "$draft" != false ] || { echo "$version is already published: raise the version" >&2; exit 1; }
  target=universal-apple-darwin
  rustup target add aarch64-apple-darwin x86_64-apple-darwin
fi

# the password is no secret (see mac-cert.sh)
signs || security import "$cert" -k "$HOME/Library/Keychains/login.keychain-db" -P phrasex -T /usr/bin/codesign

cd app
[ -d node_modules ] || npm ci
APPLE_SIGNING_IDENTITY="Phrase X" node node_modules/@tauri-apps/cli/tauri.js build ${target:+--target $target}
cd ..

apps="$PWD/target/${target:+$target/}release/bundle/macos"
right() { codesign --verify --strict "$1" && codesign -d -r- "$1" 2> /dev/null | grep -qi "$print"; }
right "$apps/Phrase X.app" || { echo "Not signed with the certificate of the published app: don't install it" >&2; exit 1; }
echo "Built: $apps/Phrase X.app"
[ -n "$target" ] || exit 0

cargo test --workspace
out="$PWD/target/publish"
rm -rf "$out" && mkdir -p "$out/image"
name="$out/PhraseX_${version}_universal"
COPYFILE_DISABLE=1 tar --no-xattrs -czf "$name.app.tar.gz" -C "$apps" "Phrase X.app" # for docs/mac.sh and the automatic update
tar -xzf "$name.app.tar.gz" -C "$out/image"
right "$out/image/Phrase X.app"
# made here and not by Tauri, which signs it: macOS 27 doesn't open an image signed without a paid account
ln -s /Applications "$out/image/"
hdiutil create -volname "Phrase X" -srcfolder "$out/image" -format UDZO "$name.dmg"

# release.py wants the app built from the very commit it publishes, so the draft says which one it is
if [ "$draft" = true ]; then
  gh release edit "v$version" --repo "$repo" --target "$commit"
else
  gh release create "v$version" --repo "$repo" --draft --target "$commit" --title "Phrase X $version" --notes ""
fi
gh release upload "v$version" --repo "$repo" --clobber "$name.app.tar.gz" "$name.dmg"
echo "Ready to publish: $version, $commit"
