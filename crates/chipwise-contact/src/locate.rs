//! Locate the programmed tool tip by descending toward a triangle mesh.

mod adaptive;
mod arc;
mod directional;
mod edge;
mod grid_filter;
mod polynomial;
mod surface;
mod triangle;

use chipwise_cutter::{
    BoundingCylinder, Cutter, CutterShape, Profile, ProfileSegment, SegmentRole,
};
use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};
use chipwise_geom::{Bvh, Part, Point3, Rigid, Tool, TriMesh, Unit3, Vec3, VecIn};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

pub use self::adaptive::{
    AdaptiveInterval, AdaptiveOptions, AdaptivePath, AdaptiveStats, Guide, GuideAxes,
    GuideProjection, LocatedSample,
};
pub use self::grid_filter::{CandidateCull, RadialMatch, RadialPacket, ScalarCull, SimdCull};
use self::surface::{Hit, Piece, roundoff};
use self::triangle::Triangle;
use crate::pose::{CandidateScratch, ToolTriangle, checked_direction, relative_z_up};
use crate::{ContactBackend, ContactError, ToolPose};

/// A locate line in the part frame, searched from `t_max` toward `t_min`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[repr(C)]
pub struct LocateQuery {
    /// Point at parameter zero.
    pub guide: Point3,
    /// Tool axis from the tip toward the spindle.
    pub axis: Unit3,
    /// Unit projection direction. Descent proceeds against this direction.
    pub direction: Unit3,
    /// Lower search limit, inclusive, in millimetres.
    pub t_min: f64,
    /// Upper search limit, inclusive, in millimetres.
    pub t_max: f64,
}

impl LocateQuery {
    /// Creates an axial query with a validated unit axis.
    pub const fn axial(guide: Point3, axis: Unit3, t_min: f64, t_max: f64) -> Self {
        Self {
            guide,
            axis,
            direction: axis,
            t_min,
            t_max,
        }
    }

    /// Normalizes raw directions and validates the line and search limits.
    pub fn new(
        guide: Point3,
        axis: Vec3,
        direction: Vec3,
        t_min: f64,
        t_max: f64,
    ) -> Result<Self, ContactError> {
        if !guide.is_finite() {
            return Err(ContactError::NonFinite {
                what: "Guide point",
                location: None,
            });
        }
        let query = Self {
            guide,
            axis: checked_direction(axis, "Tool axis", guide)?,
            direction: checked_direction(direction, "Projection direction", guide)?,
            t_min,
            t_max,
        };
        query.validate()?;
        Ok(query)
    }

    fn validate(&self) -> Result<(), ContactError> {
        if !self.guide.is_finite() || !self.t_min.is_finite() || !self.t_max.is_finite() {
            return Err(ContactError::NonFinite {
                what: "Guide point and search limits",
                location: self.guide.is_finite().then_some(self.guide),
            });
        }
        if self.t_min > self.t_max || !(self.t_max - self.t_min).is_finite() {
            return Err(ContactError::InvalidInterval {
                location: self.guide,
                t_min: self.t_min,
                t_max: self.t_max,
            });
        }
        Ok(())
    }
}

/// Source mesh feature. Vertex indices are global, and edge indices are ascending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContactFeature {
    /// A mesh vertex.
    Vertex(u32),
    /// A mesh edge.
    Edge([u32; 2]),
    /// The interior of a mesh triangle.
    Facet,
}

/// First contact, or the end of the interval if contact did not occur.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Contact {
    /// Parameter in millimetres along the locate line.
    pub t: f64,
    /// Programmed tip in the part frame.
    pub tip: Point3,
    /// Whether the tool touched the mesh.
    pub touched: bool,
    /// Source triangle, if touched.
    pub triangle: Option<u32>,
    /// Source feature. A miss uses `Facet` as a placeholder.
    pub feature: ContactFeature,
    /// Contact witness on the mesh in the part frame. A miss uses `tip`.
    pub cc_point: Point3,
    /// Winding normal or feature pseudonormal, where defined.
    pub cc_normal: Option<Unit3>,
    /// Part-frame normal pointing out of the offset cutter at the witness.
    /// At a tool corner this is the reported band's normal, where defined.
    /// A miss has no tool normal.
    #[serde(default)]
    pub tool_normal: Option<Unit3>,
    /// Index in the offset profile's `bands()`, when a band is hit.
    /// An implicit top cap has no band index.
    pub band_index: Option<usize>,
    /// Role of the contacted profile band. A miss uses `Cutting`.
    pub role: SegmentRole,
}

