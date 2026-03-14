use crate::key::Key;
use crate::modifier::Modifier;

/// A platform-agnostic shortcut: a key plus semantic modifiers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shortcut {
    pub key: Key,
    pub modifiers: Vec<Modifier>,
}

impl Shortcut {
    pub fn new(key: Key, modifiers: Vec<Modifier>) -> Self {
        Self { key, modifiers }
    }

    pub fn has_modifier(&self, m: Modifier) -> bool {
        self.modifiers.contains(&m)
    }
}
