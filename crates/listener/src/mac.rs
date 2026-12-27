//! macOS keyboard listener (event tap on a dedicated thread) + text injector.
//!
//! Needs the permission to control the Mac ("Accessibility" up to macOS 26, "System & App Protection Override"
//! from 27.3): the listener starts by itself as soon as the user grants it. Password fields hide the keys from
//! every app (secure input): there phrases are inserted with their shortcut or from the search.
//!
//! A "window" here is the process id of another app, or the NSWindow pointer of one of ours. The chooser and
//! the form are panels: they take the keyboard while the user's app stays the active one.

use block2::RcBlock;
use dispatch2::{run_on_main, DispatchQueue, MainThreadBound};
use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyClass, AnyObject, Imp, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_application_services::{AXError, AXIsProcessTrustedWithOptions, AXUIElement, AXValue, AXValueType, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{
    kCFBooleanFalse, kCFBooleanTrue, kCFRunLoopDefaultMode, CFBoolean, CFData, CFDictionary, CFMachPort, CFNotificationCenter, CFNotificationSuspensionBehavior, CFRetained,
    CFRunLoop, CFString, CFType, CGRect, ConcreteType,
};
use objc2_core_graphics::*;
use objc2_foundation::{MainThreadMarker, NSActivityOptions, NSArray, NSData, NSDictionary, NSNotification, NSNotificationCenter, NSNotificationName, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo, NSString, NSUserDefaults};
use phrasex_engine::Key;
use std::cell::RefCell;
use std::ffi::c_void;
use std::process::Command;
use std::ptr::{null, null_mut, NonNull};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::sleep;
use std::time::{Duration, Instant};

#[path = "mac_split.rs"]
mod split;
pub use split::*;

static TX: OnceLock<mpsc::Sender<Key>> = OnceLock::new();
/// Process id of the app in front (kept up to date by a notification: reading it is free).
static FRONT_PID: AtomicIsize = AtomicIsize::new(0);
/// Our window that has the keyboard, 0 when none.
static KEY_WINDOW: AtomicIsize = AtomicIsize::new(0);
/// Our main editor window: phrases can be typed into it like into any other app.
static MAIN_WINDOW: AtomicIsize = AtomicIsize::new(0);
/// The last other app the user worked in.
static LAST_APP: AtomicIsize = AtomicIsize::new(0);
/// Where insertions go: that app, or our main window.
static LAST_EXTERNAL: AtomicIsize = AtomicIsize::new(0);
/// Clipboard change count left by our own paste/restore: not a user copy.
static OWN_CLIP_SEQ: AtomicIsize = AtomicIsize::new(-1);
/// Names of the apps recently used, most recent first (for the exclusion picker).
static RECENT_APPS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Set by the app after every key: the next lowercase letter starts a sentence, so the tap turns it into
/// its capital on the way.
pub static CAPITAL_NEXT: AtomicBool = AtomicBool::new(false);

/// Marks keystrokes sent by Phrase X ("PHRX") so the tap can skip exactly those.
const OWN_INPUT_TAG: i64 = 0x5048_5258;

/// Keys the user presses while a phrase goes in: they wait here and are typed after it. Without this a fast typist's next
/// letter reaches the app before the abbreviation is erased, and the wrong letters go. None = nothing is going in.
static HELD: Mutex<Option<Vec<Held>>> = Mutex::new(None);

struct Held(CFRetained<CGEvent>);
// SAFETY: our own copy of an event, used by one thread at a time (it is behind the mutex).
unsafe impl Send for Held {}

/// Holds the user's keys until it is dropped. Inside another one it does nothing: the outer one goes on holding them.
pub struct HoldKeys(bool);

impl HoldKeys {
    pub fn start() -> Self {
        let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
        let first = held.is_none();
        held.get_or_insert_default();
        HoldKeys(first)
    }
}

impl Drop for HoldKeys {
    fn drop(&mut self) {
        if self.0 {
            release_keys();
        }
    }
}

/// Keeps a key for later if a phrase is going in. Returns whether it did.
fn hold(held: &mut Option<Vec<Held>>, key: &CGEvent) -> bool {
    let Some(keys) = held.as_mut() else { return false };
    let Some(copy) = CGEvent::new_copy(Some(key)) else { return false };
    keys.push(Held(copy));
    true
}

/// Puts letters that got to the app just before the wait ahead of the held ones: the caller erases them, and they are typed
/// again after the phrase.
pub fn hold_again(text: &str) {
    let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
    let Some(keys) = held.as_mut() else { return };
    let mut again = Vec::new();
    for c in text.chars() {
        for down in [true, false] {
            let Some(e) = CGEvent::new_keyboard_event(None, 0, down) else { continue };
            CGEvent::set_flags(Some(&e), CGEventFlags::empty());
            let mut units = [0; 2];
            let units = c.encode_utf16(&mut units);
            unsafe { CGEvent::keyboard_set_unicode_string(Some(&e), units.len() as _, units.as_ptr()) };
            again.push(Held(e));
        }
    }
    keys.splice(0..0, again);
}

/// Whether some keys are waiting.
pub fn keys_held() -> bool {
    HELD.lock().unwrap_or_else(|p| p.into_inner()).as_ref().is_some_and(|keys| !keys.is_empty())
}

/// Types the held keys, in order. The lock is kept meanwhile, so a key pressed now can't overtake them. With our tag, so an
/// abbreviation among them stays as it is: they come all at once, and the keys after it would end up inside its phrase.
pub fn release_keys() {
    let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
    for Held(key) in held.take().unwrap_or_default() {
        CGEvent::set_integer_value_field(Some(&key), CGEventField::EventSourceUserData, OWN_INPUT_TAG);
        CGEvent::post(CGEventTapLocation::HIDEventTap, Some(&key));
    }
}

fn own_pid() -> isize {
    std::process::id() as isize
}

fn send(key: Key) {
    if let Some(tx) = TX.get() {
        let _ = tx.send(key);
    }
}

/// Call it first thing, before any window exists.
pub fn prepare() {
    // The fields keep what is typed: macOS would turn "quotes" into curly ones, -- into a dash, and
    // "correct" abbreviations. Only the red underline stays, as on Windows.
    let settings = NSUserDefaults::standardUserDefaults();
    for (key, on) in [
        ("WebAutomaticQuoteSubstitutionEnabled", false),
        ("WebAutomaticDashSubstitutionEnabled", false),
        ("WebAutomaticTextReplacementEnabled", false),
        ("WebAutomaticSpellingCorrectionEnabled", false),
        ("WebContinuousSpellCheckingEnabled", true),
    ] {
        settings.setBool_forKey(on, &NSString::from_str(key));
    }
    // No App Nap: with its windows closed macOS would slow Phrase X down, and the typing with it.
    let why = NSString::from_str("expands abbreviations while the user types");
    std::mem::forget(NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, &why));
}

