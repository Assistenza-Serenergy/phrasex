//! Side by side: a shortcut opens a panel with the open windows, the user picks 2 to 4 and they share the screen.
//! The same shortcut puts them back, as long as they are where it left them and the user is in one of them.

use crate::{err, reveal_popup, Place, Res};
use base64::Engine as _;
use phrasex_listener::{Before, Frame, OpenWindow, Window};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
struct State {
    /// What the panel is showing, and the part of the screen to fill. None = closed.
    open: Option<(Vec<OpenWindow>, Frame)>,
    /// The windows side by side now: where they were, where they are.
    done: Vec<(Window, Before, Frame)>,
}

static STATE: Mutex<State> = Mutex::new(State { open: None, done: Vec::new() });
/// One thing at a time: moving the windows can take a moment.
static BUSY: Mutex<()> = Mutex::new(());

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// The shortcut was pressed.
pub fn pressed(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let Ok(_busy) = BUSY.try_lock() else { return };
        if state().open.take().is_some() {
            hide(&app); // pressed again while choosing
            return phrasex_listener::restore_focus();
        }
        let done = std::mem::take(&mut state().done);
        if done.iter().any(|(w, ..)| w.in_front()) && done.iter().all(|(w, _, at)| w.frame().is_some_and(|f| near(f, *at))) {
            done.iter().for_each(|(w, before, _)| w.put_back(before));
            return;
        }
        if phrasex_listener::permission_missing() {
            return crate::show_main(&app); // it says what to do
        }
        let mut windows = phrasex_listener::open_windows();
        // the one in use isn't always above the others: several documents opened at once, windows that stay on top
        if let Some(i) = windows.iter().position(|w| w.window.in_front()) {
            windows[..=i].rotate_right(1);
        }
        let b64 = base64::engine::general_purpose::STANDARD;
        let shown: Vec<_> = windows
            .iter()
            .map(|w| {
                let icon = w.icon.as_ref().map(|png| format!("data:image/png;base64,{}", b64.encode(png))).unwrap_or_default();
                serde_json::json!({ "app": w.app, "title": w.title, "icon": icon })
            })
            .collect();
        // the screen where the user is working
        let middle = windows.first().and_then(|w| w.window.frame()).map(|[x, y, w, h]| (x + w / 2, y + h / 2));
        let Some(area) = work_area(&app, middle.unwrap_or_else(phrasex_listener::cursor_pos)) else { return };
        state().open = Some((windows, area));
        let _ = app.emit_to("popup", "popup-show", serde_json::json!({ "mode": "split", "ids": [], "windows": shown }));
    });
}

/// The popup was closed, or shows something else.
pub fn closed() {
    state().open = None;
}

fn hide(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("popup") {
        let _ = w.hide();
    }
}

/// The screen that has that point, without the taskbar, the Dock and the menu bar.
fn work_area(app: &AppHandle, (x, y): (i32, i32)) -> Option<Frame> {
    let monitors = app.get_webview_window("popup")?.available_monitors().ok()?;
    let areas = monitors.iter().map(|m| {
        let unit = if cfg!(target_os = "macos") { m.scale_factor() } else { 1.0 };
        let points = |x: i32, y: i32, w: u32, h: u32| [x as f64, y as f64, w as f64, h as f64].map(|v| (v / unit).round() as i32);
        let area = m.work_area();
        (points(m.position().x, m.position().y, m.size().width, m.size().height), points(area.position.x, area.position.y, area.size.width, area.size.height))
    });
    let areas: Vec<_> = areas.collect();
    let here = areas.iter().find(|([left, top, w, h], _)| (*left..left + w).contains(&x) && (*top..top + h).contains(&y));
    here.or(areas.first()).map(|(_, area)| *area)
}

/// The panel is drawn and `height` (logical px) tall: show it in the middle of that screen.
#[tauri::command]
pub fn split_reveal(app: AppHandle, height: f64) {
    let area = state().open.as_ref().map(|(_, area)| *area);
    if let Some(area) = area {
        reveal_popup(&app, Place::Middle(area), 460.0, height.clamp(80.0, 640.0));
    }
}