/// A regular axial locate grid, with X advancing fastest in the output.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LocateGrid {
    /// The part-frame guide point at grid index (0, 0).
    pub origin: Point3,
    /// The tool and projection direction.
    pub axis: Unit3,
    /// Grid X direction, perpendicular to the tool axis. Grid Y is axis cross X.
    pub x_dir: Unit3,
    /// Number of columns.
    pub nx: usize,
    /// Number of rows.
    pub ny: usize,
    /// Distance between adjacent columns and rows, in millimetres.
    pub step: f64,
    /// Lower search limit for every guide point.
    pub t_min: f64,
    /// Upper search limit for every guide point.
    pub t_max: f64,
}

/// First boundary event from either end of a push-cutter fibre.
///
/// Both contact parameters use the original direction and parameter origin.
/// If both ends are free, the two events bound the outermost blocked span.
/// There may be free gaps between them.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PushFibre {
    /// Descending from the upper limit against the projection direction.
    pub from_max: Result<Contact, ContactError>,
    /// Ascending from the lower limit along the projection direction.
    pub from_min: Result<Contact, ContactError>,
}

/// An immutable cutter envelope prepared for repeated queries on one BVH.
pub struct Locator<'m> {
    bvh: &'m Bvh<'m>,
    swept_bound: BoundingCylinder,
    offset: Profile,
    pieces: Vec<Piece>,
    implicit_top_radius: Option<f64>,
    axial_ball: Option<(f64, f64)>,
    directional_bands: Vec<directional::Band>,
    tolerance: f64,
    backend: ContactBackend,
    candidate_culler: Option<&'m dyn CandidateCull>,
}

impl<'m> Locator<'m> {
    /// Prepares a cutter for locate using the contact share of the budget.
    pub fn new(
        bvh: &'m Bvh<'m>,
        cutter: &Cutter,
        allowance: f64,
        budget: &ToleranceBudget,
    ) -> Result<Self, ContactError> {
        let mut locator = Self::from_profile(bvh, cutter.profile(), allowance, budget)?;
        if matches!(cutter.shape(), CutterShape::Barrel { .. }) {
            directional::enable_circle_segments(&mut locator.directional_bands);
        }
        Ok(locator)
    }

    /// Prepares an arbitrary profile (including an assembly profile).
    ///
    /// Applies a Euclidean offset to the cutter in its original frame.
    /// For a profile starting at Z = 0, the enlarged envelope starts at
    /// Z = -allowance. The programmed tip therefore stops allowance mm
    /// above a flat floor perpendicular to the tool axis.
    pub fn from_profile(
        bvh: &'m Bvh<'m>,
        profile: &Profile,
        allowance: f64,
        budget: &ToleranceBudget,
    ) -> Result<Self, ContactError> {
        if !allowance.is_finite() {
            return Err(ContactError::NonFinite {
                what: "Machining allowance",
                location: None,
            });
        }
        if allowance < 0.0 {
            return Err(ContactError::InvalidAllowance(allowance));
        }
        let (bottom, top) = profile.z_range();
        let offset_span = (top + allowance) - (bottom - allowance);
        if !offset_span.is_finite() || !(profile.max_radius() + allowance).is_finite() {
            return Err(ContactError::InvalidCutter(
                "The allowance would make the profile bounds non-finite.".into(),
            ));
        }
        let offset = profile
            .offset(allowance)
            .map_err(|e| ContactError::InvalidCutter(e.to_string()))?;
        let (z_low, z_high) = offset.z_range();
        let mut swept_bound = BoundingCylinder {
            z_low,
            z_high,
            r_max: 0.0,
            role: SegmentRole::NonCutting,
        };
        for band in offset.bounding_cylinders() {
            swept_bound.r_max = swept_bound.r_max.max(band.r_max);
        }
        if !swept_bound.r_max.is_finite() || !(z_high - z_low).is_finite() {
            return Err(ContactError::InvalidCutter(
                "The profile bounds must be finite.".into(),
            ));
        }
        let mut pieces = Vec::new();
        let mut previous_radius = 0.0;
        for (i, (band, segment)) in offset
            .bands()
            .into_iter()
            .zip(offset.segments())
            .enumerate()
        {
            Piece::append(&mut pieces, i, band, *segment, &mut previous_radius);
        }
        let implicit_top_radius = offset
            .segments()
            .last()
            .map(|s| s.end().r)
            .filter(|&r| r > 0.0);
        Ok(Self {
            axial_ball: pieces.first().and_then(|piece| piece.low.spherical_nose()),
            directional_bands: directional::bands(&offset),
            bvh,
            swept_bound,
            offset,
            pieces,
            implicit_top_radius,
            tolerance: budget.share(ToleranceStage::Contact).min(1e-6),
            backend: ContactBackend::from_bvh(bvh),
            candidate_culler: None,
        })
    }

