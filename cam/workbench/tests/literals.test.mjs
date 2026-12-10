// Source guards: the workbench draws what the manifest describes, so string
// literals that name a toolpath kind or a toolpath setting key would mean a
// renderer that knows about one kind. Kind ids are never allowed; setting
// keys only where an allowance below says why.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import { dirname, join, relative } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';

const root = join(dirname(fileURLToPath(import.meta.url)), '..');
const repo = join(root, '../..');
// The server's operation catalog, captured as a test fixture.
const catalogPath = ['crates/chipwise-cam-server/tests/fixtures/operation-kinds.json', 'cam/web-next/tests/fixtures/operation-kinds.json']
  .map((p) => join(repo, p)).find(existsSync);
const catalog = JSON.parse(readFileSync(catalogPath, 'utf8'));

const modules = [];
(function walk(dir) {
  for (const name of readdirSync(dir).sort()) {
    const path = join(dir, name);
    if (['vendor', 'npm', 'tests', 'node_modules'].includes(name)) continue;
    if (statSync(path).isDirectory()) walk(path);
    else if (/\.(js|ts|tsx)$/.test(name)) modules.push(path);
  }
})(root);

// TypeScript is read as the JavaScript esbuild (from the dev shell) makes of
// it: types gone, JSX as calls, every string literal where it was.
const sources = Object.fromEntries(modules.map((file) => [file, file.endsWith('.js') ? readFileSync(file, 'utf8')
  : execFileSync('esbuild', [file, '--format=esm', '--jsx=automatic', '--jsx-import-source=preact', '--log-level=error'], {encoding:'utf8'})]));

// Node's bundled Acorn reads string and plain template tokens, so comments,
// regular expressions and words inside longer strings do not count.
const literals = JSON.parse(execFileSync(process.execPath, ['--expose-internals', '-e', `
  const { readFileSync } = require('node:fs');
  const { parse, tokTypes } = require('internal/deps/acorn/acorn/dist/acorn');
  const sources = JSON.parse(readFileSync(0, 'utf8'));
  const result = {};
  for (const [file, source] of Object.entries(sources)) {
    const tokens = [];
    parse(source, { sourceType: 'module', ecmaVersion: 'latest', onToken: tokens });
    result[file] = tokens.filter(({type}, i) => type === tokTypes.string ||
      type === tokTypes.template && tokens[i - 1].type === tokTypes.backQuote && tokens[i + 1].type === tokTypes.backQuote
    ).map(({value}) => value);
  }
  process.stdout.write(JSON.stringify(result));
`], { encoding: 'utf8', input: JSON.stringify(sources), maxBuffer: 1 << 26 }));

const count = (wanted) => {
  const out = new Map();
  for (const file of modules) for (const literal of literals[file]) {
    if (!wanted.has(literal)) continue;
    const key = `${relative(root, file)} "${literal}"`;
    out.set(key, (out.get(key) ?? 0) + 1);
  }
  return out;
};

test('workbench sources name no toolpath kind', () => {
  const kinds = new Set(catalog.flatMap(({id, nativeKind}) => [id, nativeKind]).filter(Boolean));
  assert.deepEqual([...count(kinds).keys()], []);
});

test('toolpath setting keys appear only where an allowance says why', () => {
  const keys = new Set(catalog.flatMap(({schema}) => schema.fields.flatMap(({key, native}) => native ? [key, native] : [key])));
  const actual = count(keys);
  const allowed = new Map();
  for (const {file, literal, count: n, reason} of JSON.parse(readFileSync(join(root, 'tests/fixtures/setting-literals.allow.json'), 'utf8'))) {
    const key = `${file} "${literal}"`;
    assert.ok(Number.isInteger(n) && n > 0 && reason?.trim(), `Missing count or reason for ${key}`);
    assert.ok(!allowed.has(key), `Duplicate allowance for ${key}`);
    allowed.set(key, n);
  }
  const differences = [];
  for (const key of new Set([...actual.keys(), ...allowed.keys()])) {
    const n = actual.get(key) ?? 0, limit = allowed.get(key) ?? 0;
    if (n > limit) differences.push(`${key}: ${n} occurrences, ${limit} allowed`);
    if (n < limit) differences.push(`${key}: ${n} occurrences, ${limit} allowed; shrink the allowlist`);
  }
  assert.equal(differences.length, 0, differences.join('\n'));
});
