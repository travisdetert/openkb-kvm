import React, { useCallback, useRef, useState } from 'react';
import { useAppStore } from '../store';
import type { ScreenRect } from '../types';

interface ScreenItem {
  machine_id: string;
  hostname: string;
  width: number;
  height: number;
  isLocal: boolean;
  x: number;
  y: number;
}

export function ScreenArrangement() {
  const status = useAppStore((s) => s.status);
  const peers = useAppStore((s) => s.peers);
  const setScreens = useAppStore((s) => s.setScreens);
  const containerRef = useRef<HTMLDivElement>(null);

  // Build screen list with layout positions.
  // Local screen anchors at (0,0), peers auto-positioned to the right.
  const buildScreens = useCallback((): ScreenItem[] => {
    const screens: ScreenItem[] = [];
    if (status) {
      screens.push({
        machine_id: status.machine_id,
        hostname: status.hostname,
        width: status.screen_width || 1920,
        height: status.screen_height || 1080,
        isLocal: true,
        x: 0,
        y: 0,
      });
    }

    let nextX = status ? (status.screen_width || 1920) : 0;
    Array.from(peers.values())
      .filter((p) => p.connected)
      .forEach((p) => {
        screens.push({
          machine_id: p.machine_id,
          hostname: p.hostname,
          width: p.screen_width || 1920,
          height: p.screen_height || 1080,
          isLocal: false,
          x: nextX,
          y: 0,
        });
        nextX += p.screen_width || 1920;
      });

    return screens;
  }, [status, peers]);

  const [screens, setLocalScreens] = useState<ScreenItem[]>(buildScreens);
  const [dragging, setDragging] = useState<string | null>(null);
  const dragOffset = useRef({ x: 0, y: 0 });

  // Rebuild screens when peers/status change (only for screens not currently being dragged).
  const prevKey = useRef('');
  const currentKey = [
    status?.machine_id,
    ...Array.from(peers.values())
      .filter((p) => p.connected)
      .map((p) => p.machine_id),
  ].join(',');

  if (currentKey !== prevKey.current && !dragging) {
    prevKey.current = currentKey;
    setLocalScreens(buildScreens());
  }

  // Compute scale to fit all screens in the container.
  const containerWidth = 660;
  const containerHeight = 280;
  const padding = 40;

  const allMinX = Math.min(0, ...screens.map((s) => s.x));
  const allMaxX = Math.max(1, ...screens.map((s) => s.x + s.width));
  const allMinY = Math.min(0, ...screens.map((s) => s.y));
  const allMaxY = Math.max(1, ...screens.map((s) => s.y + s.height));
  const totalW = allMaxX - allMinX;
  const totalH = allMaxY - allMinY;
  const scale = Math.min(
    (containerWidth - padding * 2) / totalW,
    (containerHeight - padding * 2) / totalH,
    0.15
  );

  // Center offset.
  const offsetX = (containerWidth - totalW * scale) / 2 - allMinX * scale;
  const offsetY = (containerHeight - totalH * scale) / 2 - allMinY * scale;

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
      setDragging(machineId);
    },
    [screens, scale, offsetX, offsetY]
  );

  const handleMouseMove = useCallback(
    (e: React.MouseEvent) => {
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
    if (dragging) {
      // Snap: align edges to nearest screen edge within a threshold.
      setLocalScreens((prev) => {
        const snapped = snapToEdges(prev, dragging);
        sendArrangement(snapped);
        return snapped;
      });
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

  return (
    <div
      ref={containerRef}
      className="screen-arrangement"
      style={{ height: containerHeight, cursor: dragging ? 'grabbing' : 'default' }}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      onMouseLeave={handleMouseUp}
    >
      {screens.map((screen) => (
        <div
          key={screen.machine_id}
          className={`screen-block ${screen.isLocal ? 'local' : ''} ${dragging === screen.machine_id ? 'dragging' : ''}`}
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
