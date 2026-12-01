# Indexed operations and setup suggestions

[`indexed::resolve`](src/indexed.rs) maps a fixed physical tool direction or
authored rotary words to a part-frame operation chart. It resolves the selected
profile and setup transform, then uses the reference joints to choose an
available branch and winding. [`indexed::connect`](src/indexed.rs) inserts a
clearance reposition between separately planned operations.

## Automatic fixed indexes

[`auto_index::suggest`](src/auto_index.rs) searches for a sequence of fixed tool
axes in one mounting. Supply the part mesh, the same mesh registered as a part
obstacle in a clearance scene, any fixed bodies to include, the complete tool
assembly, the machine model, and the setup transform. The face selection samples
the whole part by default. An explicit face list limits sampling while the
entire part remains an obstacle. Chart and stock predicates require an
operation chart so the suggestion API accepts only whole-part and face targets.

The default density is one sample per 64 mm², rounded up for each nonempty
source face. For each face, the sampler draws from equal-area strata of the
ordered triangle areas and assigns each sample its stratum's weight. This keeps
small selected faces in the estimate. The fixed sequence and sorted IDs make
coverage and ranking independent of thread count. Normals follow the mesh
winding and planar hints supply the exact normal where available.
The search accepts up to 8192 surface samples per request.

The search considers certified octahedral cell centers, their projections onto
reachable machine directions, and exact candidates from surface normals and the
mounted zero-rotary orientation. A reachable planar normal can replace a nearby
grid direction when it independently certifies the same sampled area. Coverage requires the actual
resolved tool axis to be within the allowed normal angle and to have a whole
cell or exact fixed-pose certificate for each counted sample. An unresolved cell
can only contribute its independently certified center. When snapping or
kinematics produces a direction outside a certificate, an additional exact
query can certify that direction. Every query uses the complete assembly,
including all modeled non-cutting components.

Greedy ranking uses newly covered area first, then the smallest certified
margin over that new area, then the sum of rotary travel from the previous
index. Candidates with identical scores use a stable part-frame direction
order. By default the search returns up to five indexes, each gaining at least
2% of selected area, plus an extra 1% required after the first index. The default
normal cone is 22.5°, angular resolution is 12°, and contact tolerance is
0.003 mm. `AutoIndexOptions` configures these values and sampling density.
Reports distinguish insufficient evidence of access, directions outside the
machine capability, the index cap, and insufficient gain. The area estimates
partition the selected source faces, with representative part-frame witness
locations for the uncovered area.

A certificate concerns a stationary tip at a sampled point in the supplied
scene. It uses the clearance library's local cutting contact exception and
assumes complete obstacle boundaries and a fixed scene during evaluation.
Spatial sampling estimates areas, so a covered face ID indicates some sampled
area on that face. Further planning must locate cutting contact, validate
linear travel and machine motion, and check stock removal and linking.
