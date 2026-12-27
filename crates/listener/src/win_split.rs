//! The open windows, to put them side by side: which are open, where they are, moving them.
//! Those opened as administrator can be moved only when Phrase X runs as administrator too.

use super::*;
use crate::{Frame, OpenWindow};
use windows_sys::Win32::Foundation::{BOOL, RECT};
use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS};
use windows_sys::Win32::Graphics::Gdi::{CreateCompatibleDC, DeleteDC, DeleteObject, GetObjectW, BITMAP};

#[derive(Clone, Copy)]
pub struct Window(isize);

/// Where a window was, to put it back.
#[derive(Clone, Copy)]
pub struct Before {
    outer: RECT,
    placement: WINDOWPLACEMENT,
}

/// The open windows, the last used first; Windows keeps the minimized ones at the end.
pub fn open_windows() -> Vec<OpenWindow> {
    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> BOOL {
        // SAFETY: `list` is the Vec below, alive while EnumWindows runs.
        unsafe { (*(list as *mut Vec<HWND>)).push(hwnd) };
        1
    }
    let mut all: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(each), &raw mut all as LPARAM);
        all.into_iter()
            .filter(|&w| in_taskbar(w))
            // the title already says the app ("Preventivo - Google Chrome")
            .map(|w| OpenWindow { window: Window(w as isize), app: String::new(), title: title_of(w), icon: icon_of(w) })
            .filter(|w| !w.title.is_empty())
            .collect()
    }
}

unsafe fn title_of(hwnd: HWND) -> String {
    let mut buf = [0u16; 512];
    let n = unsafe { GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32) }.max(0) as usize;
    String::from_utf16_lossy(&buf[..n])
}

/// The windows Alt+Tab shows (of ours only the main one), without those of a blocked app (moving them would block us too).
unsafe fn in_taskbar(hwnd: HWND) -> bool {
    unsafe {
        let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let own_button = style & WS_EX_APPWINDOW != 0;
        let mut cloaked = 0u32; // on another desktop, or a Store app that sleeps
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED as u32, (&raw mut cloaked).cast(), 4);
        IsWindowVisible(hwnd) != 0
            && cloaked == 0
            && style & WS_EX_TOOLWINDOW == 0
            && (own_button || (GetWindow(hwnd, GW_OWNER).is_null() && style & WS_EX_NOACTIVATE == 0))
            && (window_pid(hwnd) != std::process::id() || hwnd as isize == MAIN_WINDOW.load(Relaxed))
            && !is_shell(hwnd)
            && IsHungAppWindow(hwnd) == 0
    }
}

/// The icon of a window as PNG. None for some Store apps: the panel draws a plain window.
unsafe fn icon_of(hwnd: HWND) -> Option<Vec<u8>> {
    unsafe {
        let asked = [ICON_BIG, ICON_SMALL2].into_iter().map(|size| {
            let mut icon = 0usize;
            SendMessageTimeoutW(hwnd, WM_GETICON, size as WPARAM, 0, SMTO_ABORTIFHUNG, 50, &mut icon);
            icon
        });
        let icon = asked.chain([GCLP_HICON, GCLP_HICONSM].into_iter().map(|i| GetClassLongPtrW(hwnd, i))).find(|&i| i != 0)?;
        let mut info: ICONINFO = std::mem::zeroed();
        if GetIconInfo(icon as HICON, &mut info) == 0 {
            return None;
        }
        let mut size: BITMAP = std::mem::zeroed();
        let known = !info.hbmColor.is_null() && GetObjectW(info.hbmColor, size_of::<BITMAP>() as i32, (&raw mut size).cast()) != 0;
        let dc = CreateCompatibleDC(null_mut());
        let png = known.then(|| dib_of(dc, info.hbmColor, size.bmWidth, size.bmHeight)).flatten().and_then(|dib| crate::clipimg::dib_to_png(&dib));
        DeleteDC(dc);
        DeleteObject(info.hbmColor);
        DeleteObject(info.hbmMask);
        png
    }
}

impl Window {
    fn hwnd(self) -> HWND {
        self.0 as HWND
    }

