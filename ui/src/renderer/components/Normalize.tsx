import React, { useEffect, useState } from 'react';
import { useAppStore } from '../store';

// Pointer speed per machine, physical-size and cursor-size matching (ADR 0023).

const SPEED_MIN = 0.5;
const SPEED_MAX = 2;

function density(ppmm: number | null): string {
  return ppmm ? `${ppmm.toFixed(2)} points/mm` : 'not measured';
}

/** On this machine's panel: the two matching switches. */
export function LocalNormalization() {
  const info = useAppStore((s) => s.normalization);
  if (!info) return null;

  const set = (change: Partial<{ match_physical_size: boolean; match_cursor_size: boolean }>) =>
    window.daemon.sendRequest({
      type: 'SetNormalization',
      payload: {
        match_physical_size: info.match_physical_size,
        match_cursor_size: info.match_cursor_size,
        ...change,
      },
    });

  return (
    <section className="detail-section">
      <h3>Normalize machines</h3>
      <label className="detail-toggle">
        <input
          type="checkbox"
          checked={info.match_physical_size}
          onChange={(e) => set({ match_physical_size: e.target.checked })}
        />
        <span>
          Match physical size
          <small>The same hand movement covers the same distance on every screen.</small>
        </span>
      </label>
      <label className="detail-toggle">
        <input
          type="checkbox"
          checked={info.match_cursor_size}
          onChange={(e) => set({ match_cursor_size: e.target.checked })}
        />
        <span>
          Match cursor size
          <small>A machine you drive shows its cursor at this machine's size, and puts its own back after.</small>
        </span>
      </label>
      <dl className="detail-list">
        <dt>Main display</dt>
        <dd>{density(info.points_per_mm)}</dd>
        <dt>Cursor</dt>
        <dd>{info.cursor_mm ? `${info.cursor_mm.toFixed(1)} mm` : 'not measured'}</dd>
      </dl>
    </section>
  );
}

/** On a peer's panel: its speed slider and what it measures. */
export function PeerPointer({ machineId }: { machineId: string }) {
  const info = useAppStore((s) => s.normalization);
  const peer = info?.peers.find((p) => p.machine_id === machineId);
  const [speed, setSpeed] = useState(peer?.pointer_speed ?? 1);

  // Follow the daemon (another window, or a value it clamped).
  useEffect(() => {
    if (peer) setSpeed(peer.pointer_speed);
  }, [peer?.pointer_speed]);

  if (!info || !peer) return null;

  const commit = () => {
    if (Math.abs(speed - peer.pointer_speed) > 0.001) {
      window.daemon.sendRequest({ type: 'SetPointerSpeed', payload: { machine_id: machineId, speed } });
    }
  };

  return (
    <section className="detail-section">
      <h3>Pointer</h3>
      <label className="detail-slider">
        <span>
          Speed <strong>{speed.toFixed(2)}×</strong>
        </span>
        <input
          type="range"
          min={SPEED_MIN}
          max={SPEED_MAX}
          step={0.05}
          value={speed}
          onChange={(e) => setSpeed(Number(e.target.value))}
          onPointerUp={commit}
          onKeyUp={commit}
          onBlur={commit}
        />
      </label>
      <button className="btn btn-sm" disabled={speed === 1} onClick={() => {
        setSpeed(1);
        window.daemon.sendRequest({ type: 'SetPointerSpeed', payload: { machine_id: machineId, speed: 1 } });
      }}>
        Reset
      </button>
      <dl className="detail-list">
        <dt>Display</dt>
        <dd>{density(peer.points_per_mm)}</dd>
        <dt>Motion</dt>
        <dd>
          ×{peer.motion_factor.toFixed(2)}
          {info.match_physical_size && Math.abs(peer.motion_factor - peer.pointer_speed) > 0.005 && ' (speed × physical size)'}
        </dd>
      </dl>
    </section>
  );
}
