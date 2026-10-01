pub mod types;
pub mod capture;
pub mod compat;
pub mod inject;
pub mod keymap;
pub mod media;
pub mod scroll;
pub mod shake;
pub mod translate;

#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "linux")]
pub mod wayland;
#[cfg(target_os = "windows")]
pub mod windows;
