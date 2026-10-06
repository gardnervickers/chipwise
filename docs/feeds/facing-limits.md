# Explicit indexable facing limits

Indexable face mills need an applicable chipload interval and maximum axial DOC.
Flute length and cutter diameter do not establish usable insert depth, and the
operation's existing feed does not establish a minimum chip thickness.

The first implementation supplies this data at the UI/adapter request boundary.
It does not add a second tool catalog, persist new tool metadata, change the MRR
objective, or model insert-edge loads. Solid end mills used in a Face operation
retain their existing geometry policy.

## Request and core API

An indexable face request supplies:

```json
{
  "facing_limits": {
    "chipload_mm": {"minimum": 0.04, "maximum": 0.10},
    "max_axial_doc_mm": 2.0,
    "source": "Applicable cutter / insert / workpiece data",
    "basis": "user_assumption"
  },
  "max_doc_mm": 1.5,
  "aggressiveness": 50
}
```

Numbers above illustrate the interface; they are not recommendations for T14.
`basis` is `manufacturer` or `user_assumption`. A nonempty source describes the
applicable data. Provenance is declared by the caller, not independently verified
by this helper; a manufacturer's label does not establish applicability to a
different cutter body, insert, grade, material, or setup.

Call `mymill_feeds.facing_limits.resolve_facing_limits(facing_limits,
aggressiveness=..., requested_max_doc_mm=...)`. Feed/depth inputs must be numeric,
finite and positive, the chipload interval ordered, and aggressiveness in [0,100].
Missing or malformed data raises ValueError; no generic interval or depth is
invented. The pure helper does not dispatch by tool family; the adapter restricts
this contract to `face_mill`.

The result has `.chipload_mm: Range` and `.max_doc_mm: float`:

    effective_min_fz = declared_min_fz
    effective_max_fz = min_fz + (max_fz - min_fz) * aggressiveness / 100
    effective_max_doc = min(operation_max_doc, declared_max_axial_doc)

At zero aggressiveness the chipload interval is fixed at its declared minimum.
No machine, family or strategy factor may lower this supplied minimum. Pass the
returned range **explicitly** as `calculate(..., chipload=resolution.chipload_mm)`;
that path already bypasses facing's strategy chipload multiplier. Use the returned
DOC ceiling for `CutConstraints.doc_mm`; the adapter selects an appropriate
positive lower DOC bound that does not exceed the ceiling. Geometry/reach checks
and all engine power/torque/feed/deflection checks still apply.

Keep the existing load-budget scaling separate. If no cut fits those budgets,
reduce DOC/WOC where the operation allows it or report infeasibility. Do not
silently lower chipload below the declared minimum. A user-entered smaller DOC
ceiling wins over the cutter limit; the ceiling is not a commanded pass depth.

`.as_dict()` returns effective `chipload_mm` and `max_doc_mm`,
`original_chipload_mm`, `max_axial_doc_mm`, `requested_max_doc_mm`, `source`,
`basis`, `aggressiveness`, and `insert_load_validated=false`. These diagnostics
must accompany adapter results. The generic power model has no insert-edge,
minimum-chip-thickness, finish or chatter validation.

## Adapter and UI behavior

When indexable facing limits are missing, leave source operation values unchanged
and show **Needs facing limits**. Do not silently route into baseline aggression
scaling or turn the old scalar maximum feed into a claimed chipload floor.
Require explicit applicable data rather than deriving maximum axial DOC from
80% of LCF or a fraction of cutter diameter. The existing operation maximum DOC
is a separate requested cap. Percentage DOC controls, if offered, reference the
declared axial ceiling; defining that ceiling itself uses absolute units.

Maintain stable declared data independently of calculation output. Ordinary
Apply/reset already preserves cached defaults within the same identity; missing
storage, changed preset or new identity can otherwise reseed values from an
already-calculated operation. Migration must not label such legacy inferred
values as verified limits. Do not write CAM or tool catalog data merely to obtain
these inputs. Applicable manufacturer data can eventually come from the existing
tool/material catalog once the axial capability and provenance contract is added;
that persistence work is outside this initial helper.

## Validation scope

Focused tests cover preserved chipload floors across aggressiveness, both DOC
caps, fixed intervals, malformed/missing data, JSON diagnostics, and real
calculator integration. The integration checks that explicit chipload bypasses
strategy scaling and that an infeasible power budget returns failure instead of
relaxing the floor. Source checks do not establish physical acceptance of a
particular insert or live Fusion Apply behavior.
