//! Fn on Windows: the keyboard keeps it to itself, but MSI's laptops say through WMI that it was pressed (not when it is
//! released, and once however long it is held). The word comes 20-100 ms before the letter pressed with it, so Fn counts
//! for the next key only, and only for a moment. On the other computers nothing comes and Fn does nothing.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows::core::{w, Result, BSTR};
use windows::Win32::System::Com::*;
use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::System::Wmi::*;
use windows_sys::Win32::System::SystemInformation::GetTickCount;

/// What MSI_Event says for Fn (Prestige 16, 2026).
const FN_PRESSED: i32 = 0x22000B;
const VALID_MS: u32 = 2000;

/// When Fn was pressed (GetTickCount), 0 = no key is waiting for it.
static PRESSED: AtomicU32 = AtomicU32::new(0);

pub(super) fn watch() {
    std::thread::spawn(|| {
        let mut failures = 0; // at once and always: not an MSI. After hours: WMI was restarted
        while failures < 5 {
            let start = Instant::now();
            let _ = unsafe { events(|| PRESSED.store(GetTickCount().max(1), Relaxed)) };
            failures = if start.elapsed() > Duration::from_secs(60) { 0 } else { failures + 1 };
            std::thread::sleep(Duration::from_secs(20));
        }
    });
}

/// For the key pressed now: whether Fn was pressed right before it.
pub(super) fn take() -> bool {
    let at = PRESSED.swap(0, Relaxed);
    at != 0 && unsafe { GetTickCount() }.wrapping_sub(at) < VALID_MS
}

/// Calls `pressed` each time; comes back only with an error.
unsafe fn events(pressed: impl Fn()) -> Result<()> {
    CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
    let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
    let none = BSTR::new();
    let wmi = locator.ConnectServer(&"ROOT\\WMI".into(), &none, &none, &none, 0, &none, None)?;
    CoSetProxyBlanket(&wmi, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
    let how = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
    let events = wmi.ExecNotificationQuery(&"WQL".into(), &"SELECT * FROM MSI_Event".into(), how, None)?;
    CoSetProxyBlanket(&events, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None, RPC_C_AUTHN_LEVEL_CALL, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE)?;
    loop {
        let (mut event, mut count) = ([None], 0);
        events.Next(WBEM_INFINITE, &mut event, &mut count).ok()?;
        let Some(event) = &event[0] else { continue };
        let mut value = VARIANT::default();
        event.Get(w!("MSIEvt"), 0, &mut value, None, None)?;
        if i32::try_from(&value) == Ok(FN_PRESSED) {
            pressed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fn_counts_for_the_next_key_only() {
        assert!(!take());
        PRESSED.store(unsafe { GetTickCount() }.max(1), Relaxed);
        assert!(take() && !take());
        PRESSED.store(unsafe { GetTickCount() }.wrapping_sub(VALID_MS + 1).max(1), Relaxed);
        assert!(!take(), "too long ago");
    }
}
