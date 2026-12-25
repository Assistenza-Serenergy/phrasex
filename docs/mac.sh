#!/bin/bash
# Installs Phrase X on a Mac, or updates it:
#   curl -fsSL https://assistenza-serenergy.github.io/phrasex/mac.sh | bash
# An app that comes this way opens at once. One downloaded with the browser is stopped at its first start, because
# it isn't notarized (Apple asks for a paid account).
# The tests give it another latest.json as argument.
main() {
  set -euo pipefail
  stop() { echo "$1" >&2; exit 1; }
  [ "$(uname)" = Darwin ] || stop "Questo comando è per il Mac: su Windows scarica Phrase X dal sito."
  printf '13.3\n%s\n' "$(sw_vers -productVersion)" | sort -CV || stop "Phrase X funziona da macOS 13.3 in poi."

  echo "Scarico Phrase X..."
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  curl -fsSL "${1:-https://github.com/Assistenza-Serenergy/phrasex/releases/latest/download/latest.json}" -o "$tmp/latest.json"
  url=$(plutil -extract platforms.darwin-aarch64.url raw -o - "$tmp/latest.json") || stop "La versione per Mac non c'è ancora."
  curl -fSL --progress-bar "$url" | tar -xzf - -C "$tmp"
  codesign --verify --strict "$tmp/Phrase X.app"

  dir=/Applications
  [ -w "$dir" ] || { dir="$HOME/Applications"; mkdir -p "$dir"; } # not an administrator
  ! pkill -x phrasex-app || sleep 2
  rm -rf "$dir/Phrase X.app"
  mv "$tmp/Phrase X.app" "$dir/"
  open "$dir/Phrase X.app"
  echo "Fatto: Phrase X è in $dir. Se la sua finestra chiede il permesso, segui i passi scritti lì."
}
main "$@" # on the last line: a download cut halfway runs nothing