/// True until the user allows Phrase X to control the Mac, under Privacy & Security.
pub fn permission_missing() -> bool {
    !switched_on() || !taps_allowed()
}

/// The keys arrived, then macOS deleted the permission without telling: from then on this process gets no new tap, not even
/// when the user gives it again. Only a new process sees how things are.
static STALE: AtomicBool = AtomicBool::new(false);

/// Whether Phrase X has to start again to see its permission.
pub fn needs_restart() -> bool {
    STALE.load(Relaxed)
}

/// The switch of System Settings, as this process knows it.
fn switched_on() -> bool {
    autoreleasepool(|_| {
        // Since macOS 27.3 the permission can be limited to some apps, and then no key arrives here: only the
        // one for every app counts. Older systems ignore that option, but crash if the one about the prompt
        // is not there.
        let every_app: CFRetained<CFDictionary<CFString, CFType>> = CFDictionary::from_slices(
            &[unsafe { kAXTrustedCheckOptionPrompt }, &CFString::from_str("AXTrustedCheckOptionTargetBundleIdentifier")],
            &[unsafe { kCFBooleanFalse }.expect("CoreFoundation constant"), &CFString::from_str("*")],
        );
        unsafe { AXIsProcessTrustedWithOptions(Some(every_app.as_opaque())) }
    })
}

/// The check above follows the switch, but goes on saying yes when the entry is deleted in another way: then macOS refuses
/// new taps. The one made to find out is for no event at all, because a tap on the keys loses some while it goes.
fn taps_allowed() -> bool {
    autoreleasepool(|_| new_tap(0).map(|tap| tap.invalidate()).is_some())
}

fn new_tap(events: u64) -> Option<CFRetained<CFMachPort>> {
    unsafe { CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::HeadInsertEventTap, CGEventTapOptions::Default, events, Some(on_event), null_mut()) }
}

/// Shows the system window that asks for the permission (nothing if it is already there). From macOS 27.3 there
/// is no such window: this only puts Phrase X among the apps that asked, in System Settings.
fn prompt_permission() {
    unsafe {
        let ask = CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[kCFBooleanTrue.expect("CoreFoundation constant")]);
        AXIsProcessTrustedWithOptions(Some(ask.as_opaque()));
    }
}

/// Asks again from scratch. The old entry is forgotten first: when it belongs to a build with another
/// signature, or is limited to some apps, System Settings shows it as on while the keys don't arrive.
pub fn ask_permission(app_id: &str) {
    for service in ["Accessibility", "PostEvent"] {
        let _ = Command::new("tccutil").args(["reset", service, app_id]).status();
    }
    prompt_permission();
    // the systems with this constant (from macOS 27.3) are the ones that show no window
    let page_only = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"kAXTrustedCheckOptionTargetBundleIdentifier".as_ptr()) };
    if !page_only.is_null() {
        open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility");
    }
}

/// Whether the screen is locked: the user can't answer a question of the system.
pub fn screen_locked() -> bool {
    autoreleasepool(|_| {
        let Some(session) = CGSessionCopyCurrentDictionary() else { return false };
        // SAFETY: the keys of this dictionary are strings.
        let session = unsafe { session.cast_unchecked::<CFString, CFType>() };
        session.get(&CFString::from_str("CGSSessionScreenIsLocked")).is_some_and(|v| v.downcast_ref::<CFBoolean>().is_some_and(|b| b.as_bool()))
    })
}

/// Starts following the focus and the keys. Call it on the main thread.
pub fn start() -> Result<mpsc::Receiver<Key>, String> {
    let (tx, rx) = mpsc::channel();
    TX.set(tx).map_err(|_| "listener already started")?;
    watch_focus();
    watch_layout();
    prompt_permission();
    std::thread::spawn(|| {
        let mut listened = false;
        loop {
            let mut refused = 0;
            while permission_missing() {
                // only after the keys did arrive: a new process that finds no permission just waits for it, and doesn't start again.
                // And only if it lasts: a busy Mac can refuse a tap once
                refused = if switched_on() { refused + 1 } else { 0 };
                if listened && refused >= 5 {
                    STALE.store(true, Relaxed);
                }
                sleep(Duration::from_secs(1));
            }
            listen();
            listened = true;
            sleep(Duration::from_secs(1));
        }
    });
    Ok(rx)
}

/// Runs the event tap until the permission is taken away. A tap left active without the permission
/// blocks the whole keyboard, so it is checked all the time and removed.
fn listen() {
    let types = [CGEventType::KeyDown, CGEventType::LeftMouseDown, CGEventType::RightMouseDown, CGEventType::OtherMouseDown];
    let Some(tap) = new_tap(types.iter().fold(0, |m, t| m | 1 << t.0)) else { return };
    let source = CFMachPort::new_run_loop_source(None, Some(&tap), 0);
    let (Some(run_loop), Some(source)) = (CFRunLoop::current(), source) else { return };
    let mode = unsafe { kCFRunLoopDefaultMode };
    run_loop.add_source(Some(&source), mode);
    while !permission_missing() {
        if !CGEvent::tap_is_enabled(&tap) {
            CGEvent::tap_enable(&tap, true); // macOS turns off a tap it finds slow
            sleep(Duration::from_millis(20));
        }
        CFRunLoop::run_in_mode(mode, 1.0, false); // on_event stops it early when the tap is turned off
    }
    run_loop.remove_source(Some(&source), mode);
    tap.invalidate();
}

unsafe extern "C-unwind" fn on_event(_: CGEventTapProxy, kind: CGEventType, event: NonNull<CGEvent>, _: *mut c_void) -> *mut CGEvent {
    let pass = event.as_ptr();
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        send(Key::Reset);
        if let Some(run_loop) = CFRunLoop::current() {
            run_loop.stop();
        }
        return pass;
    }
    let key = unsafe { event.as_ref() };
    let event = Some(key);
    if CGEvent::integer_value_field(event, CGEventField::EventSourceUserData) == OWN_INPUT_TAG {
        return pass;
    }
    let main = MAIN_WINDOW.load(Relaxed);
    if main != 0 && foreground_window() == main {
        LAST_EXTERNAL.store(main, Relaxed); // the user is working in our editor
    }
    if kind != CGEventType::KeyDown {
        ACCENT.store(0, Relaxed);
        send(Key::Reset); // a click usually moves the caret
        return pass;
    }
    if combo(key) {
        ACCENT.store(0, Relaxed);
        send(Key::Reset);
        return null_mut();
    }
    // Locked until the key is sent: when HoldKeys::start returns, every key that got past it is already in the channel.
    let mut held = HELD.lock().unwrap_or_else(|p| p.into_inner());
    if hold(&mut held, key) {
        ACCENT.store(0, Relaxed);
        return null_mut(); // typed again by release_keys
    }
    let code = CGEvent::integer_value_field(event, CGEventField::KeyboardEventKeycode);
    let flags = CGEvent::flags(event);
    let mut keys = keys_of(code, &text_of(key, code, flags), flags);
    if let [Key::Char(c)] = keys[..] {
        let mut upper = c.to_uppercase();
        if let (true, Some(u), None) = (c.is_lowercase() && !flags.contains(CGEventFlags::MaskAlternate), upper.next(), upper.next()) {
            if CAPITAL_NEXT.swap(false, Relaxed) {
                let mut units = [0u16; 2];
                let units = u.encode_utf16(&mut units);
                CGEvent::set_flags(event, flags | CGEventFlags::MaskShift);
                unsafe { CGEvent::keyboard_set_unicode_string(event, units.len() as _, units.as_ptr()) };
                keys = vec![Key::Char(u)];
            }
        }
    }
    keys.into_iter().for_each(send);
    drop(held);
    pass
}

