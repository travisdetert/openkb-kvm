// Pairing screenshots — `npm run screenshots:pairing`.
//
// A real pairing, not a staged one: while these shots run, a second daemon
// with its own config, TLS identity and port runs on this machine and dials
// the isolated app (screenshots.config.mjs explains isolation). The app shows
// the genuine pairing dialog, with the six-digit code computed from the two
// real certificates (security plan H3, ADR 0041). Nothing outside the two
// temporary config directories is touched.
import { spawn } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';

import base from './screenshots.config.mjs';

const root = path.dirname(new URL(import.meta.url).pathname);
const isolated = path.join(os.tmpdir(), 'openkb-kvm-screenshots-pairing');
const peerDir = path.join(os.tmpdir(), 'openkb-kvm-screenshots-peer');
const peerSocket = path.join(peerDir, 'peer.sock');
const APP_PORT = 29899; // the isolated app's daemon (ui/src/main/daemon-lifecycle.ts)
const PEER_PORT = 29898;

// Fresh state each run: no leftover trust from a previous capture.
for (const dir of [isolated, peerDir]) fs.rmSync(dir, { recursive: true, force: true });
fs.mkdirSync(peerDir, { recursive: true });

const peer = spawn(
  path.join(root, 'target/debug/openkb-kvm-daemon'),
  ['--config-dir', peerDir, '--port', String(PEER_PORT), '--socket', peerSocket, '--no-discovery'],
  { stdio: 'ignore', env: { ...process.env, RUST_LOG: 'warn' } },
);
peer.unref(); // do not keep the capture run alive; it is killed on exit
process.on("exit", () => peer.kill());

// Keep asking the peer to dial the app: each shot launches the app afresh, and
// the daemon skips a dial to an address it is already connected to.
function dial() {
  let token;
  try {
    token = fs.readFileSync(path.join(peerDir, 'ipc-token'), 'utf8').trim();
  } catch {
    return; // peer still starting
  }
  const sock = net.createConnection(peerSocket);
  sock.on('error', () => {});
  sock.on('connect', () => {
    sock.write(JSON.stringify({ type: 'Authenticate', payload: { token } }) + '\n');
    sock.write(JSON.stringify({ type: 'ConnectPeer', payload: { address: `127.0.0.1:${APP_PORT}` } }) + '\n');
    setTimeout(() => sock.end(), 300);
  });
}
const dialer = setInterval(dial, 1500);
dialer.unref();

export default {
  ...base,
  env: { ...base.env, OPENKB_KVM_ISOLATED: isolated },
  shots: [
    // The pairing dialog: both machines show these same six digits.
    { name: 'pairing-dark', localStorage: { 'okb.theme': 'dark' }, settle: 9000, steps: [{ waitFor: '.pairing-code' }] },
    { name: 'pairing-light', localStorage: { 'okb.theme': 'light' }, settle: 9000, steps: [{ waitFor: '.pairing-code' }] },
    // After pairing: the peer's panel, with Forget device (security plan M7).
    {
      name: 'paired-device-panel-dark',
      localStorage: { 'okb.theme': 'dark' },
      settle: 9000,
      steps: [
        { waitFor: '.pairing-code' },
        { click: '.auth-actions .btn-primary' },
        { wait: 800 },
        { click: 'rect.svg-screen-rect:not(.local)' },
        { wait: 800 },
      ],
    },
    // Already paired by the shot above (the isolated config keeps its trust
    // store for the run), so no dialog — straight to the panel.
    {
      name: 'paired-device-panel-light',
      localStorage: { 'okb.theme': 'light' },
      settle: 9000,
      steps: [
        { click: 'rect.svg-screen-rect:not(.local)' },
        { wait: 800 },
      ],
    },
  ],
};
