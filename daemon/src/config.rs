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
    pub screen_width: u32,
    pub screen_height: u32,
    #[serde(default)]
    pub saved_screens: Vec<SavedScreen>,
    #[serde(default = "default_download_dir")]
    pub download_dir: String,
    #[serde(default = "default_source_model")]
    pub source_model: String,
    /// Scale motion to every peer by its density relative to ours (ADR 0023).
    /// On by default: normalizing the machines is the point (ADR 0044).
    #[serde(default = "on")]
    pub match_physical_size: bool,
    /// Ask peers we drive to show their cursor at our physical cursor size.
    /// On by default (ADR 0044).
    #[serde(default = "on")]
    pub match_cursor_size: bool,
    /// Pointer speed per peer machine id, 0.5–2.0; absent means 1.
    #[serde(default)]
    pub pointer_speed: std::collections::BTreeMap<String, f64>,
    /// The screen layout document (ADR 0028). Supersedes `saved_screens`,
    /// which is read once to migrate and no longer written.
    #[serde(default)]
    pub layout: Option<crate::screen::layout::Layout>,
}

fn on() -> bool {
    true
}

impl Default for Config {
    fn default() -> Self {
        Self {
            machine_id: Uuid::new_v4().to_string(),
            listen_port: 29800,
            ipc_socket_path: default_socket_path(),
            screen_width: 1920,
            screen_height: 1080,
            saved_screens: Vec::new(),
            download_dir: default_download_dir(),
            source_model: default_source_model(),
            match_physical_size: true,
            match_cursor_size: true,
            pointer_speed: Default::default(),
            layout: None,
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
        let content = toml::to_string_pretty(self)?;
        write_private(&path, content.as_bytes())?;
        Ok(())
    }
}

/// The one directory holding this daemon's identity: config, TLS cert/key,
/// the TOFU trust store, the PID file and onboarding log.
///
/// Overridable so several daemons can run on one machine, each with a separate
/// identity, which is what makes the loopback test harness possible — without
/// it two instances share a certificate and fight over one PID file. Resolution
/// order: `set_config_dir()` (the `--config-dir` flag) → `OPENKB_CONFIG_DIR` →
/// the platform default.
///
/// Note the platform default is **not** `~/.config` everywhere: on macOS
/// `dirs::config_dir()` is `~/Library/Application Support`.
/// Write a file private to this user: created 0600 beside its destination,
/// then renamed over it, so the content is never readable by others, not even
/// briefly. The config directory holds the TLS private key — this machine's
/// identity to its peers — so nothing in it may be world-readable
/// (docs/security/pre-production-plan.md, M1).
pub fn write_private(path: &std::path::Path, contents: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        create_private_dir(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let _ = std::fs::remove_file(&tmp);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&tmp)?;
    file.write_all(contents)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)
}

/// Create `dir` (and parents) if needed; the leaf is made 0700.
pub fn create_private_dir(dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Make `dir` 0700 and every file in it 0600 — repairs installs from before
/// 2026-10-03, whose key.pem was written world-readable. Returns how many
/// files were tightened.
pub fn secure_dir(dir: &std::path::Path) -> std::io::Result<usize> {
    create_private_dir(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut tightened = 0;
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_file() && meta.permissions().mode() & 0o077 != 0 {
                std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o600))?;
                tightened += 1;
            }
        }
        Ok(tightened)
    }
    // Windows: the profile directory's ACL already limits it to the user.
    #[cfg(not(unix))]
    Ok(0)
}

pub fn config_dir() -> PathBuf {
    CONFIG_DIR
        .get_or_init(|| {
            std::env::var_os("OPENKB_CONFIG_DIR")
                .map(PathBuf::from)
                .unwrap_or_else(default_config_dir)
        })
        .clone()
}

/// Pin the config directory for this process. Takes effect only if nothing has
/// read `config_dir()` yet, so it must be called before anything else starts.
pub fn set_config_dir(dir: PathBuf) -> Result<()> {
    CONFIG_DIR
        .set(dir)
        .map_err(|_| anyhow::anyhow!("config directory was already resolved"))
}

fn default_config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("~/.config"))
        .join("openkb-kvm")
}

static CONFIG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

fn default_download_dir() -> String {
    dirs::download_dir()
        .unwrap_or_else(|| PathBuf::from("~/Downloads"))
        .to_string_lossy()
        .to_string()
}