/// The letters and digits by key code, as the browser part names the keys (where they are on a US keyboard).
const KEYS: &[u8; 47] = b"ASDFHGZXCV.BQWERYT123465.97.80.OU.IP.LJ.K....NM";

/// Fn, Ctrl, Option or Cmd + a letter or digit: true when it is one of our shortcuts, so no other program must see it.
fn combo(key: &CGEvent) -> bool {
    let event = Some(key);
    let code = CGEvent::integer_value_field(event, CGEventField::KeyboardEventKeycode);
    let Some(&letter) = usize::try_from(code).ok().and_then(|c| KEYS.get(c)).filter(|l| **l != b'.') else { return false };
    let flags = CGEvent::flags(event);
    let mods = [
        (CGEventFlags::MaskSecondaryFn, "Fn+"),
        (CGEventFlags::MaskControl, "Ctrl+"),
        (CGEventFlags::MaskAlternate, "Alt+"),
        (CGEventFlags::MaskShift, "Shift+"),
        (CGEventFlags::MaskCommand, "Super+"),
    ];
    let mut name: String = mods.iter().filter(|(flag, _)| flags.contains(*flag)).map(|(_, text)| *text).collect();
    if name.is_empty() {
        return false;
    }
    name.push(letter as char);
    crate::combo::pressed(name, CGEvent::integer_value_field(event, CGEventField::KeyboardEventAutorepeat) != 0)
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyUnicodeKeyLayoutData: &'static CFString;
    static kTISNotifySelectedKeyboardInputSourceChanged: &'static CFString;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> Option<NonNull<CFType>>;
    fn TISGetInputSourceProperty(source: &CFType, property: &CFString) -> *const CFType;
    fn UCKeyTranslate(layout: *const c_void, code: u16, action: u16, modifiers: u32, keyboard: u32, options: u32, accent: &mut u32, max: usize, len: &mut usize, text: *mut u16) -> i32;
}

/// What each key of the layout in use types (macOS's own table).
static LAYOUT: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// An accent typed with its own key, waiting for the letter: 0 when none.
static ACCENT: AtomicU32 = AtomicU32::new(0);

/// Keeps LAYOUT up to date. On the main thread: macOS closes an app that asks for it, or for the characters of an
/// NSEvent, on another one.
fn watch_layout() {
    unsafe extern "C-unwind" fn read(_: *mut CFNotificationCenter, _: *mut c_void, _: *const CFString, _: *const c_void, _: *const CFDictionary) {
        // SAFETY: the source is ours (Copy) and outlives its property, which is not (Get).
        let table = unsafe { TISCopyCurrentKeyboardLayoutInputSource().map(|source| CFRetained::from_raw(source)) }
            .and_then(|source| Some(unsafe { TISGetInputSourceProperty(&source, kTISPropertyUnicodeKeyLayoutData).as_ref() }?.downcast_ref::<CFData>()?.to_vec()));
        *LAYOUT.lock().unwrap_or_else(|p| p.into_inner()) = table.unwrap_or_default();
    }
    unsafe {
        read(null_mut(), null_mut(), null(), null(), null());
        if let Some(center) = CFNotificationCenter::distributed_center() {
            // at once, even if Phrase X is not the active app (it nearly never is)
            center.add_observer(null(), Some(read), Some(kTISNotifySelectedKeyboardInputSourceChanged), null(), CFNotificationSuspensionBehavior::DeliverImmediately);
        }
    }
}

/// What a key types, by the layout in use. `modifiers`: 2 = Shift, 4 = Caps Lock, 8 = Option. None when there is no table.
fn translate(code: i64, modifiers: u32, keyboard: i64, accent: &mut u32) -> Option<String> {
    let layout = LAYOUT.lock().unwrap_or_else(|p| p.into_inner());
    let (mut text, mut len) = ([0; 8], 0);
    // SAFETY: the table is whole, as macOS gave it; the text has the length we say.
    let done = !layout.is_empty() && 0 == unsafe { UCKeyTranslate(layout.as_ptr().cast(), code as u16, 0, modifiers, keyboard as u32, 0, accent, text.len(), &mut len, text.as_mut_ptr()) };
    done.then(|| String::from_utf16_lossy(&text[..len.min(text.len())]))
}

/// The text of a key as the app in front will read it. The one inside the event doesn't put accents on their letter, and has
/// the Shift and Option of the key before when another program (remote control, automation) made the event.
fn text_of(event: &CGEvent, code: i64, flags: CGEventFlags) -> String {
    if flags.intersects(CGEventFlags::MaskCommand | CGEventFlags::MaskControl) {
        return String::new(); // a shortcut
    }
    let (mut text, mut len) = ([0; 32], 0);
    unsafe { CGEvent::keyboard_get_unicode_string(Some(event), text.len() as _, &mut len, text.as_mut_ptr()) };
    let inside = String::from_utf16_lossy(&text[..(len as usize).min(text.len())]);

    let keyboard = CGEvent::integer_value_field(Some(event), CGEventField::KeyboardEventKeyboardType);
    let modifiers = [(CGEventFlags::MaskShift, 2), (CGEventFlags::MaskAlphaShift, 4), (CGEventFlags::MaskAlternate, 8)];
    let modifiers = modifiers.iter().filter(|(flag, _)| flags.contains(*flag)).map(|(_, bit)| bit).sum();
    let mut accent = ACCENT.load(Relaxed);
    let typed = translate(code, modifiers, keyboard, &mut accent);
    ACCENT.store(accent, Relaxed);
    if accent != 0 {
        return String::new(); // it comes with the next letter
    }
    let of_this_key = || (0..8).any(|m| translate(code, m << 1, keyboard, &mut 0).is_some_and(|text| text == inside));
    match typed {
        Some(typed) if inside.is_empty() || of_this_key() => typed,
        _ => inside, // text that a program types without its key
    }
}

