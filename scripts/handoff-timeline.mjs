#!/usr/bin/env node
// Merge timing marks (`stage=` lines) from several machines' logs into one timeline
// per screen crossing, in milliseconds from the moment the edge was hit.
//
//   node scripts/handoff-timeline.mjs desktop=/path/desktop.log laptop=/path/laptop.log
//
// Each log is the app's unified log (or the daemon's). Marks are written by
// daemon/src/timing.rs. A target's times are moved onto the controller's clock
// using the offset it logged with `enter_handled` (heartbeat estimate, ± a few
// ms), so cross-machine stages carry that uncertainty; same-machine stages are
// exact to the microsecond.
import { readFileSync } from 'node:fs';

const START = new Set(['edge_hit', 'remote_exit']);
const TARGET_STAGES = ['enter_read', 'enter_handled', 'cursor_placed', 'cursor_visible', 'flash_start', 'first_move_applied'];
const WINDOW_US = 2_000_000;

const marks = [];
for (const arg of process.argv.slice(2)) {
  const [machine, file] = arg.split('=');
  for (const raw of readFileSync(file, 'utf8').split('\n')) {
    const line = raw.replace(/\x1b\[[0-9;]*m/g, '');
    const m = line.match(/t_us=(\d+) stage=(\S+)\s*(.*)$/);
    if (!m) continue;
    const detail = Object.fromEntries(
      [...m[3].matchAll(/(\w+)=(\S+)/g)].map(([, k, v]) => [k, v]),
    );
    marks.push({ machine, t: Number(m[1]), stage: m[2], detail });
  }
}
marks.sort((a, b) => a.t - b.t);

const fmt = (us) => (us / 1000).toFixed(1).padStart(7);
let n = 0;
for (const start of marks.filter((m) => START.has(m.stage))) {
  const home = start.detail.to === 'local';
  const target = home ? start.machine : null;
  const rows = [[start.machine, start.stage, 0, start.detail.to ?? '']];

  // Controller-side marks for this crossing.
  for (const s of home ? [] : ['enter_queued', 'enter_written']) {
    const m = marks.find((x) => x.machine === start.machine && x.stage === s
      && x.t >= start.t && x.t - start.t < WINDOW_US);
    if (m) rows.push([m.machine, s, m.t - start.t, m.detail.bulk_waiting ? `bulk_waiting=${m.detail.bulk_waiting}` : '']);
  }

  // Target-side marks: the next of each stage, on the target (or home) machine.
  let offsetMs = 0;
  let where = target;
  if (!home) {
    const handled = marks.find((x) => x.stage === 'enter_handled' && x.machine !== start.machine
      && x.t > start.t - WINDOW_US && x.t - start.t < WINDOW_US);
    if (handled) {
      where = handled.machine;
      offsetMs = Number(handled.detail.peer_clock_offset_ms) || 0;
    }
  }
  if (where) {
    // Each stage independently: the first one after this crossing began (the
    // target's clock may lag the estimate slightly, hence the small allowance).
    // Stages are listed in time order, whatever order they happened in.
    const from = start.t - (home ? 0 : 20_000);
    const found = [];
    for (const s of TARGET_STAGES) {
      const m = marks.find((x) => x.machine === where && x.stage === s
        && x.t + offsetMs * 1000 >= from && x.t + offsetMs * 1000 - start.t < 1_000_000);
      if (!m) continue;
      found.push([m.machine, s, m.t + offsetMs * 1000 - start.t, Object.entries(m.detail).map(([k, v]) => `${k}=${v}`).join(' ')]);
    }
    rows.push(...found.sort((a, b) => a[2] - b[2]));
  }

  // Clipboard traffic that was in flight around this crossing.
  const clip = marks.filter((x) => x.stage.startsWith('clipboard_')
    && x.t > start.t - 3_000_000 && x.t - start.t < WINDOW_US);

  n += 1;
  const when = new Date(start.t / 1000).toISOString().slice(11, 23);
  console.log(`\n#${n}  ${when}  ${start.machine} → ${home ? `${start.machine} (home)` : where ?? start.detail.to}` +
    (offsetMs ? `   (target clock offset ${offsetMs} ms)` : ''));
  for (const [machine, stage, dt, note] of rows) {
    console.log(`  ${fmt(dt)} ms  ${machine.padEnd(12)} ${stage.padEnd(15)} ${note}`);
  }
  for (const c of clip) {
    console.log(`  ${fmt(c.t - start.t)} ms  ${c.machine.padEnd(12)} ${c.stage.padEnd(15)} ${Object.entries(c.detail).map(([k, v]) => `${k}=${v}`).join(' ')}`);
  }
}
if (n === 0) console.log('No handoff marks found.');
