import { useAppStore } from '../store';

/**
 * Shown on GNOME until this machine may capture its own keyboard and mouse
 * (ADR 0027): until then it can be controlled, but cannot hand the cursor to
 * another machine — and the dialog that grants it tends to hide behind other
 * windows. Nothing is shown anywhere access is simply granted.
 */
export function CaptureAccessBanner() {
  const access = useAppStore((s) => s.captureAccess);
  if (access === null || access === 'granted') return null;

  const askAgain = () => window.daemon.sendRequest({ type: 'RequestCaptureAccess' });
  return (
    <div className={`capture-banner ${access}`} role="alert">
      {access === 'waiting' ? (
        <p>
          <strong>Click Allow to share this keyboard and mouse.</strong> GNOME is asking whether
          OpenKB-KVM may use them — look for its dialog, which may be behind other windows. Until
          then this machine can be controlled, but cannot hand the cursor to another.
        </p>
      ) : (
        <>
          <p>
            <strong>Input sharing is off on this machine.</strong>{' '}
            {access === 'declined'
              ? 'The request was dismissed.'
              : 'GNOME’s input-capture session is not available.'}{' '}
            It can be controlled, but cannot hand the cursor to another.
          </p>
          <button className="btn btn-sm btn-primary" onClick={askAgain}>
            Ask again
          </button>
        </>
      )}
    </div>
  );
}