/// Puts the picked windows side by side, in that order; `stacked` as in `places`.
/// The answer is what couldn't be moved: then nothing changes and the panel stays.
#[tauri::command(async)]
pub fn split_apply(app: AppHandle, picks: Vec<usize>, stacked: bool) -> Res<Vec<usize>> {
    let _busy = BUSY.lock().map_err(err)?;
    let (windows, area) = {
        let state = state();
        let Some((open, area)) = &state.open else { return Ok(vec![]) };
        (picks.iter().filter_map(|&i| Some(open.get(i)?.window.clone())).collect::<Vec<_>>(), *area)
    };
    if windows.len() != picks.len() || !(2..=4).contains(&windows.len()) {
        return Err("invalid windows".into());
    }
    let mut done = Vec::new();
    let mut refused = Vec::new();
    for ((window, to), pick) in windows.iter().zip(places(windows.len(), stacked, area)).zip(&picks) {
        let before = window.now();
        match before {
            Some(before) if window.place(to) => {
                // wider than its part (it has its own smallest size): at least all of it on the screen
                if let Some([x, y, w, h]) = window.frame() {
                    let inside = [x.min(area[0] + area[2] - w).max(area[0]), y.min(area[1] + area[3] - h).max(area[1]), w, h];
                    if !near(inside, [x, y, w, h]) {
                        window.place(inside);
                    }
                }
                done.push((window.clone(), before, to));
            }
            _ => refused.push(*pick),
        }
    }
    if !refused.is_empty() {
        done.iter().for_each(|(w, before, _)| w.put_back(before));
        return Ok(refused);
    }
    closed();
    phrasex_listener::bring_forward(&windows);
    hide(&app);
    std::thread::sleep(Duration::from_millis(200)); // some apps take their new size a moment later
    for (window, _, at) in &mut done {
        *at = window.frame().unwrap_or(*at);
    }
    state().done = done;
    Ok(vec![])
}

fn near(a: Frame, b: Frame) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 8)
}

/// How `n` windows share the area: columns, or `stacked`: 3 = a large one with two on top of each other at its right,
/// 4 = two above and two below.
fn places(n: usize, stacked: bool, [x, y, w, h]: Frame) -> Vec<Frame> {
    if n == 4 && stacked {
        let (left, top) = (w / 2, h / 2);
        return vec![[x, y, left, top], [x + left, y, w - left, top], [x, y + top, left, h - top], [x + left, y + top, w - left, h - top]];
    }
    if n == 3 && stacked {
        let (left, top) = (w * 3 / 5, h / 2);
        return vec![[x, y, left, h], [x + left, y, w - left, top], [x + left, y + top, w - left, h - top]];
    }
    let edge = |i: usize| w * i as i32 / n as i32;
    (0..n).map(|i| [x + edge(i), y, edge(i + 1) - edge(i), h]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_fill_the_screen_without_holes() {
        // a second screen at the left of the first, with a width that 2, 3 and 4 don't divide
        let area = [-1367, 25, 1367, 743];
        assert_eq!(places(2, false, area), [[-1367, 25, 683, 743], [-684, 25, 684, 743]]);
        assert_eq!(places(2, true, area), places(2, false, area), "two windows have one arrangement");
        for (n, stacked) in [(2, false), (3, false), (3, true), (4, false), (4, true)] {
            let all = places(n, stacked, area);
            assert_eq!(all.len(), n);
            assert_eq!(all.iter().map(|[_, _, w, h]| w * h).sum::<i32>(), area[2] * area[3], "{n} {stacked}");
            assert!(all.iter().all(|[x, y, w, h]| *x >= -1367 && x + w <= 0 && *y >= 25 && y + h <= 768));
        }
        assert_eq!(places(3, true, [0, 0, 1000, 600]), [[0, 0, 600, 600], [600, 0, 400, 300], [600, 300, 400, 300]]);
        assert_eq!(places(4, true, [0, 0, 1000, 600]), [[0, 0, 500, 300], [500, 0, 500, 300], [0, 300, 500, 300], [500, 300, 500, 300]]);
    }
}