/// What a key press means for the typing buffer.
fn keys_of(code: i64, text: &str, flags: CGEventFlags) -> Vec<Key> {
    if flags.intersects(CGEventFlags::MaskCommand | CGEventFlags::MaskControl) {
        return vec![Key::Reset]; // a shortcut
    }
    if code == code::BACKSPACE as i64 {
        // Option+Backspace erases a whole word
        return vec![if flags.contains(CGEventFlags::MaskAlternate) { Key::Reset } else { Key::Backspace }];
    }
    // Enter, Tab, Esc are control characters; arrows, Home, F-keys come as private-use ones
    if text.chars().any(|c| c.is_control() || ('\u{F700}'..='\u{F8FE}').contains(&c)) {
        return vec![Key::Reset];
    }
    text.chars().map(Key::Char).collect()
}

/// Keeps FRONT_PID, KEY_WINDOW and LAST_EXTERNAL up to date.
fn watch_focus() {
    let workspace = NSWorkspace::sharedWorkspace();
    if let Some(app) = workspace.frontmostApplication() {
        app_activated(&app);
    }
    let windows = NSNotificationCenter::defaultCenter();
    unsafe {
        observe(&workspace.notificationCenter(), NSWorkspaceActiveSpaceDidChangeNotification, |_| look_for_full_screen());
        observe(&workspace.notificationCenter(), NSWorkspaceDidActivateApplicationNotification, |n| {
            let app = n.userInfo().and_then(|i| i.objectForKey(NSWorkspaceApplicationKey)).and_then(|a| a.downcast::<NSRunningApplication>().ok());
            if let Some(app) = app {
                app_activated(&app);
            }
        });
        observe(&windows, NSWindowDidBecomeKeyNotification, |n| {
            KEY_WINDOW.store(window_of(n), Relaxed);
            send(Key::Reset);
        });
        observe(&windows, NSWindowDidResignKeyNotification, |n| {
            let _ = KEY_WINDOW.compare_exchange(window_of(n), 0, Relaxed, Relaxed);
            send(Key::Reset);
        });
    }
}

/// Calls `f` on every `name` notification, for as long as Phrase X runs.
unsafe fn observe(center: &NSNotificationCenter, name: &NSNotificationName, f: impl Fn(&NSNotification) + 'static) {
    let block = RcBlock::new(move |n: NonNull<NSNotification>| f(unsafe { n.as_ref() }));
    std::mem::forget(unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block) });
}

fn window_of(n: &NSNotification) -> isize {
    n.object().map_or(0, |w| Retained::as_ptr(&w) as isize)
}

fn app_activated(app: &NSRunningApplication) {
    let pid = app.processIdentifier() as isize;
    FRONT_PID.store(pid, Relaxed);
    send(Key::Reset);
    look_for_full_screen();
    if pid == own_pid() {
        return; // our popup / form: insertions go back to the app before it
    }
    LAST_APP.store(pid, Relaxed);
    LAST_EXTERNAL.store(pid, Relaxed);
    let name = name_of(app);
    if !name.is_empty() {
        let mut recent = RECENT_APPS.lock().unwrap_or_else(|p| p.into_inner());
        recent.retain(|e| *e != name);
        recent.insert(0, name);
        recent.truncate(15);
    }
}

fn name_of(app: &NSRunningApplication) -> String {
    app.localizedName().map(|n| n.to_string().to_lowercase()).unwrap_or_default()
}

/// Apps the user recently worked in, most recent first.
pub fn recent_apps() -> Vec<String> {
    RECENT_APPS.lock().unwrap_or_else(|p| p.into_inner()).clone()
}

/// True when the keys go to Phrase X: it is the active app, or one of its panels has the keyboard.
pub fn foreground_is_own_process() -> bool {
    KEY_WINDOW.load(Relaxed) != 0 || FRONT_PID.load(Relaxed) == own_pid()
}

/// Registers our main editor window (NSWindow pointer) as a valid insertion target.
pub fn set_main_window(window: isize) {
    MAIN_WINDOW.store(window, Relaxed);
}

/// The focused "window" (cheap; use it to cache [`foreground_exe`]).
pub fn foreground_window() -> isize {
    match (KEY_WINDOW.load(Relaxed), FRONT_PID.load(Relaxed)) {
        (0, pid) if pid == own_pid() => 0,
        (0, pid) => pid,
        (window, _) => window,
    }
}

/// Lower-case name of the app in front, e.g. "safari" ("" if unknown).
pub fn foreground_exe() -> String {
    autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(FRONT_PID.load(Relaxed) as _);
        app.map(|a| name_of(&a)).unwrap_or_default()
    })
}

/// Makes another app the active one.
fn activate(pid: isize) {
    autoreleasepool(|_| {
        if let Some(app) = NSRunningApplication::runningApplicationWithProcessIdentifier(pid as _) {
            #[allow(deprecated)] // still what makes older systems switch
            app.activateWithOptions(NSApplicationActivationOptions::ActivateIgnoringOtherApps);
        }
    });
}

/// Waits until the keyboard is back where the user was working (after our popup or form closed).
/// macOS gives it back by itself; another app is activated only when Phrase X had become the active one.
pub fn restore_focus() {
    let target = LAST_EXTERNAL.load(Relaxed);
    if target == 0 || foreground_window() == target || !foreground_is_own_process() {
        return;
    }
    if target != MAIN_WINDOW.load(Relaxed) && FRONT_PID.load(Relaxed) == own_pid() {
        activate(target);
    }
    let start = Instant::now();
    while foreground_window() != target && start.elapsed() < Duration::from_millis(600) {
        sleep(Duration::from_millis(10));
    }
    sleep(Duration::from_millis(80)); // let the target process the change before typing
}

/// Our main window was closed: back to the app used before it, as Windows does by itself.
pub fn main_closed() {
    let app = LAST_APP.load(Relaxed);
    LAST_EXTERNAL.store(app, Relaxed);
    if app != 0 && FRONT_PID.load(Relaxed) == own_pid() {
        activate(app);
    }
}

/// Brings Phrase X to the front (the window itself is shown by the caller).
pub fn force_foreground(_window: isize) {
    activate(own_pid());
}

define_class!(
    // SAFETY: NSPanel has no subclassing requirements; no instance variables, no Drop.
    #[unsafe(super(NSPanel))]
    #[thread_kind = MainThreadOnly]
    #[name = "PhraseXPanel"]
    struct Panel;

    impl Panel {
        #[unsafe(method(canBecomeKeyWindow))]
        fn can_become_key(&self) -> bool {
            true // AppKit says no for windows without a title bar
        }

        #[unsafe(method(canBecomeMainWindow))]
        fn can_become_main(&self) -> bool {
            false
        }
    }
);

