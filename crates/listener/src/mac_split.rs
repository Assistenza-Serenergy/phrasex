//! The open windows, to put them side by side: which are open, where they are, moving them.
//! Everything goes through accessibility, so the permission Phrase X already has is enough (pictures of the windows
//! would need the one to record the screen). Windows on another desktop are left out: macOS doesn't list them. Nor those in
//! full screen, which have a desktop of their own: `full_screen_of` finds them.
//! Asking about our own window runs our own code, so it is done on the main thread.

use super::*;
use crate::{Frame, OpenWindow};
use objc2::rc::Allocated;
use objc2_core_foundation::{CFArray, CFNumber, CGPoint, CGSize};
use objc2_foundation::NSRect;

#[derive(Clone)]
pub struct Window {
    element: CFRetained<AXUIElement>,
    pid: isize,
}
// SAFETY: the element is a constant reference to a window of another process; its functions work from any thread.
unsafe impl Send for Window {}
unsafe impl Sync for Window {}

/// Where a window was, to put it back.
#[derive(Clone)]
pub struct Before {
    frame: Frame,
    minimized: bool,
    full_screen: bool,
    /// Its app was hidden (Cmd+H).
    hidden: bool,
}

struct Found {
    window: Window,
    title: String,
    before: Before,
}

/// The open windows, the last used first, then those not on the screen now (full screen, hidden, minimized).
pub fn open_windows() -> Vec<OpenWindow> {
    autoreleasepool(|_| {
        let running = NSWorkspace::sharedWorkspace().runningApplications();
        let apps: Vec<_> = running
            .iter()
            .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular)
            .collect();
        // all the apps at once: a slow one doesn't keep the others waiting
        let mut found: Vec<Found> = std::thread::scope(|s| {
            let asked: Vec<_> = apps.iter().map(|a| a.processIdentifier() as isize).map(|pid| s.spawn(move || on_its_thread(pid, || windows_of(pid)))).collect();
            asked.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
        });
        let covering = covering_elsewhere();
        found.extend(std::thread::scope(|s| {
            let covering = covering.into_iter().filter(|pid| apps.iter().any(|a| a.processIdentifier() as isize == *pid));
            let asked: Vec<_> = covering.map(|pid| s.spawn(move || full_screen_of(pid))).collect();
            asked.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect::<Vec<_>>()
        }));
        let mut sorted = Vec::new();
        for (pid, frame) in on_screen() {
            if let Some(i) = found.iter().position(|f| f.window.pid == pid && !f.before.minimized && near(f.before.frame, frame)) {
                sorted.push(found.remove(i));
            }
        }
        found.sort_by_key(|f| f.before.minimized);
        sorted.extend(found);
        let mut icons: Vec<(isize, Option<Vec<u8>>)> = Vec::new();
        sorted
            .into_iter()
            .map(|f| {
                let app = apps.iter().find(|a| a.processIdentifier() as isize == f.window.pid);
                if !icons.iter().any(|(pid, _)| *pid == f.window.pid) {
                    icons.push((f.window.pid, app.and_then(|a| a.icon()).and_then(|i| png_of(&i))));
                }
                OpenWindow {
                    app: app.and_then(|a| a.localizedName()).map(|n| n.to_string()).unwrap_or_default(),
                    title: f.title,
                    icon: icons.iter().find(|(pid, _)| *pid == f.window.pid).and_then(|(_, png)| png.clone()),
                    window: f.window,
                }
            })
            .collect()
    })
}

/// Runs it here, or on the main thread when it is about our own window.
fn on_its_thread<T: Send>(pid: isize, f: impl FnOnce() -> T + Send) -> T {
    if pid == own_pid() { dispatch2::run_on_main(|_| f()) } else { f() }
}

fn running(pid: isize) -> Option<Retained<NSRunningApplication>> {
    NSRunningApplication::runningApplicationWithProcessIdentifier(pid as _)
}

/// Waits for something macOS does with an animation.
fn wait(max: Duration, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() && start.elapsed() < max {
        sleep(Duration::from_millis(20));
    }
}

fn windows_of(pid: isize) -> Vec<Found> {
    let app = unsafe { AXUIElement::new_application(pid as _) };
    unsafe { app.set_messaging_timeout(0.3) };
    let Some(list) = attribute_as::<CFArray>(&app, "AXWindows") else { return Vec::new() };
    // SAFETY: AXWindows is a list of elements.
    let list: CFRetained<CFArray<AXUIElement>> = unsafe { CFRetained::cast_unchecked(list) };
    list.iter().filter_map(|element| found(element, pid)).collect()
}

/// None = not a window to put side by side: a panel, a dialog.
fn found(element: CFRetained<AXUIElement>, pid: isize) -> Option<Found> {
    unsafe { element.set_messaging_timeout(0.5) };
    let text = |name| attribute_as::<CFString>(&element, name).map(|t| t.to_string()).unwrap_or_default();
    let kind = text("AXSubrole");
    if kind != "AXStandardWindow" && kind != "AXDialog" {
        return None;
    }
    let title = text("AXTitle");
    let window = Window { element, pid };
    let before = window.now()?;
    // macOS calls every window a dialog while it is minimized or its app is hidden; a real dialog has no button to minimize it
    let real = kind == "AXStandardWindow" || ((before.minimized || before.hidden) && attribute(&window.element, "AXMinimizeButton").is_some());
    real.then_some(Found { title, before, window })
}