    /// Axial position relative to the programmed tip and radius of the
    /// prepared envelope's lowest cutting disk, including any allowance.
    /// A point contact or a noncutting bottom has no such disk.
    pub fn cutting_bottom_disk(&self) -> Option<(f64, f64)> {
        let first = self.pieces.first()?;
        let radius = first.low.cap_radius();
        (first.role == SegmentRole::Cutting && radius > 0.0).then(|| (first.low.lowest_z(), radius))
    }

    /// Selects the scalar reference or detected SIMD backend for batches.
    pub fn with_backend(mut self, backend: ContactBackend) -> Self {
        self.backend = backend;
        self
    }

    /// Supplies a conservative radial culler for shared grid candidate packets.
    pub fn with_candidate_culler(mut self, culler: &'m dyn CandidateCull) -> Self {
        self.candidate_culler = Some(culler);
        self
    }

    /// Upper bound in millimetres on numerical refinement error in contact
    /// height, excluding floating-point roundoff and mesh tessellation.
    pub const fn numerical_tolerance(&self) -> f64 {
        self.tolerance
    }

    /// Descends from the upper limit to the first contact.
    ///
    /// A miss returns `t_min`. An already penetrating start pose is an
    /// error. Winding affects the reported normal, while contact itself
    /// uses the two-sided mesh.
    pub fn locate(&self, query: &LocateQuery) -> Result<Contact, ContactError> {
        self.locate_with(query, &mut Scratch::default())
    }

    /// Locates each query in order, in the active Rayon pool.
    pub fn locate_batch(&self, queries: &[LocateQuery]) -> Vec<Result<Contact, ContactError>> {
        self.locate_queries(queries, true)
    }

    pub(super) fn locate_batch_unshared(
        &self,
        queries: &[LocateQuery],
    ) -> Vec<Result<Contact, ContactError>> {
        // Guides have an outer Rayon dimension already. Keep the initial
        // queries ordered on that worker and reuse its candidate scratch.
        let mut scratch = Scratch::batch(self.backend, false);
        queries
            .iter()
            .map(|query| self.locate_with(query, &mut scratch))
            .collect()
    }

    fn locate_queries(
        &self,
        queries: &[LocateQuery],
        reuse: bool,
    ) -> Vec<Result<Contact, ContactError>> {
        queries
            .par_chunks(64)
            .map_init(
                || Scratch::batch(self.backend, reuse),
                |scratch, packet| {
                    scratch.directional.begin_packet();
                    packet
                        .iter()
                        .map(|query| self.locate_with(query, scratch))
                        .collect::<Vec<_>>()
                },
            )
            .flat_map_iter(|packet| packet)
            .collect()
    }

    /// Locates transverse fibres in input order from both endpoints.
    ///
    /// An already penetrating endpoint is reported in that endpoint's
    /// result. A miss from an endpoint returns the opposite limit.
    pub fn locate_push_fibres(
        &self,
        guides: &[Point3],
        axis: Unit3,
        direction: Unit3,
        [t_min, t_max]: [f64; 2],
    ) -> Result<Vec<PushFibre>, ContactError> {
        let base = LocateQuery {
            direction,
            ..LocateQuery::axial(Point3::ZERO, axis, t_min, t_max)
        };
        base.validate()?;
        if axis.get().dot(direction.get()).abs() > 16.0 * f64::EPSILON {
            return Err(ContactError::InvalidPushDirection {
                location: guides.first().copied().filter(|point| point.is_finite()),
            });
        }
        let reverse_direction =
            checked_direction(-direction.get(), "Push direction", Point3::ZERO)?;
        Ok(guides
            .par_chunks(64)
            .map_init(
                || Scratch::batch(self.backend, true),
                |scratch, packet| {
                    scratch.directional.begin_packet();
                    packet
                        .iter()
                        .map(|&guide| {
                            let query = LocateQuery { guide, ..base };
                            let reverse = LocateQuery {
                                direction: reverse_direction,
                                t_min: -t_max,
                                t_max: -t_min,
                                ..query
                            };
                            PushFibre {
                                from_max: self.locate_with(&query, scratch),
                                from_min: self.locate_with(&reverse, scratch).map(|contact| {
                                    Contact {
                                        t: -contact.t,
                                        ..contact
                                    }
                                }),
                            }
                        })
                        .collect::<Vec<_>>()
                },
            )
            .flat_map_iter(|packet| packet)
            .collect())
    }