    /// With the borders that Windows 10 and 11 don't draw.
    fn outer(self) -> Option<RECT> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        (unsafe { GetWindowRect(self.hwnd(), &mut r) } != 0).then_some(r)
    }

    /// What the user sees of it.
    fn seen(self) -> Option<RECT> {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        let e = unsafe { DwmGetWindowAttribute(self.hwnd(), DWMWA_EXTENDED_FRAME_BOUNDS as u32, (&raw mut r).cast(), size_of::<RECT>() as u32) };
        if e == 0 { Some(r) } else { self.outer() }
    }

    /// Where it is, in screen pixels. None = closed.
    pub fn frame(&self) -> Option<Frame> {
        self.seen().map(|r| [r.left, r.top, r.right - r.left, r.bottom - r.top])
    }

    pub fn now(&self) -> Option<Before> {
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..unsafe { std::mem::zeroed() } };
        let ok = unsafe { GetWindowPlacement(self.hwnd(), &mut placement) } != 0;
        Some(Before { outer: self.outer().filter(|_| ok)?, placement })
    }

    /// Moves it there; false = it can't be moved. An app may keep it larger than asked (it has its own smallest size).
    pub fn place(&self, [x, y, w, h]: Frame) -> bool {
        // twice: a minimized window can come back maximized; and on a screen with another scale it changes size once there
        (0..2).fold(false, |_, _| unsafe {
            if IsIconic(self.hwnd()) != 0 || IsZoomed(self.hwnd()) != 0 {
                ShowWindow(self.hwnd(), SW_SHOWNOACTIVATE);
            }
            let (Some(o), Some(s)) = (self.outer(), self.seen()) else { return false };
            let [left, top, right, bottom] = [s.left - o.left, s.top - o.top, o.right - s.right, o.bottom - s.bottom];
            self.move_to(x - left, y - top, w + left + right, h + top + bottom)
        })
    }

    unsafe fn move_to(&self, x: i32, y: i32, w: i32, h: i32) -> bool {
        unsafe {
            let fixed = GetWindowLongPtrW(self.hwnd(), GWL_STYLE) as u32 & WS_THICKFRAME == 0; // it has one size only
            let flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | if fixed { SWP_NOSIZE } else { 0 };
            SetWindowPos(self.hwnd(), null_mut(), x, y, w, h, flags) != 0
        }
    }

    pub fn put_back(&self, before: &Before) {
        let Before { outer: r, mut placement } = *before;
        unsafe {
            if placement.showCmd == SW_SHOWNORMAL as u32 {
                for _ in 0..2 {
                    self.move_to(r.left, r.top, r.right - r.left, r.bottom - r.top);
                }
                return;
            }
            if placement.showCmd == SW_SHOWMINIMIZED as u32 {
                placement.showCmd = SW_SHOWMINNOACTIVE as u32;
            }
            SetWindowPlacement(self.hwnd(), &placement); // maximized or minimized, and where it goes after that
        }
    }

    /// The user is working in it.
    pub fn in_front(&self) -> bool {
        foreground_window() == self.0
    }
}

/// Puts the windows above all the others; the first one gets the keyboard.
pub fn bring_forward(windows: &[Window]) {
    let Some(first) = windows.first() else { return };
    force_foreground(first.0);
    for pair in windows.windows(2) {
        // each right behind the one before: Windows lets nobody but the program in use go above the window in use
        let on_top = unsafe { GetWindowLongPtrW(pair[0].hwnd(), GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST != 0;
        let after = if on_top { HWND_TOP } else { pair[0].hwnd() }; // behind one that always stays on top it would become like it
        unsafe { SetWindowPos(pair[1].hwnd(), after, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};

    /// A real window of another program; closed at the end, also when the test fails.
    struct Form(Child);

    impl Form {
        fn open(title: &str, state: &str) -> Self {
            let script = format!(
                "Add-Type -AssemblyName System.Windows.Forms; $f = New-Object Windows.Forms.Form; $f.Text = '{title}'; $f.WindowState = '{state}'; [Windows.Forms.Application]::Run($f)"
            );
            Form(Command::new("powershell").args(["-NoProfile", "-Command", &script]).spawn().expect("powershell"))
        }
    }

    impl Drop for Form {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    #[test]
    #[ignore = "opens and moves real windows: GitHub's Windows runs it"]
    fn windows_go_side_by_side_and_back() {
        let titles = ["Phrase X trial A", "Phrase X trial B", "Phrase X trial C"];
        let _forms = [Form::open(titles[0], "Normal"), Form::open(titles[1], "Maximized"), Form::open(titles[2], "Minimized")];
        let start = Instant::now();
        let windows = loop {
            let open = open_windows();
            let ours: Vec<_> = titles.iter().filter_map(|t| open.iter().find(|w| w.title == *t)).map(|w| w.window).collect();
            if ours.len() == 3 {
                let icon = open.iter().find(|w| w.title == titles[0]).and_then(|w| w.icon.clone()).expect("icon");
                assert!(icon.starts_with(b"\x89PNG"));
                break ours;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "the windows didn't open");
            sleep(Duration::from_millis(300));
        };
        sleep(Duration::from_secs(1));
        let states = || unsafe { windows.iter().map(|w| (IsZoomed(w.hwnd()), IsIconic(w.hwnd()))).collect::<Vec<_>>() };
        let before: Vec<_> = windows.iter().map(|w| w.now().expect("open")).collect();
        let (state, first) = (states(), windows[0].frame());

        let places = [[0, 0, 340, 500], [340, 0, 341, 500], [681, 0, 340, 500]];
        for (w, to) in windows.iter().zip(places) {
            assert!(w.place(to));
        }
        for used in &windows {
            force_foreground(used.0); // whichever the user was in
            sleep(Duration::from_millis(300));
            bring_forward(&windows);
            sleep(Duration::from_millis(300));
            assert!(windows[0].in_front());
            let order: Vec<_> = open_windows().into_iter().map(|w| w.title).filter(|t| titles.contains(&t.as_str())).collect();
            assert_eq!(order, titles, "the first above the others");
        }
        assert_eq!(windows.iter().map(|w| w.frame().unwrap()).collect::<Vec<_>>(), places, "without holes: the invisible borders count");

        windows.iter().zip(&before).for_each(|(w, b)| w.put_back(b));
        sleep(Duration::from_millis(500));
        assert_eq!((states(), windows[0].frame()), (state, first), "as they were: normal, maximized, minimized");
    }
}
