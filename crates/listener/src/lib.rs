//! Keyboard listener, text injector, clipboard and focus: one file per system, same functions.

#[cfg(windows)]
mod clipimg;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(windows)]
mod win;

#[cfg(target_os = "macos")]
pub use mac::*;
#[cfg(windows)]
pub use win::*;
