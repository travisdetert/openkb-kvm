import React from 'react';
import { useAppStore } from '../store';
import type { AuthRequest } from '../types';

interface AuthDialogProps {
  request: AuthRequest;
}

export function AuthDialog({ request }: AuthDialogProps) {
  const removeAuthRequest = useAppStore((s) => s.removeAuthRequest);

  const handleAccept = async () => {
    try {
      await window.daemon.sendRequest({
        type: 'AcceptPeer',
        payload: { machine_id: request.machine_id, fingerprint: request.fingerprint },
      });
    } catch (err) {
      console.error('Failed to accept peer:', err);
    }
    removeAuthRequest(request.machine_id);
  };

  const handleReject = async () => {
    try {
      await window.daemon.sendRequest({
        type: 'RejectPeer',
        payload: { machine_id: request.machine_id },
      });
    } catch (err) {
      console.error('Failed to reject peer:', err);
    }
    removeAuthRequest(request.machine_id);
  };

  // Pairing (security plan H3): both machines show the same six digits only if
  // nobody is in between — the user compares them across the two screens.
  const changed = !!request.key_changed;
  return (
    <div className="auth-modal">
      <div className={`auth-dialog${changed ? ' key-changed' : ''}`} role="alertdialog" aria-labelledby="auth-title">
        <h3 id="auth-title">{changed ? 'This device’s identity changed' : 'Pair with a new device'}</h3>
        {changed ? (
          <p>
            <strong>{request.hostname}</strong> was paired before, but it now presents a different key.
            That happens if it was reinstalled — or if another machine is pretending to be it. Accept only if
            you know why it changed.
          </p>
        ) : (
          <p>
            <strong>{request.hostname}</strong> wants to pair. Once paired it can use this machine’s keyboard,
            mouse and clipboard.
          </p>
        )}
        {request.pairing_code ? (
          <>
            <p className="auth-instruction">Check that {request.hostname} shows the same code:</p>
            <div className="pairing-code" aria-label={`Pairing code ${request.pairing_code}`}>
              {request.pairing_code}
            </div>
            <p className="auth-instruction">If the codes differ, choose Reject.</p>
          </>
        ) : null}
        <details className="auth-fingerprint">
          <summary>Full key fingerprint</summary>
          <div className="fingerprint">{request.fingerprint}</div>
        </details>
        <div className="auth-actions">
          <button className="btn btn-danger" onClick={handleReject}>
            Reject
          </button>
          <button className="btn btn-primary" onClick={handleAccept}>
            {request.pairing_code ? 'Codes match — Pair' : 'Accept & Trust'}
          </button>
        </div>
      </div>
    </div>
  );
}