/// Turns one of our small windows into a panel, like Spotlight: it opens over any app, full screen included,
/// at once, and takes the keyboard without making Phrase X the active app (so the editor behind doesn't come
/// forward and the user's app keeps its caret). `rounded` = the corners Windows 11 gives to borderless windows.
/// Call it on the main thread, once per window.
pub fn make_panel(window: isize, rounded: bool) {
    let object = window as *mut AnyObject;
    // SAFETY: `window` is a live NSWindow we own. NSPanel adds no storage to NSWindow, so the object may
    // change class (what tauri-nspanel does too).
    let panel = unsafe {
        AnyObject::set_class(&*object, Panel::class());
        &*object.cast::<NSPanel>()
    };
    panel.setStyleMask(panel.styleMask() | NSWindowStyleMask::NonactivatingPanel);
    panel.setHidesOnDeactivate(false);
    panel.setAnimationBehavior(NSWindowAnimationBehavior::None);
    panel.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary);
    if rounded {
        panel.setOpaque(false);
        panel.setBackgroundColor(Some(&NSColor::clearColor()));
        if let Some(view) = panel.contentView() {
            view.setWantsLayer(true);
            if let Some(layer) = view.layer() {
                layer.setCornerRadius(8.0);
                layer.setMasksToBounds(true);
            }
        }
    }
}

/// Our icon in the menu bar (an NSStatusItem).
static ICON: AtomicIsize = AtomicIsize::new(0);
/// The window in front is in full screen: the icon has its menu all the time.
static OVER_FULL_SCREEN: AtomicBool = AtomicBool::new(false);
/// `keep_icon_menu` is only after the menu: it must not open.
static KEEPING: AtomicBool = AtomicBool::new(false);
thread_local!(static ICON_MENU: RefCell<Option<Retained<NSMenu>>> = const { RefCell::new(None) });

/// Remembers the menu of the icon, which only tray-icon has: `show` is its way to open it. After `own_icon_menu`, on the main thread.
pub fn keep_icon_menu(show: impl FnOnce()) {
    if ICON.load(Relaxed) != 0 {
        KEEPING.store(true, Relaxed);
        show();
        KEEPING.store(false, Relaxed);
        give_icon_menu();
    }
}

/// Over a full screen app a right click on the icon shows nothing on macOS 27.3, even with our own way to open the menu. An icon
/// that has a menu is macOS's business, so there it has it, and any click opens it; elsewhere the left one opens the main window.
fn give_icon_menu() {
    // SAFETY: set by `own_icon_menu`, see there.
    if let Some(icon) = unsafe { (ICON.load(Relaxed) as *const NSStatusItem).as_ref() } {
        ICON_MENU.with_borrow(|menu| icon.setMenu(menu.as_deref().filter(|_| OVER_FULL_SCREEN.load(Relaxed))));
    }
}

/// Another app or another desktop is in front. Asked more than once: the change is animated.
fn look_for_full_screen() {
    static LAST: AtomicU32 = AtomicU32::new(0);
    let turn = LAST.fetch_add(1, Relaxed) + 1;
    std::thread::spawn(move || {
        for wait in [50, 400, 1000] {
            sleep(Duration::from_millis(wait));
            if LAST.load(Relaxed) != turn {
                return;
            }
            let full = autoreleasepool(|_| match front_app() {
                Some(app) => attribute_as::<AXUIElement>(&app, "AXFocusedWindow")
                    .and_then(|w| attribute_as::<CFBoolean>(&w, "AXFullScreen"))
                    .is_some_and(|b| b.as_bool()),
                None => on_main(|main| {
                    let ours = NSApplication::sharedApplication(main).windows();
                    ours.iter().any(|w| w.isOnActiveSpace() && w.styleMask().contains(NSWindowStyleMask::FullScreen))
                }),
            });
            if OVER_FULL_SCREEN.swap(full, Relaxed) != full {
                DispatchQueue::main().exec_async(give_icon_menu);
            }
        }
    });
}

/// tray-icon opens the menu by giving it to the icon for a moment and pressing its button (`performClick`): over a full
/// screen app macOS 27 only highlights the icon. So here that press opens the menu itself. Call it on the main thread.
pub fn own_icon_menu(icon: isize) {
    let Some(main) = MainThreadMarker::new() else { return };
    // SAFETY: `icon` is the live NSStatusItem of our tray icon, which lasts as long as the app.
    let Some(button) = (unsafe { (*(icon as *const NSStatusItem)).button(main) }) else { return };
    ICON.store(icon, Relaxed);
    let object: &AnyObject = &button;
    let class = object.class() as *const AnyClass;
    // SAFETY: `open_icon_menu` has the arguments of `performClick:` ("v@:@"); this process has no other status button.
    unsafe {
        let open: Imp = std::mem::transmute(open_icon_menu as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject));
        objc2::ffi::class_replaceMethod(class.cast_mut(), sel!(performClick:), open, c"v@:@".as_ptr());
    }
}

extern "C-unwind" fn open_icon_menu(_button: *mut AnyObject, _: Sel, _: *mut AnyObject) {
    let Some(main) = MainThreadMarker::new() else { return };
    // SAFETY: set by `own_icon_menu`, see there.
    let Some(icon) = (unsafe { (ICON.load(Relaxed) as *const NSStatusItem).as_ref() }) else { return };
    let (Some(menu), Some(button)) = (icon.menu(main), icon.button(main)) else { return };
    if KEEPING.load(Relaxed) {
        return ICON_MENU.set(Some(menu));
    }
    icon.setMenu(None); // or macOS keeps the clicks for itself
    let below = if button.isFlipped() { button.bounds().size.height + 5.0 } else { -5.0 };
    button.highlight(true);
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, below), Some(&button)); // until it is closed
    button.highlight(false);
    DispatchQueue::main().exec_async(give_icon_menu); // tray-icon takes the menu away when this ends
}

/// Ctrl is held: with the left button it is the Mac's right click.
pub fn control_held() -> bool {
    NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Control)
}

/// Mouse position in screen points.
pub fn cursor_pos() -> (i32, i32) {
    let p = CGEvent::location(CGEvent::new(None).as_deref());
    (p.x as i32, p.y as i32)
}

// ---------- accessibility: caret and window titles ----------

fn attribute(el: &AXUIElement, name: &str) -> Option<CFRetained<CFType>> {
    let mut out: *const CFType = null();
    let e = unsafe { el.copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut out)) };
    owned(e, out)
}

fn owned(e: AXError, out: *const CFType) -> Option<CFRetained<CFType>> {
    let p = NonNull::new(out.cast_mut()).filter(|_| e == AXError::Success)?;
    Some(unsafe { CFRetained::from_raw(p) }) // "Copy" functions hand over the ownership
}

fn attribute_as<T: ConcreteType>(el: &AXUIElement, name: &str) -> Option<CFRetained<T>> {
    attribute(el, name)?.downcast::<T>().ok()
}

