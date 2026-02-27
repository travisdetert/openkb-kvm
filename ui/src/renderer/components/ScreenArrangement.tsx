import React, { useCallback, useEffect, useRef, useState } from 'react';
import { useAppStore } from '../store';
import type { ScreenRect } from '../types';

interface ScreenItem {
  machine_id: string;
  hostname: string;
  width: number;
  height: number;
  /** Actual screen resolution for display label */
  realWidth: number;
  realHeight: number;
  isLocal: boolean;
  connected: boolean;
  x: number;
  y: number;
}

interface EdgeIndicator {
  key: string;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

const UNIFORM_W = 1920; // All screens rendered at same size in layout
const UNIFORM_H = 1080;
const MIN_SCREEN_W = 400;
const MIN_SCREEN_H = 300;
const SNAP_THRESHOLD = 100; // logical pixels
const VIEWBOX_PADDING = 200; // logical pixels of padding around all screens
// Font sizes in logical (screen) pixels — they scale with the viewBox automatically.
const FONT_LABEL = 90;
const FONT_DIMS = 60;
const FONT_BADGE = 50;
const FONT_LOCK = 70;
const EDGE_THICKNESS = 20; // logical pixels

/** Check if two screens are pixel-perfectly adjacent (share an edge with overlapping range). */
function areAdjacent(a: ScreenItem, b: ScreenItem): boolean {
  const aRight = a.x + a.width;
  const aBottom = a.y + a.height;
  const bRight = b.x + b.width;
  const bBottom = b.y + b.height;

  if (aRight === b.x || bRight === a.x) {
    const overlapTop = Math.max(a.y, b.y);
    const overlapBottom = Math.min(aBottom, bBottom);
    if (overlapBottom > overlapTop) return true;
  }
  if (aBottom === b.y || bBottom === a.y) {
    const overlapLeft = Math.max(a.x, b.x);
    const overlapRight = Math.min(aRight, bRight);
    if (overlapRight > overlapLeft) return true;
  }
  return false;
}

/** Find all screens transitively connected to the given screen via adjacency (flood fill).
 *  Unlocked screens act as barriers — they are never added to another screen's group. */
function findConnectedGroup(screens: ScreenItem[], machineId: string, unlocked: Set<string>): Set<string> {
  if (unlocked.has(machineId)) return new Set([machineId]);

  const group = new Set<string>();
  const queue = [machineId];
  group.add(machineId);

  while (queue.length > 0) {
    const current = queue.pop()!;
    const currentScreen = screens.find((s) => s.machine_id === current);
    if (!currentScreen) continue;

    for (const other of screens) {
      if (group.has(other.machine_id)) continue;
      if (unlocked.has(other.machine_id)) continue;
      if (areAdjacent(currentScreen, other)) {
        group.add(other.machine_id);
        queue.push(other.machine_id);
      }
    }
  }

  return group;
}

/** Compute edge indicator lines for all pairs of screens that are pixel-perfectly abutting. */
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
        const top = Math.max(a.y, b.y);
        const bottom = Math.min(aBottom, bBottom);
        if (bottom > top) indicators.push({ key: `${a.machine_id}-${b.machine_id}-r`, x1: aRight, y1: top, x2: aRight, y2: bottom });
      }
      // b's right edge == a's left edge
      if (bRight === a.x) {
        const top = Math.max(a.y, b.y);
        const bottom = Math.min(aBottom, bBottom);
        if (bottom > top) indicators.push({ key: `${b.machine_id}-${a.machine_id}-r`, x1: a.x, y1: top, x2: a.x, y2: bottom });
      }
      // a's bottom edge == b's top edge
      if (aBottom === b.y) {
        const left = Math.max(a.x, b.x);
        const right = Math.min(aRight, bRight);
        if (right > left) indicators.push({ key: `${a.machine_id}-${b.machine_id}-b`, x1: left, y1: aBottom, x2: right, y2: aBottom });
      }
      // b's bottom edge == a's top edge
      if (bBottom === a.y) {
        const left = Math.max(a.x, b.x);
        const right = Math.min(aRight, bRight);
        if (right > left) indicators.push({ key: `${b.machine_id}-${a.machine_id}-b`, x1: left, y1: a.y, x2: right, y2: a.y });
      }
    }
  }

  return indicators;
}

