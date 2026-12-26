//! Shared crate-private raw FFI bindings for macOS Objective-C and Windows GDI32/User32.

#[cfg(target_os = "macos")]
pub(crate) mod macos;

#[cfg(target_os = "windows")]
pub(crate) mod windows;
