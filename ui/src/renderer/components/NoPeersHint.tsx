import { useAppStore } from '../store';

/**
 * Shown while no other machine is connected: what happens next, and what to
 * check if it doesn't. Hidden as soon as a peer appears.
 */
export function NoPeersHint() {
  const connected = useAppStore((s) => s.daemonConnected);
  const peers = useAppStore((s) => s.peers);
  if (!connected || peers.size > 0) return null;
  return (
    <div className="no-peers-hint" role="note">
      <p className="no-peers-title">Waiting for your other computers</p>
      <p>
        Start OpenKB-KVM on another computer on this network — it appears here by itself, and
        you accept it once. Then drag the screens to match your desk.
      </p>
      <p className="no-peers-check">
        Not showing up? Both machines on the same network, the app running on both, and TCP port
        29800 and mDNS (UDP 5353) allowed through any firewall.
      </p>
    </div>
  );
}
