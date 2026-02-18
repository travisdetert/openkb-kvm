import { useEffect } from 'react';
import { useAppStore } from '../store';

export function useDiscovery() {
  const peers = useAppStore((s) => s.peers);

  useEffect(() => {
    // Request device list on mount.
    window.daemon.sendRequest({ type: 'GetDevices' }).catch(console.error);

    // Poll for updates every 5s.
    const interval = setInterval(() => {
      window.daemon.sendRequest({ type: 'GetDevices' }).catch(console.error);
    }, 5000);

    return () => clearInterval(interval);
  }, []);

  return { peers: Array.from(peers.values()) };
}
