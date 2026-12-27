//! Keyboard listener, text injector, clipboard and focus: one file per system, same functions.

#[cfg(windows)]
mod clipimg;
mod combo;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;

pub use combo::{forget_combos, on_combo, record_combos, take_combo};
#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
pub use win::*;

/// Left, top, width and height of a window: points on a Mac, pixels on Windows.
pub type Frame = [i32; 4];

/// A window of another app, as the user knows it.
pub struct OpenWindow {
    pub window: Window,
    /// "" on Windows, where the title already says it.
    pub app: String,
    pub title: String,
    /// PNG
    pub icon: Option<Vec<u8>>,
}
