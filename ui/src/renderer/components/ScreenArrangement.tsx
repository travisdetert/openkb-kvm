import React from 'react';
import { useAppStore } from '../store';

export function ScreenArrangement() {
  const status = useAppStore((s) => s.status);
  const peers = useAppStore((s) => s.peers);

  const allScreens = [
    ...(status
      ? [
          {
            machine_id: status.machine_id,
            hostname: status.hostname,
            width: status.screen_width,
            height: status.screen_height,
            isLocal: true,
            x: 0,
            y: 0,
          },
        ]
      : []),
    ...Array.from(peers.values())
      .filter((p) => p.connected)
      .map((p, i) => ({
        machine_id: p.machine_id,
        hostname: p.hostname,
        width: p.screen_width,
        height: p.screen_height,
        isLocal: false,
        x: (i + 1) * 220,
        y: 0,
      })),
  ];

  const scale = 0.1;

  if (allScreens.length === 0) {
    return (
      <div className="screen-arrangement">
        <div className="empty-state">
          <h3>Screen Arrangement</h3>
          <p>Connect to the daemon and discover peers to arrange screens.</p>
        </div>
      </div>
    );
  }

  return (
    <div className="screen-arrangement" style={{ height: 400 }}>
      {allScreens.map((screen) => (
        <div
          key={screen.machine_id}
          className={`screen-block ${screen.isLocal ? 'local' : ''}`}
          style={{
            left: 50 + screen.x * scale,
            top: 100 + screen.y * scale,
            width: screen.width * scale,
            height: screen.height * scale,
          }}
        >
          <span className="screen-label">{screen.hostname}</span>
          <span className="screen-dims">
            {screen.width}x{screen.height}
          </span>
        </div>
      ))}
    </div>
  );
}
