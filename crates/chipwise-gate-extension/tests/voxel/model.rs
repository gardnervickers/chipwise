//! A stock model written against the public stock interface only: a dense
//! grid of cells over a box blank. A cell is stock until a cutter covers its
//! centre.
//!
//! As a [StockSnapshot] it offers no cache fingerprint or measured extents.
//! For continuous motion approval it keeps the original box and ordered
//! cuts alongside the sampled grid. Both belong to the same snapshot.

use std::{any::Any, collections::HashMap, sync::Arc};

use chipwise_cutter::Assembly;
use chipwise_geom::{
    Aabb3, FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
};
use chipwise_stockview::{
    AnalyticStock, Collision, CommitOptions, CommitRecord, Component, Lowered, Presence,
    ProbeResult, Region, StockBlank, StockContact, StockError, StockModel, StockSnapshot,
    StockView, ToolTable, Toolpath, lowered_with_history,
    proof::{Budget, Prefix},
};

/// Deliberate defects, so the conformance suite can be seen to catch them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    None,
    /// Proves every box clear.
    CertifiesEverything,
    /// Commits return the stock unchanged.
    ForgetsCuts,
    /// Commits also remove cells a millimetre beyond the cutter.
    CutsTooWide,
    /// A commit for an application returns no contacts.
    HidesContacts,
    /// Every snapshot has the same fingerprint, whatever was cut.
    OneFingerprint,
}

#[derive(Clone)]
pub struct VoxelStock {
    bounds: Aabb3,
    dims: [usize; 3],
    pitch: Vec3,
    cells: Arc<Vec<bool>>,
    history: Option<Prefix>,
    record: Option<Arc<CommitRecord>>,
    time: f64,
    spindle: Option<f64>,
    fault: Fault,
}

impl VoxelStock {
    pub fn new(bounds: Aabb3, pitch: f64) -> Self {
        Self::with_fault(bounds, pitch, Fault::None)
    }

    pub fn with_fault(bounds: Aabb3, pitch: f64, fault: Fault) -> Self {
        let size = bounds.extent();
        let dims = [size.x, size.y, size.z].map(|side| (side / pitch).ceil().max(1.0) as usize);
        Self {
            bounds,
            dims,
            pitch: size / Vec3::new(dims[0] as f64, dims[1] as f64, dims[2] as f64),
            cells: Arc::new(vec![true; dims.iter().product()]),
            history: AnalyticStock::new(StockBlank::Box(bounds), pitch)
                .ok()
                .and_then(|blank| blank.continuous_stock()),
            record: None,
            time: 0.0,
            spindle: None,
            fault,
        }
    }

    fn index(&self, [i, j, k]: [usize; 3]) -> usize {
        i + self.dims[0] * (j + self.dims[1] * k)
    }

    fn centre(&self, [i, j, k]: [usize; 3]) -> Point3 {
        self.bounds.min + Vec3::new(i as f64 + 0.5, j as f64 + 0.5, k as f64 + 0.5) * self.pitch
    }

    /// The cell holding a point of the half-open grid.
    fn cell(&self, point: Point3) -> Option<[usize; 3]> {
        if !point.is_finite()
            || point.cmplt(self.bounds.min).any()
            || point.cmpge(self.bounds.max).any()
        {
            return None;
        }
        let at = (point - self.bounds.min) / self.pitch;
        // Rounding can place a point just under the upper face in the next cell.
        Some(std::array::from_fn(|axis| {
            (at[axis] as usize).min(self.dims[axis] - 1)
        }))
    }

    /// Cells whose closed boxes meet the closed query box.
    fn cells_meeting(
        &self,
        low: Point3,
        high: Point3,
    ) -> Option<[std::ops::RangeInclusive<usize>; 3]> {
        if low.cmpgt(self.bounds.max).any() || high.cmplt(self.bounds.min).any() {
            return None;
        }
        let first = (low - self.bounds.min) / self.pitch;
        let last = (high - self.bounds.min) / self.pitch;
        let range = |axis: usize| {
            let lo = (first[axis].floor() - 1.0).max(0.0) as usize;
            let hi = ((last[axis].floor() + 1.0).max(0.0) as usize).min(self.dims[axis] - 1);
            lo..=hi
        };
        Some([range(0), range(1), range(2)])
    }