    /// Locates a perpendicular grid in row-major order.
    ///
    /// Grid-wide validation errors are returned before the per-point results.
    /// A zero-size dimension produces an empty result.
    pub fn locate_grid(
        &self,
        grid: &LocateGrid,
    ) -> Result<Vec<Result<Contact, ContactError>>, ContactError> {
        let base = LocateQuery::axial(grid.origin, grid.axis, grid.t_min, grid.t_max);
        base.validate()?;
        let invalid = |what| ContactError::InvalidGrid {
            location: grid.origin,
            what,
        };
        if !grid.step.is_finite() || grid.step <= 0.0 {
            return Err(invalid("Grid spacing must be finite and positive."));
        }
        let axis = grid.axis.get().normalize();
        let x = grid.x_dir.get().normalize();
        let dot = x.dot(axis);
        if dot.abs() > 1e-9 {
            return Err(invalid("Grid X must be perpendicular to the tool axis."));
        }
        let x = (x - axis * dot).normalize();
        let y = axis.cross(x);
        let count = grid
            .nx
            .checked_mul(grid.ny)
            .ok_or_else(|| invalid("Grid size overflow."))?;
        let mut results = Vec::new();
        results
            .try_reserve_exact(count)
            .map_err(|_| invalid("Grid is too large."))?;
        let block_width = ((self.swept_bound.r_max / grid.step) as usize).clamp(1, 8);
        (0..count)
            .into_par_iter()
            .map_init(
                || GridScratch::new(self.backend),
                |scratch, i| {
                    let column = i % grid.nx;
                    let row = i / grid.nx;
                    let yy = row as f64 * grid.step;
                    let at_column =
                        |column: usize| grid.origin + x * (column as f64 * grid.step) + y * yy;
                    if block_width == 1 {
                        let query = LocateQuery {
                            guide: at_column(column),
                            ..base
                        };
                        query.validate()?;
                        return self.locate_axial_with(&query, &mut scratch.axial);
                    }
                    let block = column / block_width * block_width;
                    let key = [row, block];
                    if scratch.key != Some(key) {
                        let last = (block.saturating_add(block_width - 1)).min(grid.nx - 1);
                        let center = (block as f64).midpoint(last as f64) * grid.step;
                        let anchor = grid.origin + x * center + y * yy;
                        let reach = grid.step * (last - block) as f64 * 0.5;
                        scratch.prepare(
                            self,
                            &LocateQuery {
                                guide: anchor,
                                ..base
                            },
                            reach,
                            key,
                        );
                        for (slot, column) in (block..=last).enumerate() {
                            scratch.guides[slot] = at_column(column);
                        }
                        scratch.filter(self, last - block + 1);
                    }
                    let slot = column - block;
                    let guide = scratch.guides[slot];
                    let query = LocateQuery { guide, ..base };
                    query.validate()?;
                    let hits = &scratch.hits[scratch.offsets[slot]..scratch.offsets[slot + 1]];
                    let scale = guide.abs().max_element();
                    let projection = if scratch.world && scale <= f64::MAX * 0.5 {
                        Some(BlockProjection::World)
                    } else if scratch.defer_tilted && scale <= DEFER_LIMIT {
                        Some(BlockProjection::Tilted {
                            shift_z: scratch.centers_z[slot],
                            padding: scratch.padding,
                        })
                    } else {
                        None
                    };
                    if let Some(projection) = projection {
                        return self.locate_axial_candidates(
                            &query,
                            &mut scratch.axial,
                            None,
                            Some(BlockCandidates {
                                triangles: &scratch.block_triangles,
                                hits,
                                projection,
                            }),
                        );
                    }
                    scratch.filtered.clear();
                    scratch.filtered.extend(
                        hits.iter()
                            .map(|hit| scratch.bounds.index[hit.candidate as usize]),
                    );
                    self.locate_axial_candidates(
                        &query,
                        &mut scratch.axial,
                        scratch.frame.map(|_| scratch.filtered.as_slice()),
                        None,
                    )
                },
            )
            .collect_into_vec(&mut results);
        Ok(results)
    }

    fn locate_with(
        &self,
        query: &LocateQuery,
        scratch: &mut Scratch,
    ) -> Result<Contact, ContactError> {
        query.validate()?;
        let axis = query.axis.get().normalize();
        let direction = query.direction.get().normalize();
        if (axis - direction).abs().max_element() <= 4.0 * f64::EPSILON {
            self.locate_axial_with(query, &mut scratch.axial)
        } else {
            self.locate_directional_with(
                query,
                &mut scratch.directional,
                &mut scratch.axial,
                scratch.reuse,
            )
        }
    }

