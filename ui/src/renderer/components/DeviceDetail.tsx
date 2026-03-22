import React, { useRef, useState } from 'react';
import { useAppStore } from '../store';

export function DeviceDetail() {
  const selectedDevice = useAppStore((s) => s.selectedDevice);
  const setSelectedDevice = useAppStore((s) => s.setSelectedDevice);
  const status = useAppStore((s) => s.status);
  const peers = useAppStore((s) => s.peers);
  const groups = useAppStore((s) => s.groups);
  const transfers = useAppStore((s) => s.transfers);
  const [groupsExpanded, setGroupsExpanded] = useState(false);
  const [groupName, setGroupName] = useState('');
  const fileInputRef = useRef<HTMLInputElement>(null);

  if (!selectedDevice) return null;

  const isLocal = status?.machine_id === selectedDevice;
  const peer = peers.get(selectedDevice);

  // Must be either local or a known peer
  if (!isLocal && !peer) return null;

  const hostname = isLocal ? status!.hostname : peer!.hostname;
  const screenWidth = isLocal ? (status!.screen_width || 1920) : (peer!.screen_width || 1920);
  const screenHeight = isLocal ? (status!.screen_height || 1080) : (peer!.screen_height || 1080);

  // File transfers for this device
  const deviceTransfers = Array.from(transfers.values()).filter(
    (t) => t.transfer_id.includes(selectedDevice)
  );

  const deviceGroups = groups.filter(
    (g) => g.members.includes(selectedDevice)
  );

  return (
    <div className={`device-detail-panel open`}>
      <div className="device-detail-header">
        <h2>{hostname}</h2>
        <button className="device-detail-close" onClick={() => setSelectedDevice(null)}>
          &times;
        </button>
      </div>

      <div className="device-detail-body">
        <section className="detail-section">
          <h3>Device Info</h3>
          <dl className="detail-list">
            <dt>Hostname</dt>
            <dd>{hostname}</dd>
            <dt>Machine ID</dt>
            <dd className="monospace">{selectedDevice}</dd>
            {!isLocal && peer && (
              <>
                <dt>Address</dt>
                <dd className="monospace">{peer.address}</dd>
                <dt>Status</dt>
                <dd>
                  <span className={`status-dot ${peer.connected ? 'connected' : 'disconnected'}`} />
                  {' '}{peer.connected ? 'Online' : 'Offline'}
                </dd>
              </>
            )}
            <dt>Resolution</dt>
            <dd>{screenWidth} &times; {screenHeight}</dd>
          </dl>
        </section>

        <section className="detail-section">
          <h3
            className="detail-section-toggle"
            onClick={() => setGroupsExpanded(!groupsExpanded)}
          >
            Groups {groupsExpanded ? '\u25BE' : '\u25B8'}
          </h3>
          {groupsExpanded && (
            <div className="detail-groups">
              {deviceGroups.length > 0 ? (
                deviceGroups.map((g) => (
                  <div key={g.id} className="detail-group-item">
                    <span>{g.name}</span>
                    <button
                      className="btn btn-sm btn-danger"
                      onClick={() =>
                        window.daemon.sendRequest({ type: 'LeaveGroup', payload: { group_id: g.id } })
                      }
                    >
                      Leave
                    </button>
                  </div>
                ))
              ) : (
                <p className="detail-empty">Not in any groups</p>
              )}
              <div className="detail-group-create">
                <input
                  type="text"
                  placeholder="New group name"
                  value={groupName}
                  onChange={(e) => setGroupName(e.target.value)}
                />
                <button
                  className="btn btn-sm btn-primary"
                  disabled={!groupName.trim()}
                  onClick={() => {
                    window.daemon.sendRequest({ type: 'CreateGroup', payload: { name: groupName.trim() } });
                    setGroupName('');
                  }}
                >
                  Create
                </button>
              </div>
            </div>
          )}
        </section>

        {!isLocal && peer?.connected && (
          <section className="detail-section">
            <h3>File Transfer</h3>
            <input
              ref={fileInputRef}
              type="file"
              style={{ display: 'none' }}
              onChange={(e) => {
                const file = e.target.files?.[0] as (File & { path?: string }) | undefined;
                if (file?.path) {
                  window.daemon.sendRequest({
                    type: 'SendFile',
                    payload: { peer_id: selectedDevice, path: file.path },
                  });
                }
                if (fileInputRef.current) fileInputRef.current.value = '';
              }}
            />
            <button
              className="btn btn-sm btn-primary"
              onClick={() => fileInputRef.current?.click()}
            >
              Send File
            </button>
          </section>
        )}

        <section className="detail-section">
          <h3>Debug</h3>
          <button
            className="btn btn-sm"
            onClick={() =>
              window.daemon.sendRequest({ type: 'BroadcastShowDebugPanel' })
            }
          >
            Show panel on all peers
          </button>
        </section>

        {deviceTransfers.length > 0 && (
          <section className="detail-section">
            <h3>File Transfers</h3>
            {deviceTransfers.map((t) => {
              const pct = t.bytes_total > 0 ? (t.bytes_sent / t.bytes_total) * 100 : 0;
              return (
                <div key={t.transfer_id} className="transfer-item">
                  <div className="transfer-name">{t.filename}</div>
                  <div className="progress-bar">
                    <div className="progress-fill" style={{ width: `${pct}%` }} />
                  </div>
                </div>
              );
            })}
          </section>
        )}
      </div>
    </div>
  );
}