/// The apps with a window as wide as a screen on another desktop: it may be in full screen.
fn covering_elsewhere() -> Vec<isize> {
    let mut ids = [0; 16];
    let mut count = 0;
    unsafe { CGGetActiveDisplayList(ids.len() as _, ids.as_mut_ptr(), &mut count) };
    let screens: Vec<i32> = ids[..count as usize].iter().map(|&id| CGDisplayBounds(id).size.width.round() as i32).collect();
    let here = on_screen();
    let mut pids: Vec<isize> = listed(CGWindowListOption::OptionAll)
        .into_iter()
        .filter(|(pid, f)| *pid != own_pid() && screens.contains(&f[2]) && f[3] > f[2] / 3 && !here.contains(&(*pid, *f)))
        .map(|(pid, _)| pid)
        .collect();
    pids.sort();
    pids.dedup();
    pids
}

/// The windows of an app in full screen on another desktop. macOS doesn't list them, but gives any element whose number is known:
/// the function isn't documented, so without it they are simply not there, as with an app that has made too many elements.
fn full_screen_of(pid: isize) -> Vec<Found> {
    type Make = unsafe extern "C" fn(*const CFData) -> *mut AXUIElement;
    let make = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"_AXUIElementCreateWithRemoteToken".as_ptr()) };
    if make.is_null() {
        return Vec::new();
    }
    // SAFETY: that is how the function is, on every macOS that has it.
    let make: Make = unsafe { std::mem::transmute(make) };
    let known = windows_of(pid);
    let start = Instant::now();
    (0u64..1000)
        .take_while(|_| start.elapsed() < Duration::from_millis(150))
        .filter_map(|number| {
            let mut token = [0u8; 20];
            token[..4].copy_from_slice(&(pid as i32).to_ne_bytes());
            token[8..12].copy_from_slice(&0x636f_636fu32.to_ne_bytes()); // "coco"
            token[12..].copy_from_slice(&number.to_ne_bytes());
            let element = NonNull::new(unsafe { make(&*CFData::from_bytes(&token)) })?;
            // SAFETY: the function gives an element of ours to release.
            let element = unsafe { CFRetained::from_raw(element) };
            unsafe { element.set_messaging_timeout(0.1) };
            attribute_as::<CFBoolean>(&element, "AXFullScreen").filter(|b| b.as_bool())?;
            found(element, pid).filter(|f| !known.iter().any(|k| k.window.element == f.window.element))
        })
        .collect()
}

/// The windows on the screen, front to back.
fn on_screen() -> Vec<(isize, Frame)> {
    listed(CGWindowListOption::OptionOnScreenOnly)
}

/// Who the windows belong to and where they are need no permission.
fn listed(which: CGWindowListOption) -> Vec<(isize, Frame)> {
    let Some(list) = CGWindowListCopyWindowInfo(which | CGWindowListOption::ExcludeDesktopElements, 0) else { return Vec::new() };
    // SAFETY: a list of dictionaries whose keys are strings, says the documentation.
    let list: CFRetained<CFArray<CFDictionary<CFString, CFType>>> = unsafe { CFRetained::cast_unchecked(list) };
    list.iter()
        .filter_map(|w| {
            let number = |key: &CFString| w.get(key)?.downcast::<CFNumber>().ok()?.as_i64();
            let mut r = CGRect::default();
            unsafe {
                let bounds = w.get(kCGWindowBounds)?.downcast::<CFDictionary>().ok()?;
                let ok = number(kCGWindowLayer)? == 0 && CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut r);
                ok.then_some((number(kCGWindowOwnerPID)? as isize, frame_of(r)))
            }
        })
        .collect()
}

fn frame_of(r: CGRect) -> Frame {
    [r.origin.x, r.origin.y, r.size.width, r.size.height].map(|v| v.round() as i32)
}

fn near(a: Frame, b: Frame) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2)
}

/// An icon as a 64 pixel PNG.
fn png_of(icon: &NSImage) -> Option<Vec<u8>> {
    const SIDE: isize = 64;
    let rep: Allocated<NSBitmapImageRep> = NSBitmapImageRep::alloc();
    // SAFETY: no memory of ours (null: AppKit makes its own), 8 bits x 4 colours.
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            rep, null_mut(), SIDE, SIDE, 8, 4, true, false, NSDeviceRGBColorSpace, 0, 0,
        )
    }?;
    let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&context));
    icon.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), CGSize::new(SIDE as f64, SIDE as f64)));
    NSGraphicsContext::restoreGraphicsState_class();
    let png = unsafe { rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new()) }?;
    Some(png.to_vec())
}