/** Compute the viewBox string to fit all screens with padding. */
function computeViewBox(screens: ScreenItem[], pad: number): string {
  if (screens.length === 0) return '0 0 1 1';
  const minX = Math.min(...screens.map((s) => s.x)) - pad;
  const minY = Math.min(...screens.map((s) => s.y)) - pad;
  const maxX = Math.max(...screens.map((s) => s.x + s.width)) + pad;
  const maxY = Math.max(...screens.map((s) => s.y + s.height)) + pad;
  return `${minX} ${minY} ${maxX - minX} ${maxY - minY}`;
}

/** Convert a pointer event's client coords to SVG logical coords. */
function clientToSVG(svgEl: SVGSVGElement, clientX: number, clientY: number): { x: number; y: number } {
  const pt = svgEl.createSVGPoint();
  pt.x = clientX;
  pt.y = clientY;
  const svgPt = pt.matrixTransform(svgEl.getScreenCTM()!.inverse());
  return { x: svgPt.x, y: svgPt.y };
}

export function ScreenArrangement() {
  const status = useAppStore((s) => s.status);
  const peers = useAppStore((s) => s.peers);
  const storeScreens = useAppStore((s) => s.screens);
  const setScreens = useAppStore((s) => s.setScreens);
  const selectedDevice = useAppStore((s) => s.selectedDevice);
  const setSelectedDevice = useAppStore((s) => s.setSelectedDevice);
  const focusState = useAppStore((s) => s.focusState);
  const svgRef = useRef<SVGSVGElement>(null);
  const mouseDownPos = useRef<{ x: number; y: number } | null>(null);
  const [flashDevice, setFlashDevice] = useState<string | null>(null);
  const prevFocusState = useRef(focusState);

  // Flash the focused screen briefly when focus changes.
  useEffect(() => {
    if (focusState === prevFocusState.current) return;
    prevFocusState.current = focusState;

    let focusedId: string | null = null;
    if (focusState === 'local') {
      focusedId = status?.machine_id ?? null;
    } else if (focusState.startsWith('remote:')) {
      focusedId = focusState.slice(7);
    }
    if (!focusedId) return;

    setFlashDevice(focusedId);
    const timer = setTimeout(() => setFlashDevice(null), 600);
    return () => clearTimeout(timer);
  }, [focusState, status?.machine_id]);

  const buildScreens = useCallback((): ScreenItem[] => {
    const savedMap = new Map(storeScreens.map((s) => [s.machine_id, s]));
    const items: ScreenItem[] = [];

    if (status) {
      const saved = savedMap.get(status.machine_id);
      items.push({
        machine_id: status.machine_id,
        hostname: status.hostname,
        width: UNIFORM_W,
        height: UNIFORM_H,
        realWidth: status.screen_width || 1920,
        realHeight: status.screen_height || 1080,
        isLocal: true,
        connected: true,
        x: saved?.x ?? 0,
        y: saved?.y ?? 0,
      });
    }

    let nextX = status ? UNIFORM_W : 0;
    Array.from(peers.values()).forEach((p) => {
      const saved = savedMap.get(p.machine_id);
      items.push({
        machine_id: p.machine_id,
        hostname: p.hostname,
        width: UNIFORM_W,
        height: UNIFORM_H,
        realWidth: p.screen_width || 1920,
        realHeight: p.screen_height || 1080,
        isLocal: false,
        connected: p.connected,
        x: saved?.x ?? nextX,
        y: saved?.y ?? 0,
      });
      if (!saved) {
        nextX += UNIFORM_W;
      }
    });

    return items;
  }, [status, peers, storeScreens]);

  const [screens, setLocalScreens] = useState<ScreenItem[]>(buildScreens);
  const [dragging, setDragging] = useState<string | null>(null);
  const [unlockedScreens, setUnlockedScreens] = useState<Set<string>>(new Set());
  const dragStartSVG = useRef({ x: 0, y: 0 });
  const lockedViewBox = useRef<string | null>(null);
  const resizing = useRef<{ machineId: string; startX: number; startY: number; startW: number; startH: number } | null>(null);
  const dragGroup = useRef<Map<string, { x: number; y: number }> | null>(null);

  // Rebuild screens when peers/status/arrangement change (only when not interacting).
  const prevKey = useRef('');
  const currentKey = [
    status?.machine_id,
    ...Array.from(peers.values()).map((p) => `${p.machine_id}:${p.connected}`),
    ...storeScreens.map((s) => `${s.machine_id}:${s.x}:${s.y}:${s.width}:${s.height}`),
  ].join(',');

  // Track which screen IDs exist — only recalculate viewBox when set changes.
  const prevScreenIds = useRef('');
  const currentScreenIds = [
    status?.machine_id,
    ...Array.from(peers.values()).map((p) => p.machine_id),
  ].sort().join(',');
  const screenSetChanged = currentScreenIds !== prevScreenIds.current;

  if (currentKey !== prevKey.current && !dragging && !resizing.current) {
    prevKey.current = currentKey;
    setLocalScreens(buildScreens());
  }

  // Only recalculate viewBox when the set of screens changes (peer added/removed),
  // not when screens are just repositioned. This prevents annoying re-centering.
  if (screenSetChanged) {
    prevScreenIds.current = currentScreenIds;
    lockedViewBox.current = null; // force recalc
  }

  const viewBox = lockedViewBox.current
    ? lockedViewBox.current
    : computeViewBox(screens, VIEWBOX_PADDING);

  const sendArrangement = useCallback(
    (updatedScreens: ScreenItem[]) => {
      const rects: ScreenRect[] = updatedScreens.map((s) => ({
        machine_id: s.machine_id,
        x: s.x,
        y: s.y,
        width: s.realWidth,
        height: s.realHeight,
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
      e.stopPropagation();
      const svg = svgRef.current;
      if (!svg) return;

      const screen = screens.find((s) => s.machine_id === machineId);
      if (!screen) return;

      mouseDownPos.current = { x: e.clientX, y: e.clientY };
      const pt = clientToSVG(svg, e.clientX, e.clientY);
      dragStartSVG.current = { x: pt.x - screen.x, y: pt.y - screen.y };
      lockedViewBox.current = computeViewBox(screens, VIEWBOX_PADDING);

      const groupIds = findConnectedGroup(screens, machineId, unlockedScreens);
      const origins = new Map<string, { x: number; y: number }>();
      for (const id of groupIds) {
        const s = screens.find((sc) => sc.machine_id === id);
        if (s) origins.set(id, { x: s.x, y: s.y });
      }
      dragGroup.current = origins;

      setDragging(machineId);
    },
    [screens, unlockedScreens]
  );

  const toggleLock = useCallback(
    (e: React.MouseEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const machineId = (e.currentTarget as SVGElement).getAttribute('data-machine-id');
      if (!machineId) return;
      setUnlockedScreens((prev) => {
        const next = new Set(prev);
        if (next.has(machineId)) {
          next.delete(machineId);
        } else {
          next.add(machineId);
        }
        return next;
      });
    },
    []
  );

  const handleResizeDown = useCallback(
    (e: React.MouseEvent, machineId: string) => {
      e.preventDefault();
      e.stopPropagation();
      const svg = svgRef.current;
      if (!svg) return;
      const screen = screens.find((s) => s.machine_id === machineId);
      if (!screen) return;

      const pt = clientToSVG(svg, e.clientX, e.clientY);
      lockedViewBox.current = computeViewBox(screens, VIEWBOX_PADDING);
      resizing.current = {
        machineId,
        startX: pt.x,
        startY: pt.y,
        startW: screen.width,
        startH: screen.height,
      };
      setLocalScreens((prev) => [...prev]);
    },
    [screens]
  );

  const handleMouseMove = useCallback(
    (e: React.MouseEvent) => {
      const svg = svgRef.current;
      if (!svg) return;

      if (resizing.current) {
        const r = resizing.current;
        const pt = clientToSVG(svg, e.clientX, e.clientY);
        const dx = pt.x - r.startX;
        const dy = pt.y - r.startY;
        const newW = Math.max(MIN_SCREEN_W, Math.round(r.startW + dx));
        const newH = Math.max(MIN_SCREEN_H, Math.round(r.startH + dy));

        setLocalScreens((prev) =>
          prev.map((s) =>
            s.machine_id === r.machineId ? { ...s, width: newW, height: newH } : s
          )
        );
        return;
      }

      if (!dragging || !dragGroup.current) return;
      const pt = clientToSVG(svg, e.clientX, e.clientY);
      const logicalX = Math.round(pt.x - dragStartSVG.current.x);
      const logicalY = Math.round(pt.y - dragStartSVG.current.y);

      const origin = dragGroup.current.get(dragging);
      if (!origin) return;
      const dx = logicalX - origin.x;
      const dy = logicalY - origin.y;

      const group = dragGroup.current;
      setLocalScreens((prev) =>
        prev.map((s) => {
          const memberOrigin = group.get(s.machine_id);
          if (memberOrigin) {
            return { ...s, x: memberOrigin.x + dx, y: memberOrigin.y + dy };
          }
          return s;
        })
      );
    },
    [dragging]
  );

  const handleMouseUp = useCallback((e: React.MouseEvent) => {
    if (resizing.current) {
      resizing.current = null;
      mouseDownPos.current = null;
      setLocalScreens((prev) => {
        sendArrangement(prev);
        // Update locked viewBox to fit new sizes without re-centering jump.
        lockedViewBox.current = computeViewBox(prev, VIEWBOX_PADDING);
        return prev;
      });
      return;
    }

    if (dragging) {
      // Detect click vs drag: < 5px movement = click
      const downPos = mouseDownPos.current;
      if (downPos) {
        const dx = e.clientX - downPos.x;
        const dy = e.clientY - downPos.y;
        const dist = Math.sqrt(dx * dx + dy * dy);
        if (dist < 5) {
          setSelectedDevice(dragging);
        }
      }
      mouseDownPos.current = null;

      setLocalScreens((prev) => {
        const snapped = snapGroupToEdges(prev, dragging, dragGroup.current);
        sendArrangement(snapped);
        // Keep viewBox locked to the post-snap layout.
        lockedViewBox.current = computeViewBox(snapped, VIEWBOX_PADDING);
        return snapped;
      });
      dragGroup.current = null;
      setDragging(null);
    }
  }, [dragging, sendArrangement, setSelectedDevice]);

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
  const cursorStyle = dragging ? 'grabbing' : resizing.current ? 'se-resize' : 'default';

  return (
    <svg
      ref={svgRef}
      className="screen-arrangement-svg"
      viewBox={viewBox}
      preserveAspectRatio="xMidYMid meet"
      style={{ cursor: cursorStyle }}
      onMouseMove={handleMouseMove}
      onMouseUp={handleMouseUp}
      onMouseLeave={handleMouseUp}
      onClick={(e) => { if (e.target === svgRef.current) setSelectedDevice(null); }}
    >
      {/* Edge indicators */}
      {edgeIndicators.map((ind) => (
        <line
          key={ind.key}
          x1={ind.x1} y1={ind.y1}
          x2={ind.x2} y2={ind.y2}
          className="svg-edge-indicator"
          strokeWidth={EDGE_THICKNESS}
        />
      ))}

      {/* Screen blocks */}
      {screens.map((screen) => {
        const cx = screen.x + screen.width / 2;
        const cy = screen.y + screen.height / 2;
        const isInGroup = dragging && dragGroup.current?.has(screen.machine_id);
        const isUnlocked = unlockedScreens.has(screen.machine_id);

        const isSelected = selectedDevice === screen.machine_id;
        const isFlashing = flashDevice === screen.machine_id;

        const rectClass = [
          'svg-screen-rect',
          screen.isLocal ? 'local' : '',
          !screen.connected ? 'offline' : '',
          isInGroup ? 'dragging' : '',
          isUnlocked ? 'unlocked' : '',
          isSelected ? 'selected' : '',
          isFlashing ? 'focus-flash' : '',
        ].filter(Boolean).join(' ');

        return (
          <g key={screen.machine_id} onMouseDown={(e) => handleMouseDown(e, screen.machine_id)}>
            <rect
              x={screen.x}
              y={screen.y}
              width={screen.width}
              height={screen.height}
              rx={30}
              className={rectClass}
            />
            {/* Lock toggle */}
            <text
              x={screen.x + 40}
              y={screen.y + 80}
              className="svg-lock-toggle"
              data-machine-id={screen.machine_id}
              onClick={toggleLock}
            >
              {isUnlocked ? '\u{1F513}' : '\u{1F512}'}
            </text>
            {/* Hostname */}
            <text x={cx} y={cy - 20} className="svg-screen-label" textAnchor="middle" dominantBaseline="middle">
              {screen.hostname}
            </text>
            {/* Dimensions */}
            <text x={cx} y={cy + FONT_LABEL / 2 + 10} className="svg-screen-dims" textAnchor="middle" dominantBaseline="middle">
              {screen.realWidth}x{screen.realHeight}
            </text>
            {/* Offline badge */}
            {!screen.connected && (
              <text x={cx} y={cy + FONT_LABEL / 2 + FONT_DIMS + 10} className="svg-screen-badge" textAnchor="middle" dominantBaseline="middle">
                OFFLINE
              </text>
            )}
          </g>
        );
      })}
    </svg>
  );
}

/** Snap the dragged group's edges to align with non-group screens' edges.
 *  Always snaps to the nearest edge — no threshold limit. Screens will
 *  always end up abutting another screen. */
function snapGroupToEdges(
  screens: ScreenItem[],
  draggedId: string,
  group: Map<string, { x: number; y: number }> | null
): ScreenItem[] {
  const groupIds = group ? new Set(group.keys()) : new Set([draggedId]);
  const groupScreens = screens.filter((s) => groupIds.has(s.machine_id));
  const otherScreens = screens.filter((s) => !groupIds.has(s.machine_id));

  if (groupScreens.length === 0 || otherScreens.length === 0) return screens;

  let bestDx = 0;
  let bestDy = 0;
  let bestDistX = Infinity;
  let bestDistY = Infinity;

  for (const member of groupScreens) {
    const mRight = member.x + member.width;
    const mBottom = member.y + member.height;

    for (const other of otherScreens) {
      const oRight = other.x + other.width;
      const oBottom = other.y + other.height;

      // X-axis snaps: left-to-right, right-to-left, left-to-left, right-to-right
      const xSnaps = [
        { dist: Math.abs(member.x - oRight), dx: oRight - member.x },
        { dist: Math.abs(mRight - other.x), dx: other.x - mRight },
        { dist: Math.abs(member.x - other.x), dx: other.x - member.x },
        { dist: Math.abs(mRight - oRight), dx: oRight - mRight },
      ];
      for (const snap of xSnaps) {
        if (snap.dist < bestDistX) {
          bestDistX = snap.dist;
          bestDx = snap.dx;
        }
      }

      // Y-axis snaps: top-to-bottom, bottom-to-top, top-to-top, bottom-to-bottom
      const ySnaps = [
        { dist: Math.abs(member.y - oBottom), dy: oBottom - member.y },
        { dist: Math.abs(mBottom - other.y), dy: other.y - mBottom },
        { dist: Math.abs(member.y - other.y), dy: other.y - member.y },
        { dist: Math.abs(mBottom - oBottom), dy: oBottom - mBottom },
      ];
      for (const snap of ySnaps) {
        if (snap.dist < bestDistY) {
          bestDistY = snap.dist;
          bestDy = snap.dy;
        }
      }
    }
  }

  if (bestDx === 0 && bestDy === 0) return screens;

  return screens.map((s) =>
    groupIds.has(s.machine_id) ? { ...s, x: s.x + bestDx, y: s.y + bestDy } : s
  );
}