    /// Runs the directional solver even when the projection is axial.
    pub fn locate_directional(&self, query: &LocateQuery) -> Result<Contact, ContactError> {
        query.validate()?;
        self.locate_directional_with(
            query,
            &mut directional::Scratch::default(),
            &mut CandidateScratch::default(),
            false,
        )
    }

    fn locate_axial_with(
        &self,
        query: &LocateQuery,
        scratch: &mut CandidateScratch,
    ) -> Result<Contact, ContactError> {
        self.locate_axial_candidates(query, scratch, None, None)
    }

    fn locate_axial_candidates(
        &self,
        query: &LocateQuery,
        scratch: &mut CandidateScratch,
        candidates: Option<&[u32]>,
        block: Option<BlockCandidates<'_>>,
    ) -> Result<Contact, ContactError> {
        let axis = query.axis.get().normalize();
        let tip_at = |t| query.guide + axis * t;
        let start_tip = tip_at(query.t_max);
        let end_tip = tip_at(query.t_min);
        if !start_tip.is_finite() || !end_tip.is_finite() {
            return Err(ContactError::NonFinite {
                what: "Locate endpoint",
                location: Some(query.guide),
            });
        }
        let pose = ToolPose {
            tip: query.guide,
            axis: query.axis,
        };
        let bound = self.swept_bound;
        // Cover roundoff in the part-frame BVH query. All geometric
        // inclusion decisions then use the local coordinates.
        // A longer search interval can expand the broad phase but must
        // not turn distinct contacts into a tie.
        let scale = query
            .guide
            .abs()
            .max_element()
            .max(bound.r_max)
            .max(bound.z_low.abs())
            .max(bound.z_high.abs());
        let padding = roundoff(scale.max(query.t_min.abs()).max(query.t_max.abs()));
        let frame = if block.is_some() {
            pose.to_tool_frame()?
        } else if let Some(indices) = candidates {
            scratch.gather_indices(self.bvh, pose, indices)?
        } else {
            scratch.gather(
                self.bvh,
                pose,
                &[bound],
                [query.t_min, query.t_max],
                padding,
            )?
        };
        // The witness, and the first contact height of all hits so far.
        let mut best = surface::Peak::new();
        let key = |(index, piece): (u32, &Piece), hit: Hit| (index, hit.feature, piece.band_index);
        let precision = || ContactError::Precision {
            location: query.guide,
        };
        let padded_radius = bound.r_max + roundoff(bound.r_max);
        let radial_limit_squared = padded_radius * padded_radius;
        let candidates = block.map_or(scratch.triangles.len(), |block| block.hits.len());
        for i in 0..candidates {
            // A triangle that could tie the first contact is still solved.
            let minimum = best.top().map_or(query.t_min, |hit| hit.t - padding);
            let (candidate, points, radial_squared, max_z) = if let Some(block) = block {
                let hit = block.hits[i];
                let cached = &block.triangles[hit.candidate as usize];
                let candidate = &cached.triangle;
                match block.projection {
                    BlockProjection::World => (
                        candidate,
                        None,
                        hit.distance_squared,
                        cached.max_z - pose.tip.z,
                    ),
                    BlockProjection::Tilted { shift_z, padding } => {
                        let bound_error = cached.transform_error + padding;
                        let upper = (cached.max_z - shift_z + bound_error) - bound.z_low;
                        let tolerance =
                            roundoff(upper.abs().max(minimum.abs()).max(query.t_max.abs()));
                        if upper + tolerance < minimum && upper < query.t_max - tolerance {
                            continue;
                        }
                        let points = candidate
                            .points
                            .map(|p| frame.apply_vec(VecIn::new(p - pose.tip)).into_inner());
                        let radial = Triangle::radial_bounds_distance_squared(points);
                        if radial > radial_limit_squared {
                            continue;
                        }
                        let [a, b, c] = points;
                        (candidate, Some(points), radial, a.z.max(b.z).max(c.z))
                    }
                }
            } else {
                let candidate = &scratch.triangles[i];
                let radial_squared = Triangle::radial_bounds_distance_squared(candidate.points);
                if radial_squared > radial_limit_squared {
                    continue;
                }
                let [a, b, c] = candidate.points;
                (
                    candidate,
                    Some(candidate.points),
                    radial_squared,
                    a.z.max(b.z).max(c.z),
                )
            };
            let upper = max_z - bound.z_low;
            let below_start = upper < query.t_max - roundoff(upper.abs().max(query.t_max.abs()));
            if below_start {
                if upper + roundoff(upper.abs().max(minimum.abs())) < minimum {
                    continue;
                }
                if let Some((center, radius)) = self.axial_ball {
                    // Every point of this triangle remains below the ball
                    // center as the tool moves farther toward the start.
                    // There only the spherical nose can reach it, and the
                    // box-to-center distance increases with travel.
                    let pad =
                        roundoff(center.abs().max(radius).max(minimum.abs()).max(max_z.abs()));
                    let axial = minimum + center - max_z;
                    let padded_sphere_squared = (radius + 4.0 * pad).powi(2);
                    if axial > pad
                        && padded_sphere_squared.is_normal()
                        && radial_squared + axial * axial > padded_sphere_squared
                    {
                        continue;
                    }
                }
            }
            let points = points.unwrap_or_else(|| {
                candidate
                    .points
                    .map(|point| relative_z_up(point - pose.tip, frame))
            });
            let triangle = Triangle::new(points, candidate.vertices);
            let mut previous_slab: Option<&Piece> = None;
            for piece in &self.pieces {
                let has_interior = piece.low.lowest_z() < -piece.high.lowest_z();
                let previous_piece = if has_interior {
                    previous_slab.replace(piece)
                } else {
                    None
                };
                if below_start && !piece.visible_from_above {
                    continue;
                }
                let upper = triangle.max_z - piece.low.lowest_z();
                let lower = triangle.min_z + piece.high.lowest_z();
                let eps = roundoff(upper.abs().max(lower.abs()).max(query.t_max.abs()));
                if lower > query.t_max + eps || (below_start && upper + eps < minimum) {
                    continue;
                }
                let Some(mut hit) = piece
                    .low
                    .solve(&triangle, &self.offset, false, self.tolerance)
                    .map_err(|()| precision())?
                else {
                    continue;
                };
                if hit.t > query.t_max + eps {
                    let Some(exit) = piece
                        .high
                        .solve(&triangle.reflected(), &self.offset, true, self.tolerance)
                        .map_err(|()| precision())?
                    else {
                        continue;
                    };
                    let exit_t = -exit.t;
                    if exit_t > query.t_max + eps {
                        continue;
                    }
                    let radius = piece.low.radius();
                    if exit_t < query.t_max - eps
                        && has_interior
                        && triangle.min_radius() < radius - roundoff(radius)
                    {
                        return Err(ContactError::StartInCollision {
                            location: start_tip,
                            triangle: candidate.index,
                        });
                    }
                    // At an exit or during radial grazing the translation
                    // starts in contact. Interpolate the two witnesses at
                    // the requested parameter within this filled slab.
                    let blend = ((query.t_max - exit_t) / (hit.t - exit_t)).clamp(0.0, 1.0);
                    let exit_point = Point3::new(exit.point.x, exit.point.y, -exit.point.z);
                    hit.point = exit_point.lerp(hit.point, blend);
                    hit.feature = triangle.feature_at(hit.point);
                    hit.t = query.t_max;
                } else if (hit.t - query.t_max).abs() <= eps
                    && let Some(previous_piece) = previous_piece
                    && interior_seam(previous_piece, piece, &triangle, query.t_max, eps)
                {
                    return Err(ContactError::StartInCollision {
                        location: start_tip,
                        triangle: candidate.index,
                    });
                }
                if hit.t < query.t_min - roundoff(hit.t.abs().max(query.t_min.abs())) {
                    continue;
                }
                hit.t = hit.t.clamp(query.t_min, query.t_max);
                best.consider(hit, (candidate.index, piece), scale, key);
            }
        }
        let Some((hit, (index, piece), t)) = best.finish(scale, key) else {
            return Ok(miss(query.t_min, end_tip));
        };
        let cc_normal = contact_normal(self.bvh.mesh(), index, hit.feature);
        let to_part = frame.inverse();
        let cc_point = pose.tip + to_part.apply_vec(VecIn::new(hit.point)).into_inner();
        if !cc_point.is_finite() {
            return Err(ContactError::NonFinite {
                what: "Cutter contact point",
                location: Some(query.guide),
            });
        }
        let implicit_cap = self.implicit_top_radius.is_some_and(|r| {
            let tool_z = hit.point.z - hit.t;
            let z_top = bound.z_high;
            (tool_z - z_top).abs() <= roundoff(hit.point.z.abs().max(hit.t.abs()).max(z_top.abs()))
                && {
                    let radial = surface::length(surface::radial(hit.point));
                    radial < r - roundoff(r) || (hit.t == query.t_max && radial <= r + roundoff(r))
                }
        });
        let band_index = (!implicit_cap).then_some(piece.band_index);
        Ok(Contact {
            t,
            tip: tip_at(t),
            touched: true,
            triangle: Some(index),
            feature: hit.feature,
            cc_point,
            cc_normal,
            tool_normal: self.tool_normal(
                band_index,
                hit.point.with_z(hit.point.z - hit.t),
                to_part,
            ),
            band_index,
            role: if implicit_cap {
                SegmentRole::NonCutting
            } else {
                piece.role
            },
        })
    }

