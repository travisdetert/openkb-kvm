import React from 'react';
import { useAppStore } from '../store';

interface AuthDialogProps {
  request: {
    machine_id: string;
    hostname: string;
    fingerprint: string;
  };
}

export function AuthDialog({ request }: AuthDialogProps) {
  const removeAuthRequest = useAppStore((s) => s.removeAuthRequest);

  const handleAccept = async () => {
    await window.daemon.sendRequest({
      type: 'AcceptPeer',
      payload: { machine_id: request.machine_id, fingerprint: request.fingerprint },
    });
    removeAuthRequest(request.machine_id);
  };

  const handleReject = async () => {
    await window.daemon.sendRequest({
      type: 'RejectPeer',
      payload: { machine_id: request.machine_id },
    });
    removeAuthRequest(request.machine_id);
  };

  return (
    <div className="auth-modal">
      <div className="auth-dialog">
        <h3>New Device Connection</h3>
        <p>
          <strong>{request.hostname}</strong> wants to connect. Verify the fingerprint matches:
        </p>
        <div className="fingerprint">{request.fingerprint}</div>
        <div className="auth-actions">
          <button className="btn btn-danger" onClick={handleReject}>
            Reject
          </button>
          <button className="btn btn-primary" onClick={handleAccept}>
            Accept & Trust
          </button>
        </div>
      </div>
    </div>
  );
}
