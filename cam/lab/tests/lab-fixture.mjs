import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { machineCases } from './lab-machine.mjs';

// Build from the same native case registry as the live server. No saved
// render input can drift apart from the current cutter or machine schema.
export async function exportCases(root, machine) {
  const ids = machine ? [...machineCases.keys()] : [
    'coupon/helical-groove/ball4', 'coupon/pocket-box/flat6', 'coupon/sphere-cap/ball6',
  ];
  const metrics = resolve(root, 'empty-metrics');
  await mkdir(metrics);
  execFileSync('cargo', ['run', '--locked', '--profile', 'quick', '-p', 'chipwise-camcheck',
    '--', 'lab', '--out', root, '--tier', 'fast', ...ids.flatMap(id => ['--case', id])], {
    cwd: fileURLToPath(new URL('../../../', import.meta.url)),
    env: {...process.env, CHIPWISE_LAB_METRICS:metrics},
    stdio:'inherit',
  });
  if (!machine) await addComparison(root);
}

// Exercise the optional comparison on a fresh, private export only.
async function addComparison(root) {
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
}