    fn tool_normal(
        &self,
        band_index: Option<usize>,
        tool_point: Point3,
        to_part: Rigid<Tool, Part>,
    ) -> Option<Unit3> {
        let normal = match band_index {
            None => Vec3::Z, // Implicit top cap.
            Some(i) => match *self.offset.segments().get(i)? {
                ProfileSegment::Line { start, end, .. } => {
                    meridian_normal(tool_point, end.z - start.z, start.r - end.r)?
                }
                ProfileSegment::Arc { center, ccw, .. } => {
                    let normal = if center.r == 0.0 {
                        tool_point.with_z(tool_point.z - center.z)
                    } else {
                        let radius = chipwise_trig::hypot(tool_point.x, tool_point.y);
                        meridian_normal(tool_point, radius - center.r, tool_point.z - center.z)?
                    };
                    if ccw { normal } else { -normal }
                }
            },
        };
        let scaled = normal / normal.abs().max_element();
        Unit3::new(to_part.apply_vec(VecIn::new(scaled)).into_inner())
    }
}

// A nonzero radial component at the axis has no unique azimuth, as at
// the point of a cone. A purely axial normal needs no radial direction.
fn meridian_normal(point: Point3, radial: f64, axial: f64) -> Option<Vec3> {
    if radial == 0.0 {
        return Some(Vec3::Z * axial);
    }
    let radius = chipwise_trig::hypot(point.x, point.y);
    (radius > 0.0).then(|| {
        Vec3::new(
            (point.x / radius) * radial,
            (point.y / radius) * radial,
            axial,
        )
    })
}

