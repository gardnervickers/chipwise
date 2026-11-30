# Mold ball contact reference

`camlib-ball-mold.json.gz` records the first +Z-axis drop contact for a
6 mm diameter ball with zero allowance. It uses the Chipwise vendored
camlib pin `d05c0df8d74d6b766e1460da4c70010005e676f8` and the patches
listed for that pin in
[`cam/upstream-sources.json`](../../../../../cam/upstream-sources.json).
The generator calls camlib's `SurfaceMesh::prepare` and
`PreparedSurface::contact` directly through a temporary Cargo project.

The source is the [mold tessellation fixture](../../../../chipwise-geom/tests/fixtures/mesh/README.md).
Its gzip SHA-256 is
`bd8c24d919c98580cae724fc947633c924d9af4731f47c09434ea7a999a8cdef`.
Camlib rejects zero-area facets at preparation. The generator checks that
each of the 16 zero-area triangles collapses to a segment identical to an
edge of a retained triangle. It omits those redundant facets and retains
all original vertex coordinates, edge geometry and surface gaps.

There are 61 columns and 46 rows at 2 mm spacing, with guides from
`(-60, -45, 0)` to `(60, 45, 0)`. The X coordinate varies fastest.
The axial interval is `[-10, 45]` mm. Camlib's synthetic machining base is
at `-10` mm, below the mesh. A result supported by that base is recorded as
`null`. A mesh contact is recorded as ball center height minus 3 mm in the
`tip_z` array. The fixture contains 2,584 contacts and 222 misses.
Its gzip SHA-256 is
`5a98a5b7fe34f5db3cf3f72f1e424390ba04d9bc44e04f6d2f3e66490f3eee3d`.

From the repository root with camlib materialized, run

```sh
nix develop -c python3 crates/chipwise-contact/tests/fixtures/locate/generate_camlib_ball.py
```

The command regenerates the gzip without a timestamp and keeps Cargo
build output in the checkout's `target/locate-reference`.
