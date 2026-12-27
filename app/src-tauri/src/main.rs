//! Phrase X desktop app: library editor (React UI) + tray icon + background expansion,
//! hotkey popup, fill-in forms, per-phrase hotkeys, settings.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod split;

use phrasex_engine::macros::{self, Action, Context, DateTime, Field, FieldKind};
use phrasex_engine::{Case, Engine, Key, Mode, Options, Snippet};
use phrasex_store::{sync::Library as Snapshot, Entry, Folder, Store, TrashRow};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, LogicalPosition, Manager, PhysicalPosition, State, WindowEvent, Wry};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Modifiers, Shortcut, ShortcutState};

const DEFAULT_POPUP_HOTKEY: &str = "Ctrl+Shift+Space";
const DEFAULT_CLIP_HOTKEY: &str = "Ctrl+Alt+V";

struct AppState {
    store: Mutex<Store>,
    engine: Arc<Mutex<Engine>>,
    paused: Arc<AtomicBool>,
    excluded: Arc<Mutex<Vec<String>>>,
    /// global shortcut id -> phrase ids (several = the user picks one)
    hotkeys: Mutex<HashMap<u32, Vec<i64>>>,
    popup_hotkey: Mutex<Option<u32>>,
    clip_hotkey: Mutex<Option<u32>>,
    /// Screenshot shortcuts: id -> true to select an area, false for the whole screen.
    shot_hotkeys: Mutex<HashMap<u32, bool>>,
    /// Windows side by side.
    split_hotkey: Mutex<Option<u32>>,
    form: Mutex<Option<PendingForm>>,
    /// Phrases waiting for the user's pick in the chooser (shared trigger or hotkey).
    choice: Mutex<Option<Choice>>,
    /// Our main window (expansion works in it, except in fields marked no-expand).
    main_window: AtomicIsize,
    /// The focused field of the main window must not expand (abbreviation, shortcut, search).
    no_expand: AtomicBool,
    /// A shortcut field is recording: global hotkeys are off so it receives the keys.
    recording: AtomicBool,
    undo: Mutex<Undo>,
}

/// What Ctrl+Z brings back: the own library, the trash and the settings (without "run as administrator": it restarts the app).
#[derive(Clone)]
struct Step {
    lib: Snapshot,
    trash: Vec<TrashRow>,
    settings: Settings,
}

impl Step {
    fn now(app: &AppHandle, store: &Store) -> Res<Self> {
        let settings = Settings { run_as_admin: false, ..load_settings(app, store) };
        Ok(Self { lib: store.sync_snapshot().map_err(err)?, trash: store.trash_rows().map_err(err)?, settings })
    }

    fn same(&self, other: &Self) -> bool {
        self.settings == other.settings && self.trash == other.trash && self.lib.same_content(&other.lib)
    }
}

/// Ctrl+Z / Ctrl+Y in the main window: how things were before each change, newest last.
#[derive(Default)]
struct Undo {
    steps: Vec<Step>,
    /// what Ctrl+Z took back, until something else changes
    undone: Vec<Step>,
    /// what the newest step was for, and when: the same text written a piece at a time (autosave) is one step
    last: Option<(String, Instant)>,
    /// Several changes the user made as one (a group moved): Some(true) once it has its step.
    group: Option<bool>,
}

const UNDO_STEPS: usize = 50;
/// After a pause this long, writing more in the same text is another step.
const UNDO_PAUSE: Duration = Duration::from_secs(60);

impl Undo {
    /// Whether the change about to be made needs a step of its own. `key` = the text being written, "" = anything else.
    fn wants(&mut self, key: &str) -> bool {
        let goes_on = !key.is_empty() && self.last.as_ref().is_some_and(|(k, at)| k == key && at.elapsed() < UNDO_PAUSE);
        self.last = Some((key.to_string(), Instant::now()));
        !goes_on
            && match &mut self.group {
                None => true,
                Some(had) => !std::mem::replace(had, true),
            }
    }

    fn add(&mut self, step: Step) {
        self.undone.clear();
        self.steps.push(step);
        if self.steps.len() > UNDO_STEPS {
            self.steps.remove(0);
        }
    }

    /// The state to go to. Steps that changed nothing are skipped.
    fn travel(&mut self, back: bool, now: Step) -> Option<Step> {
        self.last = None;
        let (from, to) = if back { (&mut self.steps, &mut self.undone) } else { (&mut self.undone, &mut self.steps) };
        while let Some(step) = from.pop() {
            if !step.same(&now) {
                to.push(now);
                return Some(step);
            }
        }
        None
    }
}

/// Call before changing the library or the settings (store locked): Ctrl+Z comes back to this state.
fn remember(app: &AppHandle, state: &AppState, store: &Store, key: &str) {
    let mut u = state.undo.lock().unwrap();
    if u.wants(key) {
        if let Ok(step) = Step::now(app, store) {
            u.add(step);
        }
    }
}

/// `false` = nothing left to undo (or to redo).
fn travel(app: &AppHandle, state: &AppState, back: bool) -> Res<bool> {
    let mut store = state.store.lock().unwrap();
    let now = Step::now(app, &store)?;
    let settings = now.settings.clone();
    let Some(step) = state.undo.lock().unwrap().travel(back, now) else { return Ok(false) };
    store.restore(&step.lib).map_err(err)?;
    store.set_trash_rows(&step.trash).map_err(err)?;
    if step.settings != settings {
        write_settings(app, &store, &step.settings)?;
    }
    reload(app, &store)?;
    Ok(true)
}

#[tauri::command]
fn undo(app: AppHandle, state: State<AppState>) -> Res<bool> {
    travel(&app, &state, true)
}

#[tauri::command]
fn redo(app: AppHandle, state: State<AppState>) -> Res<bool> {
    travel(&app, &state, false)
}

/// The changes between on and off are one step.
#[tauri::command]
fn undo_group(state: State<AppState>, on: bool) {
    state.undo.lock().unwrap().group = on.then_some(false);
}

/// For `remember`: what an edit of a phrase changes. None = nothing, "" = a step of its own, or the text being written.
fn edit_key(old: &Entry, new: &Entry) -> Option<String> {
    let text = [("name", old.name != new.name), ("trigger", old.trigger != new.trigger), ("body", old.body != new.body)];
    let rest = |e: &Entry| Entry { name: String::new(), trigger: None, body: String::new(), ..e.clone() };
    if rest(old) != rest(new) {
        return Some(String::new());
    }
    let written: Vec<_> = text.iter().filter(|(_, changed)| *changed).map(|(name, _)| *name).collect();
    (!written.is_empty()).then(|| format!("e{} {}", old.id, written.join(" ")))
}

struct Choice {
    ids: Vec<i64>,
    backspaces: usize,
    case: Case,
    suffix: String,
}

struct PendingForm {
    fields: Vec<FieldDto>,
    reply: mpsc::Sender<Option<HashMap<String, String>>>,
}

/// Serializes insertions (typed trigger, popup, tray, hotkey): one form / one injection at a time.
static DELIVER: Mutex<()> = Mutex::new(());

