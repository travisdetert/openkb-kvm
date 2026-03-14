pub mod types;
pub mod capture;
pub mod compat;
pub mod inject;
pub mod keymap;

#[cfg(target_os = "macos")]
pub mod visual;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "windows")]
pub mod windows;
