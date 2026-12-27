//! The windows of the other apps, to put them side by side: which are open, where they are, moving them.
//! Everything goes through accessibility, so the permission Phrase X already has is enough (pictures of the windows
//! would need the one to record the screen). Windows in full screen or on another desktop are left out.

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

/// Where a window was, to put it back.
#[derive(Clone)]
pub struct Before {
    frame: Frame,
    minimized: bool,
}

struct Found {
    window: Window,
    title: String,
    before: Before,
}

/// The open windows, the last used first, then the minimized ones.
pub fn open_windows() -> Vec<OpenWindow> {
    autoreleasepool(|_| {
        let running = NSWorkspace::sharedWorkspace().runningApplications();
        let apps: Vec<_> = running
            .iter()
            .filter(|a| a.activationPolicy() == NSApplicationActivationPolicy::Regular && a.processIdentifier() as isize != own_pid())
            .collect();
        // all the apps at once: a slow one doesn't keep the others waiting
        let mut found: Vec<Found> = std::thread::scope(|s| {
            let asked: Vec<_> = apps.iter().map(|a| a.processIdentifier() as isize).map(|pid| s.spawn(move || windows_of(pid))).collect();
            asked.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
        });
        let mut sorted = Vec::new();
        for (pid, frame) in on_screen() {
            if let Some(i) = found.iter().position(|f| f.window.pid == pid && !f.before.minimized && near(f.before.frame, frame)) {
                sorted.push(found.remove(i));
            }
        }
        sorted.extend(found.into_iter().filter(|f| f.before.minimized)); // the rest is on another desktop, or hidden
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

fn windows_of(pid: isize) -> Vec<Found> {
    let app = unsafe { AXUIElement::new_application(pid as _) };
    unsafe { app.set_messaging_timeout(0.3) };
    let Some(list) = attribute_as::<CFArray>(&app, "AXWindows") else { return Vec::new() };
    // SAFETY: AXWindows is a list of elements.
    let list: CFRetained<CFArray<AXUIElement>> = unsafe { CFRetained::cast_unchecked(list) };
    list.iter()
        .filter_map(|element| {
            unsafe { element.set_messaging_timeout(0.5) };
            let text = |name| attribute_as::<CFString>(&element, name).map(|t| t.to_string()).unwrap_or_default();
            if text("AXSubrole") != "AXStandardWindow" || is(&element, "AXFullScreen") {
                return None; // panels, dialogs
            }
            let title = text("AXTitle");
            let window = Window { element, pid };
            Some(Found { title, before: window.now()?, window })
        })
        .collect()
}

fn is(el: &AXUIElement, name: &str) -> bool {
    attribute_as::<CFBoolean>(el, name).is_some_and(|b| b.as_bool())
}

/// The windows on the screen, front to back. Who they belong to and where they are need no permission.
fn on_screen() -> Vec<(isize, Frame)> {
    let options = CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements;
    let Some(list) = CGWindowListCopyWindowInfo(options, 0) else { return Vec::new() };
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
        let (mut at, mut size) = (CGPoint::default(), CGSize::default());
        let read = |name, kind, to: NonNull<c_void>| attribute_as::<AXValue>(&self.element, name).is_some_and(|v| unsafe { v.value(kind, to) });
        let ok = read("AXPosition", AXValueType::CGPoint, NonNull::from(&mut at).cast()) && read("AXSize", AXValueType::CGSize, NonNull::from(&mut size).cast());
        ok.then(|| frame_of(CGRect::new(at, size)))
    }

    pub fn now(&self) -> Option<Before> {
        Some(Before { frame: self.frame()?, minimized: is(&self.element, "AXMinimized") })
    }

    /// Moves it there; false = it can't be moved. An app may keep it larger than asked (it has its own smallest size).
    pub fn place(&self, [x, y, w, h]: Frame) -> bool {
        if is(&self.element, "AXMinimized") {
            self.minimize(false);
            let start = Instant::now();
            while is(&self.element, "AXMinimized") && start.elapsed() < Duration::from_secs(1) {
                sleep(Duration::from_millis(20));
            }
        }
        let mut at = CGPoint::new(x as f64, y as f64);
        let mut size = CGSize::new(w as f64, h as f64);
        let mut resize = || self.set("AXSize", AXValueType::CGSize, NonNull::from(&mut size).cast());
        resize(); // before too: macOS cuts a window that would end outside the screen
        let moved = self.set("AXPosition", AXValueType::CGPoint, NonNull::from(&mut at).cast());
        resize();
        moved
    }

    pub fn put_back(&self, before: &Before) {
        self.place(before.frame);
        if before.minimized {
            self.minimize(true);
        }
    }

    /// The user is working in it.
    pub fn in_front(&self) -> bool {
        let app = front_app().filter(|_| FRONT_PID.load(Relaxed) == self.pid);
        app.and_then(|a| attribute_as::<AXUIElement>(&a, "AXFocusedWindow")).is_some_and(|w| w == self.element)
    }

    fn minimize(&self, on: bool) {
        self.turn(&self.element, "AXMinimized", on);
    }

    fn turn(&self, el: &AXUIElement, name: &str, on: bool) {
        if let Some(value) = unsafe { if on { kCFBooleanTrue } else { kCFBooleanFalse } } {
            unsafe { el.set_attribute_value(&CFString::from_str(name), value) };
        }
    }

    fn set(&self, name: &str, kind: AXValueType, value: NonNull<c_void>) -> bool {
        // SAFETY: the callers pass the structure that goes with `kind`.
        let value = unsafe { AXValue::new(kind, value) };
        value.is_some_and(|v| unsafe { self.element.set_attribute_value(&CFString::from_str(name), &v) } == AXError::Success)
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
        w.turn(&w.element, "AXMain", true);
        unsafe { w.element.perform_action(&CFString::from_str("AXRaise")) };
        activate(w.pid); // only that window comes forward, not the others of its app, which could cover the one next to it
        if !arrived(w) {
            let app = unsafe { AXUIElement::new_application(w.pid as _) };
            unsafe { app.set_messaging_timeout(0.5) };
            w.turn(&app, "AXFrontmost", true); // macOS can refuse the first way to an app that isn't the active one
            arrived(w);
        }
    }
}
