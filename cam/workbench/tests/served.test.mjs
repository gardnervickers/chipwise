// Every file the workbench page loads is one the server serves. The server
// embeds a fixed list (workbench_assets! in chipwise-cam-server's
// workbench.rs) plus the bundle esbuild makes (app.js, app.css); a file the
// page asks for that is missing from it is a 404 at load, and the whole
// workbench fails to start. This reads the page and the bundle's one
// outside import, so it fails in seconds, before any landing.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const server = readFileSync(join(root, '../../crates/chipwise-cam-server/src/workbench.rs'), 'utf8');
const build = readFileSync(join(root, '../../crates/chipwise-cam-server/build.rs'), 'utf8');

function served() {
  const block = server.slice(server.indexOf('workbench_assets!('));
  const listed = [...block.slice(0, block.indexOf(');')).matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  return new Set([...listed, 'app.js', 'app.css']);
}

// The page's scripts, stylesheets, fonts and import map, and the files the
// bundle leaves outside itself (esbuild --external), which it imports by path.
function loaded() {
  const html = readFileSync(join(root, 'index.html'), 'utf8');
  const files = [...html.matchAll(/(?:src|href)="\.\/([^"]+)"/g), ...html.matchAll(/"\.\/([^"]+\.js)"/g), ...html.matchAll(/url\(\.\/([^)]+)\)/g)].map((m) => m[1]);
  const external = [...build.matchAll(/"--external:\.\/([^"]+)"/g)].map((m) => m[1]);
  return [...new Set([...files, ...external])].sort();
}

test('every file the workbench page loads is in the server\'s asset list', () => {
  const list = served();
  const files = loaded();
  assert.ok(files.includes('app.js') && files.includes('app.css') && files.includes('vendor/three.module.min.js'), files.join(' '));
  assert.deepEqual(files.filter((f) => !list.has(f)), []);
});
