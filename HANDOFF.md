# Phrase X — handoff (2026-12-25)

Open-source text expander (clean-room alternative to PhraseExpress) for X Holding. MIT, no limits, IT/EN UI.
Public repo https://github.com/Assistenza-Serenergy/phrasex (gh logged in as Assistenza-Serenergy), branch main,
GitHub Pages from /docs (website + privacy). Current version 0.4.5, published as a GitHub Release (Windows and Mac).
Same code for Windows and macOS, all on `main`. The user works on it from two main computers, this Windows PC and a
Mac, and each must be able to do everything, the other system's version included (see "Two computers").

## User rules
- Italian, short answers (≤10 lines), first line = concrete action, plain words, no AI slop in UI texts.
- After each group of changes: commit + push on main, then build + reinstall — unless the user says to hold commits.
- **No GUI tests / computer use on the user's PC** unless they ask; verify with tests, typecheck, build, and the
  screenshot mode below (fake backend in the browser pane). On the user's Mac instead (Dec 27, 2026) install and try there when
  it helps, without asking, with the screen unlocked: own test documents only, the clipboard and the settings left as they were.
  The app is tried only there, on that Mac's macOS, and little: too many trials annoy the user.
- Ask before anything outward-facing (GitHub Release, website wording about data, privacy page).
- Clean-room: behaviour like PhraseExpress, never its code/assets/texts/trade dress. No elevation tricks
  (the UAC secure desktop can't be typed into).
- Irreversible actions in the UI: two-click ConfirmButton, never native confirm(). Deletes go to the trash with Undo.

## Build, install, release (Git Bash)
- PATH="$HOME/.cargo/bin:/c/Program Files/nodejs:/c/Windows/System32:/c/Windows:$PATH" (Git's link.exe shadows MSVC).
- Tests `cargo test --workspace`; typecheck `node node_modules/typescript/bin/tsc --noEmit` in app/.
- On the Windows PC build ONLY with `sh scripts/build.sh`: sets the updater signing key (`%USERPROFILE%/.tauri/phrasex-updater.key`,
  no password, outside the repo; the user must keep a backup) and writes the NSIS installer + .sig.
- Reinstall the user's copy (%LOCALAPPDATA%\Phrase X): `explorer.exe 'C:\Users\Marco\Desktop\PhraseX\scripts\reinstall.vbs'`
  (absolute path; a relative one does nothing). reinstall.cmd asks the app to quit (`%APPDATA%\PhraseX\quit-request`,
  polled in watch_clipboard: taskkill can't stop an elevated app), runs the newest *-setup.exe /S, restarts it,
  writes scripts/reinstall.log. Processes started by Claude are MSIX-sandboxed: real AppData/registry only via explorer.exe.
- Release: bump the version in tauri.conf.json, Cargo workspace and app/package.json, push on main; on the Mac
  `sh scripts/mac-build.sh --publish` (runs the tests, builds for every Mac, leaves the app in a draft release); wait for the "Windows"
  action of the same commit; ask the user; then `gh workflow run release.yml -f notes="..."` from either computer: `scripts/release.py`
  takes the two apps, signs the updates, adds latest.json and publishes the draft. No push in between: both must be of the last commit
  (one that changes only .md files starts no build: `gh workflow run windows.yml`). The app checks
  `releases/latest/download/latest.json` at start and shows "Aggiorna".
- After icon changes: `touch app/src-tauri/build.rs app/src-tauri/src/main.rs`. Logo: `app/make-icons.py`
  (user's choice "B": glossy black bubble with the X Holding X from app/x-mark.png); `python scripts/icon-preview.py`
  before changing it. Installer art: `scripts/make-installer-art.py` (approved).
- Website screenshots: `.claude/launch.json` "shots" = the UI with a fake backend (app/vite.shots.config.ts,
  app/shots/*; `?mac` = as on a Mac without the permission); headless Chrome `--screenshot` (popup through
  shots/frame.html: headless has a minimum width).
- Python edit scripts: heredocs in Git Bash mangle backslashes; write the script with the Write tool instead.
- Local only, gitignored: google-oauth.json, firebase.json. Installers for other people: only the GitHub Releases.

## Two computers
- Always `git pull` before starting and commit + push when done: the other computer has only what is on GitHub.
- GitHub builds the Windows installer at every push (`.github/workflows/windows.yml`, artifact `phrasex-windows`) and runs the tests
  there, so the Mac can change, build and release the Windows version too. The Mac app is built only on the user's Mac (user's
  choice, Dec 27, 2026): GitHub's Macs aren't used any more, not even for the tests.
- Releases are signed on GitHub, where the Google files and the updater key are Actions secrets. The originals, with the certificate,
  are on the Windows PC (`%USERPROFILE%\.tauri`, `app/src-tauri/*.json`); the Mac has the certificate and the Google files too, in
  `~/.tauri` (copy the two .json to `app/src-tauri` after a new clone). Never commit or print them.
- Setting up the Mac: Xcode command line tools, Rust (rustup), Node 24, `gh auth login -s workflow` (the user signs in; without
  that scope a push that touches the actions is refused), clone, `npm ci` in app/. Tests and typecheck as above, with the Mac's PATH.
- To try the app on the Mac build it there with `sh scripts/mac-build.sh` (only for that Mac's processor). It needs the certificate and
  the two Google files on the Mac, or the permission and the Google sign-in would be lost: it stops and says which one is missing.
- `win.rs` isn't compiled on a Mac: the "Windows" action does it. `mac.rs` isn't on Windows: there only the type check (see "macOS").
  After a change to it from Windows, say what the Mac has to run: `cargo test --workspace` and the build.

## Code map
- `crates/engine` — typing buffer, triggers (case adapt, undo data; `reload` in main.rs forces every phrase to
  immediate, the user's wish, so the word-end mode is unused by the app), writing assistance
  (double caps; `capital_next` for sentence capitals), macros (`macros.rs`).
- `crates/listener` — one file per system with the same functions, `win.rs` and `mac.rs` (see "macOS"); `clipimg.rs`
  (DIB <-> PNG, Windows). Windows: LL keyboard/mouse hooks, focus tracking, injector, clipboard. Own keystrokes tagged
  `OWN_INPUT_TAG`; real layout keys via VkKeyScanEx + hardware scan codes (WinUI apps need them); text > 2 chars pasted
  via the clipboard and restored. Sentence capital: the hook swallows the lowercase key and types the capital
  (`CAPITAL_NEXT`, set by run_engine) — erasing and retyping raced with fast typing.
- `crates/store` — SQLite, migrations V1–V13 (foreign keys off while migrating). V6 sync uids/tombstones, V7 folder
  hotkey, V8 shared rows, V9 manual order, V10 folder colour, V11 clipboard images, V12 drops tags, V13 phrase colour.
  `sync.rs`: sync document (`Library` incl. `settings`), `merge` (newest per uid; tombstones), `apply_sync`, `set_shared`.
- `app/src-tauri/src` — `main.rs` (commands, tray, global shortcuts, windows, sync loop, sharing round, import/export,
  trash, updater, Mac menu bar), `cloud.rs` (Google OAuth + Drive + Firebase sharing).
- `app/src` — `App.tsx` (toolbar, tree, editors, trash, shortcuts, autosave), `Settings.tsx` (side tabs),
  `Popup.tsx` (search / clipboard / chooser), `Form.tsx`, `icons.tsx`, `theme.ts`, `locales/*.json`, `styles.css`.

## Behaviour worth knowing
- Autosave everywhere (600 ms after the last change, saves chained); the draft is never overwritten by the saved
  copy (it would eat spaces while typing). No Save button.
- Tree: drag only from the name; beside the name = box selection; Ctrl+click toggles; Del, F2, Ctrl+N,
  Ctrl+Shift+N, Ctrl+F, Ctrl+C/V (`paste_items`: keeps abbreviations, drops shortcuts), arrows/Enter.
  Manual order by dragging onto another phrase of the same folder; "Ordina A-Z" resets it.
- Several phrases may share an abbreviation or shortcut: a chooser opens at the caret. A folder shortcut opens the
  chooser with every enabled phrase of the folder and its subfolders.
- Colours: folders ("" = yellow), phrases ("" grey, "folder" = same as its folder, or hex);
  "Applica a tutto il contenuto della cartella" sets subfolders to the colour and phrases to "folder".
- Expansion also works in our main window except in fields with `data-noexpand`.
- Run as administrator: Task Scheduler task "Phrase X" (one UAC prompt to create/delete); normal starts run the task.
  Phrase X then runs elevated, so computer use can't click in it (UIPI).
- Undo (Ctrl+Z, Ctrl+Y / Ctrl+Shift+Z; Cmd on a Mac): `Undo` in main.rs keeps library, trash and settings before each change (`remember`);
  not "run as administrator". `undo_group` makes one step of several calls (a group moved). In a text field its own undo comes first
  (`typedIn` in App.tsx), so what the app writes in a field goes through `execCommand`. Changes from another computer empty the steps.
  The Mac's Edit menu has our own Undo and Redo (event "travel"): macOS's know only the text fields.
- Trash: JSON snapshot per deletion, restore into the original parent, purged after 30 days.
- Clipboard history: text and images (PNG, max 20 images of 200 items); password-manager content skipped.
- Screenshots: two shortcuts in Settings > Generale (`shot_area_hotkey`, `shot_full_hotkey`, "" = off, local to each computer);
  the picture goes to the clipboard, so also to its history. Windows: `ms-screenclip:` (Snipping Tool) for an area, GDI for the
  whole screen. Mac: Phrase X presses macOS's own Cmd+Ctrl+Shift+4 / 3, because `screencapture` would need one more permission.
- Windows side by side (`split_hotkey`, "" = off, local to each computer): the shortcut opens the popup in its "split" mode
  (`Split.tsx`) with the open windows, last used first and two already picked; 2 to 4 share the screen of the window in use.
  Pressed again it puts them back, if they are still where it left them and one of them is in front. `split.rs` decides, `mac_split.rs`
  and `win_split.rs` list and move. All of them are listed (user's wish), ours too: on a Mac asking about our own window through
  accessibility must run on the main thread. Left out only what the system doesn't list: a Mac's windows on another desktop.
  Mac: `activate` raises only the chosen window, `AXFrontmost` all those of its app, which would cover the one next to it: so the
  picked ones are raised once more at the end. macOS calls a window `AXDialog` while it is minimized or its app is hidden (a real
  dialog has no `AXMinimizeButton`), and doesn't list those in full screen: `full_screen_of` finds them by number, with a function
  Apple doesn't document (`_AXUIElementCreateWithRemoteToken`, looked for with `dlsym`: without it they are only left out).
  Windows: 10 and 11 have invisible borders (`outer` / `seen`); an administrator's window is refused, and the panel says so.
- Shortcut fields: all the global shortcuts are off while one has the focus, so in Settings it is left by itself when the keys
  are released (`leave`); before 0.3.4 a new shortcut seemed dead until the user clicked elsewhere.
- Shortcuts the system refuses or doesn't know (`combo.rs`): Win + a letter Windows uses itself (all but Win+L), Fn + a letter on
  a Mac. `reload` tries the normal registration first, then `take_combo`: the keyboard listener swallows them. While a shortcut
  field has the focus the listener also tells it what was pressed (event "combo"), so on a Mac any one of Fn, Ctrl, Option and
  Cmd + a letter can be recorded, Cmd+C included. On Windows Fn works only on
  MSI laptops (`win_fn.rs`: they say through WMI that it was pressed, not when it is released, so it counts for the next key
  only); elsewhere the keyboard keeps it to itself. In password fields
  of a Mac the ones with Fn don't arrive (they need the listener).
- Windows: `device_event_filter(Always)` must stay, or the keyboard hook gets no key while one of our windows is in front.
- Updates: looked for at start, every 6 hours and from Settings > Aggiornamenti; only "Aggiorna" in the
  toolbar says that there is one (the user doesn't want red dots, nor explanations next to the button).
- Theme: system / light / dark (`data-theme` on <html> + window setTheme).

## macOS
- User's wishes: free (no Apple Developer account), and it must look and work exactly as on Windows.
- Type check from Windows: `cargo check --workspace --tests --target aarch64-apple-darwin` with
  CC/AR/SDKROOT pointing to stand-ins (C code is not compiled by a check). The rest runs on the
  user's Mac: `cargo test --workspace` and `scripts/mac-build.sh` (macOS 13.3+, Intel and Apple; the user doesn't need older ones).
- Signature: free self-signed certificate `%USERPROFILE%\.tauri\phrasex-mac.p12` (the user must keep a backup). It is always the
  same one, so the permission survives the updates; with an ad-hoc signature macOS would ask again each time.
  `mac-build.sh` knows its fingerprint and refuses any other. `scripts/mac-secrets.sh` gives GitHub the other files: only the user runs it.
  The updates are signed by the "Release" action: the updater key is among the Actions secrets (user's choice, no USB sticks), so
  whoever can write to the repository can publish an update. Keep the account safe and add no collaborators lightly.
- Install: `curl -fsSL https://assistenza-serenergy.github.io/phrasex/mac.sh | bash` (`docs/mac.sh`: online once it is on
  main, works from the first release with a Mac version). The app isn't notarized (99 $/year), so macOS stops one downloaded
  with the browser at its first start ("Open Anyway"); what curl downloads isn't marked and opens at once. Terminal may ask
  to confirm the paste. The .dmg is the second way, unsigned because macOS 27 refuses an image signed without a paid account.
- Permission, one for everything (Privacy & Security): "Accessibility" up to macOS 26, "Device Control and Data Access" in
  27.0-27.2, "System & App Protection Override" from 27.3 (Dec 14, 2026): there macOS shows no request, the user adds
  Phrase X with + and must choose to override the protections. With "Choose Apps" macOS says the permission is there but no
  key arrives: `permission_missing` tells the two apart. Without it a bar under the toolbar says what to do ("Dai il
  permesso" opens the right page). On 27.3 the menu bar shows a mark while Phrase X runs; the live activity can be turned
  off there, with the i next to its name. The 27.3 steps come from Apple's guide
  (support.apple.com/149699) and other apps, not tried here. The user's Mac went from 27.2 to 27.3.1: the permission stayed.
- `mac.rs`: event tap, own keys tagged as on Windows, terminals typed. Popup and form are non-activating panels
  (`make_panel`), so the user's app stays the active one. In the Dock only while the main window is open.
- Learnt on GitHub's Macs, used up to 0.4.4: when another program sends a key, the text inside the event has the Shift and Option of the key
  before, and the layout that was there when that program started; so `text_of` works it out from the layout's table (`LAYOUT`,
  read on the main thread: an app that asks for the layout, or for the characters of an NSEvent, on another thread is closed by
  macOS, while the same code in a program without windows works). Real keys always have the right text. Our Cmd+V presses and
  releases Cmd for real, or macOS thinks it is still held and the next phrase waits 1 s. The clipboard is given back only after
  the app in front has read it (`Paste`, a data provider): slow apps pasted the old content. A tap left without the permission
  blocks the whole keyboard, so `listen` checks every second (it takes half a millisecond); after `tccutil reset` the usual
  check goes on saying yes, so `permission_missing` also tries a tap for no event (one for the keys loses letters). codesign
  takes our certificate without trusting it first.
- `NSPasteboard` only on the main thread (`on_main` in `mac.rs`): up to 0.4.1 `watch_clipboard` looked at it while a phrase was being
  pasted, and now and then macOS closed the app. So the main thread must never wait for a thread that is inserting something.
- The user's keys wait from the first erased letter to the end of the phrase (`HoldKeys` in `deliver`): the letter typed right after an abbreviation
  reached the app before the abbreviation was erased. When the permission is deleted while the app runs, that process never sees it
  given back: `needs_restart` makes the app start again. Tried by hand on macOS 27.2 with the Italian keyboard.
- The letters that got to the app before `HoldKeys` started (busy Mac, very fast typing) were erased instead of the abbreviation.
  Since 0.3.5 `run_engine` takes them from the queue (`typed_after`), erases them too and puts them ahead of the held ones
  (`hold_again`). If the caret has moved meanwhile the phrase doesn't go in. An abbreviation among those letters stays as it is.
- Keychain: our certificate isn't Apple's, so every build is another app to it (partition list = cdhash) and each reading asks for the
  Mac's password. `refresh_token` reads once and writes back, which makes the entry that build's own: one question per update.
  No answer (refused, screen locked) is "google_keychain": the account stays and "Sincronizza ora" asks again. Before 0.3.5 it
  signed the user out, for example when a new version was installed behind a locked screen; now the sync waits for the unlock.
- GitHub's Macs are not like real ones: with less than 4 processors macOS 27 (up to 27.2) draws every web page empty, Safari's
  too (WebKit bug 323881; the trial sets `WebKit2GPUProcessForDOMRendering`); macOS 26 there takes minutes for the first window
  of each app; the screen of the one with macOS 27 is small, so the buttons of the toolbar show only their icon.
- Menu of the icon in the menu bar: tray-icon opens it with `performClick`, which on macOS 27.2 does nothing over a full screen
  app (tray-icon issues 251 and 318), so `own_icon_menu` in `mac.rs` replaces that method and opens the menu itself.
  With the main window open Phrase X is a normal app, in the Dock, and the menus of those open on their own desktop, not over another
  app's full screen (27.3.1; seen in `/usr/bin/log show`, the click does arrive): so it leaves the Dock while that menu is open.
  Computer use can't click there: only the user can try it, and it worked.
- Look: `data-os="mac"` rules at the end of styles.css redraw what WebKit draws its own way; Carlito stands in for Calibri.
  Shortcuts inside the window use Cmd, the global ones keep Ctrl; Backspace also deletes. No "run as administrator".
- Password fields: macOS hides the keys there from every program, so abbreviations can't work (never work around it: it would
  mean reading passwords). Phrases go in with their shortcut, from the search, from the tray, or with a login phrase started
  in the user name (user <Tab> password). The tooltip of the abbreviation field says so.
- Limits: open drop-down lists are the Mac's own; a future macOS may ask for permission to read the clipboard (27.2 doesn't).
  From macOS 26 the system puts a logo that isn't a square with round corners on a grey one, in the Dock and in Finder.

## Cloud sync, sharing
- "Accedi con Google": OAuth loopback + PKCE (openid email profile drive.appdata), refresh token in Credential
  Manager, Drive file `phrasex-library.json` in appDataFolder. Sync at start, ≤1 min after a change, every 5 min.
  Settings in SYNCED_SETTINGS travel too (newest `settings_updated_at`); autostart/admin stay local.
  Reload with hotkey registration runs on the main thread: never call reload off-main while holding the store lock.
- Account switch: backup `backups\phrasex-cambio-account-<date>.db`, then that account's cloud library replaces the local one.
- Google Cloud project `phrase-x` (spagnuolomarco01@gmail.com): External, in production, non-sensitive scopes.
- Sharing via Firebase (same project, Spark): Settings email list `share_with`; readers get a read-only top-level
  folder named after the owner. Firestore `shares/{uid}` {ownerName, ownerEmail, readers, library} (1 MB cap);
  rules: owner writes, verified reader emails read. Settings are never sent to readers. Recipient side not tested yet.
- Settings are stamped (`touch_settings`) only when a synced value really changes and never on the first start
  (a new PC would push its defaults everywhere, and an empty share list deletes the share).
- Known limits: no conditional upload (same-second edits on two PCs resend next round); tombstones never pruned.
- Privacy page mentions settings on Drive but not Firebase sharing yet (ask the user).

## Not now / no
PhraseExpress import (the user will move phrases by hand), rich text, encryption, network-folder library,
uiAccess build, Linux.