// ---------- DTOs shared with the UI ----------

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EntryDto {
    id: i64,
    folder_id: Option<i64>,
    name: String,
    trigger: String,
    body: String,
    immediate: bool,
    case_sensitive: bool,
    enabled: bool,
    hotkey: String,
    /// "" = default, "folder" = same as its folder, or "#rrggbb"
    #[serde(default)]
    color: String,
    #[serde(default)]
    uses: i64,
    /// Part of a library someone shared with this user: read-only.
    #[serde(default)]
    shared: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FolderDto {
    id: i64,
    parent_id: Option<i64>,
    name: String,
    hotkey: String,
    color: String,
    shared: bool,
}

#[derive(Serialize)]
struct Library {
    folders: Vec<FolderDto>,
    entries: Vec<EntryDto>,
    paused: bool,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Settings {
    lang: String,
    popup_hotkey: String,
    autostart: bool,
    run_as_admin: bool,
    excluded_apps: Vec<String>,
    clip_history: bool,
    clip_hotkey: String,
    /// Screenshots, "" = off. Not synced: the keys that are free (and Print Screen) differ between computers.
    #[serde(default)]
    shot_area_hotkey: String,
    #[serde(default)]
    shot_full_hotkey: String,
    /// Windows side by side: as above.
    #[serde(default)]
    split_hotkey: String,
    fix_double_caps: bool,
    capitalize_sentences: bool,
    /// Order of the phrases in the popup and in the menus: "uses" (most used first), "name" (A-Z) or "tree" (as in the library).
    #[serde(default)]
    popup_sort: String,
    /// Emails that see this user's phrases (read-only) when they sign in to Phrase X.
    #[serde(default)]
    share_with: Vec<String>,
    /// "system" (follow the computer), "light" or "dark".
    #[serde(default)]
    theme: String,
}

#[derive(Serialize)]
struct ClipDto {
    id: i64,
    text: String,
    /// data: URL of a copied picture ("" for text)
    image: String,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FieldDto {
    label: String,
    kind: &'static str,
    options: Vec<String>,
    check_text: String,
}

impl From<&Field> for FieldDto {
    fn from(f: &Field) -> Self {
        let (kind, options, check_text) = match &f.kind {
            FieldKind::Text => ("text", vec![], String::new()),
            FieldKind::Multiline => ("multiline", vec![], String::new()),
            FieldKind::Date => ("date", vec![], String::new()),
            FieldKind::Check(t) => ("check", vec![], t.clone()),
            FieldKind::Choice(o) => ("choice", o.clone(), String::new()),
        };
        Self { label: f.label.clone(), kind, options, check_text }
    }
}

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn to_dto(e: Entry, uses: &HashMap<i64, i64>) -> EntryDto {
    EntryDto {
        uses: uses.get(&e.id).copied().unwrap_or(0),
        id: e.id,
        folder_id: e.folder_id,
        name: e.name,
        trigger: e.trigger.unwrap_or_default(),
        body: e.body,
        immediate: e.mode == Mode::Immediate,
        case_sensitive: e.case_sensitive,
        enabled: e.enabled,
        hotkey: e.hotkey.unwrap_or_default(),
        color: e.color.unwrap_or_default(),
        shared: false,
    }
}

/// "" (default), a "#rrggbb" colour, or "folder" when `follow` is allowed (phrases only).
fn valid_color(c: &str, follow: bool) -> bool {
    c.is_empty() || (follow && c == "folder") || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()))
}

fn load_settings(app: &AppHandle, store: &Store) -> Settings {
    let get = |k: &str| store.setting(k).ok().flatten().unwrap_or_default();
    let or = |k: &str, default: &str| store.setting(k).ok().flatten().unwrap_or_else(|| default.into()); // "" = the user took it off
    Settings {
        lang: get("lang"),
        popup_hotkey: or("popup_hotkey", DEFAULT_POPUP_HOTKEY),
        clip_hotkey: or("clip_hotkey", DEFAULT_CLIP_HOTKEY),
        shot_area_hotkey: get("shot_area_hotkey"),
        shot_full_hotkey: get("shot_full_hotkey"),
        split_hotkey: get("split_hotkey"),
        clip_history: get("clip_history") != "off",
        fix_double_caps: get("fix_double_caps") != "off",
        capitalize_sentences: get("capitalize_sentences") == "on",
        popup_sort: match get("popup_sort").as_str() {
            s @ ("name" | "tree") => s.into(),
            _ => "uses".into(),
        },
        share_with: emails(&get("share_with")),
        theme: match get("theme").as_str() {
            t @ ("light" | "dark") => t.into(),
            _ => "system".into(),
        },
        autostart: app.autolaunch().is_enabled().unwrap_or(false),
        run_as_admin: get("run_as_admin") == "on",
        excluded_apps: get("excluded_apps").lines().map(str::to_string).filter(|s| !s.is_empty()).collect(),
    }
}

/// One email per line, lowercase, without blanks and duplicates.
fn emails(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text.lines().map(|l| l.trim().to_lowercase()).filter(|l| l.contains('@')).collect();
    out.sort();
    out.dedup();
    out
}

fn lang(store: &Store) -> String {
    store.setting("lang").ok().flatten().filter(|l| l == "en").unwrap_or_else(|| "it".into())
}

// ---------- reload: engine, tray menu, global hotkeys ----------

/// Reads a saved shortcut. "Fn+" is ours: the plugin doesn't know it.
fn parse_shortcut(hotkey: &str) -> Option<Shortcut> {
    let Some(rest) = hotkey.strip_prefix("Fn+") else { return hotkey.parse().ok() };
    let shortcut: Shortcut = rest.parse().ok()?;
    Some(Shortcut::new(Some(shortcut.mods | Modifiers::FN), shortcut.key))
}

/// Applies the stored library and settings everywhere. Returns ids of phrases and of folders whose hotkey
/// could not be registered, and the error code if one of the shortcuts in Settings failed.
fn reload(app: &AppHandle, store: &Store) -> Res<(Vec<i64>, Vec<i64>, Option<&'static str>)> {
    SYNC_DIRTY.store(true, Relaxed);
    let state = app.state::<AppState>();
    let s = load_settings(app, store);
    let opts = Options { fix_double_caps: s.fix_double_caps, capitalize_sentences: s.capitalize_sentences };
    let snippets = store.engine_snippets().map_err(err)?.into_iter().map(|s| Snippet { mode: Mode::Immediate, ..s }).collect();
    *state.engine.lock().unwrap() = Engine::with_options(snippets, opts);
    *state.excluded.lock().unwrap() = s.excluded_apps.iter().map(|s| s.to_lowercase()).collect();

    let menu = tray_menu(app, store, &lang(store), state.paused.load(Relaxed)).map_err(err)?;
    if let Some(tray) = app.tray_by_id("main") {
        tray.set_menu(Some(menu)).map_err(err)?;
        #[cfg(target_os = "macos")]
        tray.with_inner_tray_icon(|t| phrasex_listener::keep_icon_menu(|| t.show_menu())).map_err(err)?;
    }
    #[cfg(target_os = "macos")]
    menu_bar(app, &lang(store)).map_err(err)?;

    let gs = app.global_shortcut();
    let _ = gs.unregister_all();
    phrasex_listener::forget_combos();
    if state.recording.load(Relaxed) {
        return Ok((vec![], vec![], None)); // a shortcut field is listening: re-registered when it loses focus
    }
    let mut settings_failed = None;
    let settings = s;
    // what the system refuses (it uses the keys itself, or doesn't know Fn) is taken from the keyboard
    let listen = |hk: &str, sc: Shortcut| (!sc.mods.contains(Modifiers::FN) && gs.register(sc).is_ok()) || phrasex_listener::take_combo(hk);
    let mut register = |hk: &str, code| match parse_shortcut(hk) {
        _ if hk.is_empty() => None, // off
        Some(sc) if listen(hk, sc) => Some(sc.id()),
        _ => {
            settings_failed.get_or_insert(code);
            None
        }
    };
    *state.popup_hotkey.lock().unwrap() = register(&settings.popup_hotkey, "popup_hotkey_unavailable");
    *state.clip_hotkey.lock().unwrap() = if settings.clip_history { register(&settings.clip_hotkey, "hotkey_unavailable") } else { None };
    *state.shot_hotkeys.lock().unwrap() = [(&settings.shot_area_hotkey, true), (&settings.shot_full_hotkey, false)]
        .into_iter()
        .filter(|(hk, _)| !hk.is_empty())
        .filter_map(|(hk, area)| Some((register(hk, "shot_hotkey_unavailable")?, area)))
        .collect();
    *state.split_hotkey.lock().unwrap() = register(&settings.split_hotkey, "split_hotkey_unavailable");
    let in_settings = |id: u32| {
        [&state.popup_hotkey, &state.clip_hotkey, &state.split_hotkey].iter().any(|h| *h.lock().unwrap() == Some(id)) || state.shot_hotkeys.lock().unwrap().contains_key(&id)
    };
    let mut map: HashMap<u32, Vec<i64>> = HashMap::new();
    let mut failed = Vec::new();
    let entries = store.entries().map_err(err)?;
    for e in entries.clone() {
        let Some(hk) = e.hotkey.filter(|h| !h.is_empty()) else { continue };
        let Some(sc) = parse_shortcut(&hk) else {
            failed.push(e.id);
            continue;
        };
        if in_settings(sc.id()) {
            failed.push(e.id);
        } else if let Some(ids) = map.get_mut(&sc.id()) {
            ids.push(e.id); // shared shortcut: a menu lets the user pick
        } else if listen(&hk, sc) {
            map.insert(sc.id(), vec![e.id]);
        } else {
            failed.push(e.id);
        }
    }
    // Folder shortcut: menu with the enabled phrases of the folder and its subfolders.
    let folders = store.folders().map_err(err)?;
    let links: Vec<(i64, Option<i64>)> = folders.iter().map(|f| (f.id, f.parent_id)).collect();
    let mut failed_folders = Vec::new();
    for f in folders {
        let Some(hk) = f.hotkey.filter(|h| !h.is_empty()) else { continue };
        let Some(sc) = parse_shortcut(&hk) else {
            failed_folders.push(f.id);
            continue;
        };
        let inside = subtree(&links, f.id);
        let ids = entries.iter().filter(|e| e.enabled && e.folder_id.is_some_and(|id| inside.contains(&id))).map(|e| e.id);
        if in_settings(sc.id()) {
            failed_folders.push(f.id);
        } else if let Some(list) = map.get_mut(&sc.id()) {
            list.extend(ids.filter(|id| !list.contains(id)).collect::<Vec<_>>());
        } else if listen(&hk, sc) {
            map.insert(sc.id(), ids.collect());
        } else {
            failed_folders.push(f.id);
        }
    }
    *state.hotkeys.lock().unwrap() = map;
    Ok((failed, failed_folders, settings_failed))
}

// ---------- cloud sync ("Accedi con Google") ----------

/// One sync at a time (background loop and "Sincronizza ora").
static SYNC: Mutex<()> = Mutex::new(());
/// The library changed since the last sync: the background loop syncs within a minute.
static SYNC_DIRTY: AtomicBool = AtomicBool::new(true);
const SYNC_EVERY: Duration = Duration::from_secs(300);

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct SyncStatus {
    configured: bool,
    email: String,
    last: String,
    error: String,
    share_error: String,
    /// The user's name on their Google account (empty until they sign in with the profile scope).
    name: String,
}

fn sync_status_of(store: &Store) -> SyncStatus {
    let get = |k: &str| store.setting(k).ok().flatten().unwrap_or_default();
    SyncStatus {
        configured: cloud::configured(),
        email: get("sync_email"),
        last: get("sync_last"),
        error: get("sync_error"),
        share_error: get("share_error"),
        name: get("sync_name"),
    }
}

/// Publishes this user's library for the emails in Settings (when it or the list changed), then
/// brings in the libraries other people share with this user (when they changed).
fn share_round(app: &AppHandle) -> Res<()> {
    let mut sharing = cloud::Sharing::connect()?;
    {
        // Google puts the name only in the sign-in token, not in refreshed ones: keep the one saved at sign-in
        let state = app.state::<AppState>();
        let store = state.store.lock().unwrap();
        if sharing.name != sharing.email {
            store.set_setting("sync_name", &sharing.name).map_err(err)?;
        } else if let Some(saved) = store.setting("sync_name").ok().flatten().filter(|n| !n.trim().is_empty()) {
            sharing.name = saved;
        }
    }
    let state = app.state::<AppState>();
    let (readers, lib, published, received) = {
        let store = state.store.lock().unwrap();
        let get = |k: &str| store.setting(k).ok().flatten().unwrap_or_default();
        (emails(&get("share_with")), store.sync_snapshot().map_err(err)?, get("share_published"), get("share_received"))
    };
    let lib = phrasex_store::sync::Library { tombstones: vec![], settings: None, ..lib }; // readers get phrases only
    let stamp = if readers.is_empty() { String::new() } else { cloud::fingerprint(&serde_json::to_string(&(&readers, &lib, &sharing.name)).map_err(err)?) };
    if stamp != published {
        sharing.publish(&readers, &lib)?;
        state.store.lock().unwrap().set_setting("share_published", &stamp).map_err(err)?;
    }
    let shares = sharing.incoming()?;
    let stamp = cloud::fingerprint(&serde_json::to_string(&shares).map_err(err)?);
    if stamp != received {
        let mut store = state.store.lock().unwrap();
        store.set_shared(&shares).map_err(err)?;
        store.set_setting("share_received", &stamp).map_err(err)?;
        drop(store);
        let h = app.clone();
        app.run_on_main_thread(move || {
            let state = h.state::<AppState>();
            let _ = reload(&h, &state.store.lock().unwrap());
            let _ = h.emit("library-changed", ());
        })
        .map_err(err)?;
    }
    Ok(())
}

/// Download, merge (newest edit per phrase wins), upload if the cloud is behind, apply if this PC is behind.
fn sync_round(app: &AppHandle) -> Res<()> {
    let state = app.state::<AppState>();
    let (local, adopt, switched) = {
        let store = state.store.lock().unwrap();
        let get = |k: &str| store.setting(k).ok().flatten().unwrap_or_default();
        let local = store.sync_snapshot().map_err(err)?;
        // the local library belongs to another Google account: this account's cloud library replaces it
        let switched = !get("sync_account").is_empty() && !get("sync_account").eq_ignore_ascii_case(&get("sync_email"));
        let adopt = get("sync_last").is_empty() && (local.is_pristine() || switched);
        (local, adopt, switched)
    };
    let mut drive = cloud::Drive::connect()?; // network without holding the store lock
    let plan = cloud::plan(&local, drive.download()?.as_ref(), adopt);
    if plan.upload {
        drive.upload(&plan.merged)?;
    }
    if plan.apply {
        let mut store = state.store.lock().unwrap();
        let now = store.sync_snapshot().map_err(err)?;
        let changed_meanwhile = now != local;
        // edits made during the download are newer: they win and go up on the next round
        let target = if changed_meanwhile { phrasex_store::sync::merge(&now, &plan.merged) } else { plan.merged };
        if switched {
            // the previous account's library is in its own cloud; keep a local copy too
            let dir = data_dir().join("backups");
            let _ = std::fs::create_dir_all(&dir);
            let _ = store.backup_to(&dir.join(format!("phrasex-cambio-account-{}.db", today())));
        }
        store.apply_sync(&target).map_err(err)?;
        // undo steps predate what came from the other PC: going back would also undo that
        *state.undo.lock().unwrap() = Undo::default();
        drop(store);
        // reload registers hotkeys on the main thread: never from here while holding the store lock
        let h = app.clone();
        app.run_on_main_thread(move || {
            let state = h.state::<AppState>();
            let _ = reload(&h, &state.store.lock().unwrap());
            SYNC_DIRTY.store(changed_meanwhile, Relaxed);
            let _ = h.emit("library-changed", ());
        })
        .map_err(err)?;
    }
    Ok(())
}

/// Runs a sync round and records its outcome for Settings (also sent as the "sync-status" event).
fn sync_now_inner(app: &AppHandle) -> SyncStatus {
    let (result, share_error) = {
        let _one = SYNC.lock().unwrap();
        SYNC_DIRTY.store(false, Relaxed);
        let result = sync_round(app);
        let share = if result.is_ok() && cloud::sharing_configured() { share_round(app).err().unwrap_or_default() } else { String::new() };
        (result, share)
    };
    let state = app.state::<AppState>();
    let store = state.store.lock().unwrap();
    let _ = store.set_setting("share_error", &share_error);
    match &result {
        Ok(()) => {
            let t = phrasex_listener::System.now();
            let when = format!("{:04}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute);
            let _ = store.set_setting("sync_last", &when);
            let _ = store.set_setting("sync_error", "");
            // whose library this PC now holds (kept on sign-out, compared on the next sign-in)
            let _ = store.set_setting("sync_account", &store.setting("sync_email").ok().flatten().unwrap_or_default());
        }
        Err(e) => {
            SYNC_DIRTY.store(true, Relaxed); // retry on the next tick
            let _ = store.set_setting("sync_error", e);
            if e == cloud::SCOPE_MISSING || e == "google_relogin" || e == "google_signed_out" {
                // retrying can't help: forget the account so Settings shows "Accedi con Google" again
                cloud::logout();
                let _ = store.set_setting("sync_email", "");
                let _ = store.set_setting("sync_last", "");
            }
        }
    }
    let status = sync_status_of(&store);
    let _ = app.emit("sync-status", &status);
    status
}

fn signed_in(app: &AppHandle) -> bool {
    !app.state::<AppState>().store.lock().unwrap().setting("sync_email").ok().flatten().unwrap_or_default().is_empty()
}

/// Background sync: at start, within a minute of a change, and every few minutes for other PCs' changes.
fn sync_loop(app: AppHandle) {
    let mut last: Option<std::time::Instant> = None;
    loop {
        let due = last.map_or(true, |t| t.elapsed() >= SYNC_EVERY) || SYNC_DIRTY.load(Relaxed);
        // not behind a locked screen: a new version has to ask the user for the Mac's Keychain
        if due && signed_in(&app) && !phrasex_listener::screen_locked() {
            sync_now_inner(&app);
            last = Some(std::time::Instant::now());
        }
        std::thread::sleep(Duration::from_secs(60));
    }
}

#[tauri::command]
fn sync_status(state: State<AppState>) -> SyncStatus {
    sync_status_of(&state.store.lock().unwrap())
}

/// Opens Google sign-in in the browser and waits (up to 5 minutes), then syncs at once.
#[tauri::command(async)]
fn sync_login(app: AppHandle) -> Res<SyncStatus> {
    let (email, name) = cloud::login(|url| {
        phrasex_listener::open_url(url);
        let _ = app.emit("sync-login-url", url); // Settings offers "copy link" if no browser shows up
    })?;
    // close the browser tab the sign-in ended on (once its title shows up), then back to Phrase X
    for _ in 0..15 {
        std::thread::sleep(Duration::from_millis(200));
        if phrasex_listener::close_tab_titled(cloud::LOGIN_DONE_TITLE) {
            break;
        }
    }
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(w) = h.get_webview_window("main") {
            let _ = w.show();
            let _ = w.unminimize();
        }
        phrasex_listener::force_foreground(h.state::<AppState>().main_window.load(Relaxed));
    });
    {
        let state = app.state::<AppState>();
        let store = state.store.lock().unwrap();
        store.set_setting("sync_email", if email.is_empty() { "Google" } else { &email }).map_err(err)?;
        store.set_setting("sync_name", &name).map_err(err)?;
        store.set_setting("sync_last", "").map_err(err)?; // first sync of this PC with this account
        store.set_setting("sync_error", "").map_err(err)?;
    }
    Ok(sync_now_inner(&app))
}

