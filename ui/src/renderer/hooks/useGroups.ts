import { useCallback } from 'react';
import { useAppStore } from '../store';

export function useGroups() {
  const groups = useAppStore((s) => s.groups);

  const createGroup = useCallback(async (name: string) => {
    await window.daemon.sendRequest({ type: 'CreateGroup', payload: { name } });
  }, []);

  const joinGroup = useCallback(async (groupId: string) => {
    await window.daemon.sendRequest({ type: 'JoinGroup', payload: { group_id: groupId } });
  }, []);

  const leaveGroup = useCallback(async (groupId: string) => {
    await window.daemon.sendRequest({ type: 'LeaveGroup', payload: { group_id: groupId } });
  }, []);

  return { groups, createGroup, joinGroup, leaveGroup };
}
