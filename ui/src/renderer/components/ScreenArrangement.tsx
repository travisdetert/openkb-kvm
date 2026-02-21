import React, { useCallback, useRef, useState } from 'react';
import { useAppStore } from '../store';
import type { ScreenRect } from '../types';

interface ScreenItem {
  machine_id: string;
  hostname: string;
  width: number;
  height: number;
  isLocal: boolean;
  connected: boolean;
  x: number;
  y: number;
}

interface EdgeIndicator {
  key: string;
  x: number;
  y: number;
  width: number;
  height: number;
}

const INDICATOR_THICKNESS = 4; // logical pixels for the line thickness
const MIN_SCREEN_W = 400;
const MIN_SCREEN_H = 300;

/** Compute edge indicators for all pairs of screens that are pixel-perfectly abutting. */
function computeEdgeIndicators(screens: ScreenItem[]): EdgeIndicator[] {
  const indicators: EdgeIndicator[] = [];

  for (let i = 0; i < screens.length; i++) {
    for (let j = i + 1; j < screens.length; j++) {
      const a = screens[i];
      const b = screens[j];

      const aRight = a.x + a.width;
      const aBottom = a.y + a.height;
      const bRight = b.x + b.width;
      const bBottom = b.y + b.height;

      // a's right edge == b's left edge
      if (aRight === b.x) {
        const overlapTop = Math.max(a.y, b.y);
        const overlapBottom = Math.min(aBottom, bBottom);
        if (overlapBottom > overlapTop) {
          indicators.push({
            key: `${a.machine_id}-${b.machine_id}-right`,
            x: aRight - INDICATOR_THICKNESS / 2,
            y: overlapTop,
            width: INDICATOR_THICKNESS,
            height: overlapBottom - overlapTop,
          });
        }
      }

      // b's right edge == a's left edge
      if (bRight === a.x) {
        const overlapTop = Math.max(a.y, b.y);
        const overlapBottom = Math.min(aBottom, bBottom);
        if (overlapBottom > overlapTop) {
          indicators.push({
            key: `${b.machine_id}-${a.machine_id}-right`,
            x: a.x - INDICATOR_THICKNESS / 2,
            y: overlapTop,
            width: INDICATOR_THICKNESS,
            height: overlapBottom - overlapTop,
          });
        }
      }

      // a's bottom edge == b's top edge
      if (aBottom === b.y) {
        const overlapLeft = Math.max(a.x, b.x);
        const overlapRight = Math.min(aRight, bRight);
        if (overlapRight > overlapLeft) {
          indicators.push({
            key: `${a.machine_id}-${b.machine_id}-bottom`,
            x: overlapLeft,
            y: aBottom - INDICATOR_THICKNESS / 2,
            width: overlapRight - overlapLeft,
            height: INDICATOR_THICKNESS,
          });
        }
      }

      // b's bottom edge == a's top edge
      if (bBottom === a.y) {
        const overlapLeft = Math.max(a.x, b.x);
        const overlapRight = Math.min(aRight, bRight);
        if (overlapRight > overlapLeft) {
          indicators.push({
            key: `${b.machine_id}-${a.machine_id}-bottom`,
            x: overlapLeft,
            y: a.y - INDICATOR_THICKNESS / 2,
            width: overlapRight - overlapLeft,
            height: INDICATOR_THICKNESS,
          });
        }
      }
    }
  }

  return indicators;
}

