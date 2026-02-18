import React from 'react';
import { useAppStore } from '../store';

export function Settings() {
  const status = useAppStore((s) => s.status);

  return (
    <div className="sidebar-section">
      <h2>Info</h2>
      {status && (
        <div style={{ fontSize: 12, color: 'var(--text-secondary)', lineHeight: 1.8 }}>
          <div>Machine ID: {status.machine_id.slice(0, 8)}...</div>
          <div>Hostname: {status.hostname}</div>
          <div>
            Screen: {status.screen_width}x{status.screen_height}
          </div>
        </div>
      )}
    </div>
  );
}