/// The app in front, unless it is ours. Answers within a moment even if that app hangs.
fn front_app() -> Option<CFRetained<AXUIElement>> {
    let pid = FRONT_PID.load(Relaxed);
    if pid == 0 || pid == own_pid() {
        return None;
    }
    let app = unsafe { AXUIElement::new_application(pid as _) };
    unsafe { app.set_messaging_timeout(0.3) };
    Some(app)
}

/// Text caret of the focused field in screen points (bottom-left). None when the app doesn't tell:
/// callers fall back to the mouse.
pub fn caret_pos() -> Option<(i32, i32)> {
    let app = front_app()?;
    if let Some(at) = caret_in(&app) {
        return Some(at);
    }
    // Chrome, Edge and Electron apps describe their pages only once someone asks: ask, and give them a
    // moment. Once per app, so the ones that never tell don't slow the chooser down every time.
    static ASKED: Mutex<Vec<isize>> = Mutex::new(Vec::new());
    let pid = FRONT_PID.load(Relaxed);
    let mut asked = ASKED.lock().unwrap_or_else(|p| p.into_inner());
    if asked.contains(&pid) {
        return None;
    }
    asked.push(pid);
    let _ = attribute(&app, "AXRole");
    unsafe { app.set_attribute_value(&CFString::from_str("AXManualAccessibility"), kCFBooleanTrue?) };
    (0..5).find_map(|_| {
        sleep(Duration::from_millis(50));
        caret_in(&app)
    })
}

/// Safari's web pages answer to the second pair only.
const CARET: [(&str, &str); 2] = [("AXSelectedTextRange", "AXBoundsForRange"), ("AXSelectedTextMarkerRange", "AXBoundsForTextMarkerRange")];

fn caret_in(app: &AXUIElement) -> Option<(i32, i32)> {
    let field: CFRetained<AXUIElement> = attribute_as(app, "AXFocusedUIElement")?;
    unsafe { field.set_messaging_timeout(0.3) };
    CARET.iter().find_map(|(selection, bounds)| {
        let selection = attribute(&field, selection)?;
        let mut out: *const CFType = null();
        let e = unsafe { field.copy_parameterized_attribute_value(&CFString::from_str(bounds), &selection, NonNull::from(&mut out)) };
        let value = owned(e, out)?.downcast::<AXValue>().ok()?;
        let mut r = CGRect::default();
        let ok = unsafe { value.value(AXValueType::CGRect, NonNull::from(&mut r).cast()) };
        (ok && r.size.height > 0.0).then_some((r.origin.x as i32, (r.origin.y + r.size.height) as i32))
    })
}

/// Closes the focused browser tab with Cmd+W when its window title starts with `title` and it is not
/// one of ours (see the Windows version). Returns whether it did.
pub fn close_tab_titled(title: &str) -> bool {
    let focused_tab_is = || {
        let window: Option<CFRetained<AXUIElement>> = front_app().and_then(|a| attribute_as(&a, "AXFocusedWindow"));
        let text: Option<CFRetained<CFString>> = window.and_then(|w| attribute_as(&w, "AXTitle"));
        text.is_some_and(|t| t.to_string().starts_with(title))
    };
    if !focused_tab_is() {
        return false;
    }
    wait_modifiers_released();
    press(code::W, CGEventFlags::MaskCommand);
    // the browser reads the keys a moment later: changing the focus before that sends them elsewhere
    for _ in 0..20 {
        sleep(Duration::from_millis(75));
        if !focused_tab_is() {
            break;
        }
    }
    true
}

// ---------- typing ----------

/// Virtual key codes: positions on the keyboard, the same on every layout.
/// ponytail: V and W are where QWERTY has them (Italian included); look them up if someone uses Dvorak.
mod code {
    pub const V: u16 = 9;
    pub const W: u16 = 13;
    pub const ENTER: u16 = 36;
    pub const TAB: u16 = 48;
    pub const SPACE: u16 = 49;
    pub const BACKSPACE: u16 = 51;
    pub const ESC: u16 = 53;
    pub const CMD: u16 = 55;
    pub const THREE: u16 = 20;
    pub const FOUR: u16 = 21;
    pub const LEFT: u16 = 123;
    pub const RIGHT: u16 = 124;
    pub const F: [u16; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
}

const KEY_DELAY_MS: u64 = 5;
const PASTE_SETTLE_MS: u64 = 300;
/// Text longer than this (or multi-line) is pasted, as on Windows.
const PASTE_MIN_CHARS: usize = 2;

/// Waits (max 1 s) until Cmd/Ctrl/Option/Shift are released, so typed text is not read as shortcuts.
fn wait_modifiers_released() {
    let start = Instant::now();
    let mods = CGEventFlags::MaskCommand | CGEventFlags::MaskControl | CGEventFlags::MaskAlternate | CGEventFlags::MaskShift | CGEventFlags::MaskSecondaryFn;
    while CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).intersects(mods) && start.elapsed() < Duration::from_secs(1) {
        sleep(Duration::from_millis(10));
    }
}

/// One key going down or up, tagged as ours. With `text`, the key types that text whatever its code.
fn post(code: u16, down: bool, mods: CGEventFlags, text: Option<&[u16]>) {
    let Some(e) = CGEvent::new_keyboard_event(None, code, down) else { return };
    let e = Some(&*e);
    // keep only what belongs to the key itself (arrows), not modifiers or Caps Lock of the moment
    let own = CGEvent::flags(e) & (CGEventFlags::MaskNumericPad | CGEventFlags::MaskSecondaryFn);
    CGEvent::set_flags(e, own | mods);
    CGEvent::set_integer_value_field(e, CGEventField::EventSourceUserData, OWN_INPUT_TAG);
    if let Some(t) = text {
        unsafe { CGEvent::keyboard_set_unicode_string(e, t.len() as _, t.as_ptr()) };
    }
    CGEvent::post(CGEventTapLocation::HIDEventTap, e);
}

/// Key down + up.
fn stroke(code: u16, mods: CGEventFlags, text: Option<&[u16]>) {
    post(code, true, mods, text);
    post(code, false, mods, text);
    sleep(Duration::from_millis(KEY_DELAY_MS));
}

/// Cmd goes down and up as on a real keyboard: with its flag alone macOS can go on thinking it is held.
fn press(code: u16, mods: CGEventFlags) {
    let cmd = mods.contains(CGEventFlags::MaskCommand);
    if cmd {
        post(code::CMD, true, mods, None);
    }
    stroke(code, mods, None);
    if cmd {
        post(code::CMD, false, CGEventFlags::empty(), None);
    }
}

