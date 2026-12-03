# End of the distance-field edge-following round (iteration 3)

The last complete run is **run 9** (commit fe4a5bae). Its numbers are in `run9/report.md`
and `run9/diagnosis.md`, and its images are in `run9/<sample>/`.

| Sample | Status at run 9 |
|---|---|
| Bracket | Passes the legacy, orderliness and tiny-move gates on every level except the L2 notch spacing (CV 0.694 against a 0.15 limit). |
| Manifold | Fails. The pocket lobes still use the fallback because the spiral hand-off was blocked by load and crossing checks. The L5 bridges leave about 93 + 92 mm² against the kernel's 155 mm² total. Reversals, residue and plan time are worse than the kernel on L0–7. |
| Mold | Fails. L11–12 now wrap the boss and block with nested wall-distance passes (plan time 26 s → 1.3 s), but the passes are about four times too dense (cycle 170 → 347 s on L11) and leave patches between the walls. |

Run 10 (concentric join fillets, single-pass open arcs, pocket morph) was stopped part-way
when the plan pivoted to solved fields. Its unfinished, untested diff is kept in
`run10-partial.patch` for reference only.
