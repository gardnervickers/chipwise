# Analytic sampled-ray reference

This additive prototype reference computes binary64 intersections for an initial
axis-aligned box and ordered continuous capsule sweeps in stable material-frame
millimeters. A capsule is a **full sphere swept along a straight segment**. It
is not a generic ball-end mill, flat-end mill, holder, or rotating five-axis
assembly. The zero-length sweep is a sphere.

`fixtures.json` contains 14 deterministic requests and frozen analytic results.
The common request is:

```js
{version: 1, stock: {min: [x,y,z], max: [x,y,z]},
 rays: [{axis: 0, u: y, v: z}],
 batches: [[{start: [x,y,z], end: [x,y,z], radius: r}]],
 intervalCapacity: 16}
```

Axis 0 evaluates `[t,u,v]`, axis 1 `[u,t,v]`, and axis 2 `[u,v,t]`. Each ray
stores sorted, disjoint, positive-length remaining-material intervals. Stock
includes rays on transverse box faces. Removal uses capsule interior:
point tangency and a ray exactly along the cylinder wall remove no interval;
zero-length retained intervals are discarded. This convention is explicit,
not an endpoint-comparison tolerance.

Each ordered batch publishes every ray together or refuses, leaving the exact
previous committed prefix. Capacity is checked after each cut, including
transient overflow that a later cut might erase. Pure subtraction commutes in
its final mathematical set; different prefixes and capacity-conditioned
transactions can differ. No fake noncommuting material operation is introduced.

The fixtures include all three orthogonal grid-ray families, off-stock rays,
splits into four spans, a through hole, full removal, repeated cuts, oblique and
near-parallel sweeps, point/wall tangencies, first/second-batch capacity refusal,
transient overflow, a right-handed tilted setup whose sweeps are transformed
into material coordinates, and a translated/scaled control. Setup metadata is
retained beside the request; GPU input already contains material coordinates.

## Independent evidence and precision

`oracle.mjs` is pure browser-importable ESM. It analytically decomposes a capsule
into a finite cylinder and two endpoint balls, solves their ray intersection
intervals in binary64, and subtracts their union. Tests also check elementary
closed-form answers and use independent point-to-segment distance predicates
for occupancy witnesses. Neither the oracle nor fixtures invoke GPU code or
copy the WGSL program.

`compareResult(input, result, {tolerance, allowNumericalRefusal})` checks exact
transaction status/prefix, finite sorted spans, capacity and ray identity.
It computes the interval symmetric difference analytically, permitting any
occupancy disagreement only within **expected analytic endpoint** bands. An
actual output cannot hide a remote tiny span/hole by introducing new endpoints.
Separate occupancy samples away from expected bands cross-check the analytic
reference against distance predicates. Equal-topology endpoints must also agree
within the fixture's 0.001 mm tolerance.

That threshold is an engineering agreement criterion for these fixtures. It is
not a theorem covering every accepted coordinate, ill-conditioned root,
boolean sequence or GPU. `parallel-and-near-parallel` permits an explicit
`numerical_conditioning` refusal; even then every returned ray must match the
exact preceding committed prefix. Its analytic completed result remains in the
fixture, and reporting must distinguish a refusal from completed geometry.
Other cases require their recorded status. A numeric refusal cannot excuse
capacity corruption or partial material publication.

These are **sampled rays**, not inner/outer occupied bounds over finite cell
footprints. Three directions reduce directional blindness but do not establish
watertight reconstruction, whole-cell collision clearance, CAD target
comparison, clamping stability or physical machining safety. General mesh
inside/outside evidence, conservative finite-cell enclosures and rotating
full-assembly sweeps remain separate work.

The reference tests do not establish browser cancellation, stale result rejection
or device-loss behavior. A wrapper must accept only a result bound to its active
request and input identity, invalidate on edit/cancel, and report device/readback
failure without publishing an uncommitted candidate. Those lifecycle properties
need actual wrapper/device evidence.

Run only the focused oracle checks during worker development:

```sh
nix develop -c node --test prototype/gpu-dexel/oracle/oracle.test.mjs
```

The designated reviewer owns the candidate full suite. No live machine,
configuration, production CAM kernel or existing browser UI is used here.
