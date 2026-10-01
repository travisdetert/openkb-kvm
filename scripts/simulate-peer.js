#!/usr/bin/env node
/**
 * Simulates peers connecting to the daemon for testing.
 * Usage:
 *   node scripts/simulate-peer.js                  # Add one default peer
 *   node scripts/simulate-peer.js --count 3        # Add 3 peers
 *   node scripts/simulate-peer.js --disconnect-after 10  # Disconnect after 10s
 *   node scripts/simulate-peer.js --interactive    # Interactive mode
 *
 * Needs a DEBUG daemon started by hand (`cargo run --manifest-path
 * daemon/Cargo.toml`): release builds do not have the SimulatePeer request, and
 * the app's own daemon takes its IPC token from the app, privately. A daemon
 * started by hand writes its token to `<config dir>/ipc-token`, which this
 * script presents first (ADR 0025). The config dir is OPENKB_CONFIG_DIR, or
 * ~/Library/Application Support/openkb-kvm (macOS) / ~/.config/openkb-kvm.
 */

const net = require('net');
const os = require('os');
const path = require('path');
const readline = require('readline');
const fs = require('fs');

function configDir() {
  if (process.env.OPENKB_CONFIG_DIR) return process.env.OPENKB_CONFIG_DIR;
  return process.platform === 'darwin'
    ? path.join(os.homedir(), 'Library', 'Application Support', 'openkb-kvm')
    : path.join(process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config'), 'openkb-kvm');
}

function readToken() {
  const file = path.join(configDir(), 'ipc-token');
  try {
    return fs.readFileSync(file, 'utf8').trim();
  } catch {
    console.error(`No IPC token at ${file}: start a debug daemon by hand first (see the header).`);
    process.exit(1);
  }
}

// OPENKB_SOCKET points it at a daemon other than the default one.
const SOCKET_PATH = process.env.OPENKB_SOCKET || path.join(os.tmpdir(), 'openkb-kvm.sock');

const FAKE_PEERS = [
  { hostname: 'macbook-pro.local', address: '192.168.1.101', screen_width: 2560, screen_height: 1600 },
  { hostname: 'linux-desktop.local', address: '192.168.1.102', screen_width: 3840, screen_height: 2160 },
  { hostname: 'windows-pc.local', address: '192.168.1.103', screen_width: 1920, screen_height: 1080 },
  { hostname: 'imac-studio.local', address: '192.168.1.104', screen_width: 5120, screen_height: 2880 },
  { hostname: 'dev-server.local', address: '192.168.1.105', screen_width: 1920, screen_height: 1200 },
];

function parseArgs() {
  const args = process.argv.slice(2);
  const opts = { count: 1, disconnectAfter: 0, interactive: false };
  for (let i = 0; i < args.length; i++) {
    if (args[i] === '--count' && args[i + 1]) opts.count = parseInt(args[i + 1], 10);
    if (args[i] === '--disconnect-after' && args[i + 1]) opts.disconnectAfter = parseInt(args[i + 1], 10);
    if (args[i] === '--interactive') opts.interactive = true;
  }
  return opts;
}

function connect() {
  return new Promise((resolve, reject) => {
    const sock = net.createConnection(SOCKET_PATH);
    let buffer = '';
    const events = [];

    sock.on('connect', () => {
      sock.write(JSON.stringify({ type: 'Authenticate', payload: { token: readToken() } }) + '\n');
      resolve({ sock, events });
    });
    sock.on('error', reject);
    sock.on('data', (data) => {
      buffer += data.toString();
      const lines = buffer.split('\n');
      buffer = lines.pop() || '';
      for (const line of lines) {
        if (line.trim()) {
          try {
            const event = JSON.parse(line);
            events.push(event);
          } catch {}
        }
      }
    });
  });
}

function send(sock, request) {
  sock.write(JSON.stringify(request) + '\n');
}

async function main() {
  const opts = parseArgs();

  console.log(`Connecting to daemon at ${SOCKET_PATH}...`);
  const { sock, events } = await connect();
  console.log('Connected!\n');

  // Track added peer machine_ids for disconnect.
  const addedPeers = [];

  if (opts.interactive) {
    const rl = readline.createInterface({ input: process.stdin, output: process.stdout });

    console.log('Interactive mode. Commands:');
    console.log('  add [index]   - Add a simulated peer (0-4)');
    console.log('  remove [id]   - Remove a peer by machine_id');
    console.log('  list          - List added peers');
    console.log('  status        - Request daemon status');
    console.log('  devices       - Request device list');
    console.log('  events        - Show received events');
    console.log('  quit          - Exit\n');

    const prompt = () => rl.question('> ', async (input) => {
      const [cmd, ...args] = input.trim().split(/\s+/);

      switch (cmd) {
        case 'add': {
          const idx = parseInt(args[0] || addedPeers.length, 10) % FAKE_PEERS.length;
          const peer = FAKE_PEERS[idx];
          console.log(`Adding peer: ${peer.hostname} (${peer.address})`);
          send(sock, { type: 'SimulatePeer', payload: peer });
          // Wait for the events to come back.
          await new Promise(r => setTimeout(r, 200));
          const discovered = events.filter(e => e.type === 'PeerConnected').pop();
          if (discovered?.payload?.machine_id) {
            addedPeers.push({ ...peer, machine_id: discovered.payload.machine_id });
            console.log(`  -> machine_id: ${discovered.payload.machine_id}`);
          }
          break;
        }
        case 'remove': {
          const id = args[0];
          if (id) {
            send(sock, { type: 'SimulatePeerDisconnect', payload: { machine_id: id } });
            console.log(`Removing peer: ${id}`);
          } else if (addedPeers.length > 0) {
            const last = addedPeers.pop();
            send(sock, { type: 'SimulatePeerDisconnect', payload: { machine_id: last.machine_id } });
            console.log(`Removing peer: ${last.hostname} (${last.machine_id})`);
          } else {
            console.log('No peers to remove');
          }
          break;
        }
        case 'list':
          if (addedPeers.length === 0) {
            console.log('No simulated peers');
          } else {
            addedPeers.forEach((p, i) => {
              console.log(`  ${i}: ${p.hostname} (${p.address}) - ${p.machine_id}`);
            });
          }
          break;
        case 'status':
          send(sock, { type: 'GetStatus' });
          await new Promise(r => setTimeout(r, 200));
          const status = events.filter(e => e.type === 'Status').pop();
          if (status) console.log(JSON.stringify(status.payload, null, 2));
          break;
        case 'devices':
          send(sock, { type: 'GetDevices' });
          await new Promise(r => setTimeout(r, 200));
          const devList = events.filter(e => e.type === 'DeviceList').pop();
          if (devList) console.log(JSON.stringify(devList.payload, null, 2));
          break;
        case 'events':
          console.log(`${events.length} events received:`);
          events.slice(-10).forEach(e => console.log(`  ${e.type}: ${JSON.stringify(e.payload || {}).slice(0, 80)}`));
          break;
        case 'quit':
        case 'exit':
          sock.destroy();
          rl.close();
          process.exit(0);
        default:
          console.log('Unknown command. Try: add, remove, list, status, devices, events, quit');
      }
      prompt();
    });
    prompt();
    return;
  }

  // Non-interactive: add peers, optionally disconnect later.
  const count = Math.min(opts.count, FAKE_PEERS.length);
  console.log(`Simulating ${count} peer(s)...`);

  for (let i = 0; i < count; i++) {
    const peer = FAKE_PEERS[i];
    console.log(`  Adding: ${peer.hostname} (${peer.address}, ${peer.screen_width}x${peer.screen_height})`);
    send(sock, { type: 'SimulatePeer', payload: peer });
    await new Promise(r => setTimeout(r, 300));
  }

  // Wait for events to arrive.
  await new Promise(r => setTimeout(r, 500));

  // Print what the daemon sent back.
  const connected = events.filter(e => e.type === 'PeerConnected');
  console.log(`\n${connected.length} peer(s) connected:`);
  connected.forEach(e => {
    console.log(`  ${e.payload.hostname} - ${e.payload.machine_id}`);
    addedPeers.push(e.payload);
  });

  if (opts.disconnectAfter > 0) {
    console.log(`\nWill disconnect peers in ${opts.disconnectAfter}s...`);
    await new Promise(r => setTimeout(r, opts.disconnectAfter * 1000));

    for (const peer of addedPeers) {
      console.log(`  Disconnecting: ${peer.hostname}`);
      send(sock, { type: 'SimulatePeerDisconnect', payload: { machine_id: peer.machine_id } });
      await new Promise(r => setTimeout(r, 200));
    }
    console.log('All peers disconnected.');
  } else {
    console.log('\nPeers will remain until daemon restarts. Press Ctrl+C to exit.');
    await new Promise(() => {}); // hang
  }

  sock.destroy();
}

main().catch(err => {
  console.error('Error:', err.message);
  process.exit(1);
});
