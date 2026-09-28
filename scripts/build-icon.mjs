#!/usr/bin/env node
// Install the OpenKB-KVM app icon from the brand library.
//
// The icon is `mark-connected` from openkb-logo (vendored at vendor/brand): the
// OpenKB mark with a node on each outer tip, linked — one pointer spanning
// several machines. The library generates every size and format from its
// geometry, including the reduced form it switches to below its computed detail
// floor (openkb-logo ADR-0013). This script only copies; nothing is drawn here
// (ADR 0009, superseding ADR 0008).
//
// Output (committed, so a checkout needs no submodule to run or package):
//   ui/build/icon.svg          full master
//   ui/build/icon-small.svg    reduced master (small sizes)
//   ui/build/icon.png          1024 px — electron-builder's default source
//   ui/build/icons/<n>.png     Linux icon set; dev window/dock icon
//   ui/build/icon.icns         macOS
//   ui/build/icon.ico          Windows
//
// Run after `git submodule update --init vendor/brand` (or --remote to take a
// newer brand): node scripts/build-icon.mjs

import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const ROOT = join(dirname(fileURLToPath(import.meta.url)), '..');
const BRAND = join(ROOT, 'vendor/brand');
const VARIANT = 'mark-connected';
const OUT = join(ROOT, 'ui/build');

const manifestPath = join(BRAND, 'dist/index.json');
if (!existsSync(manifestPath)) {
  console.error('vendor/brand is empty — run: git submodule update --init vendor/brand');
  process.exit(1);
}
const entry = JSON.parse(readFileSync(manifestPath, 'utf8')).variants[VARIANT];
if (!entry) {
  console.error(`vendor/brand has no ${VARIANT} — update it: git submodule update --remote vendor/brand`);
  process.exit(1);
}

const from = (p) => join(BRAND, p);
const copy = (src, dst) => copyFileSync(from(src), join(OUT, dst));

rmSync(join(OUT, 'icons'), { recursive: true, force: true });
mkdirSync(join(OUT, 'icons'), { recursive: true });

copy(entry.svg, 'icon.svg');
copy(entry.svgReduced, 'icon-small.svg');
for (const [px, p] of Object.entries(entry.png)) copy(p, join('icons', `${px}.png`));
copy(entry.png[1024], 'icon.png');
copy(entry.icns, 'icon.icns');
copy(entry.ico, 'icon.ico');

console.log(`${VARIANT} from vendor/brand @ ${readdirSync(join(OUT, 'icons')).length} sizes ` +
  `(reduced below ${entry.reducedBelowPx} px) → ui/build/`);