fn default_source_model() -> String {
    "macos".to_string()
}

#[cfg(windows)]
fn default_socket_path() -> String {
    // Named pipe endpoint; the UI connects to the same path.
    r"\\.\pipe\openkb-kvm".to_string()
}

#[cfg(not(windows))]
fn default_socket_path() -> String {
    let runtime_dir = dirs::runtime_dir()
        .or_else(|| std::env::var("TMPDIR").ok().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    runtime_dir
        .join("openkb-kvm.sock")
        .to_string_lossy()
        .to_string()
}

#[cfg(test)]
mod tests {

    /// ADR 0044: normalization is on unless the user turned it off.
    #[test]
    fn normalization_is_on_by_default_and_respects_an_explicit_off() {
        let fresh = Config::default();
        assert!(fresh.match_cursor_size && fresh.match_physical_size);
        // A saved config from before the keys existed: the same file without them.
        let saved = toml::to_string_pretty(&fresh).unwrap();
        let without: String = saved.lines().filter(|l| !l.starts_with("match_")).map(|l| format!("{l}\n")).collect();
        let unset: Config = toml::from_str(&without).unwrap();
        assert!(unset.match_cursor_size && unset.match_physical_size, "absent keys mean on");
        let off: Config = toml::from_str(&format!("match_cursor_size = false\n{without}")).unwrap();
        assert!(!off.match_cursor_size, "an explicit off stays off");
    }


    #[cfg(unix)]
    fn mode(path: &std::path::Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    /// M1: the TLS key and its neighbours are created private to the user.
    #[cfg(unix)]
    #[test]
    fn write_private_creates_owner_only_files_and_dirs() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("openkb-kvm");
        let key = dir.join("key.pem");
        write_private(&key, b"secret").unwrap();
        assert_eq!(std::fs::read(&key).unwrap(), b"secret");
        assert_eq!(mode(&key), 0o600);
        assert_eq!(mode(&dir), 0o700);
        // Overwriting keeps it private and leaves no temp file behind.
        write_private(&key, b"rotated").unwrap();
        assert_eq!(mode(&key), 0o600);
        assert!(!dir.join("key.pem.tmp").exists());
    }

    /// M1: installs from before the fix had key.pem 0644 in a 0755 directory.
    #[cfg(unix)]
    #[test]
    fn secure_dir_repairs_world_readable_files() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("openkb-kvm");
        std::fs::create_dir(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        for name in ["key.pem", "known_peers.toml"] {
            std::fs::write(dir.join(name), b"x").unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(secure_dir(&dir).unwrap(), 2);
        assert_eq!(mode(&dir), 0o700);
        assert_eq!(mode(&dir.join("key.pem")), 0o600);
        assert_eq!(mode(&dir.join("known_peers.toml")), 0o600);
        assert_eq!(secure_dir(&dir).unwrap(), 0, "already private");
    }

    use super::*;
    use crate::screen::arrangement::{ScreenArrangement, ScreenPosition};
    use std::collections::HashMap;

    fn make_config(machine_id: &str) -> Config {
        Config {
            machine_id: machine_id.to_string(),
            listen_port: 29800,
            ipc_socket_path: "/tmp/test.sock".to_string(),
            screen_width: 1920,
            screen_height: 1080,
            saved_screens: Vec::new(),
            download_dir: "/tmp/downloads".to_string(),
            source_model: "macos".to_string(),
            ..Config::default()
        }
    }

    #[test]
    fn normalization_settings_round_trip_through_toml() {
        let mut config = make_config("local");
        // Different values, set explicitly: each must survive on its own.
        config.match_physical_size = true;
        config.match_cursor_size = false;
        config.pointer_speed.insert("peer-a".into(), 1.5);
        let text = toml::to_string(&config).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert!(back.match_physical_size && !back.match_cursor_size);
        assert_eq!(back.pointer_speed.get("peer-a"), Some(&1.5));
    }

    fn make_screen(id: &str, x: i32, y: i32) -> ScreenPosition {
        ScreenPosition {
            machine_id: id.to_string(),
            x,
            y,
            width: 1920,
            height: 1080,
            edit_epoch: 0,
            writer_id: String::new(),
            timestamp: 0,
        }
    }

    fn make_arrangement(screens: Vec<ScreenPosition>) -> ScreenArrangement {
        let mut map = HashMap::new();
        for s in screens {
            map.insert(s.machine_id.clone(), s);
        }
        ScreenArrangement {
            screens: map,
            edit_epoch_counter: 0,
        }
    }

    // -- update_saved_screens tests --

    #[test]
    fn update_saved_screens_adds_new_entries() {
        let mut cfg = make_config("local");
        let arr = make_arrangement(vec![make_screen("peer-a", 1920, 0)]);
        cfg.update_saved_screens(&arr);
        assert_eq!(cfg.saved_screens.len(), 1);
        assert_eq!(cfg.saved_screens[0].machine_id, "peer-a");
        assert_eq!(cfg.saved_screens[0].x, 1920);
    }

    #[test]
    fn update_saved_screens_overwrites_existing() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "peer-a".to_string(),
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 0,
            writer_id: String::new(),
            timestamp: 0,
        });
        let arr = make_arrangement(vec![make_screen("peer-a", 3840, 0)]);
        cfg.update_saved_screens(&arr);
        assert_eq!(cfg.saved_screens.len(), 1);
        assert_eq!(cfg.saved_screens[0].x, 3840);
    }

    #[test]
    fn update_saved_screens_preserves_absent_peers() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "offline-peer".to_string(),
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
            edit_epoch: 1,
            writer_id: "someone".to_string(),
            timestamp: 100,
        });
        let arr = make_arrangement(vec![make_screen("peer-a", 1920, 0)]);
        cfg.update_saved_screens(&arr);
        assert_eq!(cfg.saved_screens.len(), 2);
        let offline = cfg.saved_screens.iter().find(|s| s.machine_id == "offline-peer").unwrap();
        assert_eq!(offline.x, -1920);
    }

    #[test]
    fn update_saved_screens_preserves_crdt_metadata() {
        let mut cfg = make_config("local");
        let mut screen = make_screen("peer-a", 1920, 0);
        screen.edit_epoch = 5;
        screen.writer_id = "editor".to_string();
        screen.timestamp = 12345;
        let arr = make_arrangement(vec![screen]);
        cfg.update_saved_screens(&arr);
        let saved = &cfg.saved_screens[0];
        assert_eq!(saved.edit_epoch, 5);
        assert_eq!(saved.writer_id, "editor");
        assert_eq!(saved.timestamp, 12345);
    }

    #[test]
    fn update_saved_screens_handles_empty_arrangement() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "old".to_string(),
            x: 0, y: 0, width: 1920, height: 1080,
            edit_epoch: 0, writer_id: String::new(), timestamp: 0,
        });
        let arr = make_arrangement(vec![]);
        cfg.update_saved_screens(&arr);
        // Absent peers are preserved even with empty arrangement
        assert_eq!(cfg.saved_screens.len(), 1);
        assert_eq!(cfg.saved_screens[0].machine_id, "old");
    }

    // -- apply_saved_screens tests --

    #[test]
    fn apply_saved_screens_restores_peer_position() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "peer-a".to_string(),
            x: 1920, y: 0, width: 1920, height: 1080,
            edit_epoch: 3, writer_id: "user".to_string(), timestamp: 500,
        });
        let mut arr = make_arrangement(vec![make_screen("peer-a", 0, 0)]);
        cfg.apply_saved_screens(&mut arr);
        let restored = arr.screens.get("peer-a").unwrap();
        assert_eq!(restored.x, 1920);
        assert_eq!(restored.edit_epoch, 3);
        assert_eq!(restored.writer_id, "user");
    }

    #[test]
    fn apply_saved_screens_skips_local_machine() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "local".to_string(),
            x: 999, y: 999, width: 1920, height: 1080,
            edit_epoch: 0, writer_id: String::new(), timestamp: 0,
        });
        let mut arr = make_arrangement(vec![make_screen("local", 0, 0)]);
        cfg.apply_saved_screens(&mut arr);
        let local = arr.screens.get("local").unwrap();
        assert_eq!(local.x, 0);
        assert_eq!(local.y, 0);
    }

    #[test]
    fn apply_saved_screens_ignores_absent_peers() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "ghost".to_string(),
            x: 1920, y: 0, width: 1920, height: 1080,
            edit_epoch: 0, writer_id: String::new(), timestamp: 0,
        });
        let mut arr = make_arrangement(vec![make_screen("local", 0, 0)]);
        cfg.apply_saved_screens(&mut arr);
        assert!(!arr.screens.contains_key("ghost"));
    }

    #[test]
    fn apply_saved_screens_advances_epoch_counter() {
        let mut cfg = make_config("local");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "peer-a".to_string(),
            x: 1920, y: 0, width: 1920, height: 1080,
            edit_epoch: 10, writer_id: "user".to_string(), timestamp: 0,
        });
        let mut arr = make_arrangement(vec![make_screen("peer-a", 0, 0)]);
        assert_eq!(arr.edit_epoch_counter, 0);
        cfg.apply_saved_screens(&mut arr);
        assert_eq!(arr.edit_epoch_counter, 10);
    }

    // --- Config serde & defaults ---

    #[test]
    fn a_config_from_before_groups_were_removed_still_loads() {
        // Groups were removed (ADR 0021); a config written earlier may still
        // carry `group_id`. Unknown keys must be ignored, not fail the load.
        let saved = Config::default();
        let old = format!(
            "group_id = \"550e8400-e29b-41d4-a716-446655440000\"\n{}",
            toml::to_string(&saved).unwrap()
        );
        let cfg: Config = toml::from_str(&old).unwrap();
        assert_eq!(cfg.machine_id, saved.machine_id);
    }

    #[test]
    fn config_default_values() {
        let cfg = Config::default();
        assert_eq!(cfg.listen_port, 29800);
        assert_eq!(cfg.screen_width, 1920);
        assert_eq!(cfg.screen_height, 1080);
        assert!(cfg.saved_screens.is_empty());
        assert!(!cfg.machine_id.is_empty());
    }

    #[test]
    fn config_serde_roundtrip() {
        let mut cfg = make_config("test-machine");
        cfg.saved_screens.push(SavedScreen {
            machine_id: "peer".to_string(),
            x: 1920, y: 0, width: 2560, height: 1440,
            edit_epoch: 5, writer_id: "editor".to_string(), timestamp: 12345,
        });
        let toml_str = toml::to_string_pretty(&cfg).unwrap();
        let deserialized: Config = toml::from_str(&toml_str).unwrap();

        assert_eq!(deserialized.machine_id, "test-machine");
        assert_eq!(deserialized.listen_port, 29800);
        assert_eq!(deserialized.saved_screens.len(), 1);
        assert_eq!(deserialized.saved_screens[0].edit_epoch, 5);
        assert_eq!(deserialized.saved_screens[0].writer_id, "editor");
    }

    #[test]
    fn config_serde_missing_optional_fields() {
        // Minimal TOML without saved_screens or CRDT fields
        let toml_str = r#"
machine_id = "test"
listen_port = 29800
ipc_socket_path = "/tmp/test.sock"
screen_width = 1920
screen_height = 1080

[[saved_screens]]
machine_id = "peer"
x = 100
y = 200
width = 1920
height = 1080
"#;
        let cfg: Config = toml::from_str(toml_str).unwrap();
        assert_eq!(cfg.saved_screens.len(), 1);
        // CRDT fields default to 0/empty when missing
        assert_eq!(cfg.saved_screens[0].edit_epoch, 0);
        assert_eq!(cfg.saved_screens[0].writer_id, "");
        assert_eq!(cfg.saved_screens[0].timestamp, 0);
    }

    #[test]
    fn update_then_apply_roundtrip() {
        let mut cfg = make_config("local");
        let arr = make_arrangement(vec![
            make_screen("local", 0, 0),
            {
                let mut s = make_screen("peer", 1920, 0);
                s.edit_epoch = 3;
                s.writer_id = "user".to_string();
                s.timestamp = 500;
                s
            },
        ]);

        cfg.update_saved_screens(&arr);

        // Now create a fresh arrangement with just the peer at a different position
        let mut new_arr = make_arrangement(vec![
            make_screen("local", 0, 0),
            make_screen("peer", 0, 0), // wrong position, will be overwritten
        ]);
        cfg.apply_saved_screens(&mut new_arr);

        let restored = new_arr.screens.get("peer").unwrap();
        assert_eq!(restored.x, 1920);
        assert_eq!(restored.edit_epoch, 3);
    }
}