export function ScreenArrangement() {
  const status = useAppStore((s) => s.status);
  const peers = useAppStore((s) => s.peers);
  const storeScreens = useAppStore((s) => s.screens);
  const setScreens = useAppStore((s) => s.setScreens);
  const containerRef = useRef<HTMLDivElement>(null);

  // Build screen list with layout positions.
  // Uses saved positions from the store (via ArrangementUpdated) if available,
  // otherwise falls back to local at (0,0) and peers auto-positioned to the right.
  const buildScreens = useCallback((): ScreenItem[] => {
    const savedMap = new Map(storeScreens.map((s) => [s.machine_id, s]));
    const items: ScreenItem[] = [];

    if (status) {
      const saved = savedMap.get(status.machine_id);
      items.push({
        machine_id: status.machine_id,
        hostname: status.hostname,
        width: saved?.width || status.screen_width || 1920,
        height: saved?.height || status.screen_height || 1080,
        isLocal: true,
        connected: true,
        x: saved?.x ?? 0,
        y: saved?.y ?? 0,
      });
    }

    let nextX = status ? (status.screen_width || 1920) : 0;
    Array.from(peers.values()).forEach((p) => {
      const saved = savedMap.get(p.machine_id);
      items.push({
        machine_id: p.machine_id,
        hostname: p.hostname,
        width: saved?.width || p.screen_width || 1920,
        height: saved?.height || p.screen_height || 1080,
        isLocal: false,
        connected: p.connected,
        x: saved?.x ?? nextX,
        y: saved?.y ?? 0,
      });
      if (!saved) {
        nextX += p.screen_width || 1920;
      }
    });

    return items;
  }, [status, peers, storeScreens]);

  const [screens, setLocalScreens] = useState<ScreenItem[]>(buildScreens);
  const [dragging, setDragging] = useState<string | null>(null);
  const dragOffset = useRef({ x: 0, y: 0 });
  const lockedView = useRef<{ scale: number; offsetX: number; offsetY: number } | null>(null);
  const resizing = useRef<{ machineId: string; startX: number; startY: number; startW: number; startH: number } | null>(null);

  // Rebuild screens when peers/status/arrangement change (only for screens not currently being dragged).
  const prevKey = useRef('');
  const currentKey = [
    status?.machine_id,
    ...Array.from(peers.values())
      .map((p) => `${p.machine_id}:${p.connected}`),
    ...storeScreens.map((s) => `${s.machine_id}:${s.x}:${s.y}:${s.width}:${s.height}`),
  ].join(',');

  if (currentKey !== prevKey.current && !dragging && !resizing.current) {
    prevKey.current = currentKey;
    setLocalScreens(buildScreens());
  }

  // Compute scale to fit all screens in the container.
  const containerWidth = 660;
  const containerHeight = 280;
  const padding = 40;

  const computeView = (items: ScreenItem[]) => {
    const allMinX = Math.min(0, ...items.map((s) => s.x));
    const allMaxX = Math.max(1, ...items.map((s) => s.x + s.width));
    const allMinY = Math.min(0, ...items.map((s) => s.y));
    const allMaxY = Math.max(1, ...items.map((s) => s.y + s.height));
    const totalW = allMaxX - allMinX;
    const totalH = allMaxY - allMinY;
    const s = Math.min(
      (containerWidth - padding * 2) / totalW,
      (containerHeight - padding * 2) / totalH,
      0.15
    );
    return {
      scale: s,
      offsetX: (containerWidth - totalW * s) / 2 - allMinX * s,
      offsetY: (containerHeight - totalH * s) / 2 - allMinY * s,
    };
  };

  // Use locked view during drag/resize so boxes don't resize.
  const liveView = computeView(screens);
  const { scale, offsetX, offsetY } = (dragging || resizing.current) && lockedView.current
    ? lockedView.current
    : liveView;

  const sendArrangement = useCallback(
    (updatedScreens: ScreenItem[]) => {
      const rects: ScreenRect[] = updatedScreens.map((s) => ({
        machine_id: s.machine_id,
        x: s.x,
        y: s.y,
        width: s.width,
        height: s.height,
      }));
      setScreens(rects);
      window.daemon.sendRequest({
        type: 'UpdateArrangement',
        payload: { screens: rects },
      });
    },
    [setScreens]
  );

  const handleMouseDown = useCallback(
    (e: React.MouseEvent, machineId: string) => {
      e.preventDefault();
      const screen = screens.find((s) => s.machine_id === machineId);
      if (!screen) return;

      const screenPixelX = screen.x * scale + offsetX;
      const screenPixelY = screen.y * scale + offsetY;
      const container = containerRef.current;
      if (!container) return;
      const rect = container.getBoundingClientRect();

      dragOffset.current = {
        x: e.clientX - rect.left - screenPixelX,
        y: e.clientY - rect.top - screenPixelY,
      };
      lockedView.current = { scale, offsetX, offsetY };
      setDragging(machineId);
    },
    [screens, scale, offsetX, offsetY]
  );

  const handleResizeDown = useCallback(
    (e: React.MouseEvent, machineId: string) => {
      e.preventDefault();
      e.stopPropagation();
      const screen = screens.find((s) => s.machine_id === machineId);
      if (!screen) return;

      lockedView.current = { scale, offsetX, offsetY };
      resizing.current = {
        machineId,
        startX: e.clientX,
        startY: e.clientY,
        startW: screen.width,
        startH: screen.height,
      };
      // Force a re-render to lock view
      setLocalScreens((prev) => [...prev]);
    },
    [screens, scale, offsetX, offsetY]
  );

  const handleMouseMove = useCallback(
    (e: React.MouseEvent) => {
      if (resizing.current) {
        const r = resizing.current;
        const dx = (e.clientX - r.startX) / scale;
        const dy = (e.clientY - r.startY) / scale;
        const newW = Math.max(MIN_SCREEN_W, Math.round(r.startW + dx));
        const newH = Math.max(MIN_SCREEN_H, Math.round(r.startH + dy));

        setLocalScreens((prev) =>
          prev.map((s) =>
            s.machine_id === r.machineId ? { ...s, width: newW, height: newH } : s
          )
        );
        return;
      }

      if (!dragging || !containerRef.current) return;
      const rect = containerRef.current.getBoundingClientRect();
      const pixelX = e.clientX - rect.left - dragOffset.current.x;
      const pixelY = e.clientY - rect.top - dragOffset.current.y;

      // Convert pixel position back to logical coordinates.
      const logicalX = Math.round((pixelX - offsetX) / scale);
      const logicalY = Math.round((pixelY - offsetY) / scale);

      setLocalScreens((prev) =>
        prev.map((s) =>
          s.machine_id === dragging ? { ...s, x: logicalX, y: logicalY } : s
        )
      );
    },
    [dragging, scale, offsetX, offsetY]
  );

  const handleMouseUp = useCallback(() => {
    if (resizing.current) {
      resizing.current = null;
      lockedView.current = null;
      setLocalScreens((prev) => {
        sendArrangement(prev);
        return prev;
      });
      return;
    }

    if (dragging) {
      // Snap: align edges to nearest screen edge within a threshold.
      setLocalScreens((prev) => {
        const snapped = snapToEdges(prev, dragging);
        sendArrangement(snapped);
        return snapped;
      });
      lockedView.current = null;
      setDragging(null);
    }
  }, [dragging, sendArrangement]);

  if (screens.length === 0) {
    return (
      <div className="screen-arrangement">
        <div className="empty-state">
          <h3>Screen Arrangement</h3>
          <p>Connect to the daemon and discover peers to arrange screens.</p>
        </div>
      </div>
    );
  }

  const edgeIndicators = computeEdgeIndicators(screens);

  return (
    <div
      ref={containerRef}
      className="screen-arrangement"
      style={{ height: containerHeight, cursor: dragging ? 'grabbing' : resizing.current ? 'se-resize' : 'default' }}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      onMouseLeave={handleMouseUp}
    >
      {edgeIndicators.map((ind) => (
        <div
          key={ind.key}
          className="edge-indicator"
          style={{
            left: ind.x * scale + offsetX,
            top: ind.y * scale + offsetY,
            width: Math.max(INDICATOR_THICKNESS, ind.width * scale),
            height: Math.max(INDICATOR_THICKNESS, ind.height * scale),
          }}
        />
      ))}
      {screens.map((screen) => (
        <div
          key={screen.machine_id}
          className={`screen-block ${screen.isLocal ? 'local' : ''} ${!screen.connected ? 'offline' : ''} ${dragging === screen.machine_id ? 'dragging' : ''}`}
          style={{
            left: screen.x * scale + offsetX,
            top: screen.y * scale + offsetY,
            width: Math.max(100, screen.width * scale),
            height: Math.max(60, screen.height * scale),
          }}
          onMouseDown={(e) => handleMouseDown(e, screen.machine_id)}
        >
          <span className="screen-label">{screen.hostname}</span>
          <span className="screen-dims">
            {screen.width}x{screen.height}
          </span>
          {!screen.connected && <span className="screen-offline-badge">Offline</span>}
          <div
            className="resize-handle"
            onMouseDown={(e) => handleResizeDown(e, screen.machine_id)}
          />
        </div>
      ))}
    </div>
  );
}

