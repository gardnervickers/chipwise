import assert from 'node:assert/strict';
import { readFile, readdir, stat, writeFile } from 'node:fs/promises';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

// Run after exporting the registry with chipwise-camcheck lab --tier fast.
const root = resolve(process.argv[2] || resolve(dirname(fileURLToPath(import.meta.url)), 'lab-fixtures'));
const pocket = 'coupon/pocket-box/flat6';
const path = resolve(root, 'cases', pocket);
const bundlePath = resolve(path, 'case.json');
const bundle = JSON.parse(await readFile(bundlePath, 'utf8'));
const { report: { metrics } } = JSON.parse(await readFile(resolve(path, 'report.json'), 'utf8'));
const { poses, source, sources } = bundle.timeline;
const positions = [];
for (let i = 0; i < source.length && positions.length < 64 * 6; i++) {
  if (sources[source[i]].kind !== 'cut') continue;
  const at = i * 12;
  positions.push(poses[at], poses[at + 1] + 0.8, poses[at + 2] + 0.4,
    poses[at + 6], poses[at + 7] + 0.8, poses[at + 8] + 0.4);
}
assert(positions.length > 0, 'Fixture needs reference cutting segments');
bundle.comparison = {
  toolpath: { positions },
  metrics: [
    { metric: 'Cycle time', unit: 's', lab: metrics.cycle_time_s, reference: metrics.cycle_time_s * 1.1 },
    { metric: 'Leftover', unit: 'mm', lab: metrics.leftover_max_mm, reference: metrics.leftover_max_mm + 0.04 },
    { metric: 'Gouge', unit: 'mm', lab: metrics.gouge_max_mm, reference: metrics.gouge_max_mm + 0.01 },
    { metric: 'Collisions', unit: 'count', lab: metrics.collisions.length, reference: 1 },
  ],
};
await writeFile(bundlePath, JSON.stringify(bundle) + '\n');

const files = await readdir(root, { recursive: true, withFileTypes: true });
const sizes = await Promise.all(files.filter((entry) => entry.isFile())
  .map(async (entry) => (await stat(resolve(entry.parentPath, entry.name))).size));
const total = sizes.reduce((sum, size) => sum + size, 0);
assert(total <= 2 * 1024 * 1024, `Lab fixture exceeds 2 MiB (${total} bytes)`);
console.log(`Lab fixture with synthetic comparison: ${total} bytes`);
