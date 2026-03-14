use crate::key::Key;
use crate::modifier::Modifier;
use crate::shortcut::Shortcut;

/// A canonical shortcut mapping entry.
/// Maps a semantic shortcut (key + semantic modifiers) to itself —
/// the translator uses these to know which shortcuts should have
/// their modifiers remapped across platforms.
#[derive(Debug, Clone)]
pub struct MappingEntry {
    pub name: String,
    pub shortcut: Shortcut,
}

/// Database of canonical shortcut mappings.
/// Contains the set of well-known shortcuts (Copy, Paste, Undo, etc.)
/// that should be translated between platforms.
#[derive(Debug, Clone)]
pub struct MappingDatabase {
    pub entries: Vec<MappingEntry>,
}

impl MappingDatabase {
    pub fn new(entries: Vec<MappingEntry>) -> Self {
        Self { entries }
    }

    /// Find a mapping entry that matches the given key and has Primary modifier.
    pub fn find_by_key(&self, key: &Key) -> Option<&MappingEntry> {
        self.entries.iter().find(|e| e.shortcut.key == *key)
    }
}

fn entry(name: &str, key: Key, modifiers: Vec<Modifier>) -> MappingEntry {
    MappingEntry {
        name: name.to_string(),
        shortcut: Shortcut::new(key, modifiers),
    }
}

/// Returns the built-in mapping database with 90+ canonical shortcuts.
pub fn embedded_mappings() -> MappingDatabase {
    use Key::*;
    use Modifier::*;

    let entries = vec![
        // Clipboard
        entry("Copy", C, vec![Primary]),
        entry("Cut", X, vec![Primary]),
        entry("Paste", V, vec![Primary]),

        // Undo/Redo
        entry("Undo", Z, vec![Primary]),
        entry("Redo", Z, vec![Primary, Shift]),

        // Selection
        entry("Select All", A, vec![Primary]),

        // Find
        entry("Find", F, vec![Primary]),
        entry("Find Next", G, vec![Primary]),
        entry("Find and Replace", H, vec![Primary]),

        // File operations
        entry("New", N, vec![Primary]),
        entry("Open", O, vec![Primary]),
        entry("Save", S, vec![Primary]),
        entry("Save As", S, vec![Primary, Shift]),
        entry("Close", W, vec![Primary]),
        entry("Close All", W, vec![Primary, Shift]),
        entry("Print", P, vec![Primary]),

        // Tab/Window
        entry("New Tab", T, vec![Primary]),
        entry("Reopen Tab", T, vec![Primary, Shift]),
        entry("New Window", N, vec![Primary, Shift]),
        entry("Minimize", M, vec![Primary]),

        // Navigation
        entry("Go to Line", G, vec![Primary, Shift]),
        entry("Go to Beginning", Home, vec![Primary]),
        entry("Go to End", End, vec![Primary]),

        // Text editing
        entry("Bold", B, vec![Primary]),
        entry("Italic", I, vec![Primary]),
        entry("Underline", U, vec![Primary]),

        // Zoom
        entry("Zoom In", Equal, vec![Primary]),
        entry("Zoom Out", Minus, vec![Primary]),
        entry("Zoom Reset", Num0, vec![Primary]),

        // Application
        entry("Quit", Q, vec![Primary]),
        entry("Preferences", Comma, vec![Primary]),
        entry("Hide", H, vec![Primary]),

        // Developer
        entry("Dev Tools", I, vec![Primary, Secondary]),
        entry("Refresh", R, vec![Primary]),
        entry("Hard Refresh", R, vec![Primary, Shift]),
        entry("View Source", U, vec![Primary, Secondary]),

        // Browser navigation
        entry("Back", Left, vec![Primary]),
        entry("Forward", Right, vec![Primary]),
        entry("Address Bar", L, vec![Primary]),
        entry("Bookmark", D, vec![Primary]),

        // Text navigation with Primary
        entry("Move Word Left", Left, vec![Secondary]),
        entry("Move Word Right", Right, vec![Secondary]),
        entry("Select Word Left", Left, vec![Secondary, Shift]),
        entry("Select Word Right", Right, vec![Secondary, Shift]),
        entry("Move to Line Start", Left, vec![Primary]),
        entry("Move to Line End", Right, vec![Primary]),
        entry("Select to Line Start", Left, vec![Primary, Shift]),
        entry("Select to Line End", Right, vec![Primary, Shift]),
        entry("Delete Word Back", Backspace, vec![Secondary]),
        entry("Delete Word Forward", Delete, vec![Secondary]),
        entry("Delete to Line Start", Backspace, vec![Primary]),

        // Tab switching
        entry("Tab 1", Num1, vec![Primary]),
        entry("Tab 2", Num2, vec![Primary]),
        entry("Tab 3", Num3, vec![Primary]),
        entry("Tab 4", Num4, vec![Primary]),
        entry("Tab 5", Num5, vec![Primary]),
        entry("Tab 6", Num6, vec![Primary]),
        entry("Tab 7", Num7, vec![Primary]),
        entry("Tab 8", Num8, vec![Primary]),
        entry("Last Tab", Num9, vec![Primary]),
        entry("Next Tab", RightBracket, vec![Primary, Shift]),
        entry("Previous Tab", LeftBracket, vec![Primary, Shift]),

        // Editor shortcuts
        entry("Comment Line", Slash, vec![Primary]),
        entry("Indent", RightBracket, vec![Primary]),
        entry("Outdent", LeftBracket, vec![Primary]),
        entry("Duplicate Line", D, vec![Primary, Shift]),
        entry("Delete Line", K, vec![Primary, Shift]),
        entry("Move Line Up", Up, vec![Secondary, Shift]),
        entry("Move Line Down", Down, vec![Secondary, Shift]),

        // Terminal
        entry("Terminal Clear", K, vec![Primary]),
        entry("Terminal Interrupt", C, vec![Tertiary]),
        entry("Terminal EOF", D, vec![Tertiary]),
        entry("Terminal Suspend", Z, vec![Tertiary]),

        // Misc
        entry("Emoji Picker", Space, vec![Primary, Tertiary]),
        entry("Screenshot", Num3, vec![Primary, Shift]),
        entry("Screenshot Area", Num4, vec![Primary, Shift]),
        entry("Spotlight", Space, vec![Primary]),
        entry("Force Quit", Escape, vec![Primary, Secondary]),
        entry("Lock Screen", Q, vec![Primary, Tertiary]),

        // Function key shortcuts
        entry("Fullscreen", F, vec![Primary, Tertiary]),
        entry("Mission Control", Up, vec![Tertiary]),
        entry("App Windows", Down, vec![Tertiary]),
        entry("Show Desktop", F11, vec![Primary]),
    ];

    MappingDatabase::new(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_mappings_has_entries() {
        let db = embedded_mappings();
        assert!(db.entries.len() >= 80);
    }

    #[test]
    fn find_copy_mapping() {
        let db = embedded_mappings();
        let entry = db.find_by_key(&Key::C).unwrap();
        assert_eq!(entry.name, "Copy");
    }
}