#[tauri::command]
fn sync_cancel_login() {
    cloud::CANCEL_LOGIN.store(true, Relaxed);
}

#[tauri::command(async)]
fn sync_logout(app: AppHandle) -> SyncStatus {
    let _one = SYNC.lock().unwrap();
    cloud::logout();
    let state = app.state::<AppState>();
    let mut store = state.store.lock().unwrap();
    for k in ["sync_email", "sync_name", "sync_last", "sync_error", "share_error", "share_received", "share_published"] {
        let _ = store.set_setting(k, "");
    }
    // what others shared came with this account: it goes with it
    if store.set_shared(&[]).is_ok() {
        let _ = reload(&app, &store);
        let _ = app.emit("library-changed", ());
    }
    let status = sync_status_of(&store);
    let _ = app.emit("sync-status", &status);
    status
}

#[tauri::command(async)]
fn sync_now(app: AppHandle) -> SyncStatus {
    cloud::ask_again();
    sync_now_inner(&app)
}

// ---------- commands ----------

#[tauri::command]
fn library(state: State<AppState>) -> Res<Library> {
    let store = state.store.lock().unwrap();
    let folders = store.folders().map_err(err)?;
    let entries = store.entries().map_err(err)?;
    let uses: HashMap<i64, i64> = store.usage().map_err(err)?.into_iter().collect();
    let (shared_folders, shared_entries) = store.shared_ids().map_err(err)?;
    Ok(Library {
        folders: folders
            .into_iter()
            .map(|f| FolderDto { shared: shared_folders.contains(&f.id), id: f.id, parent_id: f.parent_id, name: f.name, hotkey: f.hotkey.unwrap_or_default(), color: f.color.unwrap_or_default() })
            .collect(),
        entries: entries
            .into_iter()
            .map(|e| EntryDto { shared: shared_entries.contains(&e.id), ..to_dto(e, &uses) })
            .collect(),
        paused: state.paused.load(Relaxed),
    })
}

/// Libraries shared with this user are read-only, and nothing of the user's own may go inside them
/// (the next refresh of the share would delete it).
fn own_only(store: &Store, entries: &[i64], folders: &[Option<i64>]) -> Res<()> {
    let (shared_folders, shared_entries) = store.shared_ids().map_err(err)?;
    if entries.iter().any(|e| shared_entries.contains(e)) || folders.iter().flatten().any(|f| shared_folders.contains(f)) {
        return Err("shared_read_only".into());
    }
    Ok(())
}

#[tauri::command]
fn save_entry(app: AppHandle, state: State<AppState>, entry: EntryDto) -> Res<i64> {
    let hotkey = entry.hotkey.trim().to_string();
    if !hotkey.is_empty() && parse_shortcut(&hotkey).is_none() {
        return Err("invalid_hotkey".into());
    }
    if !valid_color(&entry.color, true) {
        return Err("invalid_color".into());
    }
    let store = state.store.lock().unwrap();
    own_only(&store, &[entry.id], &[entry.folder_id])?;
    let trigger = entry.trigger.trim();
    let new = Entry {
        id: entry.id,
        folder_id: entry.folder_id,
        name: entry.name.trim().to_string(),
        trigger: (!trigger.is_empty()).then(|| trigger.to_string()),
        body: entry.body,
        mode: if entry.immediate { Mode::Immediate } else { Mode::WordEnd },
        case_sensitive: entry.case_sensitive,
        enabled: entry.enabled,
        hotkey: (!hotkey.is_empty()).then_some(hotkey),
        color: (!entry.color.is_empty()).then_some(entry.color),
    };
    let old = store.entries().map_err(err)?.into_iter().find(|e| e.id == new.id);
    if let Some(key) = old.map_or(Some(String::new()), |old| edit_key(&old, &new)) {
        remember(&app, &state, &store, &key);
    }
    let id = store.save(&new).map_err(err)?;
    let (failed, _, _) = reload(&app, &store)?;
    if failed.contains(&id) {
        return Err(format!("hotkey_unavailable:{id}"));
    }
    Ok(id)
}

/// Manual order of one folder's phrases (dragged in the tree).
#[tauri::command]
fn reorder_entries(app: AppHandle, state: State<AppState>, ids: Vec<i64>) -> Res<()> {
    let mut store = state.store.lock().unwrap();
    own_only(&store, &ids, &[])?;
    remember(&app, &state, &store, "");
    store.reorder(&ids).map_err(err)?;
    reload(&app, &store).map(drop)
}

/// Folder colour: a CSS hex colour, or empty for the default.
#[tauri::command]
fn set_folder_color(app: AppHandle, state: State<AppState>, id: i64, color: String) -> Res<()> {
    if !valid_color(&color, false) {
        return Err("invalid_color".into());
    }
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id)])?;
    remember(&app, &state, &store, "");
    store.set_folder_color(id, (!color.is_empty()).then_some(color.as_str())).map_err(err)?;
    reload(&app, &store).map(drop)
}

/// "Applica a tutto il contenuto": subfolders take this folder's colour, phrases follow their folder.
/// Each item can still be given its own colour afterwards.
#[tauri::command]
fn apply_folder_color(app: AppHandle, state: State<AppState>, id: i64) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id)])?;
    remember(&app, &state, &store, "");
    let folders = store.folders().map_err(err)?;
    let color = folders.iter().find(|f| f.id == id).ok_or("folder_missing")?.color.clone();
    let keep = subtree(&folders.iter().map(|f| (f.id, f.parent_id)).collect::<Vec<_>>(), id);
    for f in folders.iter().filter(|f| f.id != id && keep.contains(&f.id)) {
        store.set_folder_color(f.id, color.as_deref()).map_err(err)?;
    }
    for e in store.entries().map_err(err)?.iter().filter(|e| e.folder_id.is_some_and(|f| keep.contains(&f))) {
        store.set_entry_color(e.id, Some("folder")).map_err(err)?;
    }
    reload(&app, &store).map(drop)
}

/// "Ordina A-Z" on a folder: its phrases go back to alphabetical order.
#[tauri::command]
fn sort_folder(app: AppHandle, state: State<AppState>, folder_id: Option<i64>) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[folder_id])?;
    remember(&app, &state, &store, "");
    store.sort_folder(folder_id).map_err(err)?;
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn delete_entry(app: AppHandle, state: State<AppState>, id: i64) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[id], &[])?;
    remember(&app, &state, &store, "");
    if let Some(mut e) = store.entries().map_err(err)?.into_iter().find(|e| e.id == id) {
        let (name, parent) = (e.name.clone(), e.folder_id.take());
        let file = snapshot(vec![], vec![e])?;
        store.add_trash(&name, false, parent, &serde_json::to_string(&file).map_err(err)?).map_err(err)?;
    }
    store.delete(id).map_err(err)?;
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn add_folder(app: AppHandle, state: State<AppState>, parent_id: Option<i64>, name: String) -> Res<i64> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[parent_id])?;
    remember(&app, &state, &store, "");
    let id = store.add_folder(parent_id, name.trim()).map_err(err)?;
    reload(&app, &store)?;
    Ok(id)
}

#[tauri::command]
fn rename_folder(app: AppHandle, state: State<AppState>, id: i64, name: String) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id)])?;
    remember(&app, &state, &store, &format!("rf{id}"));
    store.rename_folder(id, name.trim()).map_err(err)?;
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn set_folder_hotkey(app: AppHandle, state: State<AppState>, id: i64, hotkey: String) -> Res<()> {
    let hotkey = hotkey.trim();
    if !hotkey.is_empty() && parse_shortcut(&hotkey).is_none() {
        return Err("invalid_hotkey".into());
    }
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id)])?;
    remember(&app, &state, &store, "");
    store.set_folder_hotkey(id, Some(hotkey).filter(|h| !h.is_empty())).map_err(err)?;
    let (_, failed, _) = reload(&app, &store)?;
    if failed.contains(&id) {
        return Err("hotkey_unavailable".into());
    }
    Ok(())
}

