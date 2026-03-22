use std::collections::HashMap;
use uuid::Uuid;

/// Manages group membership and state.
pub struct GroupManager {
    /// Groups this machine belongs to.
    groups: HashMap<Uuid, GroupState>,
}

#[derive(Debug, Clone)]
pub struct GroupState {
    pub id: Uuid,
    pub name: String,
    pub members: Vec<String>,
    pub lamport_clock: u64,
}

impl GroupManager {
    pub fn new() -> Self {
        Self {
            groups: HashMap::new(),
        }
    }

    pub fn create_group(&mut self, name: String) -> GroupState {
        let id = Uuid::new_v4();
        let state = GroupState {
            id,
            name,
            members: vec![],
            lamport_clock: 0,
        };
        self.groups.insert(id, state.clone());
        state
    }

    pub fn join_group(&mut self, id: Uuid, name: String) -> &GroupState {
        self.groups.entry(id).or_insert_with(|| GroupState {
            id,
            name,
            members: vec![],
            lamport_clock: 0,
        })
    }

    pub fn leave_group(&mut self, id: &Uuid) {
        self.groups.remove(id);
    }

    pub fn get_group(&self, id: &Uuid) -> Option<&GroupState> {
        self.groups.get(id)
    }

    pub fn all_groups(&self) -> Vec<&GroupState> {
        self.groups.values().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_group() {
        let mut mgr = GroupManager::new();
        let g = mgr.create_group("test".into());
        assert_eq!(g.name, "test");
        assert!(g.members.is_empty());
        assert!(mgr.get_group(&g.id).is_some());
    }

    #[test]
    fn join_group_creates_if_missing() {
        let mut mgr = GroupManager::new();
        let id = Uuid::new_v4();
        let g = mgr.join_group(id, "joined".into());
        assert_eq!(g.id, id);
        assert_eq!(g.name, "joined");
    }

    #[test]
    fn join_group_existing_returns_existing() {
        let mut mgr = GroupManager::new();
        let created = mgr.create_group("orig".into());
        let id = created.id;
        let g = mgr.join_group(id, "different_name".into());
        assert_eq!(g.name, "orig"); // original name preserved
    }

    #[test]
    fn leave_group_removes() {
        let mut mgr = GroupManager::new();
        let g = mgr.create_group("test".into());
        let id = g.id;
        mgr.leave_group(&id);
        assert!(mgr.get_group(&id).is_none());
    }

    #[test]
    fn all_groups_returns_all() {
        let mut mgr = GroupManager::new();
        mgr.create_group("a".into());
        mgr.create_group("b".into());
        assert_eq!(mgr.all_groups().len(), 2);
    }

    #[test]
    fn get_group_missing_returns_none() {
        let mgr = GroupManager::new();
        assert!(mgr.get_group(&Uuid::new_v4()).is_none());
    }

    #[test]
    fn create_group_initializes_lamport_clock_at_zero() {
        let mut mgr = GroupManager::new();
        let g = mgr.create_group("test".into());
        assert_eq!(g.lamport_clock, 0);
    }

    #[test]
    fn join_group_idempotent() {
        let mut mgr = GroupManager::new();
        let id = Uuid::new_v4();
        mgr.join_group(id, "first".into());
        mgr.join_group(id, "second".into());
        // Only one group exists, with the original name
        assert_eq!(mgr.all_groups().len(), 1);
        assert_eq!(mgr.get_group(&id).unwrap().name, "first");
    }

    #[test]
    fn leave_nonexistent_group_is_noop() {
        let mut mgr = GroupManager::new();
        mgr.leave_group(&Uuid::new_v4()); // should not panic
        assert_eq!(mgr.all_groups().len(), 0);
    }

    #[test]
    fn create_multiple_groups_unique_ids() {
        let mut mgr = GroupManager::new();
        let g1 = mgr.create_group("a".into());
        let g2 = mgr.create_group("b".into());
        assert_ne!(g1.id, g2.id);
    }
}