/** Snap the dragged screen's edges to align with other screens' edges. */
function snapToEdges(screens: ScreenItem[], draggedId: string): ScreenItem[] {
  const threshold = 100; // logical pixels snap distance
  const dragged = screens.find((s) => s.machine_id === draggedId);
  if (!dragged) return screens;

  let bestX = dragged.x;
  let bestY = dragged.y;

  const draggedRight = dragged.x + dragged.width;
  const draggedBottom = dragged.y + dragged.height;

  for (const other of screens) {
    if (other.machine_id === draggedId) continue;

    const otherRight = other.x + other.width;
    const otherBottom = other.y + other.height;

    // Snap left edge to other's right edge (place to the right of other).
    if (Math.abs(dragged.x - otherRight) < threshold) {
      bestX = otherRight;
    }
    // Snap right edge to other's left edge (place to the left of other).
    if (Math.abs(draggedRight - other.x) < threshold) {
      bestX = other.x - dragged.width;
    }
    // Snap left edges together.
    if (Math.abs(dragged.x - other.x) < threshold) {
      bestX = other.x;
    }
    // Snap right edges together.
    if (Math.abs(draggedRight - otherRight) < threshold) {
      bestX = otherRight - dragged.width;
    }

    // Snap top edge to other's bottom edge.
    if (Math.abs(dragged.y - otherBottom) < threshold) {
      bestY = otherBottom;
    }
    // Snap bottom edge to other's top edge.
    if (Math.abs(draggedBottom - other.y) < threshold) {
      bestY = other.y - dragged.height;
    }
    // Snap top edges together.
    if (Math.abs(dragged.y - other.y) < threshold) {
      bestY = other.y;
    }
    // Snap bottom edges together.
    if (Math.abs(draggedBottom - otherBottom) < threshold) {
      bestY = otherBottom - dragged.height;
    }
  }

  return screens.map((s) =>
    s.machine_id === draggedId ? { ...s, x: bestX, y: bestY } : s
  );
}