#[tauri::command]
fn move_folder(app: AppHandle, state: State<AppState>, id: i64, parent_id: Option<i64>) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id), parent_id])?;
    remember(&app, &state, &store, "");
    if !store.move_folder(id, parent_id).map_err(err)? {
        return Err("folder_loop".into());
    }
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn delete_folder(app: AppHandle, state: State<AppState>, id: i64) -> Res<()> {
    let store = state.store.lock().unwrap();
    own_only(&store, &[], &[Some(id)])?;
    remember(&app, &state, &store, "");
    let (file, name, parent) = folder_snapshot(&store, id)?;
    store.add_trash(&name, true, parent, &serde_json::to_string(&file).map_err(err)?).map_err(err)?;
    store.delete_folder(id).map_err(err)?;
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn set_paused(app: AppHandle, state: State<AppState>, paused: bool) -> Res<()> {
    state.paused.store(paused, Relaxed);
    let store = state.store.lock().unwrap();
    reload(&app, &store).map(drop)
}

#[tauri::command]
fn settings(app: AppHandle, state: State<AppState>) -> Settings {
    load_settings(&app, &state.store.lock().unwrap())
}

/// Writes them all, except "run as administrator".
fn write_settings(app: &AppHandle, store: &Store, settings: &Settings) -> Res<()> {
    let synced = |store: &Store| -> Vec<Option<String>> {
        phrasex_store::sync::SYNCED_SETTINGS.iter().map(|k| store.setting(k).ok().flatten()).collect()
    };
    let before = synced(store);
    let first_run = store.setting("lang").ok().flatten().unwrap_or_default().is_empty();
    store.set_setting("lang", &settings.lang).map_err(err)?;
    store.set_setting("popup_hotkey", settings.popup_hotkey.trim()).map_err(err)?;
    store.set_setting("clip_hotkey", settings.clip_hotkey.trim()).map_err(err)?;
    let optional = [
        ("shot_area_hotkey", &settings.shot_area_hotkey),
        ("shot_full_hotkey", &settings.shot_full_hotkey),
        ("split_hotkey", &settings.split_hotkey),
    ];
    for (key, hk) in optional {
        store.set_setting(key, hk.trim()).map_err(err)?;
    }
    store.set_setting("clip_history", if settings.clip_history { "on" } else { "off" }).map_err(err)?;
    store.set_setting("fix_double_caps", if settings.fix_double_caps { "on" } else { "off" }).map_err(err)?;
    store.set_setting("capitalize_sentences", if settings.capitalize_sentences { "on" } else { "off" }).map_err(err)?;
    store.set_setting("share_with", &emails(&settings.share_with.join("\n")).join("\n")).map_err(err)?;
    let theme = settings.theme.as_str();
    store.set_setting("theme", if matches!(theme, "light" | "dark") { theme } else { "system" }).map_err(err)?;
    let sort = settings.popup_sort.as_str();
    store.set_setting("popup_sort", if matches!(sort, "name" | "tree") { sort } else { "uses" }).map_err(err)?;
    if !settings.clip_history {
        store.clear_clips().map_err(err)?;
    }
    let apps: Vec<String> = settings.excluded_apps.iter().map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect();
    store.set_setting("excluded_apps", &apps.join("\n")).map_err(err)?;
    // a real change goes to the user's other PCs on the next sync round; the first start (defaults) never does,
    // or a new PC would overwrite the settings everywhere
    if !first_run && synced(store) != before {
        store.touch_settings().map_err(err)?;
    }
    let auto = app.autolaunch();
    let _ = if settings.autostart { auto.enable() } else { auto.disable() };
    Ok(())
}

#[tauri::command]
fn save_settings(app: AppHandle, state: State<AppState>, settings: Settings) -> Res<()> {
    let hotkeys = [&settings.popup_hotkey, &settings.clip_hotkey, &settings.shot_area_hotkey, &settings.shot_full_hotkey, &settings.split_hotkey];
    if hotkeys.iter().any(|hk| !hk.trim().is_empty() && parse_shortcut(hk).is_none()) {
        return Err("invalid_hotkey".into());
    }
    let store = state.store.lock().unwrap();
    let old = load_settings(&app, &store);
    if !old.lang.is_empty() && (Settings { run_as_admin: old.run_as_admin, ..settings.clone() }) != old {
        remember(&app, &state, &store, "");
    }
    write_settings(&app, &store, &settings)?;
    #[cfg(windows)]
    let was_admin = store.setting("run_as_admin").ok().flatten().as_deref() == Some("on");
    #[cfg(windows)]
    if settings.run_as_admin != was_admin {
        let ok = if settings.run_as_admin { admin::create_task() } else { admin::delete_task() };
        if !ok {
            return Err("admin_cancelled".into());
        }
        store.set_setting("run_as_admin", if settings.run_as_admin { "on" } else { "off" }).map_err(err)?;
        if settings.run_as_admin {
            // restart elevated now; the new instance must start after this one is gone (single instance)
            store.set_setting(admin::LAUNCH_FLAG, "show").map_err(err)?;
            admin::run_task_after_exit();
            app.exit(0);
            return Ok(());
        }
    }
    let (_, _, failed) = reload(&app, &store)?;
    failed.map_or(Ok(()), |code| Err(code.into()))
}

/// "Run as administrator" without a UAC prompt at every start: a Task Scheduler task with the highest
/// run level starts Phrase X elevated. Creating/deleting it asks UAC once; a normal start (Start menu,
/// autostart) just runs the task and exits. A Mac needs none of this: one permission covers every app.
#[cfg(windows)]
mod admin {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    const TASK: &str = "Phrase X";
    const NO_WINDOW: u32 = 0x0800_0000;
    /// Set right before running the task; the elevated instance clears it ("show" or "min").
    pub const LAUNCH_FLAG: &str = "elevated_launch";

    /// Runs schtasks elevated (UAC prompt unless already admin); false if refused or failed.
    fn schtasks_admin(args: &str) -> bool {
        let status = if phrasex_listener::is_elevated() {
            Command::new("schtasks").raw_arg(args).creation_flags(NO_WINDOW).status()
        } else {
            let ps = format!(
                "try {{ $p = Start-Process schtasks.exe -ArgumentList '{}' -Verb RunAs -WindowStyle Hidden -Wait -PassThru; exit $p.ExitCode }} catch {{ exit 1 }}",
                args.replace('\'', "''")
            );
            Command::new("powershell").args(["-NoProfile", "-Command", &ps]).creation_flags(NO_WINDOW).status()
        };
        status.is_ok_and(|s| s.success())
    }

    pub fn task_xml(exe: &str, user: &str) -> String {
        let esc = |v: &str| v.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Starts Phrase X as administrator, so it also types into elevated windows.</Description></RegistrationInfo>
  <Principals><Principal id="Author"><UserId>{}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>Parallel</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="Author"><Exec><Command>{}</Command></Exec></Actions>
</Task>
"#,
            esc(user),
            esc(exe)
        )
    }

    pub fn create_task() -> bool {
        let Ok(exe) = std::env::current_exe() else { return false };
        let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), std::env::var("USERNAME").unwrap_or_default());
        let xml = task_xml(&exe.to_string_lossy(), &user);
        let path = std::env::temp_dir().join("phrasex-task.xml");
        let mut bytes = vec![0xFF, 0xFE]; // UTF-16 LE with BOM, what schtasks expects
        bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        if std::fs::write(&path, bytes).is_err() {
            return false;
        }
        let ok = schtasks_admin(&format!("/Create /F /TN \"{TASK}\" /XML \"{}\"", path.display()));
        let _ = std::fs::remove_file(path);
        ok
    }

    pub fn delete_task() -> bool {
        schtasks_admin(&format!("/Delete /F /TN \"{TASK}\""))
    }

    /// Starts the elevated instance (no prompt once the task exists); false if the task is missing.
    pub fn run_task() -> bool {
        Command::new("schtasks").args(["/Run", "/TN", TASK]).creation_flags(NO_WINDOW).status().is_ok_and(|s| s.success())
    }

    /// Same, two seconds from now, so this instance can exit first.
    pub fn run_task_after_exit() {
        let _ = Command::new("cmd")
            .raw_arg(format!("/c ping -n 3 127.0.0.1 >nul & schtasks /Run /TN \"{TASK}\""))
            .creation_flags(NO_WINDOW)
            .spawn();
    }
}

/// Executable of the window the user was in before opening Phrase X ("" if none), for the exclusion list.
#[tauri::command]
fn running_apps() -> Vec<String> {
    phrasex_listener::recent_apps()
}

#[tauri::command]
fn popup_insert(app: AppHandle, id: i64) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    insert_phrase(&app, id);
}

// ---------- import / export / backup ----------

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportFolder {
    id: i64,
    parent_id: Option<i64>,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    hotkey: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    color: String,
}

#[derive(Serialize, Deserialize)]
struct ExportFile {
    app: String,
    version: u32,
    folders: Vec<ExportFolder>,
    phrases: Vec<EntryDto>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ImportReport {
    phrases: usize,
    folders: usize,
}

fn data_dir() -> std::path::PathBuf {
    phrasex_store::data_dir().unwrap_or_default()
}

fn today() -> String {
    let t = phrasex_listener::System.now();
    format!("{:04}-{:02}-{:02}", t.year, t.month, t.day)
}

/// Folder ids in the subtree rooted at `root` (root included).
fn subtree(folders: &[(i64, Option<i64>)], root: i64) -> std::collections::HashSet<i64> {
    let mut out = std::collections::HashSet::from([root]);
    loop {
        let before = out.len();
        for &(id, parent) in folders {
            if parent.is_some_and(|p| out.contains(&p)) {
                out.insert(id);
            }
        }
        if out.len() == before {
            return out;
        }
    }
}

/// Keeps only file-name-safe characters.
fn file_safe(name: &str) -> String {
    name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect::<String>().trim().to_string()
}

/// Snapshot of some folders and phrases in the export format.
fn snapshot(folders: Vec<Folder>, entries: Vec<Entry>) -> Res<ExportFile> {
    let uses = HashMap::new();
    Ok(ExportFile {
        app: "Phrase X".into(),
        version: 1,
        folders: folders
            .into_iter()
            .map(|f| ExportFolder { id: f.id, parent_id: f.parent_id, name: f.name, hotkey: f.hotkey.unwrap_or_default(), color: f.color.unwrap_or_default() })
            .collect(),
        phrases: entries.into_iter().map(|e| to_dto(e, &uses)).collect(),
    })
}

/// A folder with its subfolders and phrases; the folder itself is made top level.
/// Also returns its name and original parent.
fn folder_snapshot(store: &Store, root: i64) -> Res<(ExportFile, String, Option<i64>)> {
    let mut folders = store.folders().map_err(err)?;
    let mut entries = store.entries().map_err(err)?;
    let keep = subtree(&folders.iter().map(|f| (f.id, f.parent_id)).collect::<Vec<_>>(), root);
    folders.retain(|f| keep.contains(&f.id));
    entries.retain(|e| e.folder_id.is_some_and(|f| keep.contains(&f)));
    let f = folders.iter_mut().find(|f| f.id == root).ok_or("folder_missing")?;
    let (name, parent) = (f.name.clone(), f.parent_id.take());
    Ok((snapshot(folders, entries)?, name, parent))
}

/// Writes the whole library, or one folder with its subfolders, to
/// Documents\PhraseX[-folder]-YYYY-MM-DD.json and shows it in Explorer / Finder, ready to send to someone else.
/// Off the main thread and without the database: the first time macOS asks the user if it may write there.
#[tauri::command(async)]
fn export_data(state: State<AppState>, folder_id: Option<i64>) -> Res<String> {
    let store = state.store.lock().unwrap();
    let (file, label) = match folder_id {
        Some(root) => {
            let (file, name, _) = folder_snapshot(&store, root)?;
            (file, format!("-{}", file_safe(&name)))
        }
        None => {
            let (shared_folders, shared_entries) = store.shared_ids().map_err(err)?;
            let mut folders = store.folders().map_err(err)?;
            let mut entries = store.entries().map_err(err)?;
            folders.retain(|f| !shared_folders.contains(&f.id));
            entries.retain(|e| !shared_entries.contains(&e.id));
            (snapshot(folders, entries)?, String::new())
        }
    };
    drop(store);
    let docs = std::env::home_dir().unwrap_or_default().join("Documents");
    let path = docs.join(format!("PhraseX{label}-{}.json", today()));
    std::fs::write(&path, serde_json::to_string_pretty(&file).map_err(err)?).map_err(err)?;
    phrasex_listener::reveal(&path);
    Ok(path.display().to_string())
}

/// Saves an imported phrase.
fn import_phrase(store: &mut Store, report: &mut ImportReport, folder: Option<i64>, p: EntryDto, keep_hotkey: bool) -> Res<()> {
    let e = Entry {
        id: 0,
        folder_id: folder,
        name: p.name,
        trigger: Some(p.trigger.trim().to_string()).filter(|t| !t.is_empty()),
        body: p.body,
        mode: if p.immediate { Mode::Immediate } else { Mode::WordEnd },
        case_sensitive: p.case_sensitive,
        enabled: p.enabled,
        // shortcuts are machine-specific: only kept when restoring from the trash
        hotkey: Some(p.hotkey).filter(|h| keep_hotkey && !h.is_empty()),
        color: Some(p.color).filter(|c| valid_color(c, true) && !c.is_empty()),
    };
    store.save(&e).map_err(err)?;
    report.phrases += 1;
    Ok(())
}

/// Adds an export snapshot under `root` (None = top level), keeping its folder tree.
fn import_snapshot(store: &mut Store, report: &mut ImportReport, file: ExportFile, root: Option<i64>, keep_hotkeys: bool) -> Res<()> {
    let mut ids: HashMap<i64, i64> = HashMap::new();
    // parents before children: repeat until every folder is placed
    let mut pending = file.folders;
    while !pending.is_empty() {
        let before = pending.len();
        let mut rest = Vec::new();
        for f in pending {
            match f.parent_id {
                Some(p) if !ids.contains_key(&p) => rest.push(f),
                parent => {
                    let new_parent = parent.and_then(|p| ids.get(&p).copied()).or(root);
                    let id = store.add_folder(new_parent, &f.name).map_err(err)?;
                    if keep_hotkeys && !f.hotkey.is_empty() {
                        store.set_folder_hotkey(id, Some(&f.hotkey)).map_err(err)?;
                    }
                    if !f.color.is_empty() && valid_color(&f.color, false) {
                        store.set_folder_color(id, Some(&f.color)).map_err(err)?;
                    }
                    ids.insert(f.id, id);
                    report.folders += 1;
                }
            }
        }
        if rest.len() == before {
            break; // broken parent links: drop them
        }
        pending = rest;
    }
    for p in file.phrases {
        let folder = p.folder_id.and_then(|f| ids.get(&f).copied()).or(root);
        import_phrase(store, report, folder, p, keep_hotkeys)?;
    }
    Ok(())
}

/// Ctrl+C / Ctrl+V in the tree: copies of folders (with their content) and phrases under `target`.
/// Abbreviations are kept, shortcuts are not (a shortcut works only once).
#[tauri::command]
fn paste_items(app: AppHandle, state: State<AppState>, folders: Vec<i64>, entries: Vec<i64>, target: Option<i64>) -> Res<ImportReport> {
    let mut store = state.store.lock().unwrap();
    own_only(&store, &[], &[target])?;
    remember(&app, &state, &store, "");
    let mut report = ImportReport { phrases: 0, folders: 0 };
    for id in folders {
        let (file, _, _) = folder_snapshot(&store, id)?;
        import_snapshot(&mut store, &mut report, file, target, false)?;
    }
    let mut picked: Vec<Entry> = store.entries().map_err(err)?.into_iter().filter(|e| entries.contains(&e.id)).collect();
    picked.iter_mut().for_each(|e| e.folder_id = None);
    let file = snapshot(vec![], picked)?;
    import_snapshot(&mut store, &mut report, file, target, false)?;
    reload(&app, &store)?;
    Ok(report)
}

/// Imports a Phrase X JSON export, or a CSV with columns description;abbreviation;text
/// (comma or semicolon separated, header optional). Everything lands in a new folder.
#[tauri::command]
fn import_data(app: AppHandle, state: State<AppState>, content: String, file_name: String) -> Res<ImportReport> {
    import_check(&content, &file_name)?;
    let mut store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    let mut report = ImportReport { phrases: 0, folders: 0 };
    let file: Option<ExportFile> = if content.trim_start().starts_with('{') {
        Some(serde_json::from_str(&content).map_err(|_| "import_invalid".to_string())?)
    } else {
        None
    };
    let base = file_name.rsplit(['\\', '/']).next().unwrap_or("Import").to_string();
    let root = Some(store.add_folder(None, &format!("Import {base}")).map_err(err)?);
    report.folders += 1;
    match file {
        Some(file) => import_snapshot(&mut store, &mut report, file, root, false)?,
        None => {
            for (i, cols) in parse_csv(&content).into_iter().enumerate() {
                if cols.len() < 3 || (i == 0 && ["testo", "text"].contains(&cols[2].trim().to_lowercase().as_str())) {
                    continue; // header or incomplete row
                }
                let p = EntryDto {
                    id: 0, folder_id: None, name: cols[0].clone(), trigger: cols[1].clone(), body: cols[2].clone(),
                    immediate: true, case_sensitive: false, enabled: true, hotkey: String::new(), color: String::new(), uses: 0, shared: false,
                };
                import_phrase(&mut store, &mut report, root, p, false)?;
            }
        }
    }
    reload(&app, &store)?;
    Ok(report)
}

/// Refuses files that aren't text: PhraseExpress libraries/exports (.pexdb/.pxp are encrypted) and binaries,
/// which the browser hands over as text full of U+FFFD and would become hundreds of garbage phrases.
fn import_check(content: &str, file_name: &str) -> Result<(), String> {
    let ext = file_name.rsplit('.').next().unwrap_or("").to_lowercase();
    if ["pexdb", "pxp", "pex"].contains(&ext.as_str()) {
        return Err("import_phraseexpress".into());
    }
    let bad = content.chars().filter(|&c| c == '\u{FFFD}' || c == '\0').count();
    if bad > 3 && bad * 100 > content.chars().count() {
        return Err("import_invalid".into());
    }
    Ok(())
}

// ---------- trash ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrashDto {
    id: i64,
    label: String,
    is_folder: bool,
    deleted_at: String,
}

