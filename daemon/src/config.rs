use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use uuid::Uuid;

use crate::screen::arrangement::{ScreenArrangement, ScreenPosition};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedScreen {
    pub machine_id: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub edit_epoch: u64,
    #[serde(default)]
    pub writer_id: String,
    #[serde(default)]
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub machine_id: String,
    pub listen_port: u16,
    pub ipc_socket_path: String,
    pub group_id: Option<Uuid>,
    pub screen_width: u32,
    pub screen_height: u32,
    #[serde(default)]
    pub saved_screens: Vec<SavedScreen>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            machine_id: Uuid::new_v4().to_string(),
            listen_port: 29800,
            ipc_socket_path: default_socket_path(),
            group_id: None,
            screen_width: 1920,
            screen_height: 1080,
            saved_screens: Vec::new(),
        }
    }
}

impl Config {
    /// Load config from the standard path, or create a default one.
    pub fn load() -> Result<Self> {
        let path = config_path();
        if path.exists() {
            let content = std::fs::read_to_string(&path)?;
            let config: Config = toml::from_str(&content)?;
            Ok(config)
        } else {
            let config = Config::default();
            config.save()?;
            Ok(config)
        }
    }

    /// Update saved_screens from the current arrangement.
    /// Screens in the arrangement overwrite their saved entry. Saved entries
    /// for peers NOT in the arrangement are preserved so that layouts survive
    /// daemon restarts and temporary disconnects.
    pub fn update_saved_screens(&mut self, arrangement: &ScreenArrangement) {
        use std::collections::HashMap;
        let mut by_id: HashMap<String, SavedScreen> = self
            .saved_screens
            .drain(..)
            .map(|s| (s.machine_id.clone(), s))
            .collect();

        for s in arrangement.screens.values() {
            by_id.insert(
                s.machine_id.clone(),
                SavedScreen {
                    machine_id: s.machine_id.clone(),
                    x: s.x,
                    y: s.y,
                    width: s.width,
                    height: s.height,
                    edit_epoch: s.edit_epoch,
                    writer_id: s.writer_id.clone(),
                    timestamp: s.timestamp,
                },
            );
        }

        self.saved_screens = by_id.into_values().collect();
    }

    /// Apply saved screen positions to an arrangement (for screens that exist in it).
    pub fn apply_saved_screens(&self, arrangement: &mut ScreenArrangement) {
        for saved in &self.saved_screens {
            // Never move the local screen — its position must match X11 coordinates (0,0).
            if saved.machine_id == self.machine_id {
                continue;
            }
            if arrangement.screens.contains_key(&saved.machine_id) {
                arrangement.set_screen_from_saved(ScreenPosition {
                    machine_id: saved.machine_id.clone(),
                    x: saved.x,
                    y: saved.y,
                    width: saved.width,
                    height: saved.height,
                    edit_epoch: saved.edit_epoch,
                    writer_id: saved.writer_id.clone(),
                    timestamp: saved.timestamp,
                });
            }
        }
    }

    /// Save config to the standard path.
    pub fn save(&self) -> Result<()> {
        let path = config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = toml::to_string_pretty(self)?;
        std::fs::write(&path, content)?;
        Ok(())
    }
}

fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("openkb-kvm")
}

fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

fn default_socket_path() -> String {
    let runtime_dir = dirs::runtime_dir()
        .or_else(|| std::env::var("TMPDIR").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime_dir
        .join("openkb-kvm.sock")
        .to_string_lossy()
        .to_string()
}
