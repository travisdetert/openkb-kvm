import { describe, it, expect, beforeEach } from 'vitest';
import { useAppStore } from './index';

const reset = () =>
  useAppStore.setState({ eventLog: [], authRequests: [], peers: new Map() });

describe('app store', () => {
  beforeEach(reset);

  it('caps the event log at 200 entries', () => {
    const { addLog } = useAppStore.getState();
    for (let i = 0; i < 250; i++) addLog('info', `msg ${i}`);
    const log = useAppStore.getState().eventLog;
    expect(log.length).toBe(200);
    // Oldest entries are dropped; the most recent is kept.
    expect(log[log.length - 1].message).toBe('msg 249');
    expect(log[0].message).toBe('msg 50');
  });

  it('dedupes auth requests by machine_id', () => {
    const { addAuthRequest } = useAppStore.getState();
    addAuthRequest({ machine_id: 'm1', hostname: 'a', fingerprint: 'FP1' });
    addAuthRequest({ machine_id: 'm1', hostname: 'a', fingerprint: 'FP2' });
    const reqs = useAppStore.getState().authRequests;
    expect(reqs.length).toBe(1);
    // The latest fingerprint wins.
    expect(reqs[0].fingerprint).toBe('FP2');
  });

  it('removes an auth request by machine_id', () => {
    const { addAuthRequest, removeAuthRequest } = useAppStore.getState();
    addAuthRequest({ machine_id: 'm1', hostname: 'a', fingerprint: 'FP1' });
    addAuthRequest({ machine_id: 'm2', hostname: 'b', fingerprint: 'FP2' });
    removeAuthRequest('m1');
    const reqs = useAppStore.getState().authRequests;
    expect(reqs.map((r) => r.machine_id)).toEqual(['m2']);
  });
});

describe('discovery never downgrades a connected peer', () => {
  it('keeps connected, size and name; takes the new address', async () => {
    const { useAppStore } = await import('./index');
    const s = useAppStore.getState();
    s.addPeer({ machine_id: 'laptop', hostname: 'laptop-host', address: '10.0.0.2:24800', connected: true, screen_width: 1680, screen_height: 1050 });
    s.notePeerDiscovered({ machine_id: 'laptop', hostname: '', address: '10.0.0.9:24800', connected: false, screen_width: 0, screen_height: 0 });
    const p = useAppStore.getState().peers.get('laptop')!;
    expect(p).toEqual({ machine_id: 'laptop', hostname: 'laptop-host', address: '10.0.0.9:24800', connected: true, screen_width: 1680, screen_height: 1050 });
  });
});