#[tauri::command]
fn trash(state: State<AppState>) -> Res<Vec<TrashDto>> {
    let store = state.store.lock().unwrap();
    Ok(store
        .trash()
        .map_err(err)?
        .into_iter()
        .map(|t| TrashDto { id: t.id, label: t.label, is_folder: t.is_folder, deleted_at: t.deleted_at })
        .collect())
}

/// Puts the item back where it was (top level if that folder is gone too).
#[tauri::command]
fn trash_restore(app: AppHandle, state: State<AppState>, id: i64) -> Res<ImportReport> {
    let mut store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    let mut report = ImportReport { phrases: 0, folders: 0 };
    let Some((parent, payload)) = store.trash_entry(id).map_err(err)? else { return Ok(report) };
    let file: ExportFile = serde_json::from_str(&payload).map_err(err)?;
    import_snapshot(&mut store, &mut report, file, parent, true)?;
    store.take_trash(id).map_err(err)?; // only once it is back: a failed restore keeps it in the trash
    reload(&app, &store)?;
    Ok(report)
}

/// Deletes one trashed item for good.
#[tauri::command]
fn trash_delete(app: AppHandle, state: State<AppState>, id: i64) -> Res<()> {
    let store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    store.take_trash(id).map(drop).map_err(err)
}

#[tauri::command]
fn trash_clear(app: AppHandle, state: State<AppState>) -> Res<()> {
    let store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    store.clear_trash().map_err(err)
}

/// Minimal CSV: `,` or `;` separator (auto), double quotes with "" escapes, multi-line quoted cells.
fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let first = text.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() > first.matches(',').count() { ';' } else { ',' };
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            c if c == sep && !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

/// Daily database copy in the "backups" folder of the data folder, keeping the 10 most recent.
fn daily_backup(store: &Store) {
    let dir = data_dir().join("backups");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(format!("phrasex-{}.db", today()));
    if !path.exists() {
        let _ = store.backup_to(&path);
    }
    let mut files: Vec<_> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    files.sort();
    for old in files.iter().rev().skip(10) {
        let _ = std::fs::remove_file(old);
    }
}

/// Common Italian misspellings, as normal phrases in an "Autocorrezione" folder (editable, removable).
const AUTOCORRECT_IT: &[(&str, &str)] = &[
    ("perchè", "perché"), ("poichè", "poiché"), ("affinchè", "affinché"), ("benchè", "benché"), ("finchè", "finché"),
    ("nè", "né"), ("sè", "sé"), ("pò", "po'"), ("stò", "sto"), ("stà", "sta"), ("fà", "fa"), ("quì", "qui"),
    ("quà", "qua"), ("sù", "su"), ("qual'è", "qual è"), ("un'altro", "un altro"), ("qualcun'altro", "qualcun altro"),
    ("ad'esempio", "ad esempio"), ("sopratutto", "soprattutto"), ("propio", "proprio"), ("daccordo", "d'accordo"),
    ("pultroppo", "purtroppo"), ("inquanto", "in quanto"), ("aereoporto", "aeroporto"), ("areoplano", "aeroplano"),
    ("metereologico", "meteorologico"), ("eccezzionale", "eccezionale"), ("coscenza", "coscienza"),
    ("efficenza", "efficienza"), ("sufficente", "sufficiente"), ("beneficienza", "beneficenza"),
    ("ingegniere", "ingegnere"), ("accellerare", "accelerare"), ("celebrale", "cerebrale"),
];

#[tauri::command]
fn install_autocorrect(app: AppHandle, state: State<AppState>) -> Res<usize> {
    let store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    let folder = store.add_folder(None, "Autocorrezione").map_err(err)?;
    let mut added = 0;
    for (wrong, right) in AUTOCORRECT_IT {
        if store.save(&Entry::new(Some(folder), &format!("{wrong} → {right}"), wrong, right)).is_ok() {
            added += 1;
        }
    }
    reload(&app, &store)?;
    Ok(added)
}

#[tauri::command]
fn open_backups() {
    phrasex_listener::open(&data_dir().join("backups").to_string_lossy());
}

#[tauri::command]
fn clips(state: State<AppState>) -> Res<Vec<ClipDto>> {
    let store = state.store.lock().unwrap();
    use base64::Engine;
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(store
        .clips()
        .map_err(err)?
        .into_iter()
        .map(|(id, text, image)| match image {
            Some(png) => ClipDto { id, text: String::new(), image: format!("data:image/png;base64,{}", b64.encode(png)) },
            None => ClipDto { id, text, image: String::new() },
        })
        .collect())
}

/// Pastes a history item as is (no macros) into the last used app.
#[tauri::command]
fn clip_insert(app: AppHandle, state: State<AppState>, id: i64) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    let clip = state.store.lock().unwrap().clip(id).ok().flatten();
    if let Some((text, image)) = clip {
        std::thread::spawn(move || {
            let _one_at_a_time = DELIVER.lock().unwrap_or_else(|p| p.into_inner());
            phrasex_listener::restore_focus();
            match image {
                Some(png) => phrasex_listener::inject_image(&png),
                None => phrasex_listener::inject(0, &text),
            }
        });
    }
}

#[tauri::command]
fn clip_delete(state: State<AppState>, id: i64) -> Res<()> {
    state.store.lock().unwrap().delete_clip(id).map_err(err)
}

#[tauri::command]
fn clip_clear(state: State<AppState>) -> Res<()> {
    state.store.lock().unwrap().clear_clips().map_err(err)
}

/// Turns a history item into a phrase and opens it in the editor.
#[tauri::command]
fn clip_to_phrase(app: AppHandle, state: State<AppState>, id: i64) -> Res<i64> {
    let store = state.store.lock().unwrap();
    remember(&app, &state, &store, "");
    let text = match store.clip(id).map_err(err)? {
        Some((text, None)) => text,
        _ => return Err("not found".into()), // gone, or a picture
    };
    let name: String = text.lines().next().unwrap_or("").chars().take(40).collect();
    let new_id = store.save(&Entry::new(None, name.trim(), "", &text)).map_err(err)?;
    reload(&app, &store)?;
    drop(store);
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    show_main(&app);
    let _ = app.emit_to("main", "open-entry", new_id);
    Ok(new_id)
}

#[tauri::command]
fn popup_hide(app: AppHandle, state: State<AppState>) {
    if let Some(w) = app.get_webview_window("popup") {
        // closed with Esc (not because the user clicked elsewhere): back to their app. Windows does it alone.
        #[cfg(target_os = "macos")]
        if w.is_focused().unwrap_or(false) {
            std::thread::spawn(phrasex_listener::restore_focus);
        }
        let _ = w.hide();
    }
    state.choice.lock().unwrap().take(); // closing the chooser = cancel
    split::closed();
}

/// Several phrases share what was typed (or pressed): ask which one, next to the caret.
/// The chooser renders while hidden, measures itself and calls `choice_reveal`, so it appears
/// at once, already filled and sized to its content.
fn offer_choice(app: &AppHandle, choice: Choice) {
    let ids = choice.ids.clone();
    *app.state::<AppState>().choice.lock().unwrap() = Some(choice);
    let _ = app.emit_to("popup", "popup-show", serde_json::json!({ "mode": "choose", "ids": ids }));
    // the page never answered (still loading, or broken): show it anyway at a usual size
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(400));
        let hidden = app.get_webview_window("popup").is_some_and(|w| !w.is_visible().unwrap_or(true));
        if hidden && app.state::<AppState>().choice.lock().unwrap().is_some() {
            reveal_popup(&app, Place::Caret, 440.0, 330.0);
        }
    });
}

/// The chooser is rendered and `height` (logical px) tall: show it.
#[tauri::command]
fn choice_reveal(app: AppHandle, state: State<AppState>, height: f64) {
    if state.choice.lock().unwrap().is_some() {
        reveal_popup(&app, Place::Caret, 440.0, height.clamp(80.0, 640.0));
    }
}

/// Inserts the picked phrase in place of the typed abbreviation; `None` = cancel (the text stays as typed).
#[tauri::command]
fn choice_pick(app: AppHandle, state: State<AppState>, id: Option<i64>) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
    let Some(choice) = state.choice.lock().unwrap().take() else { return };
    let body = id.filter(|id| choice.ids.contains(id)).and_then(|id| {
        let store = state.store.lock().unwrap();
        store.entries().ok()?.into_iter().find(|e| e.id == id).map(|e| (id, e.body))
    });
    let app = app.clone();
    std::thread::spawn(move || match body {
        Some((id, body)) => {
            if deliver(&app, choice.backspaces, &format!("{body}{}", choice.suffix), choice.case).is_some() {
                let _ = app.state::<AppState>().store.lock().unwrap().count_use(id);
            }
        }
        None => phrasex_listener::restore_focus(),
    });
}

