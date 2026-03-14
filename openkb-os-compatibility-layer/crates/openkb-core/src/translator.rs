use crate::config::{Config, Platform, SourceModel};
use crate::mapping::MappingDatabase;
use crate::shortcut::Shortcut;

/// Result of translating a shortcut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslationResult {
    /// Same platform — no translation needed.
    Passthrough,
    /// Successfully translated to target platform conventions.
    Translated(Shortcut),
    /// Key not found in mapping database — pass through as-is.
    NotFound,
}

/// Translates shortcuts between platform conventions.
pub struct Translator {
    config: Config,
    db: MappingDatabase,
}

impl Translator {
    pub fn new(config: Config, db: MappingDatabase) -> Self {
        Self { config, db }
    }

    /// Create a translator for the current platform.
    pub fn for_current_platform(config: Config, db: MappingDatabase) -> Self {
        Self::new(config, db)
    }

    /// Returns true if source and target are the same platform family,
    /// meaning no modifier remapping is needed.
    fn is_same_platform(&self) -> bool {
        match (self.config.source_model, self.config.target_platform) {
            (SourceModel::MacOS, Platform::MacOS) => true,
            (SourceModel::Windows, Platform::Linux) => true,
            (SourceModel::Windows, Platform::Windows) => true,
            _ => false,
        }
    }

    /// Translate a shortcut from source platform conventions to target platform conventions.
    pub fn translate(&self, shortcut: &Shortcut) -> TranslationResult {
        // Same platform family — no translation needed
        if self.is_same_platform() {
            return TranslationResult::Passthrough;
        }

        // Check if any semantic modifier is present
        if shortcut.modifiers.is_empty() {
            return TranslationResult::NotFound;
        }

        // Look up the key in the mapping database to verify it's a known shortcut
        let _entry = match self.db.find_by_key(&shortcut.key) {
            Some(e) => e,
            None => return TranslationResult::NotFound,
        };

        // Remap the semantic modifiers to the target platform's physical modifiers.
        // The shortcut already uses semantic modifiers (Primary, Secondary, etc.),
        // so translation is just returning it — the compat layer handles
        // converting semantic → physical for each platform.
        TranslationResult::Translated(shortcut.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Key, Modifier};
    use crate::mapping::embedded_mappings;

    #[test]
    fn same_platform_passthrough() {
        let config = Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::MacOS,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let shortcut = Shortcut::new(Key::C, vec![Modifier::Primary]);
        assert_eq!(translator.translate(&shortcut), TranslationResult::Passthrough);
    }

    #[test]
    fn cross_platform_translates() {
        let config = Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::Linux,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let shortcut = Shortcut::new(Key::C, vec![Modifier::Primary]);
        match translator.translate(&shortcut) {
            TranslationResult::Translated(s) => {
                assert_eq!(s.key, Key::C);
                assert!(s.has_modifier(Modifier::Primary));
            }
            other => panic!("Expected Translated, got {:?}", other),
        }
    }

    #[test]
    fn unknown_key_not_found() {
        let config = Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::Linux,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let shortcut = Shortcut::new(Key::CapsLock, vec![Modifier::Primary]);
        assert_eq!(translator.translate(&shortcut), TranslationResult::NotFound);
    }

    #[test]
    fn no_modifiers_not_found() {
        let config = Config {
            source_model: SourceModel::MacOS,
            target_platform: Platform::Linux,
        };
        let db = embedded_mappings();
        let translator = Translator::for_current_platform(config, db);

        let shortcut = Shortcut::new(Key::C, vec![]);
        assert_eq!(translator.translate(&shortcut), TranslationResult::NotFound);
    }
}
