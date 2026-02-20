import React from 'react';
import { useDiscovery } from '../hooks/useDiscovery';

export function DeviceList() {
  const { peers } = useDiscovery();

  return (
    <div className="sidebar-section">
      <h2>Devices</h2>
      {peers.length === 0 ? (
        <p style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
          No devices discovered yet. Start the daemon on another machine on the same network.
        </p>
      ) : (
        peers.map((peer) => (
          <div key={peer.machine_id} className="device-item">
            <span className={`device-dot ${peer.connected ? 'online' : 'offline'}`} />
            <div>
              <div className="device-name">{peer.hostname}</div>
              <div className="device-address">
                {peer.address}
                {peer.screen_width > 0 && ` - ${peer.screen_width}x${peer.screen_height}`}
              </div>
            </div>
          </div>
        ))
      )}
    </div>
  );
}
