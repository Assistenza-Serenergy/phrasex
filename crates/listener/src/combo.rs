//! Shortcuts the system doesn't give to programs: Win + a letter Windows uses itself, Fn + a letter. The keyboard
//! listener sees them before the system does, so it takes them, and tells the shortcut fields what was pressed.
//! Written as the fields save them: "Fn+Ctrl+Alt+Shift+Super+K", with only the keys that are held.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};

static TAKEN: Mutex<Vec<String>> = Mutex::new(Vec::new());
static RECORDING: AtomicBool = AtomicBool::new(false);
static ON_COMBO: OnceLock<Box<dyn Fn(String) + Send + Sync>> = OnceLock::new();

/// What to do when one is pressed (on its own thread).
pub fn on_combo(act: impl Fn(String) + Send + Sync + 'static) {
    let _ = ON_COMBO.set(Box::new(act));
}

/// While a shortcut field has the focus every combination comes here, taken or not.
pub fn record_combos(on: bool) {
    RECORDING.store(on, Relaxed);
}

pub fn forget_combos() {
    TAKEN.lock().unwrap_or_else(|p| p.into_inner()).clear();
}

/// Takes a shortcut that the system didn't register. False: it can't be taken here either.
pub fn take_combo(hotkey: &str) -> bool {
    let ok = can_take(hotkey);
    if ok {
        TAKEN.lock().unwrap_or_else(|p| p.into_inner()).push(hotkey.into());
    }
    ok
}

fn can_take(hotkey: &str) -> bool {
    let Some((mods, key)) = hotkey.rsplit_once('+') else { return false };
    let simple = key.len() == 1 && key.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit());
    let mods: Vec<&str> = mods.split('+').collect();
    simple
        && if cfg!(windows) {
            // Win+L locks the computer whatever a program does
            let win = mods.contains(&"Super");
            (win || mods.contains(&"Fn")) && !(win && key == "L")
        } else {
            mods != ["Shift"]
        }
}

/// Called by the listener for a letter or digit pressed with those keys. Returns whether to keep it from everyone else.
/// `again`: the key is being held down.
pub(crate) fn pressed(combo: String, again: bool) -> bool {
    // Cmd+Z in a shortcut field takes back the last change, like everywhere in the window: it gets there as a key
    let undo = cfg!(target_os = "macos") && matches!(combo.as_str(), "Super+Z" | "Shift+Super+Z");
    let ours = can_take(&combo) && ((RECORDING.load(Relaxed) && !undo) || TAKEN.lock().unwrap_or_else(|p| p.into_inner()).contains(&combo));
    if ours && !again {
        // the listener must answer the system at once
        std::thread::spawn(|| ON_COMBO.get().map(|act| act(combo)));
    }
    ours
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_only_what_it_can() {
        assert!(can_take("Super+E") && can_take("Ctrl+Super+1"));
        assert!(!can_take("Shift+E") && !can_take("E") && !can_take("Super+F5") && !can_take("Super+"));
        assert!(can_take("Fn+E") && can_take("Fn+L"));
        assert_eq!(can_take("Alt+E"), cfg!(target_os = "macos"));
        assert_eq!(can_take("Super+L"), cfg!(target_os = "macos"));

        assert!(!pressed("Super+E".into(), false), "nobody wants it");
        assert!(take_combo("Super+E"));
        assert!(pressed("Super+E".into(), false) && !pressed("Super+K".into(), false));
        forget_combos();
        assert!(!pressed("Super+E".into(), false));
        record_combos(true);
        assert!(pressed("Super+K".into(), false), "a field is listening");
        assert_eq!(pressed("Super+Z".into(), false), cfg!(windows), "on a Mac it is undo");
        record_combos(false);
    }
}