impl Window {
    /// Where it is, in screen points. None = closed.
    pub fn frame(&self) -> Option<Frame> {
        on_its_thread(self.pid, || {
            let (mut at, mut size) = (CGPoint::default(), CGSize::default());
            let read = |name, kind, to: NonNull<c_void>| attribute_as::<AXValue>(&self.element, name).is_some_and(|v| unsafe { v.value(kind, to) });
            let ok = read("AXPosition", AXValueType::CGPoint, NonNull::from(&mut at).cast()) && read("AXSize", AXValueType::CGSize, NonNull::from(&mut size).cast());
            ok.then(|| frame_of(CGRect::new(at, size)))
        })
    }

    pub fn now(&self) -> Option<Before> {
        Some(Before { frame: self.frame()?, minimized: self.is("AXMinimized"), full_screen: self.is("AXFullScreen"), hidden: self.hidden() })
    }

    /// Moves it there; false = it can't be moved. An app may keep it larger than asked (it has its own smallest size).
    pub fn place(&self, [x, y, w, h]: Frame) -> bool {
        if self.hidden() {
            running(self.pid).inspect(|app| _ = app.unhide());
            wait(Duration::from_secs(1), || !self.hidden());
        }
        if self.is("AXMinimized") {
            self.turn("AXMinimized", false);
            wait(Duration::from_secs(1), || !self.is("AXMinimized"));
        }
        if self.is("AXFullScreen") {
            self.turn("AXFullScreen", false);
            wait(Duration::from_secs(2), || !self.is("AXFullScreen"));
            sleep(Duration::from_millis(800)); // it says so before the animation ends, and until then it can't be moved
        }
        let resize = || self.set("AXSize", AXValueType::CGSize, [w, h]);
        resize(); // before too: macOS cuts a window that would end outside the screen
        let moved = self.set("AXPosition", AXValueType::CGPoint, [x, y]);
        resize();
        moved
    }

    pub fn put_back(&self, before: &Before) {
        self.place(before.frame);
        if before.full_screen {
            self.turn("AXFullScreen", true);
        }
        if before.minimized {
            self.turn("AXMinimized", true);
        }
        if before.hidden {
            running(self.pid).inspect(|app| _ = app.hide());
        }
    }

    /// The user is working in it.
    pub fn in_front(&self) -> bool {
        if self.pid == own_pid() {
            return foreground_window() == MAIN_WINDOW.load(Relaxed);
        }
        let app = front_app().filter(|_| FRONT_PID.load(Relaxed) == self.pid);
        app.and_then(|a| attribute_as::<AXUIElement>(&a, "AXFocusedWindow")).is_some_and(|w| w == self.element)
    }

    fn hidden(&self) -> bool {
        running(self.pid).is_some_and(|app| app.isHidden())
    }

    fn is(&self, name: &str) -> bool {
        on_its_thread(self.pid, || attribute_as::<CFBoolean>(&self.element, name).is_some_and(|b| b.as_bool()))
    }

    fn turn(&self, name: &str, on: bool) {
        on_its_thread(self.pid, || switch(&self.element, name, on));
    }

    fn set(&self, name: &str, kind: AXValueType, value: [i32; 2]) -> bool {
        on_its_thread(self.pid, || {
            let mut value = value.map(f64::from);
            // SAFETY: a CGPoint and a CGSize, the two kinds used, are both made of two f64.
            let value = unsafe { AXValue::new(kind, NonNull::from(&mut value).cast()) };
            value.is_some_and(|v| unsafe { self.element.set_attribute_value(&CFString::from_str(name), &v) } == AXError::Success)
        })
    }
}

fn switch(el: &AXUIElement, name: &str, on: bool) {
    if let Some(value) = unsafe { if on { kCFBooleanTrue } else { kCFBooleanFalse } } {
        unsafe { el.set_attribute_value(&CFString::from_str(name), value) };
    }
}

/// Puts the windows above all the others; the first one gets the keyboard.
pub fn bring_forward(windows: &[Window]) {
    let arrived = |w: &Window| {
        let start = Instant::now();
        while FRONT_PID.load(Relaxed) != w.pid && start.elapsed() < Duration::from_millis(400) {
            sleep(Duration::from_millis(10));
        }
        FRONT_PID.load(Relaxed) == w.pid
    };
    for w in windows.iter().rev() {
        w.turn("AXMain", true);
        raise(w);
        activate(w.pid); // only that window comes forward, not the others of its app, which could cover the one next to it
        if !arrived(w) && w.pid != own_pid() {
            let app = unsafe { AXUIElement::new_application(w.pid as _) };
            unsafe { app.set_messaging_timeout(0.5) };
            switch(&app, "AXFrontmost", true); // macOS can refuse the first way to an app that isn't the active one
            arrived(w);
        }
    }
    windows.iter().rev().for_each(raise); // that second way brings forward all the windows of the app: the picked ones above them again
}

fn raise(w: &Window) {
    on_its_thread(w.pid, || _ = unsafe { w.element.perform_action(&CFString::from_str("AXRaise")) });
}