/// macOS hasn't been told yet to let Phrase X type in the other apps (always false on Windows).
#[tauri::command]
fn permission_missing() -> bool {
    phrasex_listener::permission_missing()
}

#[tauri::command(async)]
fn ask_permission(app: AppHandle) {
    phrasex_listener::ask_permission(&app.config().identifier);
}

/// The main window tells which kind of field has the focus.
#[tauri::command]
fn set_no_expand(state: State<AppState>, on: bool) {
    state.no_expand.store(on, Relaxed);
}

/// A global shortcut was pressed. Call it on the main thread.
fn hotkey_pressed(app: &AppHandle, shortcut: u32) {
    let state = app.state::<AppState>();
    if Some(shortcut) == *state.popup_hotkey.lock().unwrap() {
        show_popup(app, "phrases");
    } else if Some(shortcut) == *state.clip_hotkey.lock().unwrap() {
        show_popup(app, "clips");
    } else if let Some(area) = state.shot_hotkeys.lock().unwrap().get(&shortcut).copied() {
        std::thread::spawn(move || phrasex_listener::screenshot(area));
    } else if Some(shortcut) == *state.split_hotkey.lock().unwrap() {
        split::pressed(app);
    } else if let Some(ids) = state.hotkeys.lock().unwrap().get(&shortcut).cloned() {
        match ids[..] {
            [] => {} // folder shortcut on a folder with no enabled phrases
            [id] => insert_phrase(app, id),
            _ => offer_choice(app, Choice { ids, backspaces: 0, case: Case::AsIs, suffix: String::new() }),
        }
    }
}

/// A shortcut field starts/stops listening: global hotkeys off/on so it can record any combination.
/// When it stops, a shortcut of the Settings that another program already uses comes back as an error.
#[tauri::command]
fn set_recording_hotkey(app: AppHandle, state: State<AppState>, on: bool) -> Res<()> {
    state.recording.store(on, Relaxed);
    phrasex_listener::record_combos(on);
    let store = state.store.lock().unwrap();
    let (_, _, failed) = reload(&app, &store)?;
    failed.map_or(Ok(()), |code| Err(code.into()))
}

#[tauri::command]
fn form_pending(state: State<AppState>) -> Option<Vec<FieldDto>> {
    state.form.lock().unwrap().as_ref().map(|p| p.fields.clone())
}

#[tauri::command]
fn form_submit(state: State<AppState>, answers: Option<HashMap<String, String>>) {
    if let Some(p) = state.form.lock().unwrap().take() {
        let _ = p.reply.send(answers);
    }
}

// ---------- inserting text ----------

/// Real clock/clipboard + the form window for fill-in fields.
struct AppContext<'a> {
    app: &'a AppHandle,
}

impl Context for AppContext<'_> {
    fn now(&self) -> DateTime {
        phrasex_listener::System.now()
    }

    fn clipboard(&self) -> String {
        phrasex_listener::System.clipboard()
    }

    fn form(&self, fields: &[Field]) -> Option<HashMap<String, String>> {
        let (tx, rx) = mpsc::channel();
        let dto: Vec<FieldDto> = fields.iter().map(FieldDto::from).collect();
        let state = self.app.state::<AppState>();
        *state.form.lock().unwrap() = Some(PendingForm { fields: dto.clone(), reply: tx });
        let w = self.app.get_webview_window("form")?;
        phrasex_listener::release_keys(); // to write in it
        let _ = w.center();
        show_small(&w);
        let _ = self.app.emit_to("form", "form-request", &dto);
        let answer = rx.recv_timeout(Duration::from_secs(900)).ok().flatten();
        state.form.lock().unwrap().take();
        let _ = w.hide();
        answer
    }

    fn lang(&self) -> &str {
        let state = self.app.state::<AppState>();
        let store = state.store.lock().unwrap();
        if lang(&store) == "en" { "en" } else { "it" }
    }

    fn phrase(&self, key: &str) -> Option<String> {
        let state = self.app.state::<AppState>();
        let store = state.store.lock().unwrap();
        let key = key.to_lowercase();
        store.entries().ok()?.into_iter().find(|e| {
            e.name.to_lowercase() == key || e.trigger.as_deref().is_some_and(|t| t.to_lowercase() == key)
        }).map(|e| e.body)
    }

    fn counter(&self, name: &str) -> u64 {
        let state = self.app.state::<AppState>();
        let store = state.store.lock().unwrap();
        let k = format!("counter:{name}");
        let next = store.setting(&k).ok().flatten().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) + 1;
        let _ = store.set_setting(&k, &next.to_string());
        next
    }

    fn random(&self, n: usize) -> usize {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
        nanos as usize % n.max(1)
    }
}

/// Renders macros (maybe asking a form), returns focus to the user's app and inserts.
/// Returns how many characters were inserted (for undo), `None` if cancelled.
fn deliver(app: &AppHandle, backspaces: usize, body: &str, case: Case) -> Option<usize> {
    let _one_at_a_time = DELIVER.lock().unwrap_or_else(|p| p.into_inner());
    let form_fill = body.contains('\t'); // user name <Tab> password: see the Text action below
    let actions = macros::render_actions(body, &AppContext { app });
    phrasex_listener::restore_focus();
    let mut actions = actions?;
    // from the first erased letter to the last key: what the user types meanwhile comes after the whole phrase
    let mut hold = Some(phrasex_listener::HoldKeys::start());
    // line breaks at the very end of the phrase press Enter (confirm a login or a form); inside the
    // text they stay line breaks. Not with {cursor}: the caret goes back into the text afterwards.
    let mut enters = 0;
    if !actions.iter().any(|a| matches!(a, Action::Cursor)) {
        if let Some(Action::Text(t)) = actions.last_mut() {
            while t.ends_with('\n') {
                t.pop();
                if t.ends_with('\r') {
                    t.pop();
                }
                enters += 1;
            }
        }
    }
    phrasex_listener::inject(backspaces, "");
    let (mut inserted, mut after_cursor, mut only_text, mut first) = (0usize, None::<usize>, true, true);
    for action in actions {
        match action {
            Action::Text(t) => {
                // Capitalize only the very start; upper case applies everywhere.
                let t = if first || case == Case::Upper { case.apply(&t) } else { t };
                first = false;
                // a tab in the text presses Tab (next field, e.g. user name -> password in a login box):
                // pasted as a character it would stay in the same field. In such a form phrase a line
                // break presses Enter (log in); elsewhere it stays a line break, so chats don't send early.
                for piece in t.split_inclusive(|c| c == '\t' || (form_fill && c == '\n')) {
                    let (text, key) = match piece.strip_suffix('\t') {
                        Some(text) => (text, Some("Tab")),
                        None => match piece.strip_suffix('\n').filter(|_| form_fill) {
                            Some(text) => (text.trim_end_matches('\r'), Some("Enter")),
                            None => (piece, None),
                        },
                    };
                    if !text.is_empty() {
                        phrasex_listener::inject(0, text);
                    }
                    if let Some(k) = key {
                        only_text = false;
                        phrasex_listener::send_key(k);
                    }
                }
                let n = t.replace("\r\n", "\n").chars().count();
                inserted += n;
                if let Some(c) = after_cursor.as_mut() {
                    *c += n;
                }
            }
            Action::Key(k) => {
                only_text = false;
                phrasex_listener::send_key(&k);
            }
            Action::Wait(ms) => {
                drop(hold.take()); // it can be long: the keyboard must not look dead
                phrasex_listener::release_keys();
                std::thread::sleep(Duration::from_millis(ms));
                hold = Some(phrasex_listener::HoldKeys::start());
            }
            Action::Cursor => {
                only_text = false;
                after_cursor = Some(0);
            }
            Action::Open(target) => {
                only_text = false;
                phrasex_listener::open(&target);
            }
        }
    }
    for _ in 0..enters {
        only_text = false;
        phrasex_listener::send_key("Enter");
    }
    if let Some(n) = after_cursor {
        phrasex_listener::press_left(n);
    }
    // Undo is only reliable when we typed plain text.
    only_text.then_some(inserted)
}

/// Inserts a stored phrase (popup, tray, hotkey) into the last used app, off the UI thread.
fn insert_phrase(app: &AppHandle, id: i64) {
    let body = {
        let state = app.state::<AppState>();
        let store = state.store.lock().unwrap();
        store.entries().ok().and_then(|es| es.into_iter().find(|e| e.id == id)).map(|e| e.body)
    };
    if let Some(body) = body {
        let app = app.clone();
        std::thread::spawn(move || {
            if deliver(&app, 0, &body, Case::AsIs).is_some() {
                let _ = app.state::<AppState>().store.lock().unwrap().count_use(id);
            }
        });
    }
}

/// Expansion loop: never touches the UI thread, so the editor can't slow down typing anywhere.
fn run_engine(app: AppHandle, keys: mpsc::Receiver<Key>) {
    let state = app.state::<AppState>();
    let (engine, paused, excluded) = (state.engine.clone(), state.paused.clone(), state.excluded.clone());
    let mut undo: Option<(usize, String)> = None; // (inserted chars, what the user typed)
    let mut exe = (0isize, String::new()); // foreground window -> executable, cached
    while let Ok(key) = keys.recv() {
        phrasex_listener::CAPITAL_NEXT.store(false, Relaxed); // set again below only when allowed here
        let fg = phrasex_listener::foreground_window();
        if fg != exe.0 {
            exe = (fg, phrasex_listener::foreground_exe());
        }
        // In our own windows only the main editor expands, and not in its abbreviation/shortcut/search fields.
        let own_blocked = phrasex_listener::foreground_is_own_process()
            && (fg != state.main_window.load(Relaxed) || state.no_expand.load(Relaxed));
        let blocked = paused.load(Relaxed) || own_blocked || excluded.lock().unwrap().contains(&exe.1);
        if blocked {
            engine.lock().unwrap().feed(Key::Reset);
            undo = None;
            continue;
        }
        // Backspace right after an expansion puts back exactly what was typed.
        if key == Key::Backspace {
            if let Some((inserted, typed)) = undo.take() {
                phrasex_listener::inject(inserted.saturating_sub(1), &typed);
                engine.lock().unwrap().feed(Key::Reset);
                continue;
            }
        }
        undo = None;
        let hit = engine.lock().unwrap().feed(key);
        if hit.is_none() {
            phrasex_listener::CAPITAL_NEXT.store(engine.lock().unwrap().capital_next(), Relaxed);
        }
        if let Some(e) = hit {
            if e.ids.len() > 1 {
                offer_choice(&app, Choice { ids: e.ids, backspaces: e.backspaces, case: e.case, suffix: e.suffix });
                continue;
            }
            let _hold = phrasex_listener::HoldKeys::start(); // at once: each key that gets past would be erased instead of the abbreviation
            let mut backspaces = e.backspaces;
            if cfg!(target_os = "macos") {
                // those that did get past before it: erased too, and typed again after the phrase
                let Some(after) = phrasex_engine::typed_after(keys.try_iter()) else { continue };
                backspaces += after.chars().count();
                phrasex_listener::hold_again(&after);
            }
            undo = deliver(&app, backspaces, &e.text, e.case).map(|n| (n, e.typed.clone()));
            if phrasex_listener::keys_held() {
                undo = None; // they go in after the phrase: a Backspace is for them
            }
            let _ = state.store.lock().unwrap().count_use_typed(&e.typed);
            while keys.try_recv().is_ok() {} // keys typed in a form or during injection are not triggers
            engine.lock().unwrap().feed(Key::Reset);
        }
    }
}