/// Terminals hold a pasted line break back instead of confirming the line: text is typed there, as on Windows.
const TERMINALS: [&str; 7] = [
    "com.apple.Terminal", "com.googlecode.iterm2", "dev.warp.Warp-Stable", "com.mitchellh.ghostty", "org.alacritty", "net.kovidgoyal.kitty", "com.github.wez.wezterm",
];

fn in_terminal() -> bool {
    autoreleasepool(|_| {
        let app = NSRunningApplication::runningApplicationWithProcessIdentifier(FRONT_PID.load(Relaxed) as _);
        let id = app.and_then(|a| a.bundleIdentifier()).map(|id| id.to_string()).unwrap_or_default();
        TERMINALS.contains(&id.as_str())
    })
}

/// Erases `backspaces` characters, then inserts `text` (typed, or pasted when long / multi-line).
pub fn inject(backspaces: usize, text: &str) {
    let _hold = HoldKeys::start();
    wait_modifiers_released();
    sleep(Duration::from_millis(KEY_DELAY_MS)); // the key that completed the abbreviation reaches the app first
    for _ in 0..backspaces {
        press(code::BACKSPACE, CGEventFlags::empty());
    }
    let text = text.replace("\r\n", "\n");
    if (text.contains('\n') || text.chars().count() > PASTE_MIN_CHARS) && !in_terminal() {
        paste(text.as_bytes(), false);
        return;
    }
    for c in text.chars() {
        match c {
            '\t' => press(code::TAB, CGEventFlags::empty()),
            '\n' => press(code::ENTER, CGEventFlags::empty()),
            c => stroke(0, CGEventFlags::empty(), Some(c.encode_utf16(&mut [0; 2]))),
        }
    }
}

/// Presses a named key (same names as on Windows). Unknown names are ignored.
pub fn send_key(name: &str) {
    let (none, cmd) = (CGEventFlags::empty(), CGEventFlags::MaskCommand);
    let (key, mods) = match name.to_lowercase().as_str() {
        "enter" | "return" | "invio" => (code::ENTER, none),
        "tab" => (code::TAB, none),
        "esc" | "escape" => (code::ESC, none),
        "space" | "spazio" => (code::SPACE, none),
        "backspace" => (code::BACKSPACE, none),
        "up" | "su" => (126, none),
        "down" | "giu" | "giù" => (125, none),
        "left" | "sinistra" => (code::LEFT, none),
        "right" | "destra" => (code::RIGHT, none),
        // on a Mac Home and End scroll the page: Cmd+arrow is what goes to the start / end of the line
        "home" => (code::LEFT, cmd),
        "end" | "fine" => (code::RIGHT, cmd),
        "delete" | "del" | "canc" => (117, none),
        "pageup" => (116, none),
        "pagedown" => (121, none),
        f => match f.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()) {
            Some(n @ 1..=12) => (code::F[n - 1], none),
            _ => return,
        },
    };
    wait_modifiers_released();
    press(key, mods);
}

/// Moves the caret left `n` characters (used for `{#cursor}`).
pub fn press_left(n: usize) {
    for _ in 0..n {
        send_key("left");
    }
}

// ---------- clipboard ----------

/// nspasteboard.org markers: content that clipboard histories must not keep.
const TRANSIENT: &str = "org.nspasteboard.TransientType";
const PRIVATE: [&str; 3] = [TRANSIENT, "org.nspasteboard.ConcealedType", "com.agilebits.onepassword"];

define_class!(
    // SAFETY: NSObject has no subclassing requirements; no Drop.
    /// What we paste. The app in front gets it from here, so we know when it has read it.
    #[unsafe(super(NSObject))]
    #[name = "PhraseXPaste"]
    #[ivars = (Retained<NSData>, mpsc::Sender<()>)]
    struct Paste;

    unsafe impl NSObjectProtocol for Paste {}

    unsafe impl NSPasteboardItemDataProvider for Paste {
        #[unsafe(method(pasteboard:item:provideDataForType:))]
        fn provide(&self, _: Option<&NSPasteboard>, item: &NSPasteboardItem, kind: &NSPasteboardType) {
            let (data, read) = self.ivars();
            item.setData_forType(data, kind);
            let _ = read.send(());
        }
    }
);

/// Everything that touches the clipboard goes through here. macOS's object for it isn't made for several threads: one looking
/// at it while another wrote closed the app, and our windows (web pages) use it on the main thread too.
/// The main thread must never wait for a thread that is inserting something.
fn on_main<R: Send>(f: impl FnOnce(MainThreadMarker) -> R + Send) -> R {
    run_on_main(|main| autoreleasepool(|_| f(main)))
}

/// Puts `data` on the clipboard, presses Cmd+V, then puts the user's clipboard back. Not on the main thread:
/// it waits for it.
fn paste(data: &[u8], picture: bool) {
    let (tx, read) = mpsc::channel();
    let (written, saved, source) = on_main(move |main| {
        let board = NSPasteboard::generalPasteboard();
        let saved: Vec<Retained<NSPasteboardItem>> = board
            .pasteboardItems()
            .map(|items| items.iter().map(|item| copy_of(&item)).collect())
            .unwrap_or_default();
        let source = Paste::alloc().set_ivars((NSData::with_bytes(data), tx));
        let source: Retained<Paste> = unsafe { msg_send![super(source), init] };
        let kind = unsafe { if picture { NSPasteboardTypePNG } else { NSPasteboardTypeString } };
        let item = NSPasteboardItem::new();
        item.setDataProvider_forTypes(ProtocolObject::from_ref(&*source), &NSArray::from_slice(&[kind]));
        item.setData_forType(&NSData::new(), &NSString::from_str(TRANSIENT));
        (write(&board, vec![item]), MainThreadBound::new(saved, main), MainThreadBound::new(source, main))
    });
    if written {
        press(code::V, CGEventFlags::MaskCommand);
        // a busy app reads the clipboard late: giving it back earlier would paste the wrong thing
        let _ = read.recv_timeout(Duration::from_millis(2000));
        sleep(Duration::from_millis(PASTE_SETTLE_MS));
    }
    on_main(move |main| {
        let board = NSPasteboard::generalPasteboard();
        write(&board, saved.into_inner(main));
        OWN_CLIP_SEQ.store(board.changeCount(), Relaxed);
        drop(source); // it had to stay until now
    });
}

/// Items on the clipboard can't be written back: their content goes into new ones.
fn copy_of(item: &NSPasteboardItem) -> Retained<NSPasteboardItem> {
    let copy = NSPasteboardItem::new();
    for kind in item.types().iter() {
        if let Some(data) = item.dataForType(&kind) {
            copy.setData_forType(&data, &kind);
        }
    }
    copy
}

fn write(board: &NSPasteboard, items: Vec<Retained<NSPasteboardItem>>) -> bool {
    board.clearContents();
    let items: Vec<_> = items.into_iter().map(ProtocolObject::<dyn NSPasteboardWriting>::from_retained).collect();
    items.is_empty() || board.writeObjects(&NSArray::from_retained_slice(&items))
}

