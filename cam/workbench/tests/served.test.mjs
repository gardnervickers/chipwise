// Every file the workbench loads is one the server serves. The server
// embeds a fixed list (workbench_assets! in chipwise-cam-server's
// workbench.rs); a module imported but missing from it is a 404 at load,
// and the whole workbench fails to start. This walks the imports from
// index.html, so it fails in seconds, before any landing.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join, normalize, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const server = readFileSync(join(root, '../../crates/chipwise-cam-server/src/workbench.rs'), 'utf8');
// Files the workbench loads that the server need not serve (none yet).
const unserved = JSON.parse(readFileSync(join(root, 'tests/unserved.allow.json'), 'utf8'));

function served() {
  const block = server.slice(server.indexOf('workbench_assets!('));
  return new Set([...block.slice(0, block.indexOf(');')).matchAll(/"([^"]+)"/g)].map((m) => m[1]));
}

// The files a page loads: index.html's scripts, stylesheets and import map,
// then every relative static or dynamic import, followed through.
function loaded() {
  const html = readFileSync(join(root, 'index.html'), 'utf8');
  const seen = new Set();
  const queue = [...html.matchAll(/(?:src|href)="\.\/([^"]+)"/g), ...html.matchAll(/"\.\/([^"]+\.js)"/g)].map((m) => m[1]);
  while (queue.length) {
    const file = queue.pop();
    if (seen.has(file)) continue;
    seen.add(file);
    if (!file.endsWith('.js')) continue;
    const source = readFileSync(join(root, file), 'utf8');
    for (const [, spec] of source.matchAll(/(?:from|import)\s*\(?\s*['"](\.{1,2}\/[^'"]+)['"]/g)) {
      queue.push(relative(root, normalize(join(root, dirname(file), spec))).replaceAll('\\', '/'));
    }
  }
  return [...seen].sort();
}

test('every file the workbench loads is in the server\'s asset list', () => {
  const list = served();
  const files = loaded();
  assert.ok(files.includes('main.js') && files.includes('contracts/manifest.js'), files.join(' '));
  assert.deepEqual(files.filter((f) => !list.has(f) && !unserved.includes(f)), []);
});