/// Polls the clipboard sequence number and stores what the user copies (when history is on).
fn watch_clipboard(app: AppHandle) {
    let mut seen = phrasex_listener::clipboard_sequence();
    let mut empty = 0;
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if phrasex_listener::needs_restart() {
            app.restart();
        }
        // scripts/reinstall.cmd asks us to quit: when we run as administrator it can't kill us
        if std::fs::remove_file(data_dir().join("quit-request")).is_ok() {
            app.exit(0);
            return;
        }
        let seq = phrasex_listener::clipboard_sequence();
        if seq == seen {
            continue;
        }
        let before = std::mem::replace(&mut seen, seq);
        let state = app.state::<AppState>();
        let enabled = state.store.lock().unwrap().setting("clip_history").ok().flatten().as_deref() != Some("off");
        if !enabled {
            continue;
        }
        if let Some(text) = phrasex_listener::copied_text() {
            let _ = state.store.lock().unwrap().add_clip(&text);
        } else if let Some(png) = phrasex_listener::copied_image() {
            use sha2::Digest;
            let hash = sha2::Sha256::digest(&png);
            // dedup key in the text column; the control character keeps it apart from any copied text
            let key = format!("{}img:{}", char::from(1u8), hash[..8].iter().map(|b| format!("{b:02x}")).collect::<String>());
            let _ = state.store.lock().unwrap().add_image_clip(&key, &png);
        } else if empty < 3 {
            // a Mac's screenshot announces itself a moment before the picture is there: look again
            empty += 1;
            seen = before;
            continue;
        }
        empty = 0;
    }
}

// ---------- updates (GitHub Releases) ----------

/// Newer version found, shown in the toolbar and in Settings.
static UPDATE: Mutex<Option<String>> = Mutex::new(None);

/// Looks for a newer version on GitHub: at start, every few hours (Phrase X stays open for days) and from Settings.
#[tauri::command]
async fn update_check(app: AppHandle) -> Res<Option<String>> {
    use tauri_plugin_updater::UpdaterExt;
    let found = app.updater().map_err(err)?.check().await.map_err(|_| "update_check_failed")?.map(|u| u.version);
    *UPDATE.lock().unwrap() = found.clone();
    let _ = app.emit("update-available", &found);
    Ok(found)
}

#[tauri::command]
fn update_available() -> Option<String> {
    UPDATE.lock().unwrap().clone()
}

/// Downloads the new version and runs its installer (which closes Phrase X and starts the new one).
#[tauri::command]
async fn update_install(app: AppHandle) -> Res<()> {
    use tauri_plugin_updater::UpdaterExt;
    let update = app.updater().map_err(err)?.check().await.map_err(err)?.ok_or("no_update")?;
    update.download_and_install(|_, _| {}, || {}).await.map_err(err)?;
    app.restart();
}

// ---------- windows & tray ----------

fn tr(lang: &str, key: &str) -> &'static str {
    let it = lang != "en";
    match key {
        "open" => if it { "Apri Phrase X" } else { "Open Phrase X" },
        "pause" => if it { "Pausa espansioni" } else { "Pause expansions" },
        "insert" => if it { "Inserisci frase" } else { "Insert phrase" },
        "search" => if it { "Cerca e inserisci…" } else { "Search and insert…" },
        "clips" => if it { "Cronologia appunti…" } else { "Clipboard history…" },
        "settings" => if it { "Impostazioni" } else { "Settings" },
        _ => if it { "Esci" } else { "Quit" },
    }
}

