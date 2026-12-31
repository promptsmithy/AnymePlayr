//! Platform-specific code. Keep it small and behind plain functions.

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(target_os = "ios")]
pub mod ios;

#[cfg(target_os = "ios")]
pub mod ios_downloads;

#[cfg(any(target_os = "macos", target_os = "ios"))]
pub mod webkit_rules;

#[cfg(windows)]
pub mod windows;