// Keep all coordinates, subtractions and quaternion products well within
// the finite range when deferring the tilted point transform.
const DEFER_LIMIT: f64 = 1e140;

#[derive(Clone, Copy)]
enum BlockProjection {
    World,
    Tilted { shift_z: f64, padding: f64 },
}

#[derive(Clone, Copy)]
struct BlockCandidates<'a> {
    triangles: &'a [BlockTriangle],
    hits: &'a [RadialMatch],
    projection: BlockProjection,
}

struct BlockTriangle {
    triangle: ToolTriangle,
    max_z: f64,
    transform_error: f64,
}

#[derive(Default)]
struct GridScratch {
    axial: CandidateScratch,
    key: Option<[usize; 2]>,
    anchor: Point3,
    frame: Option<Rigid<Part, Tool>>,
    bounds: grid_filter::GridBounds,
    block_triangles: Vec<BlockTriangle>,
    world: bool,
    defer_tilted: bool,
    centers_z: [f64; 8],
    hits: Vec<RadialMatch>,
    guides: [Point3; 8],
    offsets: [usize; 9],
    filtered: Vec<u32>,
    padding: f64,
}

impl GridScratch {
    fn new(backend: ContactBackend) -> Self {
        Self {
            axial: CandidateScratch::batch(backend),
            ..Self::default()
        }
    }

