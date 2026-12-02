import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { readFileSync, readdirSync } from 'node:fs';
import test from 'node:test';

const ui = new URL('../', import.meta.url);
const fixture = (name) => JSON.parse(readFileSync(new URL(`./fixtures/${name}.json`, import.meta.url), 'utf8'));
const catalog = fixture('operation-kinds');
const modules = readdirSync(ui).filter((file) => file.endsWith('.js')).sort();

// Use the Acorn bundled with the project's Node in a child process so these
// source guards work in a clean checkout without installing browser test packages.
// Parsing keeps strings inside template expressions and ignores comments, regular
// expressions, and quoted HTML attributes inside larger strings.
const literals = JSON.parse(execFileSync(process.execPath, ['--expose-internals', '-e', `
  const { readFileSync } = require('node:fs');
  const { parse, tokTypes } = require('internal/deps/acorn/acorn/dist/acorn');
  const result = {};
  for (const file of process.argv.slice(1)) {
    const tokens = [];
    parse(readFileSync(file, 'utf8'), { sourceType: 'module', ecmaVersion: 'latest', onToken: tokens });
    result[file] = tokens.filter(({type}, i) => type === tokTypes.string ||
      type === tokTypes.template && tokens[i - 1].type === tokTypes.backQuote && tokens[i + 1].type === tokTypes.backQuote
    ).map(({value}) => value);
  }
  process.stdout.write(JSON.stringify(result));
`, ...modules], { cwd: ui, encoding: 'utf8' }));

function checkAllowances(actual, allowed) {
  const differences = [];
  for (const key of new Set([...actual.keys(), ...allowed.keys()])) {
    const count = actual.get(key) ?? 0;
    const limit = allowed.get(key) ?? 0;
    if (count > limit) differences.push(`${key}: ${count} occurrences, ${limit} allowed`);
    if (count < limit) differences.push(`${key}: ${count} occurrences, ${limit} allowed; shrink the allowlist`);
  }
  assert.equal(differences.length, 0, differences.join('\n'));
}

test('operation parameter renderers keep documented exceptions for literal setting keys', () => {
  const keys = new Set(catalog.flatMap(({schema}) => schema.fields.flatMap(({key, native}) => native ? [key, native] : [key])));
  const actual = new Map();
  // These existing modules handle transport, logging, setup/tool configuration,
  // simulation, page views and state storage. Future UI modules are checked by default.
  const otherModules = new Set(['api.js', 'event-log.js', 'setup.js', 'simulation.js', 'views.js', 'workbench.js']);
  for (const file of modules.filter((file) => !otherModules.has(file))) {
    for (const literal of literals[file]) {
      if (!keys.has(literal)) continue;
      const key = `cam/web-next/${file} "${literal}"`;
      actual.set(key, (actual.get(key) ?? 0) + 1);
    }
  }
  const allowed = new Map();
  for (const {file, literal, count, reason} of fixture('operation-setting-literals.allow')) {
    const key = `${file} "${literal}"`;
    assert.ok(Number.isInteger(count) && count > 0 && reason?.trim(), `Missing count or reason for ${key}`);
    assert.ok(!allowed.has(key), `Duplicate allowance for ${key}`);
    allowed.set(key, count);
  }
  checkAllowances(actual, allowed);
});

test('operation-kind literals outside strategy modules stay within their file allowances', () => {
  const kinds = new Set(catalog.flatMap(({id, nativeKind}) => [id, nativeKind]));
  const actual = new Map();
  for (const file of modules) {
    const count = literals[file].filter((literal) => kinds.has(literal)).length;
    if (count) actual.set(`cam/web-next/${file}`, count);
  }
  const allowed = new Map(Object.entries(fixture('operation-kind-literals.allow')));
  for (const [file, count] of allowed) assert.ok(Number.isInteger(count) && count > 0, `Invalid allowance for ${file}`);
  checkAllowances(actual, allowed);
});
