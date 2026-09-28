#!/usr/bin/env node
// Build the OpenKB-KVM app icon from the brand master geometry.
//
// The icon is the OpenKB mark with a node on each of its three outer tips —
// the two wing ends and the tail — joined by a link arc beneath it: one pointer
// spanning several machines. It is GENERATED from vendor/brand/src/geometry.mjs,
// never traced, so it cannot drift from the mark (the brand repo's rule; see
// its ADR-0006/0007 and this repo's ADR 0008).
//
// Output (committed, so a checkout needs no submodule or tools to run the app):
//   ui/build/icon.svg        master (32 px and up)
//   ui/build/icon-small.svg  simplified master for 16–24 px
//   ui/build/icon.png        1024 px — electron-builder's Linux/default source
//   ui/build/icons/<n>.png   16…1024 px — Linux icon set, dev window/dock icon
//   ui/build/icon.icns       macOS
//   ui/build/icon.ico        Windows
//
// Requires: rsvg-convert (librsvg), magick (ImageMagick); iconutil on macOS.
// Run: node scripts/build-icon.mjs

import { execFileSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const GEOMETRY = join(ROOT, 'vendor/brand/src/geometry.mjs');
if (!existsSync(GEOMETRY)) {
  console.error('vendor/brand is empty — run: git submodule update --init --recursive');
  process.exit(1);
}
const { GROUND, PATHS, STROKE_WIDTH } = await import(GEOMETRY);
const { palette } = await import(join(ROOT, 'vendor/brand/brand.config.mjs'));

const OUT = join(ROOT, 'ui/build');
const SIZES = [16, 32, 48, 64, 128, 256, 512, 1024];

const GREEN = palette.brand;
const GROUND_FILL = palette.ink;
const TILE = '#1a1d21';

// Place the mark: its own 1024 space, scaled about its visual centre.
const SCALE = 0.7;
const CX = 512, CY = 505;          // where the mark's centre lands on the tile
const MX = 512, MY = 490;          // the mark's own visual centre
const place = (x, y) => [CX + (x - MX) * SCALE, CY + (y - MY) * SCALE];

// The three outer tips — endpoints of the outline and tail paths.
const [lx, ly] = place(50, 535);
const [rx, ry] = place(974, 535);
const [tx, ty] = place(512, 921);

const f = (n) => Math.round(n * 10) / 10;
const nodes = (r, ring) => [[lx, ly], [rx, ry], [tx, ty]]
  .map(([x, y]) => `<circle cx="${f(x)}" cy="${f(y)}" r="${r}" fill="${GREEN}" stroke="${TILE}" stroke-width="${ring}"/>`)
  .join('\n  ');

// Below 32 px the mark's 31-unit stroke lands sub-pixel and the strokes blur
// into one smear. Following the brand's rule (openkb-logo ADR-0011: drop
// detail rather than fake it), small sizes draw the mark as its solid
// silhouette — the GROUND outline filled green — with the three nodes kept.
const SMALL_MAX = 24;
const svgSmall = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <rect x="40" y="40" width="944" height="944" rx="210" fill="${TILE}"/>
  <g transform="translate(${CX},${CY}) scale(${SCALE}) translate(${-MX},${-MY})">
    <path d="${GROUND}" fill="${GREEN}"/>
  </g>
  ${nodes(78, 40)}
</svg>
`;
const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1024 1024">
  <rect x="40" y="40" width="944" height="944" rx="210" fill="${TILE}"/>
  <path d="M${f(lx)},${f(ly)} Q512,${f(ty + 250)} ${f(rx)},${f(ry)}" fill="none" stroke="${GREEN}" stroke-opacity="0.5" stroke-width="22" stroke-linecap="round"/>
  <g transform="translate(${CX},${CY}) scale(${SCALE}) translate(${-MX},${-MY})">
    <path d="${GROUND}" fill="${GROUND_FILL}"/>
    ${Object.values(PATHS)
      .map((d) => `<path d="${d}" fill="none" stroke="${GREEN}" stroke-width="${STROKE_WIDTH}" stroke-linecap="round" stroke-linejoin="round"/>`)
      .join('\n    ')}
  </g>
  ${nodes(52, 18)}
</svg>
`;

const run = (cmd, args) => execFileSync(cmd, args, { stdio: ['ignore', 'ignore', 'inherit'] });

mkdirSync(join(OUT, 'icons'), { recursive: true });
writeFileSync(join(OUT, 'icon.svg'), svg);
writeFileSync(join(OUT, 'icon-small.svg'), svgSmall);
console.log('[1/4] icon.svg, icon-small.svg');

const srcFor = (s) => join(OUT, s <= SMALL_MAX ? 'icon-small.svg' : 'icon.svg');
for (const s of SIZES) {
  run('rsvg-convert', ['-w', String(s), '-h', String(s), srcFor(s), '-o', join(OUT, 'icons', `${s}.png`)]);
}
run('rsvg-convert', ['-w', '1024', '-h', '1024', join(OUT, 'icon.svg'), '-o', join(OUT, 'icon.png')]);
console.log(`[2/4] png ${SIZES.join('/')}`);

run('magick', [16, 32, 48, 64, 128, 256].map((s) => join(OUT, 'icons', `${s}.png`)).concat(join(OUT, 'icon.ico')));
console.log('[3/4] icon.ico');

if (process.platform === 'darwin') {
  const tmp = mkdtempSync(join(tmpdir(), 'okb-icon-'));
  const set = join(tmp, 'icon.iconset');
  mkdirSync(set);
  for (const s of [16, 32, 128, 256, 512]) {
    run('rsvg-convert', ['-w', String(s), '-h', String(s), srcFor(s), '-o', join(set, `icon_${s}x${s}.png`)]);
    run('rsvg-convert', ['-w', String(s * 2), '-h', String(s * 2), srcFor(s * 2), '-o', join(set, `icon_${s}x${s}@2x.png`)]);
  }
  run('iconutil', ['-c', 'icns', set, '-o', join(OUT, 'icon.icns')]);
  rmSync(tmp, { recursive: true, force: true });
  console.log('[4/4] icon.icns');
} else {
  console.log('[4/4] icon.icns skipped (needs macOS iconutil) — existing file kept');
}
