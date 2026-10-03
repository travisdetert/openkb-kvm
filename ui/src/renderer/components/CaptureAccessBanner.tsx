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
  if (/Macintosh/.test(navigator.userAgent)) {
    // macOS asks once per app — and not at all when an entry for an earlier
    // signature of it is already listed. Only System Settings can grant it.
    return (
      <div className="capture-banner waiting" role="alert">
        <p>
          <strong>Allow OpenKB-KVM to use this Mac's keyboard and mouse.</strong> In System Settings →
          Privacy &amp; Security, turn OpenKB-KVM on under <em>Accessibility</em> and{' '}
          <em>Input Monitoring</em>. Already listed but not working? Remove it with <strong>–</strong>{' '}
          and add it again with <strong>+</strong>. It starts working as soon as both are on.
        </p>
        <button className="btn btn-sm btn-primary" onClick={askAgain}>
          Open System Settings
        </button>
      </div>
    );
  }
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
