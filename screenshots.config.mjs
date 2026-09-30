// Canonical screenshots for OpenKB-KVM — `npm run screenshots`.
//
// Captured by the shared driver (../openkb-claude-harness/scripts/screenshots/),
// which launches the app's own Electron. The app runs ISOLATED
// (OPENKB_KVM_ISOLATED): its own daemon on a private socket, config and port,
// with discovery off, so it never touches the KVM running on this machine and
// shows the real "no peers yet" state — this machine's screens alone.
//
// Not captured: a populated arrangement with peers. That genuinely needs other
// machines, and a staged one would be a fake (see the standing expectation).
import os from 'node:os';
import path from 'node:path';

const isolated = path.join(os.tmpdir(), 'openkb-kvm-screenshots');

export default {
  app: 'openkb-kvm',
  mode: 'electron',
  main: 'ui', // the Electron app lives in ui/ (its package.json "main")
  outDir: 'docs/screenshots',
  windowSize: { width: 1280, height: 820 },
  env: { OPENKB_KVM_ISOLATED: isolated, RUST_LOG: 'openkb_kvm_daemon=warn' },
  shots: [
    {
      // Main window on first run: this machine's screens, no peers yet.
      name: 'main-no-peers',
      settle: 6000,
    },
  ],
};
