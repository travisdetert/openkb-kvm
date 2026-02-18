import React from 'react';
import { useDaemonConnection } from './hooks/useDaemonConnection';
import { useAppStore } from './store';
import { DeviceList } from './components/DeviceList';
import { ScreenArrangement } from './components/ScreenArrangement';
import { GroupPanel } from './components/GroupPanel';
import { FileTransfer } from './components/FileTransfer';
import { Settings } from './components/Settings';
import { AuthDialog } from './components/AuthDialog';

export default function App() {
  const { connected } = useDaemonConnection();
  const status = useAppStore((s) => s.status);
  const authRequests = useAppStore((s) => s.authRequests);

  return (
    <div className="app">
      <header className="header">
        <h1>OpenKB-KVM</h1>
        <div className="connection-status">
          <span className={`status-dot ${connected ? 'connected' : 'disconnected'}`} />
          <span>
            {connected
              ? `Connected${status ? ` - ${status.hostname}` : ''}`
              : 'Disconnected from daemon'}
          </span>
        </div>
      </header>

      <div className="main-content">
        <aside className="sidebar">
          <DeviceList />
          <GroupPanel />
          <FileTransfer />
          <Settings />
        </aside>

        <div className="center-panel">
          <ScreenArrangement />
        </div>
      </div>

      {authRequests.length > 0 && <AuthDialog request={authRequests[0]} />}
    </div>
  );
}
