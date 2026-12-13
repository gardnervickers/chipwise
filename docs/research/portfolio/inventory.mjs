// Run from the repository root with Node 24 or newer.
import { strict as assert } from 'node:assert';
import { readFileSync } from 'node:fs';
import { Manifest } from '../../../cam/workbench/contracts/manifest.js';
import { adderModel } from '../../../cam/workbench/contracts/adder.js';

const [manifestFile, sourceRevision, binarySha256, format = '--json'] = process.argv.slice(2);
assert(manifestFile && /^[a-f0-9]{40}$/.test(sourceRevision) && /^[a-f0-9]{64}$/.test(binarySha256),
  'usage: node docs/research/portfolio/inventory.mjs MANIFEST SOURCE_REVISION BINARY_SHA256 [--json|--fields]');
assert(['--json', '--fields'].includes(format), `unknown output format ${format}`);
const data = JSON.parse(readFileSync(manifestFile));
const manifest = new Manifest(data);
assert.equal(data.version, 1);

const kindSource = readFileSync('crates/chipwise-cam/src/engine/spec/kind.rs', 'utf8');
const declaration = kindSource.match(/^op_kinds! \{\n([\s\S]+?)^\}/m)?.[1];
assert(declaration, 'native operation declaration not found');
const registered = [...declaration.matchAll(/^\s+\w+ = "([^"]+)",$/gm)].map(match => match[1]);
assert.equal(registered.length, declaration.trim().split('\n').length);
assert.equal(manifest.kinds.size, data.toolpathKinds.length);
for (const kind of data.toolpathKinds) assert(registered.includes(kind.nativeKind), kind.nativeKind);

const setup = { id: 'audit', ops: [] };
const pickerFor = (rotaryAxes, rigidTap) => {
  const job = { setups: [setup], rotaryAxes, rigidTap };
  return new Map(adderModel({ manifest, job, setup, features: [], view: 'all', lab: true })
    .commands.flatMap(command => command.rows.map(row => [row.kind.id, row])));
};
const scenarios = [
  [[], true], [[], false], [['A'], true], [['A'], false], [['A', 'C'], true], [['A', 'C'], false],
];
const picker = scenarios.map(([axes, tap]) => pickerFor(axes, tap));
const rows = picker[0];
const authored = new Map(data.commands.flatMap(command =>
  command.methods.map(method => [method.kind, method])));

const definitions = [];
const definitionIndex = new Map();
function intern(field) {
  const encoded = JSON.stringify(field);
  const existing = definitionIndex.get(encoded);
  if (existing !== undefined) return existing;
  const index = definitions.length;
  definitions.push(field);
  definitionIndex.set(encoded, index);
  return index;
}

const kinds = data.toolpathKinds.map(({ schema, ...kind }) => {
  const { fields, ...constraints } = schema;
  const declared = authored.get(kind.id);
  const pickerStatus = rows.has(kind.id) ? 'listed' : declared ? 'suppressed' : 'no_authored_row';
  return { ...kind, pickerStatus, schema: { ...constraints, fields: fields.map(intern) } };
});
const allFields = data.toolpathKinds.flatMap(kind => kind.schema.fields);
const fieldCounts = {
  total: allFields.length,
  hidden: allFields.filter(field => field.tier === 'hidden').length,
  conditional: allFields.filter(field => field.tier !== 'hidden' && field.visibleWhen).length,
  editableVisible: allFields.filter(field => field.tier !== 'hidden' && field.editable).length,
  readOnlyVisible: allFields.filter(field => field.tier !== 'hidden' && !field.editable).length,
  distinctDefinitions: definitions.length,
};
const shared = {};
for (const field of allFields) {
  if (field.tier !== 'hidden') shared[field.key] = (shared[field.key] ?? 0) + 1;
}
const inventory = {
  sourceRevision, binarySha256, manifestVersion: data.version,
  counts: {
    registeredNativeKinds: registered.length, manifestKinds: kinds.length,
    commands: data.commands.length,
    authoredMethods: data.commands.reduce((total, command) => total + command.methods.length, 0),
    listedPickerRows: rows.size, recipes: data.recipes.length, fields: fieldCounts,
  },
  nativeKinds: registered.map(id => ({
    id, clients: kinds.filter(kind => kind.nativeKind === id).map(kind => kind.id),
  })),
  machinePicker: scenarios.map(([rotaryAxes, rigidTap], index) => ({
    rotaryAxes, rigidTap,
    denied: Object.fromEntries([...picker[index]].filter(([, row]) => !row.available)
      .map(([kind, row]) => [kind, row.why])),
  })),
  commands: data.commands,
  recipes: data.recipes,
  routes: { operation: data.operationRoute, setup: data.setupRoute },
  featureKinds: data.featureKinds,
  entityKinds: data.entityKinds,
  sharedVisibleFieldCounts: Object.fromEntries(Object.entries(shared)
    .filter(([, count]) => count > 1).sort(([a], [b]) => a.localeCompare(b, 'en'))),
  toolpathKinds: kinds,
  fieldDefinitions: definitions,
};

if (format === '--fields') {
  process.stdout.write('kind\tnativeKind\tkey\tnative\tlabel\tstep\ttier\teditable\tchoices\tvisibleWhen\n');
  for (const kind of kinds) {
    for (const index of kind.schema.fields) {
      const field = definitions[index];
      const columns = [
        kind.id, kind.nativeKind, field.key, field.native ?? '', field.label, field.step, field.tier,
        field.editable, JSON.stringify(field.choices?.map(choice => choice.value) ?? []),
        JSON.stringify(field.visibleWhen ?? null),
      ];
      assert(columns.every(value => !/[\n\t]/.test(String(value))), `unescaped field ${field.key}`);
      process.stdout.write(`${columns.join('\t')}\n`);
    }
  }
  process.exit(0);
}

// Keep each operation and field record on one line for readback and diffs.
const entries = Object.entries(inventory).map(([key, value]) =>
  Array.isArray(value)
    ? `  ${JSON.stringify(key)}: [\n${value.map(item => `    ${JSON.stringify(item)}`).join(',\n')}\n  ]`
    : `  ${JSON.stringify(key)}: ${JSON.stringify(value)}`);
process.stdout.write(`{\n${entries.join(',\n')}\n}\n`);
