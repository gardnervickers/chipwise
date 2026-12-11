// Every file the workbench page loads is one the server serves. The server
// embeds a fixed list (workbench_assets! in chipwise-cam-server's
// workbench.rs) plus the bundle esbuild makes (app.js, app.css); a file the
// page asks for that is missing from it is a 404 at load, and the whole
// workbench fails to start. This reads the page and the bundle's one
// outside import, so it fails in seconds, before any landing.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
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

// Files the bundled code loads at run time by URL, such as a Worker's
// script: `new URL('./x.js', import.meta.url)`. In the bundle import.meta.url
// is app.js, at the root, so the path is read from there.
function runtime() {
  const out = [];
  (function walk(dir) {
    for (const name of readdirSync(dir)) {
      const path = join(dir, name);
      if (['npm', 'node_modules', 'vendor', 'tests'].includes(name)) continue;
      if (statSync(path).isDirectory()) walk(path);
      else if (/\.(js|ts|tsx)$/.test(name)) {
        for (const [, url] of readFileSync(path, 'utf8').matchAll(/new URL\(\s*['"]\.\/([^'"]+)['"]\s*,\s*import\.meta\.url/g)) out.push(url);
      }
    }
  })(root);
  return out;
}

// The page's scripts, stylesheets, fonts and import map, the files the
// bundle leaves outside itself (esbuild --external), which it imports by
// path, and the files it loads by URL.
function loaded() {
  const html = readFileSync(join(root, 'index.html'), 'utf8');
  const files = [...html.matchAll(/(?:src|href)="\.\/([^"]+)"/g), ...html.matchAll(/"\.\/([^"]+\.js)"/g), ...html.matchAll(/url\(\.\/([^)]+)\)/g)].map((m) => m[1]);
  const external = [...build.matchAll(/"--external:\.\/([^"]+)"/g)].map((m) => m[1]);
  return [...new Set([...files, ...external, ...runtime()])].sort();
}

test('every file the workbench page loads is in the server\'s asset list', () => {
  const list = served();
  const files = loaded();
  assert.ok(files.includes('app.js') && files.includes('app.css') && files.includes('vendor/three.module.min.js') && files.includes('sim.js'), files.join(' '));
  assert.deepEqual(files.filter((f) => !list.has(f)), []);
});