fn tray_menu(app: &AppHandle, store: &Store, lang: &str, paused: bool) -> tauri::Result<Menu<Wry>> {
    let folders = store.folders().unwrap_or_default();
    let entries = store.entries().unwrap_or_default();
    let phrases = phrase_items(app, &folders, &entries, None)?;
    let phrase_refs: Vec<&dyn IsMenuItem<Wry>> = phrases.iter().map(|b| b.as_ref()).collect();
    let open = MenuItem::with_id(app, "open", tr(lang, "open"), true, None::<&str>)?;
    let search = MenuItem::with_id(app, "search", tr(lang, "search"), true, None::<&str>)?;
    let clips = MenuItem::with_id(app, "clips", tr(lang, "clips"), true, None::<&str>)?;
    let insert = Submenu::with_items(app, tr(lang, "insert"), !phrase_refs.is_empty(), &phrase_refs)?;
    let pause = CheckMenuItem::with_id(app, "pause", tr(lang, "pause"), true, paused, None::<&str>)?;
    let settings = MenuItem::with_id(app, "settings", tr(lang, "settings"), true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", tr(lang, "quit"), true, None::<&str>)?;
    let (s1, s2) = (PredefinedMenuItem::separator(app)?, PredefinedMenuItem::separator(app)?);
    Menu::with_items(app, &[&open, &search, &clips, &insert, &s1, &pause, &settings, &s2, &quit])
}

fn phrase_items(app: &AppHandle, folders: &[Folder], entries: &[Entry], parent: Option<i64>) -> tauri::Result<Vec<Box<dyn IsMenuItem<Wry>>>> {
    let mut out: Vec<Box<dyn IsMenuItem<Wry>>> = Vec::new();
    for f in folders.iter().filter(|f| f.parent_id == parent) {
        let children = phrase_items(app, folders, entries, Some(f.id))?;
        let refs: Vec<&dyn IsMenuItem<Wry>> = children.iter().map(|b| b.as_ref()).collect();
        out.push(Box::new(Submenu::with_items(app, f.name.replace('&', "&&"), !refs.is_empty(), &refs)?));
    }
    for e in entries.iter().filter(|e| e.folder_id == parent && e.enabled) {
        let label = if e.name.is_empty() { e.trigger.clone().unwrap_or_default() } else { e.name.clone() };
        out.push(Box::new(MenuItem::with_id(app, format!("phrase:{}", e.id), label.replace('&', "&&"), true, None::<&str>)?));
    }
    Ok(out)
}

fn show_main(app: &AppHandle) {
    // in the Dock only while the window is open, like the Windows taskbar
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Regular);
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

/// The system's own handle of a window (HWND; on a Mac the NSWindow pointer).
fn handle_of(w: &tauri::WebviewWindow) -> Option<isize> {
    #[cfg(windows)]
    return w.hwnd().ok().map(|h| h.0 as isize);
    #[cfg(target_os = "macos")]
    return w.ns_window().ok().map(|p| p as isize);
}

/// Shows the popup or the form and gives it the keyboard.
fn show_small(w: &tauri::WebviewWindow) {
    let _ = w.show();
    // on a Mac they are panels: showing is enough, and focusing would make Phrase X the active app
    #[cfg(windows)]
    let _ = w.set_focus();
}

/// The menu bar (Windows has none): macOS needs it for Cmd+C / Cmd+V in the fields. In the app's language.
#[cfg(target_os = "macos")]
fn menu_bar(app: &AppHandle, lang: &str) -> tauri::Result<()> {
    static SHOWN: Mutex<String> = Mutex::new(String::new());
    let mut shown = SHOWN.lock().unwrap();
    if *shown == lang {
        return Ok(());
    }
    type P = PredefinedMenuItem<Wry>;
    let tr = |it: &'static str, en: &'static str| Some(if lang == "en" { en } else { it });
    let line = || P::separator(app);
    let settings = MenuItem::with_id(app, "settings", tr("Impostazioni…", "Settings…").unwrap(), true, Some("Cmd+,"))?;
    // ours, not macOS's: those know only the text fields
    let undo = MenuItem::with_id(app, "undo", tr("Annulla", "Undo").unwrap(), true, Some("Cmd+Z"))?;
    let redo = MenuItem::with_id(app, "redo", tr("Ripristina", "Redo").unwrap(), true, Some("Cmd+Shift+Z"))?;
    let menu = Menu::with_items(app, &[
        &Submenu::with_items(app, "Phrase X", true, &[
            &settings, &line()?,
            &P::hide(app, tr("Nascondi Phrase X", "Hide Phrase X"))?, &P::hide_others(app, tr("Nascondi altre", "Hide Others"))?, &line()?,
            &P::quit(app, tr("Esci da Phrase X", "Quit Phrase X"))?,
        ])?,
        &Submenu::with_items(app, tr("Modifica", "Edit").unwrap(), true, &[
            &undo, &redo, &line()?,
            &P::cut(app, tr("Taglia", "Cut"))?, &P::copy(app, tr("Copia", "Copy"))?, &P::paste(app, tr("Incolla", "Paste"))?,
            &P::select_all(app, tr("Seleziona tutto", "Select All"))?,
        ])?,
        &Submenu::with_items(app, tr("Finestra", "Window").unwrap(), true, &[
            &P::minimize(app, tr("Contrai", "Minimize"))?, &P::close_window(app, tr("Chiudi", "Close"))?,
        ])?,
    ])?;
    app.set_menu(menu)?;
    *shown = lang.into();
    Ok(())
}

/// Opens the search popup ("phrases" or "clips") next to the mouse, inside the current monitor.
fn show_popup(app: &AppHandle, mode: &str) {
    let _ = app.emit_to("popup", "popup-show", serde_json::json!({ "mode": mode, "ids": [] })); // repaint before it shows
    reveal_popup(app, Place::Mouse, 460.0, 440.0);
}

/// Where the popup opens: the chooser at the caret, the search at the mouse, the open windows in the middle of a screen.
#[derive(PartialEq)]
enum Place {
    Caret,
    Mouse,
    Middle(phrasex_listener::Frame),
}

/// Sizes and places the popup and shows it.
fn reveal_popup(app: &AppHandle, place: Place, lw: f64, lh: f64) {
    let Some(w) = app.get_webview_window("popup") else { return };
    let choosing = place == Place::Caret;
    if !matches!(place, Place::Middle(_)) {
        split::closed(); // it shows something else now
    }
    let (x, y) = if choosing { phrasex_listener::caret_pos() } else { None }.unwrap_or_else(phrasex_listener::cursor_pos);
    let _ = w.set_size(tauri::LogicalSize::new(lw, lh));
    // Windows places windows in physical pixels, a Mac in points
    let mac = cfg!(target_os = "macos");
    let scale = if mac { 1.0 } else { w.scale_factor().unwrap_or(1.0) };
    let (width, height) = ((lw * scale) as i32, (lh * scale) as i32);
    let (mut px, mut py) = if choosing { (x, y + 6) } else { (x - 20, y + 16) };
    for m in w.available_monitors().unwrap_or_default() {
        let unit = if mac { m.scale_factor() } else { 1.0 };
        let [left, top, wide, high] = [m.position().x as f64, m.position().y as f64, m.size().width as f64, m.size().height as f64].map(|v| (v / unit) as i32);
        if x >= left && x < left + wide && y >= top && y < top + high {
            px = px.clamp(left, left + wide - width);
            py = py.clamp(top, top + high - height - 48);
        }
        if let Place::Middle([ax, ay, aw, ah]) = place {
            if ax >= left && ax < left + wide && ay >= top && ay < top + high {
                let scale = if mac { 1.0 } else { m.scale_factor() }; // of that screen: the popup takes it on arriving
                (px, py) = (ax + (aw - (lw * scale) as i32) / 2, ay + (ah - (lh * scale) as i32) / 2);
            }
        }
    }
    let _ = if mac { w.set_position(LogicalPosition::new(px, py)) } else { w.set_position(PhysicalPosition::new(px, py)) };
    #[cfg(windows)]
    if let Some(hwnd) = handle_of(&w) {
        phrasex_listener::no_transitions(hwnd); // no Windows fade-in: there at once
        if place != Place::Mouse {
            let _ = w.show();
            phrasex_listener::force_foreground(hwnd); // the user is typing in another app
        }
    }
    show_small(&w);
}

fn main() {
    #[cfg(target_os = "macos")]
    phrasex_listener::prepare();
    let (store, _) = Store::open_default().expect("database");
    let minimized = std::env::args().any(|a| a == "--minimized");
    // "run as administrator": a normal start hands over to the elevated task and exits. The flag
    // marks the elevated start, so a failed elevation can never loop.
    #[cfg(windows)]
    let launch = store.setting(admin::LAUNCH_FLAG).ok().flatten().unwrap_or_default();
    #[cfg(windows)]
    let minimized = minimized || launch == "min";
    #[cfg(windows)]
    if !launch.is_empty() {
        let _ = store.set_setting(admin::LAUNCH_FLAG, "");
    } else if store.setting("run_as_admin").ok().flatten().as_deref() == Some("on") && !phrasex_listener::is_elevated() {
        let _ = store.set_setting(admin::LAUNCH_FLAG, if minimized { "min" } else { "show" });
        if admin::run_task() {
            return;
        }
        let _ = store.set_setting(admin::LAUNCH_FLAG, ""); // task gone: keep running normally
    }
    let engine = Arc::new(Mutex::new(Engine::new(vec![]))); // filled by reload() in setup

    #[allow(unused_mut)] // only the Mac changes it
    let mut app = tauri::Builder::default()
        // or Windows gives our keyboard hook no key while a window of ours is in front (Tauri asks for the raw input then)
        .device_event_filter(tauri::DeviceEventFilter::Always)
        .plugin(tauri_plugin_single_instance::init(|app, _, _| show_main(app)))
        .plugin(tauri_plugin_autostart::init(MacosLauncher::LaunchAgent, Some(vec!["--minimized"])))
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state() != ShortcutState::Pressed {
                        return;
                    }
                    hotkey_pressed(app, shortcut.id());
                })
                .build(),
        )
        .manage(AppState {
            store: Mutex::new(store),
            engine,
            paused: Arc::new(AtomicBool::new(false)),
            excluded: Arc::new(Mutex::new(Vec::new())),
            hotkeys: Mutex::new(HashMap::new()),
            popup_hotkey: Mutex::new(None),
            clip_hotkey: Mutex::new(None),
            shot_hotkeys: Mutex::new(HashMap::new()),
            split_hotkey: Mutex::new(None),
            form: Mutex::new(None),
            choice: Mutex::new(None),
            main_window: AtomicIsize::new(0),
            no_expand: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            undo: Mutex::new(Undo::default()),
        })
        .invoke_handler(tauri::generate_handler![
            library, save_entry, delete_entry, add_folder, rename_folder, set_folder_hotkey, reorder_entries, sort_folder, paste_items, set_folder_color, apply_folder_color, move_folder, delete_folder, set_paused,
            settings, save_settings, running_apps, popup_insert, popup_hide, split::split_reveal, split::split_apply, form_pending, form_submit,
            clips, clip_insert, clip_delete, clip_clear, clip_to_phrase, choice_reveal, export_data, import_data, open_backups, install_autocorrect,
            trash, trash_restore, trash_delete, trash_clear, choice_pick, undo, redo, undo_group, set_no_expand, set_recording_hotkey,
            sync_status, sync_login, sync_cancel_login, sync_logout, sync_now, update_available, update_check, update_install, permission_missing, ask_permission
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            TrayIconBuilder::with_id("main")
                .icon(tauri::include_image!("icons/tray.png")) // own size: bold outline at 16-32 px
                .tooltip("Phrase X")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, ev| match ev.id().as_ref() {
                    "open" => show_main(app),
                    "search" => show_popup(app, "phrases"),
                    "clips" => show_popup(app, "clips"),
                    "settings" => {
                        show_main(app);
                        let _ = app.emit_to("main", "open-settings", ());
                    }
                    which @ ("undo" | "redo") => match app.webview_windows().into_values().find(|w| w.is_focused().unwrap_or(false)) {
                        Some(w) if w.label() != "main" => _ = w.eval(format!("document.execCommand('{which}')")),
                        _ => _ = app.emit_to("main", "travel", which),
                    },
                    "pause" => {
                        let state = app.state::<AppState>();
                        let p = !state.paused.load(Relaxed);
                        state.paused.store(p, Relaxed);
                        let _ = app.emit("paused", p);
                    }
                    "quit" => app.exit(0),
                    id => {
                        if let Some(Ok(phrase)) = id.strip_prefix("phrase:").map(str::parse::<i64>) {
                            insert_phrase(app, phrase);
                        }
                    }
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        #[cfg(target_os = "macos")]
                        if phrasex_listener::control_held() {
                            let _ = tray.with_inner_tray_icon(|t| t.show_menu());
                            return;
                        }
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            #[cfg(target_os = "macos")]
            if let Some(tray) = app.tray_by_id("main") {
                let icon = tray.with_inner_tray_icon(|t| t.ns_status_item().map(|i| &*i as *const _ as isize))?;
                icon.into_iter().for_each(phrasex_listener::own_icon_menu);
            }

            {
                let state = handle.state::<AppState>();
                let store = state.store.lock().unwrap();
                reload(&handle, &store)?;
                daily_backup(&store);
            }
            if let Some(main) = app.get_webview_window("main").and_then(|w| handle_of(&w)) {
                phrasex_listener::set_main_window(main);
                handle.state::<AppState>().main_window.store(main, Relaxed);
            }
            #[cfg(target_os = "macos")]
            for label in ["popup", "form"] {
                if let Some(w) = app.get_webview_window(label).and_then(|w| handle_of(&w)) {
                    phrasex_listener::make_panel(w, label == "popup");
                }
            }
            let presser = handle.clone();
            phrasex_listener::on_combo(move |hotkey| {
                if presser.state::<AppState>().recording.load(Relaxed) {
                    let _ = presser.emit_to("main", "combo", hotkey);
                } else if let Some(shortcut) = parse_shortcut(&hotkey) {
                    let app = presser.clone();
                    let _ = presser.run_on_main_thread(move || hotkey_pressed(&app, shortcut.id()));
                }
            });
            let keys = phrasex_listener::start()?;
            let watcher = handle.clone();
            std::thread::spawn(move || run_engine(handle, keys));
            std::thread::spawn(move || watch_clipboard(watcher));
            let syncer = app.handle().clone();
            std::thread::spawn(move || sync_loop(syncer));
            let updater = app.handle().clone();
            std::thread::spawn(move || loop {
                let _ = tauri::async_runtime::block_on(update_check(updater.clone())); // offline: next time
                std::thread::sleep(Duration::from_secs(6 * 3600));
            });

            if !minimized {
                show_main(app.handle());
            }
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing any window keeps Phrase X running in the tray; closing the form cancels it.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
                #[cfg(target_os = "macos")]
                if window.label() == "main" {
                    let _ = window.app_handle().set_activation_policy(tauri::ActivationPolicy::Accessory);
                    phrasex_listener::main_closed();
                }
                if window.label() == "form" {
                    if let Some(p) = window.state::<AppState>().form.lock().unwrap().take() {
                        let _ = p.reply.send(None);
                    }
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while starting Phrase X");
    #[cfg(target_os = "macos")]
    if minimized {
        app.set_activation_policy(tauri::ActivationPolicy::Accessory); // not in the Dock until the window opens
    }
    app.run(|_app, _event| {
        // opened again from Finder or the Dock while already running
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen { .. } = _event {
            show_main(_app);
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn undo_goes_back_and_forth_one_change_at_a_time() {
        use super::{Settings, Step, Undo};
        let at = |theme: &str| Step { lib: Default::default(), trash: vec![], settings: Settings { theme: theme.into(), ..Default::default() } };
        let theme = |s: Option<Step>| s.map(|s| s.settings.theme);
        let mut u = Undo::default();
        let change = |u: &mut Undo, key: &str, before: &str| {
            if u.wants(key) {
                u.add(at(before));
            }
        };
        change(&mut u, "e1 body", "a"); // written in two saves: one step
        change(&mut u, "e1 body", "a+");
        change(&mut u, "", "b");
        change(&mut u, "", "c"); // failed, or changed nothing
        u.group = Some(false);
        change(&mut u, "", "c");
        change(&mut u, "", "c+"); // same group
        u.group = None;
        assert_eq!(theme(u.travel(true, at("d"))).as_deref(), Some("c"));
        assert_eq!(theme(u.travel(true, at("c"))).as_deref(), Some("b"));
        assert_eq!(theme(u.travel(false, at("b"))).as_deref(), Some("c"), "redo");
        assert_eq!(theme(u.travel(true, at("c"))).as_deref(), Some("b"));
        assert_eq!(theme(u.travel(true, at("b"))).as_deref(), Some("a"));
        assert!(u.travel(true, at("a")).is_none());
        change(&mut u, "e1 body", "a");
        assert!(u.travel(false, at("z")).is_none(), "a new change: nothing to redo");
    }

    #[test]
    fn only_writing_the_same_text_goes_on_as_one_step() {
        let old = super::Entry::new(None, "name", "abc", "text");
        let key = |change: fn(&mut super::Entry)| {
            let mut new = old.clone();
            change(&mut new);
            super::edit_key(&old, &new)
        };
        assert_eq!(key(|_| ()), None);
        assert_eq!(key(|e| e.body.push('x')).as_deref(), Some("e0 body"));
        assert_eq!(key(|e| e.name.push('x')).as_deref(), Some("e0 name"));
        assert_eq!(key(|e| e.hotkey = Some("Ctrl+K".into())).as_deref(), Some(""));
        assert_eq!(key(|e| (e.folder_id, e.body) = (Some(3), "x".into())).as_deref(), Some(""));
    }

    #[cfg(windows)]
    #[test]
    fn task_xml_escapes_and_runs_elevated() {
        let x = super::admin::task_xml(r"C:\A&B\phrasex-app.exe", r"PC\Marco");
        assert!(x.contains(r"<Command>C:\A&amp;B\phrasex-app.exe</Command>"));
        assert!(x.contains(r"<UserId>PC\Marco</UserId>"));
        assert!(x.contains("<RunLevel>HighestAvailable</RunLevel>"));
        assert!(x.contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>"));
        assert!(x.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>"));
    }

    #[test]
    fn csv_separators_quotes_multiline() {
        assert_eq!(super::import_check("x", "GMD.pexdb"), Err("import_phraseexpress".into()));
        assert_eq!(super::import_check("\u{FFFD}\u{FFFD}a\u{FFFD}\u{FFFD}\0", "a.txt"), Err("import_invalid".into()));
        assert_eq!(super::import_check("Firma;fir;Saluti \u{FFFD}", "a.csv"), Ok(()), "one odd char is fine");
        let rows = super::parse_csv("descrizione;abbreviazione;testo\nFirma;fir;\"Saluti\nMarco\"\n\"A \"\"B\"\"\";ab;x\n");
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[1], ["Firma", "fir", "Saluti\nMarco"]);
        assert_eq!(rows[2], ["A \"B\"", "ab", "x"]);
        assert_eq!(super::parse_csv("a,b,c")[0], ["a", "b", "c"]);
    }

    #[test]
    fn export_subtree_and_file_names() {
        let folders = [(1, None), (2, Some(1)), (3, Some(2)), (4, None), (5, Some(4))];
        let mut got: Vec<_> = super::subtree(&folders, 1).into_iter().collect();
        got.sort();
        assert_eq!(got, [1, 2, 3]);
        assert_eq!(super::file_safe("Clienti/Fornitori: 2026"), "Clienti_Fornitori_ 2026");
    }

    #[test]
    fn fn_is_not_the_bare_letter() {
        let id = |hotkey: &str| crate::parse_shortcut(hotkey).map(|s| s.id());
        assert!(id("Fn+E").is_some() && id("Super+E").is_some());
        assert!(id("Fn+E") != id("E") && id("Fn+Super+E") != id("Super+E"));
        assert_eq!(id("Fn+"), None);
    }

    #[test]
    fn folder_snapshot_restores_tree_and_hotkeys() {
        use super::*;
        let mut s = Store::open_in_memory().unwrap();
        let top = s.add_folder(None, "Top").unwrap();
        let a = s.add_folder(Some(top), "A").unwrap();
        let b = s.add_folder(Some(a), "B").unwrap();
        s.set_folder_hotkey(a, Some("Ctrl+Alt+A")).unwrap();
        let mut e = Entry::new(Some(b), "Firma", "fir", "Saluti");
        e.hotkey = Some("Ctrl+Alt+F".into());
        s.save(&e).unwrap();
        let (file, name, parent) = folder_snapshot(&s, a).unwrap();
        assert_eq!((name.as_str(), parent), ("A", Some(top)));
        s.delete_folder(a).unwrap();
        let mut report = ImportReport { phrases: 0, folders: 0 };
        import_snapshot(&mut s, &mut report, file, parent, true).unwrap();
        assert_eq!((report.folders, report.phrases), (2, 1));
        let folders = s.folders().unwrap();
        let new_a = folders.iter().find(|f| f.name == "A").unwrap();
        let new_b = folders.iter().find(|f| f.name == "B").unwrap();
        assert_eq!((new_a.parent_id, new_b.parent_id), (Some(top), Some(new_a.id)));
        assert_eq!(new_a.hotkey.as_deref(), Some("Ctrl+Alt+A"), "folder shortcut restored");
        let restored = s.entries().unwrap().into_iter().find(|e| e.name == "Firma").unwrap();
        assert_eq!((restored.folder_id, restored.trigger.as_deref(), restored.hotkey.as_deref()), (Some(new_b.id), Some("fir"), Some("Ctrl+Alt+F")));
    }
}
