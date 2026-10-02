import React from 'react';
import { useDaemonConnection } from './hooks/useDaemonConnection';
import { useAppStore } from './store';
import { ScreenArrangement } from './components/ScreenArrangement';
import { DeviceDetail } from './components/DeviceDetail';
import { AuthDialog } from './components/AuthDialog';
import { EventLog } from './components/EventLog';
import { FileTransfer } from './components/FileTransfer';
import { ThemeToggle } from './components/ThemeToggle';
import { NoPeersHint } from './components/NoPeersHint';
import { CaptureAccessBanner } from './components/CaptureAccessBanner';

export default function App() {
  const { connected } = useDaemonConnection();
  const status = useAppStore((s) => s.status);
  const authRequests = useAppStore((s) => s.authRequests);

  return (
    <div className="app">
      <header className="header">
        <h1>OpenKB-KVM</h1>
        <div className="header-right">
        <ThemeToggle />
        <div className="connection-status">
          <span className={`status-dot ${connected ? 'connected' : 'disconnected'}`} />
          <span>
            {connected
              ? `Connected${status ? ` - ${status.hostname}` : ''}`
              : 'Disconnected from daemon'}
          </span>
        </div>
        </div>
      </header>

      <CaptureAccessBanner />

      <div className="main-content">
        <div className="center-panel">
          <ScreenArrangement />
          <NoPeersHint />
        </div>
        <DeviceDetail />
      </div>

      <FileTransfer />
      <EventLog />

      {authRequests.length > 0 && <AuthDialog request={authRequests[0]} />}
    </div>
  );
}
