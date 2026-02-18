import React from 'react';
import { useAppStore } from '../store';

export function FileTransfer() {
  const transfers = useAppStore((s) => s.transfers);
  const transferList = Array.from(transfers.values());

  if (transferList.length === 0) return null;

  return (
    <div className="sidebar-section">
      <h2>File Transfers</h2>
      {transferList.map((t) => {
        const percent = t.bytes_total > 0 ? (t.bytes_sent / t.bytes_total) * 100 : 0;
        return (
          <div key={t.transfer_id} className="transfer-item">
            <div style={{ fontSize: 13 }}>{t.filename}</div>
            <div style={{ fontSize: 11, color: 'var(--text-secondary)' }}>
              {formatBytes(t.bytes_sent)} / {formatBytes(t.bytes_total)}
            </div>
            <div className="progress-bar">
              <div className="progress-fill" style={{ width: `${percent}%` }} />
            </div>
          </div>
        );
      })}
    </div>
  );
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(1)} GB`;
}
