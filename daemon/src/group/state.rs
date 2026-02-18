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
