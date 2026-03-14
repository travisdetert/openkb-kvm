/// The platform model that the source machine uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceModel {
    MacOS,
    Windows,
}

/// Target platform for translation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    MacOS,
    Linux,
    Windows,
}

impl Platform {
    /// Detect the current platform at compile time.
    pub fn current() -> Self {
        #[cfg(target_os = "macos")]
        { Platform::MacOS }
        #[cfg(target_os = "linux")]
        { Platform::Linux }
        #[cfg(target_os = "windows")]
        { Platform::Windows }
    }
}

/// Configuration for the translator.
#[derive(Debug, Clone)]
pub struct Config {
    pub source_model: SourceModel,
    pub target_platform: Platform,
}

impl Config {
    pub fn default_for_model(source_model: SourceModel) -> Self {
        Self {
            source_model,
            target_platform: Platform::current(),
        }
    }
}
