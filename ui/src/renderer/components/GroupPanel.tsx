import React, { useState } from 'react';
import { useGroups } from '../hooks/useGroups';

export function GroupPanel() {
  const { groups, createGroup, leaveGroup } = useGroups();
  const [newGroupName, setNewGroupName] = useState('');

  const handleCreate = () => {
    if (newGroupName.trim()) {
      createGroup(newGroupName.trim());
      setNewGroupName('');
    }
  };

  return (
    <div className="sidebar-section">
      <h2>Groups</h2>
      {groups.map((group) => (
        <div key={group.id} className="group-item">
          <div className="group-name">{group.name}</div>
          <div className="group-members">{group.members.length} member(s)</div>
          <button className="btn btn-danger btn-sm" onClick={() => leaveGroup(group.id)}>
            Leave
          </button>
        </div>
      ))}
      <div style={{ display: 'flex', gap: 8, marginTop: 8 }}>
        <input
          type="text"
          placeholder="Group name"
          value={newGroupName}
          onChange={(e) => setNewGroupName(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && handleCreate()}
        />
        <button className="btn btn-primary btn-sm" onClick={handleCreate}>
          Create
        </button>
      </div>
    </div>
  );
}