/// Pastes a PNG picture into the focused app, then restores the clipboard.
pub fn inject_image(png: &[u8]) {
    let _hold = HoldKeys::start();
    wait_modifiers_released();
    paste(png, true);
}

/// Changes every time anything is copied.
pub fn clipboard_sequence() -> isize {
    on_main(|_| NSPasteboard::generalPasteboard().changeCount())
}

/// On the main thread. The clipboard, unless it is our own paste, private content (password managers) or files copied in Finder.
fn board_for_history() -> Option<Retained<NSPasteboard>> {
    let board = NSPasteboard::generalPasteboard();
    let types: Vec<String> = board.types()?.iter().map(|t| t.to_string()).collect();
    let skip = |t: &String| PRIVATE.contains(&t.as_str()) || t == "public.file-url";
    (board.changeCount() != OWN_CLIP_SEQ.load(Relaxed) && !types.iter().any(skip)).then_some(board)
}

/// Text the user just copied, for the clipboard history.
pub fn copied_text() -> Option<String> {
    on_main(|_| {
        let text = board_for_history()?.stringForType(unsafe { NSPasteboardTypeString })?.to_string();
        (!text.trim().is_empty()).then_some(text)
    })
}

/// A picture the user just copied (PNG bytes), when there is no text.
pub fn copied_image() -> Option<Vec<u8>> {
    let (picture, is_png) = on_main(|_| {
        let board = board_for_history()?;
        if board.stringForType(unsafe { NSPasteboardTypeString }).is_some() {
            return None;
        }
        if let Some(png) = board.dataForType(unsafe { NSPasteboardTypePNG }) {
            return Some((png.to_vec(), true));
        }
        Some((board.dataForType(unsafe { NSPasteboardTypeTIFF })?.to_vec(), false))
    })?;
    if is_png {
        return Some(picture);
    }
    autoreleasepool(|_| {
        let image = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&picture))?;
        let png = unsafe { image.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
        Some(png.to_vec())
    })
}

/// Real OS values for the macro engine.
pub struct System;

impl phrasex_engine::macros::Context for System {
    fn now(&self) -> phrasex_engine::macros::DateTime {
        let t = unsafe {
            let (now, mut t) = (libc::time(null_mut()), std::mem::zeroed::<libc::tm>());
            libc::localtime_r(&now, &mut t);
            t
        };
        phrasex_engine::macros::DateTime {
            year: (t.tm_year + 1900) as u16,
            month: (t.tm_mon + 1) as u8,
            day: t.tm_mday as u8,
            hour: t.tm_hour as u8,
            minute: t.tm_min as u8,
            second: t.tm_sec as u8,
        }
    }

    fn clipboard(&self) -> String {
        on_main(|_| {
            let text = NSPasteboard::generalPasteboard().stringForType(unsafe { NSPasteboardTypeString });
            text.map(|t| t.to_string()).unwrap_or_default()
        })
    }

    fn form(&self, _: &[phrasex_engine::macros::Field]) -> Option<std::collections::HashMap<String, String>> {
        None
    }
}

/// Takes a picture of the screen to the clipboard: `area` = the user selects it. These are macOS's own shortcuts: its
/// `screencapture` command would ask for the permission to record the screen, again every month.
/// ponytail: does nothing if the user turned them off in System Settings > Keyboard; read them from there if it happens.
pub fn screenshot(area: bool) {
    wait_modifiers_released();
    let mods = CGEventFlags::MaskCommand | CGEventFlags::MaskControl | CGEventFlags::MaskShift;
    press(if area { code::FOUR } else { code::THREE }, mods);
}

// ---------- opening things ----------

/// Opens a URL, file, folder or app ("Safari") with its default handler.
pub fn open(target: &str) {
    let opened = Command::new("open").arg(target).status().is_ok_and(|s| s.success());
    if !opened {
        let _ = Command::new("open").args(["-a", target]).status();
    }
}

/// Shows a file in Finder, selected.
pub fn reveal(path: &std::path::Path) {
    let _ = Command::new("open").arg("-R").arg(path).status();
}

/// Opens a web page in the default browser.
pub fn open_url(url: &str) {
    let _ = Command::new("open").arg(url).status();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_by_key_code() {
        assert_eq!([0, 14, 23, 40, 46].map(|c| KEYS[c]), *b"AE5KM"); // kVK_ANSI_A, E, 5, K, M
    }

    #[test]
    fn keys_as_the_engine_wants_them() {
        let none = CGEventFlags::empty();
        assert_eq!(keys_of(0, "a", none), [Key::Char('a')]);
        assert_eq!(keys_of(41, "@", CGEventFlags::MaskAlternate), [Key::Char('@')], "Option types characters on a Mac");
        assert_eq!(keys_of(9, "v", CGEventFlags::MaskCommand), [Key::Reset]);
        assert_eq!(keys_of(51, "\u{8}", none), [Key::Backspace]);
        assert_eq!(keys_of(51, "\u{8}", CGEventFlags::MaskAlternate), [Key::Reset]);
        assert_eq!(keys_of(36, "\r", none), [Key::Reset]);
        assert_eq!(keys_of(123, "\u{F702}", none), [Key::Reset], "arrow");
        assert_eq!(keys_of(33, "", none), [], "dead key");
    }

    #[test]
    fn keys_wait_only_while_a_phrase_goes_in() {
        let key = CGEvent::new_keyboard_event(None, 0, true).unwrap();
        let hold = || super::hold(&mut HELD.lock().unwrap(), &key);
        assert!(!hold(), "nothing is going in");
        hold_again("a");
        assert!(!keys_held(), "nowhere to wait");
        let guard = HoldKeys::start();
        assert!(!keys_held());
        assert!(hold() && hold() && keys_held());
        hold_again(" è");
        // taken away before the release: a test must not type on the computer it runs on
        let keys = HELD.lock().unwrap().replace(Vec::new()).unwrap();
        assert_eq!(keys.len(), 6, "two letters, down and up, then the two keys");
        let text = |i: usize| {
            let (mut text, mut len) = ([0; 4], 0);
            unsafe { CGEvent::keyboard_get_unicode_string(Some(&keys[i].0), 4, &mut len, text.as_mut_ptr()) };
            String::from_utf16_lossy(&text[..len as usize])
        };
        assert_eq!([text(0), text(2)], [" ", "è"], "in order, before the held ones");
        drop(guard);
        assert!(!hold(), "the keyboard is free again");
    }

    #[test]
    fn clock_is_plausible() {
        use phrasex_engine::macros::Context;
        let t = System.now();
        assert!(t.year >= 2026 && (1..=12).contains(&t.month) && (1..=31).contains(&t.day));
    }
}