    fn prepare(&mut self, locator: &Locator<'_>, query: &LocateQuery, reach: f64, key: [usize; 2]) {
        let bound = locator.swept_bound;
        let pose = ToolPose {
            tip: query.guide,
            axis: query.axis,
        };
        self.key = Some(key);
        self.anchor = pose.tip;
        self.bounds.clear();
        let scale = self
            .anchor
            .abs()
            .max_element()
            .max(query.t_min.abs())
            .max(query.t_max.abs())
            .max(bound.r_max)
            .max(bound.z_low.abs())
            .max(bound.z_high.abs());
        self.padding = 8.0 * roundoff(scale + reach);
        self.block_triangles.clear();
        let mesh = locator.bvh.mesh();
        let bounds = mesh.bounds();
        let mesh_scale = bounds.min.abs().max(bounds.max.abs()).max_element();
        self.world = query.axis.get().normalize() == Vec3::Z
            && self.anchor.abs().max_element() <= f64::MAX * 0.5
            && mesh_scale <= f64::MAX * 0.5;
        self.defer_tilted = false;
        let interval = [query.t_min, query.t_max];
        let padding = reach + self.padding;
        if self.world {
            self.frame = None;
            let Ok(indices) =
                self.axial
                    .gather_bounds(locator.bvh, pose, &[bound], interval, padding)
            else {
                self.world = false;
                return;
            };
            let mesh = locator.bvh.mesh();
            let padded = bound.r_max + roundoff(bound.r_max);
            for &index in indices {
                let vertices = mesh.triangles()[index as usize];
                let points = vertices.map(|id| mesh.vertices()[id as usize]);
                let [a, b, c] = points;
                let min = a.min(b).min(c);
                let max = a.max(b).max(c);
                // Translation is monotone, so translating either endpoint
                // gives the exact radial distance squared and axial bound.
                self.bounds
                    .push(index, min.truncate(), max.truncate(), padded);
                self.block_triangles.push(BlockTriangle {
                    triangle: ToolTriangle {
                        index,
                        vertices,
                        points,
                    },
                    max_z: max.z,
                    transform_error: 0.0,
                });
            }
            return;
        }
        self.frame = self
            .axial
            .gather(locator.bvh, pose, &[bound], interval, padding)
            .ok();
        if self.frame.is_some() {
            self.defer_tilted =
                mesh_scale <= DEFER_LIMIT && self.anchor.abs().max_element() <= DEFER_LIMIT;
            for triangle in &self.axial.triangles {
                let [a, b, c] = triangle.points.map(surface::radial);
                let [p, q, r] = triangle.points;
                let error = 8.0 * roundoff(p.abs().max(q.abs()).max(r.abs()).max_element());
                // Include cancellation error from the block-local transform,
                // including triangles with vertices far from the grid.
                self.bounds.push(
                    triangle.index,
                    a.min(b).min(c),
                    a.max(b).max(c),
                    bound.r_max + self.padding + error,
                );
                if self.defer_tilted {
                    self.block_triangles.push(BlockTriangle {
                        triangle: ToolTriangle {
                            index: triangle.index,
                            vertices: triangle.vertices,
                            points: triangle.vertices.map(|id| mesh.vertices()[id as usize]),
                        },
                        max_z: p.z.max(q.z).max(r.z),
                        transform_error: error,
                    });
                }
            }
        }
    }

    fn filter(&mut self, locator: &Locator<'_>, count: usize) {
        self.offsets.fill(0);
        self.hits.clear();
        let mut centers = [[0.0; 2]; 8];
        if self.world {
            for (center, guide) in centers.iter_mut().zip(self.guides) {
                *center = guide.truncate().to_array();
            }
        } else if let Some(frame) = self.frame {
            for ((center, z), &guide) in centers
                .iter_mut()
                .zip(&mut self.centers_z)
                .zip(&self.guides)
            {
                let position = frame
                    .apply_vec(VecIn::new(guide - self.anchor))
                    .into_inner();
                *center = position.truncate().to_array();
                *z = position.z;
            }
        } else {
            return;
        }
        self.bounds.filter(
            &centers[..count],
            locator.backend,
            locator.candidate_culler,
            &mut self.hits,
        );
        for hit in &self.hits {
            self.offsets[hit.query as usize + 1] += 1;
        }
        for slot in 0..count {
            self.offsets[slot + 1] += self.offsets[slot];
        }
    }
}

#[derive(Default)]
struct Scratch {
    axial: CandidateScratch,
    directional: directional::Scratch,
    reuse: bool,
}

impl Scratch {
    fn batch(backend: ContactBackend, reuse: bool) -> Self {
        Self {
            reuse,
            axial: CandidateScratch::batch(backend),
            directional: directional::Scratch::batch(backend),
        }
    }
}

fn miss(t: f64, tip: Point3) -> Contact {
    Contact {
        t,
        tip,
        touched: false,
        triangle: None,
        feature: ContactFeature::Facet,
        cc_point: tip,
        cc_normal: None,
        tool_normal: None,
        band_index: None,
        role: SegmentRole::Cutting,
    }
}

fn contact_normal(mesh: &TriMesh, triangle: u32, feature: ContactFeature) -> Option<Unit3> {
    match feature {
        ContactFeature::Vertex(vertex) => mesh.vertex_pseudo_normal(vertex),
        ContactFeature::Edge(edge) => mesh.edge_pseudo_normal(edge),
        ContactFeature::Facet => mesh.triangle_normal(triangle),
    }
}

fn interior_seam(
    previous: &Piece,
    next: &Piece,
    triangle: &Triangle,
    tip_z: f64,
    eps: f64,
) -> bool {
    let seam = next.low.lowest_z();
    let radius = previous.high.cap_radius().min(next.low.cap_radius());
    previous.low.lowest_z() < seam
        && seam < -next.high.lowest_z()
        && seam == -previous.high.lowest_z()
        && (triangle.min_z - tip_z - seam).abs() <= eps
        && (triangle.max_z - tip_z - seam).abs() <= eps
        && triangle.min_radius() < radius - roundoff(radius)
}

// WP-11 reuses the directional feature equations without changing locate.
pub(crate) use directional::PushNarrow;
