#!/bin/bash
# Tries the app on one of GitHub's Macs the way a user would: installs it, types in TextEdit and looks at what comes out.
# Wants the .app.tar.gz, the .dmg and, in a trial, next.app.tar.gz (a later version) with next.json in the current folder.
# Results and pictures go to ./try; the exit code is the number of failures.
# It changes the Mac's permissions: only for a throwaway one.
[ "$GITHUB_ACTIONS" = true ] || { echo "only on GitHub's Mac"; exit 1; }
out="$PWD/try"
app="/Applications/Phrase X.app"
bin="$app/Contents/MacOS/phrasex-app"
data="$HOME/Library/Application Support/PhraseX"
doc="$HOME/prova.txt"
fails=0
mkdir -p "$out"

say() { echo "$1" | tee -a "$out/results.txt"; }
check() { # name, expected, got
  [ "$2" = "$3" ] && { say "OK      $1"; return 0; }
  say "FAILED  $1: expected [$2], got [$3]"
  fails=$((fails + 1))
  return 1
}
events() { osascript -e "tell application \"System Events\" to $1"; }
press() { events "$1"; sleep "${2:-0.5}"; }
pictures=10
shot() { pictures=$((pictures + 1)); screencapture -x "$out/$pictures-$1.png"; }
sql() { sqlite3 "$data/phrasex.db" "$1"; }
text() { # what TextEdit shows
  events 'get value of text area 1 of scroll area 1 of window 1 of process "TextEdit"' 2> /dev/null ||
    { press 'keystroke "s" using command down' 1; cat "$doc"; }
}
until_text() { # waits for it, about 8 s; leaves in $got what is there
  for _ in $(seq 25); do
    got=$(text)
    [ "$got" = "$1" ] && break
    sleep 0.2
  done
  sleep 0.5
}
becomes() { until_text "$2"; check "$1" "$2" "$got"; } # name, expected
empty() {
  for _ in 1 2 3; do
    press 'keystroke "a" using command down'
    press 'key code 51'
    [ -z "$(text)" ] && break
  done
}
types() { # name, keys, expected
  empty
  press "keystroke \"$2\""
  [ "$2" != "$3" ] || sleep 2 # nothing has to change: leave it the time to
  becomes "$1" "$3"
}
# What System Settings > Privacy & Security does when its switch is moved: notes it down with who signed the app, then tells
# the apps that are open.
allow() { # 2 = on, 0 = off
  codesign -d -r- "$app" 2> /dev/null | sed -n 's/.*designated => //p' | csreq -r- -b signer
  sudo sqlite3 "/Library/Application Support/com.apple.TCC/TCC.db" \
    "INSERT OR REPLACE INTO access (service, client, client_type, auth_value, auth_reason, auth_version, csreq, flags)
    VALUES ('kTCCServiceAccessibility', 'org.phrasex.desktop', 0, $1, 4, 1, X'$(xxd -p signer | tr -d '\n')', 0);"
  sudo killall tccd 2> /dev/null
  sleep 1
  osascript -l JavaScript -e 'ObjC.import("Foundation")' -e '$.NSDistributedNotificationCenter.defaultCenter
    .postNotificationNameObjectUserInfoDeliverImmediately("com.apple.accessibility.api", $(), $(), true)'
  sleep 3
}
stop() { pkill -x phrasex-app; sleep 2; }
hand() { ./hand "$(pgrep -nx phrasex-app)" "$@" | tee -a "$out/results.txt"; sleep 1; } # the mouse on Phrase X
edit() { shows TextEdit "$doc"; } # back to typing
front() { events 'get bundle identifier of first application process whose frontmost is true'; }
close() { press 'keystroke "w" using command down' 1; }
popup() { press 'key code 49 using {control down, shift down}' 2; }
clips() { press 'key code 9 using {control down, option down}' 2; }
install() { # .app.tar.gz
  printf '{"platforms":{"darwin-aarch64":{"url":"file://%s"}}}' "$1" > latest.json
  bash -s -- "file://$PWD/latest.json" < docs/mac.sh
}
shows() { # app, what to open: waits for its window (the first time it can take minutes on these Macs)
  open -a "$1" ${2:+"$2"}
  for n in $(seq 200); do
    [ "$(events "count windows of process \"$1\"" 2> /dev/null)" -gt 0 ] 2> /dev/null && break
    [ "$n" != 20 ] || slow "$1"
    sleep 1
  done
  sleep 2
}
slow() { # who is busy, and what the app and Phrase X are waiting for
  { date; top -l 2 -o cpu -n 8 -stats command,cpu | tail -9; } >> "$out/slow.txt"
  for name in "$1" phrasex-app; do sudo sample "$name" 1 >> "$out/slow.txt" 2>&1; done
}
running() { pgrep -qx phrasex-app && echo yes; }
version() { plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist"; }

swiftc scripts/mac-hand.swift -o hand &
# Apple's bug: up to macOS 27.2 the pages stay empty on a Mac with less than 4 processors, like this one (WebKit bug 323881)
[ "$(uname -m)" != arm64 ] || defaults write -g WebKit2GPUProcessForDOMRendering -bool true

# the command of the site, with Gatekeeper on as on every Mac (GitHub turns it off)
sudo spctl --global-enable
say "macOS $(sw_vers -productVersion), $(uname -m), $(spctl --status 2>&1)"
install "$(ls "$PWD"/PhraseX_*.app.tar.gz)"
check "installed" 0 $?
first=$(version)
for _ in $(seq 60); do [ -f "$data/phrasex.db" ] && break; sleep 1; done
sleep 8
check "opens at once, and stays open without the permission" yes "$(running)"
check "not marked as downloaded" 0 "$(xattr -lr "$app" | grep -c quarantine)"
check "both processors" "x86_64 arm64" "$(lipo -archs "$bin")"
{ codesign -dv --requirements - "$app"; spctl --assess -v "$app"; } > "$out/signature.txt" 2>&1

# first start: no permission yet, the window must say how to give it, and its button ask again
asks() { pgrep -qx universalAccessAuthWarn && echo yes; }
check "asks for the permission" yes "$(asks)"
shot first-start
killall universalAccessAuthWarn UserNotificationCenter 2> /dev/null
wait
hand click "Give permission"
sleep 2
check "asks again from its button" yes "$(asks)"
shot asked-again
killall universalAccessAuthWarn UserNotificationCenter 2> /dev/null

# TextEdit must not correct anything itself
defaults write -g NSAutomaticSpellingCorrectionEnabled -bool false
defaults write -g NSAutomaticCapitalizationEnabled -bool false
defaults write com.apple.TextEdit PlainTextEncodingForWrite -int 4 # UTF-8
defaults write com.apple.TextEdit ApplePersistenceIgnoreState -bool true # doesn't open again what was open
: > "$doc"
edit
types "without the permission nothing changes" "btw" "btw"

allow 2
if ! types "abbreviation, as soon as the permission is given" "btw" "by the way"; then
  shot no-expansion
  say "        again, started from the shell (which has the permission)"
  stop
  "$bin" > "$out/app.log" 2>&1 &
  sleep 5
  edit
  types "abbreviation, from the shell" "btw" "by the way"
fi

# from here on in Italian
stop
sql "INSERT INTO snippet (name, trigger, body, mode, uid) VALUES
  ('Prima', 'dup', 'prima scelta', 'immediate', 'try1'), ('Seconda', 'dup', 'seconda scelta', 'immediate', 'try2'),
  ('Modulo', 'frm', 'Gentile {#input Nome}, a presto', 'immediate', 'try3'), ('Cursore', 'crs', 'inizio {#cursor} fine', 'immediate', 'try4'),
  ('Accesso', 'lgn', 'anna' || char(9) || 'parola segreta' || char(10), 'immediate', 'try5'), ('Segreta', 'sgr', 'parola segreta', 'immediate', 'try6'),
  ('Accento', 'perchè', 'perché', 'immediate', 'try7');
  UPDATE snippet SET hotkey = 'Ctrl+Alt+P' WHERE uid = 'try6';
  INSERT OR REPLACE INTO setting VALUES ('capitalize_sentences', 'on'), ('lang', 'it');"
printf 'il mio testo' | pbcopy
open "$app"
sleep 5
edit
types "abbreviation" "btw" "by the way"
for n in 1 2 3 4 5 6; do # it went wrong only now and then
  types "next word typed at once, $n" "btw fine" "by the way fine"
  types "two abbreviations at once: the second stays, nothing gets mixed, $n" "btw btw fine" "by the way btw fine"
done
types "capital" "Btw" "By the way"
empty
./hand 0 keys s11 17 13
becomes "capital, with the keys of a real keyboard" "By the way"
types "two lines" "firma" "Cordiali saluti
Phrase X"
types "clipboard macro" ";cb" "Appunti: «il mio testo»"
check "clipboard given back" "il mio testo" "$(pbpaste)"
types "two capitals fixed" "DOmani " "Domani "

letters=abcdefghijklmnopqrstuvwxyz
types "no letter is lost" $letters$letters$letters$letters $letters$letters$letters$letters

empty
press 'keystroke "btw"'
until_text "by the way"
press 'key code 51'
becomes "Backspace puts the abbreviation back" "btw"

empty
press 'keystroke "crs"' 2
press 'keystroke "X"'
becomes "cursor" "inizio X fine"

empty
press 'keystroke "Ciao. "'
press 'keystroke "come va"'
becomes "capital after a full stop" "Ciao. Come va"

empty
press 'key code 14 using option down' # a dead key: the accent comes with the next letter
press 'keystroke "e"'
becomes "accent" "é"

# TextEdit stops hearing the keyboard on these Macs when the layout changes under it, without Phrase X too: opened again each time
layout() {
  ./hand 0 layout "com.apple.keylayout.$1"
  killall TextEdit 2> /dev/null
  sleep 2
  edit
  empty
}
stop
layout Italian-Pro
./hand 0 keys 35 14 15 8 4 33 # perchè
until_text "perchè"
alone=$got
layout US
open "$app"
sleep 5
if [ "$alone" = "perchè" ]; then
  layout Italian-Pro # with Phrase X open: it has to notice
  ./hand 0 keys 35 14 15 8 4 33
  becomes "Italian keyboard, abbreviation with an accent" "perché"
  types "the same from another program" "perchè" "perché"
  types "Italian keyboard, two lines" "firma" "Cordiali saluti
Phrase X"
  layout US
else
  say "SKIPPED Italian keyboard: without Phrase X TextEdit gets [$alone]"
  edit
fi

empty
press 'keystroke "dup"' 2
shot chooser
press 'keystroke "2"' 2
becomes "chooser" "seconda scelta"

empty
press 'keystroke "frm"' 2
shot form
press 'keystroke "Anna"'
press 'key code 36' 2
becomes "form" "Gentile Anna, a presto"

empty
popup
shot popup
press 'keystroke "way"'
press 'key code 36' 2
becomes "popup" "by the way"

empty
printf 'secondo testo' | pbcopy
sleep 1
screencapture -cx
sleep 2
clips
shot clipboard-history
press 'key code 125'
press 'key code 36' 2
becomes "text from the clipboard history" "secondo testo"

empty
popup
press 'key code 53' 1
press 'keystroke "x"'
becomes "Esc gives the keyboard back" "x"

printf '{\\rtf1 }' > ~/figura.rtf # a document that takes pictures
shows TextEdit ~/figura.rtf
for _ in $(seq 30); do [[ "$(events 'get name of window 1 of process "TextEdit"')" = figura* ]] && break; sleep 1; done
screencapture -cx
sleep 2
clips
press 'key code 36' 3
shot picture
for _ in $(seq 20); do # not until_text: when TextEdit is busy that one reads the other document
  got=$(events 'get value of text area 1 of scroll area 1 of window 1 of process "TextEdit"' 2> /dev/null)
  [ "$got" = $'\xef\xbf\xbc' ] && break # what a picture is in the text
  sleep 1
done
check "picture from the clipboard history" $'\xef\xbf\xbc' "$got"
killall TextEdit
sleep 2

# the icon in the menu bar: left button = the window, right button = the menu, as on Windows
edit
empty
hand click icon
check "the icon opens the window" org.phrasex.desktop "$(front)"
close
edit
hand right icon
shot icon-menu
press 'keystroke "ins"' # Inserisci frase > Segreta
press 'key code 124'
press 'keystroke "segr"'
press 'key code 36' 2
becomes "phrase from the icon" "parola segreta"
for now in "paused|btw" "started again|by the way"; do
  hand right icon
  press 'keystroke "pau"'
  press 'key code 36' 1
  types "${now%|*} from the icon" "btw" "${now#*|}"
done
say "        at rest: $(top -l 2 -s 10 -pid "$(pgrep -nx phrasex-app)" -stats cpu,mem | tail -1) (% of the processor, memory)"

# in terminals the text is typed, not pasted
touch ~/.zshrc
shows Terminal
press 'keystroke "cat > ~/terminale.txt"'
press 'key code 36' 1
press 'keystroke "firma"' 2
press 'key code 36'
press 'keystroke "d" using control down' 1
shot terminal
check "terminal" "Cordiali saluti
Phrase X" "$(cat ~/terminale.txt)"
killall Terminal

# password fields: macOS hides the keys there, so phrases come from their shortcut, from the search, or from a login
# phrase started in the user name. The page shows what it was sent in its title.
mkdir web
send='onsubmit="document.title=new URLSearchParams(new FormData(this));return false"'
for page in shortcut search; do
  echo "<title>$page</title><form $send><input name=p type=password autocomplete=current-password autofocus></form>" > "web/$page.html"
done
echo "<title>login</title><form $send><input name=u autofocus><input name=p type=password autocomplete=current-password><button>Entra</button></form>" > web/login.html
title() { events 'get name of window 1 of process "Safari"' 2> /dev/null; }
page() {
  shows Safari "$PWD/web/$1.html"
  for _ in $(seq 60); do [ "$(title)" = "$1" ] && break; sleep 1; done
  sleep 2
}
page shortcut
check "password field: keys hidden" yes "$(ioreg -l -w 0 | grep -q kCGSSessionSecureInputPID && echo yes)"
press 'key code 35 using {control down, option down}' 2
shot password-shortcut
press 'key code 36' 2
check "password field, with the shortcut" "p=parola+segreta" "$(title)"
page search
popup
press 'keystroke "sgr"' 1
shot password-search
press 'key code 36' 2
press 'key code 36' 2
check "password field, from the search" "p=parola+segreta" "$(title)"
page login
press 'keystroke "lgn"' 4
shot login
check "login phrase" "u=anna&p=parola+segreta" "$(title)"
killall Safari
osascript -e 'tell me to activate' -e 'text returned of (display dialog "Password" default answer "" with hidden answer)' > "$out/dialog.txt" 2>&1 &
sleep 3
press 'key code 35 using {control down, option down}' 2
shot password-dialog
press 'key code 36' 2
check "password field of a Mac app" "parola segreta" "$(cat "$out/dialog.txt")"
edit

# the main window
open "$app"
sleep 3
for _ in 1 2 3; do press 'key code 125'; done
shot main
before=$(sql "SELECT count(*) FROM snippet")
press 'keystroke "c" using command down'
press 'keystroke "v" using command down' 1
check "copy and paste a phrase" $((before + 1)) "$(sql "SELECT count(*) FROM snippet")"
press 'keystroke "z" using command down' 1
check "undo" "$before" "$(sql "SELECT count(*) FROM snippet")"
press 'keystroke "n" using command down' 1
wrong=
for n in 1 2 3 4 5 6; do # typed fast, over what was there
  press 'keystroke "a" using command down' 0.2
  press "keystroke \"Scritta in fretta sul Mac, volta $n\"" 2
  name=$(sql "SELECT name FROM snippet ORDER BY id DESC LIMIT 1")
  [ "$name" = "Scritta in fretta sul Mac, volta $n" ] || wrong="$wrong[$name]"
done
check "typing fast in our window" "" "$wrong"
press 'keystroke "a" using command down'
press 'keystroke "Scritta sul Mac, perch"'
press 'key code 14 using option down'
press 'keystroke "e"'
press 'key code 48'
press 'keystroke "btw"' 2
shot new-phrase
check "new phrase, with an abbreviation inside" "Scritta sul Mac, perché|by the way" "$(sql "SELECT name, body FROM snippet ORDER BY id DESC LIMIT 1")"
press 'keystroke "f" using command down'
press 'keystroke "firma"' 1
shot search
press 'keystroke "a" using command down'
press 'key code 51' 1

# the same window with the mouse
trashed() { sql "SELECT count(*) FROM trash WHERE label = 'Seconda'"; }
hand drag "Prima" "Esempi"
check "phrase dragged into a folder" Esempi "$(sql "SELECT folder.name FROM snippet JOIN folder ON folder.id = folder_id WHERE snippet.name = 'Prima'")"
hand right "Seconda"
shot right-click
press 'key code 53'
hand click "Seconda"
press 'key code 51' 1
check "Backspace deletes the phrase that was clicked" 1 "$(trashed)"
press 'keystroke "z" using command down' 1
check "and undo gives it back" 0 "$(trashed)"
hand click "Modulo"
hand click "#2f7de1"
sleep 1
check "colour of a phrase" "#2f7de1" "$(sql "SELECT color FROM snippet WHERE name = 'Modulo'")"
hand click "Altro colore…"
shot other-colour
press 'key code 53' 1
hand click "Esporta"
sleep 4
shot export
check "export" 1 "$(ls ~/Documents/PhraseX-*.json | grep -c json)"
printf 'Importata;imp;testo importato\n' > ~/import.csv
open "$app"
sleep 2
hand click "Importa"
press 'keystroke "g" using {command down, shift down}' 2
press "keystroke \"$HOME/import.csv\"" 1
press 'key code 36' 2
shot import
press 'key code 36' 3
check "import" "testo importato" "$(sql "SELECT body FROM snippet WHERE trigger = 'imp'")"

press 'keystroke "," using command down' 1
shot settings
osascript -e 'tell application "System Events" to tell appearance preferences to set dark mode to true'
sleep 2
shot settings-dark
edit
open "$app"
sleep 2
close
check "closing the window goes back to the app before" com.apple.TextEdit "$(front)"
shot after-closing

open "$app"
sleep 2
hand click "Programmi esclusi"
hand click "+ textedit"
shot excluded
close
edit
types "excluded app" "btw" "btw"
open "$app"
sleep 2
hand click "Rimuovi textedit"
close
edit
types "app no longer excluded" "btw" "by the way"

open "$app"
sleep 2
hand click "Generale"
hand click "Avvia Phrase X all'accensione del computer"
sleep 1
stop
launchctl bootstrap "gui/$(id -u)" ~/Library/LaunchAgents/*hrase*.plist # what macOS does at the next login
sleep 6
shot started-at-login # without the window
check "started at login" yes "$(running)"
edit
types "abbreviation, started at login" "btw" "by the way"

# the update, from the app's own button and with the command of the site: the permission stays, because the signature is the same
if [ -f next.json ]; then # only in a trial: the real app looks for updates on GitHub
  # not "python3 -m http.server": macOS 15 stops it to ask about the local network
  python3 -c 'import http.server, socketserver
socketserver.TCPServer(("127.0.0.1", 8123), http.server.SimpleHTTPRequestHandler).serve_forever()' > /dev/null 2>&1 &
  for _ in $(seq 60); do curl -sf -o /dev/null http://127.0.0.1:8123/next.json && break; sleep 0.5; done
  stop
  open "$app"
  sleep 5
  shot update
  hand click "Aggiorna"
  for _ in $(seq 60); do [ "$(version)" = 99.0.0 ] && break; sleep 1; done
  sleep 8
  shot updated
  check "updated from its button" "99.0.0 yes" "$(version) $(running)"
  edit
  types "abbreviation, after the update" "btw" "by the way"
else # and only the real one has Google's keys: as far as Google's page, nobody signs in here
  open "$app"
  sleep 3
  hand click "Accedi con Google"
  for _ in $(seq 90); do [ "$(front)" = com.apple.Safari ] && break; sleep 1; done
  sleep 15
  shot google-page
  check "Google's page opened by its button" com.apple.Safari "$(front)"
  killall Safari 2> /dev/null
  stop
fi
install "$(ls "$PWD"/PhraseX_*.app.tar.gz)"
sleep 5
check "replaced by the command" "$first yes" "$(version) $(running)"
edit
types "abbreviation, after the command" "btw" "by the way"

# the permission taken away while it runs: the keyboard must go on working
allow 0
types "permission switched off" "btw" "btw"
open "$app"
sleep 3
shot permission-gone
close
allow 2
edit
types "permission switched on again" "btw" "by the way"
tccutil reset Accessibility org.phrasex.desktop
sleep 3
empty
press 'keystroke "btw"' 2
check "permission forgotten: the keys still arrive" yes "$(text | grep -qxE 'btw|by the way' && echo yes)"

# given again the way a user does, from the app's own button
open "$app"
sleep 3
hand click "Dai il permesso"
sleep 2
killall universalAccessAuthWarn UserNotificationCenter 2> /dev/null
shot permission-again
close
allow 2
edit
# With the real switch of a real Mac (27.2) it works at once. Here the switch is only written in macOS's list, and after the
# button the app doesn't always get the keys: then it has to at its next start.
empty
press 'keystroke "btw"'
until_text "by the way"
[ "$got" = "by the way" ] && say "OK      permission given again from its button" ||
  say "SKIPPED permission given again from its button, at once: only a real switch can tell"
stop
sql "INSERT OR REPLACE INTO setting VALUES ('shot_full_hotkey', 'Ctrl+Alt+1'), ('shot_area_hotkey', 'Ctrl+Alt+2'), ('split_hotkey', 'Ctrl+Alt+3')"
open "$app"
sleep 5
# the screenshots: a picture has to take the place of the text in the clipboard
picture() {
  for _ in $(seq 10); do osascript -e 'clipboard info' | grep -qE 'PNGf|TIFF' && { echo yes; return; }; sleep 1; done
}
in_history() { sql "SELECT count(*) FROM clip WHERE image IS NOT NULL"; }
before=$(in_history)
printf text | pbcopy
press 'key code 18 using {control down, option down}' 2
check "screenshot of the whole screen" yes "$(picture)"
sleep 1 # Phrase X looks at the clipboard every 0.4 s
printf text | pbcopy
press 'key code 19 using {control down, option down}' 3
shot selecting-area
hand drag "Prima" "Impostazioni"
check "screenshot of an area" yes "$(picture)"
sleep 1
check "both screenshots in the clipboard history" $((before + 2)) "$(in_history)"
press 'key code 53'
edit
types "permission given again, at the next start" "btw" "by the way"

# two documents side by side, then back as they were
where() { events 'get {position, size} of windows of process "TextEdit"' | tr -d ' '; }
halves() { # the first two, above any other: same height, same width, one ends where the other starts
  where | awk -F, 'NF >= 8 { w = $(NF / 2 + 1); v = $(NF / 2 + 3) } NF >= 8 && $2 == $4 && $(NF / 2 + 2) == $(NF / 2 + 4) && ($1 + w == $3 || $3 + v == $1) && (w - v) ^ 2 <= 1 { print "yes" }'
}
split() { press 'key code 20 using {control down, option down}' 3; }
in_use() { events 'get value of attribute "AXTitle" of (value of attribute "AXFocusedWindow" of process "TextEdit")'; }
close
echo seconda > "$HOME/seconda.txt"
open -a TextEdit "$HOME/seconda.txt" "$doc" # together: then the one in use may not be above the other
sleep 4
used=$(in_use)
before=$(where)
split
shot split-panel
press 'key code 36' 3
shot split
check "two windows side by side" yes "$(halves)" || say "        $(where)"
check "the window in use is the first" "$used" "$(in_use)"
types "typing in the first of the two" "btw" "by the way"
split
check "the windows back where they were" "$before" "$(where)"
split
press 'key code 53' 2
check "nothing moves when the panel is closed" "$before" "$(where)"
close
close
edit

# last, because on these Macs it can block TextEdit for minutes
full() {
  events "set value of attribute \"AXFullScreen\" of window 1 of process \"TextEdit\" to $1"
  for _ in $(seq 60); do
    [ "$(events 'get value of attribute "AXFullScreen" of window 1 of process "TextEdit"' 2> /dev/null)" = "$1" ] && break
    sleep 1
  done
  sleep 4
}
full true
empty
popup
shot popup-full-screen
press 'keystroke "way"'
press 'key code 36' 2
becomes "popup over a full screen app" "by the way"
full false
stop

# the image, and what macOS says of one downloaded with the browser (only pictures: it is stopped on purpose)
downloaded() { xattr -w com.apple.quarantine "0083;$(printf %x "$(date +%s)");Safari;$(uuidgen)" "$1"; }
cp ./*.dmg ~/Downloads/PhraseX.dmg
mkdir image
hdiutil attach -nobrowse -mountpoint "$PWD/image" ~/Downloads/PhraseX.dmg
codesign --verify --strict "image/Phrase X.app"
check "disk image" "0 /Applications" "$? $(readlink image/Applications)"
rm -rf "$app"
ditto "image/Phrase X.app" "$app"
hdiutil detach "$PWD/image"
downloaded "$app"
open "$app" > /dev/null 2>&1 &
sleep 8
shot downloaded-app
killall CoreServicesUIAgent
downloaded ~/Downloads/PhraseX.dmg
open ~/Downloads/PhraseX.dmg > /dev/null 2>&1 &
sleep 8
shot downloaded-image

log show --last 20m --style compact --predicate 'process == "phrasex-app" AND NOT subsystem BEGINSWITH "com.apple.WebKit"' 2> /dev/null |
  tail -3000 > "$out/system.log"
cp ~/Library/Logs/DiagnosticReports/{*phrasex*,*WebKit*} "$out/" 2> /dev/null # the pages have a process of their own
check "never closed by itself" 0 "$(ls "$out" | grep -c '\.ips$')"
kill $(jobs -p) 2> /dev/null
{ echo '```'; cat "$out/results.txt"; echo '```'; } >> "$GITHUB_STEP_SUMMARY"
exit "$fails"