    fn any_material(
        &self,
        low: Point3,
        high: Point3,
        mut hit: impl FnMut([usize; 3]) -> bool,
    ) -> bool {
        let Some([is, js, ks]) = self.cells_meeting(low, high) else {
            return false;
        };
        for k in ks {
            for j in js.clone() {
                for i in is.clone() {
                    if self.cells[self.index([i, j, k])] && hit([i, j, k]) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// How far a point lies inside a flat cutter standing at `tip`; negative
/// outside.
fn cutter_depth(point: Point3, tip: Point3, axis: Vec3, radius: f64, flute: f64) -> f64 {
    let offset = point - tip;
    let axial = offset.dot(axis);
    let radial = (offset - axis * axial).length();
    (radius - radial).min(axial).min(flute - axial)
}

impl StockModel for VoxelStock {
    fn continuous_stock_native(&self) -> Option<Prefix> {
        self.history.clone()
    }

    fn bounds(&self) -> Aabb3 {
        self.bounds
    }

    fn is_empty(&self) -> bool {
        !self.cells.iter().any(|&cell| cell)
    }

    fn pitch(&self) -> f64 {
        self.pitch.max_element()
    }

    /// A cell is judged at its centre, half a cell diagonal from its corners.
    fn sampling_error(&self) -> f64 {
        self.pitch.length() / 2.0
    }

    fn contains(&self, point: Point3) -> bool {
        self.cell(point)
            .is_some_and(|cell| self.cells[self.index(cell)])
    }

    fn height(&self, point: Point3, direction: Unit3) -> Result<Option<f64>, StockError> {
        if !point.is_finite() {
            return Err(StockError::InvalidInput("Invalid stock query origin"));
        }
        // Walk the line back from its far end in steps well under a cell.
        let direction = direction.get();
        let reach =
            (self.bounds.max - self.bounds.min).length() + (point - self.bounds.center()).length();
        let step = self.pitch.min_element() / 4.0;
        let mut distance = reach;
        while distance >= -reach {
            if self.contains(point + direction * distance) {
                return Ok(Some(distance));
            }
            distance -= step;
        }
        Ok(None)
    }

    fn probe_native(&self, region: &Region, tolerance: f64) -> ProbeResult {
        let empty = |min, max| {
            ProbeResult::certificate(
                self.fault == Fault::CertifiesEverything || !self.any_material(min, max, |_| true),
            )
        };
        let (from, to, axis, radius, flute) = match *region {
            Region::Box(bounds) => return empty(bounds.min, bounds.max),
            Region::Cylinder { start, end, radius } => {
                let pad = Vec3::splat(radius);
                return empty(start.min(end) - pad, start.max(end) + pad);
            }
            Region::FlatCutterSweep {
                from,
                to,
                axis,
                radius,
                flute,
            } if tolerance > 0.0 => (
                from,
                to,
                axis.get(),
                radius - tolerance,
                flute - 2.0 * tolerance,
            ),
            _ => return ProbeResult::certificate(false),
        };
        if radius <= 0.0 || flute <= 0.0 {
            // Nothing is left of the cutter to meet stock.
            return ProbeResult::certificate(true);
        }
        let start = from + axis * tolerance;
        let travel = to - from;
        let top = axis * flute;
        let pad = Vec3::splat(radius);
        let low = start
            .min(start + travel)
            .min(start + top)
            .min(start + travel + top)
            - pad;
        let high = start
            .max(start + travel)
            .max(start + top)
            .max(start + travel + top)
            + pad;
        let mut tested = 0;
        let mut contact = None;
        // A cell whose centre the shrunk cutter covers at some point of the
        // move is contact. Stock that reaches no centre is within the
        // sampling error of the cutter's surface.
        self.any_material(low, high, |cell| {
            tested += 1;
            let centre = self.centre(cell);
            let along = if travel.length_squared() > 0.0 {
                ((centre - start).dot(travel) / travel.length_squared()).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let depth = cutter_depth(centre, start + travel * along, axis, radius, flute);
            if depth >= 0.0 {
                contact = Some((centre, along, depth));
            }
            contact.is_some()
        });
        ProbeResult {
            columns_tested: tested,
            presence: match contact {
                None => Presence::Clear,
                Some((centre, fraction, depth)) => Presence::Material {
                    witness: centre,
                    fraction: Some(fraction),
                    depth_mm: tolerance + depth,
                },
            },
        }
    }

    /// The faces between stock cells and empty ones.
    fn mesh(&self) -> Result<Option<TriMesh>, StockError> {
        let mut corners = HashMap::new();
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut corner = |at: [usize; 3], vertices: &mut Vec<Point3>| {
            *corners.entry(at).or_insert_with(|| {
                vertices.push(
                    self.bounds.min
                        + Vec3::new(at[0] as f64, at[1] as f64, at[2] as f64) * self.pitch,
                );
                (vertices.len() - 1) as u32
            })
        };
        for k in 0..self.dims[2] {
            for j in 0..self.dims[1] {
                for i in 0..self.dims[0] {
                    let cell = [i, j, k];
                    if !self.cells[self.index(cell)] {
                        continue;
                    }
                    for axis in 0..3 {
                        for outward in [false, true] {
                            let mut beside = cell;
                            let open = if outward {
                                beside[axis] += 1;
                                beside[axis] == self.dims[axis]
                            } else if beside[axis] == 0 {
                                true
                            } else {
                                beside[axis] -= 1;
                                false
                            };
                            if !open && self.cells[self.index(beside)] {
                                continue;
                            }
                            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                            let quad = [[0, 0], [1, 0], [1, 1], [0, 1]].map(|[a, b]| {
                                let mut at = cell;
                                at[axis] += usize::from(outward);
                                at[u] += a;
                                at[v] += b;
                                corner(at, &mut vertices)
                            });
                            let [a, b, c, d] = if outward {
                                quad
                            } else {
                                [quad[0], quad[3], quad[2], quad[1]]
                            };
                            triangles.extend([[a, b, c], [a, c, d]]);
                        }
                    }
                }
            }
        }
        if triangles.is_empty() {
            return Ok(None);
        }
        let faces = vec![FaceId(0); triangles.len()];
        let info = vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }];
        TriMesh::new(
            vertices,
            triangles,
            faces,
            info,
            MeshBuildOptions::default(),
        )
        .map(Some)
        .map_err(|error| StockError::Geometry(error.to_string()))
    }

    fn commit(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<Arc<dyn StockView>, StockError> {
        let (next, _) = self.cut(path, tools, options)?;
        Ok(Arc::new(next))
    }

    fn last_commit(&self) -> Option<&CommitRecord> {
        self.record.as_deref()
    }
}

impl StockSnapshot for VoxelStock {
    fn material_fingerprint(&self) -> Option<[u8; 32]> {
        (self.fault == Fault::OneFingerprint).then_some([1; 32])
    }

    fn estimated_bytes(&self) -> usize {
        let mut bytes = size_of::<Self>() + self.cells.len();
        if let Some(history) = &self.history {
            history.visit_shared_allocations(&mut |_, size| {
                bytes += size;
                true
            });
        }
        bytes
    }

    fn commit_with_contacts(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Arc<dyn StockSnapshot>, Vec<StockContact>), StockError> {
        let (next, lowered) = self.cut(path, tools, options)?;
        let record = next.record.as_deref().expect("a commit has a record");
        let contacts = if self.fault == Fault::HidesContacts {
            Vec::new()
        } else {
            lowered.contacts(&record.collisions)
        };
        Ok((Arc::new(next), contacts))
    }

    fn fresh_view(&self) -> Arc<dyn StockSnapshot> {
        Arc::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl VoxelStock {
    /// How many cells still hold stock.
    pub fn cells_left(&self) -> usize {
        self.cells.iter().filter(|&&cell| cell).count()
    }

    /// The stock after a toolpath, and the moves it was lowered to.
    fn cut(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        options: CommitOptions,
    ) -> Result<(Self, Lowered), StockError> {
        let assembly = tools
            .get(&path.tool)
            .ok_or_else(|| StockError::UnknownTool(path.tool.clone()))?;
        let mut budget = Budget::new(16_000_000, 32 << 20, &|| false);
        let (lowered, history) = lowered_with_history(
            self,
            path,
            tools,
            options,
            self.time,
            self.spindle,
            &mut budget,
        )?;
        let mut cells = (*self.cells).clone();
        let mut removed = 0_usize;
        let mut collisions: Vec<Collision> = Vec::new();
        let step = self.pitch.min_element() / 2.0;
        for (line, motion) in lowered.moves.iter().enumerate() {
            if !motion.sweeps {
                continue;
            }
            let travel = motion.to.tip - motion.from.tip;
            let swing = motion.from.axis.angle_to(&motion.to.axis) * assembly.reach();
            let samples = (travel.length().max(swing) / step).ceil().max(1.0) as usize;
            for sample in 0..=samples {
                let t = sample as f64 / samples as f64;
                let tip = motion.from.tip + travel * t;
                let axis = motion
                    .from
                    .axis
                    .get()
                    .lerp(motion.to.axis.get(), t)
                    .normalize();
                self.cover(&mut cells, assembly, tip, axis, |cutting, centre| {
                    if cutting && motion.kind.is_cutting() {
                        removed += 1;
                        return true;
                    }
                    let component = if cutting {
                        Component::Cutter
                    } else {
                        Component::Shank
                    };
                    if !collisions
                        .iter()
                        .any(|hit| hit.line == line + 1 && hit.component == component)
                    {
                        collisions.push(Collision {
                            t: motion.time_s[0] + (motion.time_s[1] - motion.time_s[0]) * t,
                            line: line + 1,
                            source: None,
                            op: Some(0),
                            rotary: motion.from.axis != motion.to.axis,
                            // Lowered planning intent carries no controller
                            // feed mode. Only decoded replay can assert G1.
                            noncutting_feed: false,
                            component,
                            location: centre.to_array(),
                            volume_mm3: 0.0,
                        });
                    }
                    false
                });
            }
        }
        let cell_volume = self.pitch.x * self.pitch.y * self.pitch.z;
        if self.fault == Fault::ForgetsCuts {
            cells = (*self.cells).clone();
        }
        let next = Self {
            cells: Arc::new(cells),
            // Never reuse a predecessor when this commit has no proof.
            history: history.ok(),
            record: Some(Arc::new(CommitRecord {
                op: path.op.clone(),
                move_count: lowered.moves.len(),
                removed_mm3: removed as f64 * cell_volume,
                time_s: [self.time, lowered.end_s],
                collisions,
                chord_bound_mm: lowered.chord_bound_mm,
                profile_bound_mm: 0.0,
            })),
            time: lowered.end_s,
            spindle: lowered.spindle_rpm,
            ..self.clone()
        };
        Ok((next, lowered))
    }

    /// Visit every stock cell whose centre the tool covers at this pose.
    /// The visitor says whether the cell is removed.
    fn cover(
        &self,
        cells: &mut [bool],
        assembly: &Assembly,
        tip: Point3,
        axis: Vec3,
        mut visit: impl FnMut(bool, Point3) -> bool,
    ) {
        let reach = assembly.reach();
        let widen = if self.fault == Fault::CutsTooWide {
            1.0
        } else {
            0.0
        };
        let radius = assembly.profile().max_radius() + widen;
        let flute = assembly.cutter().flute_length();
        let pad = Vec3::splat(radius);
        let top = tip + axis * reach;
        let Some([is, js, ks]) = self.cells_meeting(tip.min(top) - pad, tip.max(top) + pad) else {
            return;
        };
        for k in ks {
            for j in js.clone() {
                for i in is.clone() {
                    let index = self.index([i, j, k]);
                    if !cells[index] {
                        continue;
                    }
                    let centre = self.centre([i, j, k]);
                    let offset = centre - tip;
                    let axial = offset.dot(axis);
                    let radial = (offset - axis * axial).length();
                    let inside = assembly
                        .radius_at(axial)
                        .is_some_and(|limit| radial <= limit + widen);
                    if inside && visit(axial <= flute, centre) {
                        cells[index] = false;
                    }
                }
            }
        }
    }
}
