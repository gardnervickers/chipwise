//! Adaptive accessibility certificates on the sphere.

use std::{collections::BTreeMap, f64::consts::PI, sync::OnceLock};

use chipwise_cutter::Assembly;
use chipwise_geom::{Aabb3, Point3, Unit3, Vec3};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use super::{
    extended,
    narrow::{self, Precision, Separation},
    pose_query::{Contact, Query, contact, intersects_convex_removal, validate_pose},
    removal,
    scene::ClearanceScene,
    solid::{Exclusion, MAX_COORDINATE, PlacedTool, Prepared, Solid, prepare_assembly},
    support::{ContactError, ToolPose, invalid},
};

const ANGULAR_PAD: f64 = 128.0 * f64::EPSILON;
const MAX_DEPTH: u8 = 8;
const MIN_RESOLUTION: f64 = PI / 360.0;
const POINT_CHUNK: usize = 32;

/// One surface location and its permitted approach cone, in the part frame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccessPoint {
    /// Surface point and center of the local cutting contact exception.
    pub point: Point3,
    /// Surface normal pointing out of the material.
    pub normal: Unit3,
    /// Fixed displacement from the surface point to the programmed tool tip.
    pub tip_offset: Option<Vec3>,
}

/// Accuracy and angular limits for an accessibility map.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct MapOptions {
    /// Query accuracy and cutting penetration allowance in millimetres.
    pub tolerance: f64,
    /// Maximum angle from the surface normal in radians, from zero through π.
    pub max_angle: f64,
    /// Target maximum cap radius for unresolved cells, in radians.
    /// Supported values range from 0.5° through 180°.
    pub resolution: f64,
}

impl Default for MapOptions {
    fn default() -> Self {
        Self {
            tolerance: 0.003,
            max_angle: PI / 2.0,
            resolution: 2.0_f64.to_radians(),
        }
    }
}

impl MapOptions {
    /// Validates the angular and distance tolerances at a diagnostic location.
    pub fn validate(&self, location: Point3) -> Result<(), ContactError> {
        if !(0.0..=PI).contains(&self.max_angle)
            || !(MIN_RESOLUTION..=PI).contains(&self.resolution)
        {
            return Err(invalid(
                location,
                "Supply a normal angle from 0° through 180° and a map resolution from 0.5° through 180°",
            ));
        }
        if !self.tolerance.is_finite() || self.tolerance <= 0.0 {
            return Err(invalid(
                location,
                "Supply a finite, positive clearance tolerance",
            ));
        }
        Ok(())
    }
}

/// Stable octahedral cell identifier, independent of the scene and point.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccessCellId(u32);

impl AccessCellId {
    /// Numeric identifier. Roots are 8 through 15 and each child appends
    /// two bits to its parent's identifier.
    pub fn raw(self) -> u32 {
        self.0
    }

    fn child(self, index: usize) -> Self {
        Self((self.0 << 2) | index as u32)
    }
}

/// Evidence about the directions in a terminal accessibility cell.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccessStatus {
    /// The entire cell meets the scene clearance rules.
    Clear {
        /// Certified lower bound in millimetres over the entire cell.
        #[serde(with = "extended")]
        min_margin: f64,
    },
    /// The cell center violates a clearance rule at the requested point.
    Blocked {
        /// Center-pose witness of the violation.
        witness: Contact,
    },
    /// The solve did not certify the entire cell or find a blocking witness.
    Unknown,
}

/// A terminal spherical triangle and its covering cap.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AccessCell {
    /// Stable path in the global spherical subdivision.
    pub id: AccessCellId,
    /// Cap center, also the direction of the center-pose query.
    pub center: Unit3,
    /// Unit directions at the three triangle corners.
    pub vertices: [Unit3; 3],
    /// Conservative angular radius of the cap in radians.
    pub radius: f64,
    /// Evidence about clearance at the cell.
    pub status: AccessStatus,
    /// Certified margin for just the center, when inside the normal cone
    /// and certified. A center certificate cannot certify nearby directions.
    #[serde(with = "extended::optional")]
    pub center_margin: Option<f64>,
}

impl AccessCell {
    /// Whether the direction is in the spherical triangle, including its boundary.
    pub fn contains(&self, direction: Unit3) -> bool {
        contains(self.vertices, direction) && self.center.angle_to(&direction) <= self.radius
    }
}

/// Deterministic map work counters, excluding the separate normal-axis query.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct MapCounters {
    /// Cells whose clearance geometry was evaluated at this point.
    pub cells_tested: usize,
    /// Cells replaced by their four children.
    pub cells_refined: usize,
    /// Cells skipped because they do not intersect the normal cone.
    pub cells_pruned: usize,
    /// Cells certified from the immediately preceding point in the same batch chunk.
    pub cells_reused: usize,
}

/// Certified directions at one surface location.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessMap {
    /// Location and normal used to build the map.
    pub point: AccessPoint,
    /// Terminal cells in depth-first subdivision order.
    pub cells: Vec<AccessCell>,
    /// Deterministic work for this location.
    pub counters: MapCounters,
    /// Options used to build the map.
    pub options: MapOptions,
    /// Independently certified margin for the exact surface normal.
    #[serde(with = "extended::optional")]
    pub normal_margin: Option<f64>,
    #[serde(skip)]
    leaves: BTreeMap<AccessCellId, usize>,
}

impl AccessMap {
    /// Looks up a certified triangle containing the direction, within the
    /// allowed normal cone. Adjacent triangles can share a boundary.
    pub fn clear_cell(&self, direction: Unit3) -> Option<&AccessCell> {
        if !inside_cone(self.point.normal, direction, self.options.max_angle) {
            return None;
        }
        self.find(direction, |cell| {
            matches!(cell.status, AccessStatus::Clear { .. }).then_some(cell)
        })
    }

    /// Returns the covered cell margin or a certificate at the exact
    /// sampled direction, within the allowed normal cone.
    pub fn certified_margin(&self, direction: Unit3) -> Option<f64> {
        if !inside_cone(self.point.normal, direction, self.options.max_angle) {
            return None;
        }
        if direction == self.point.normal && self.normal_margin.is_some() {
            return self.normal_margin;
        }
        self.find(direction, |cell| match cell.status {
            AccessStatus::Clear { min_margin } => Some(min_margin),
            _ if direction == cell.center => cell.center_margin,
            _ => None,
        })
    }

    fn find<'a, T>(
        &'a self,
        direction: Unit3,
        visit: impl Fn(&'a AccessCell) -> Option<T>,
    ) -> Option<T> {
        roots()
            .iter()
            .copied()
            .find_map(|root| self.find_in(root, direction, &visit))
    }

    fn find_in<'a, T>(
        &'a self,
        cell: Triangle,
        direction: Unit3,
        visit: &impl Fn(&'a AccessCell) -> Option<T>,
    ) -> Option<T> {
        if !contains(cell.vertices, direction)
            || !cell.intersects(self.point.normal, self.options.max_angle)
        {
            return None;
        }
        if let Some(&index) = self.leaves.get(&cell.id) {
            let leaf = self.cells.get(index).filter(|leaf| leaf.id == cell.id)?;
            return leaf.contains(direction).then(|| visit(leaf)).flatten();
        }
        if cell.radius <= self.options.resolution || cell.depth == MAX_DEPTH {
            return None;
        }
        cell.children()
            .into_iter()
            .find_map(|child| self.find_in(child, direction, visit))
    }
}

/// Builds one map per point in input order against the supplied scene and assembly.
///
/// Clearance applies to stationary programmed tips. A cell certificate uses a
/// separating plane or debits the center bound by the maximum rigid tool travel
/// over its cap. The cutting-part contact exception follows [super::accessibility].
/// A witness at the center alone does not exclude other directions in its cell.
pub fn accessibility_map(
    scene: &ClearanceScene<'_>,
    assembly: &Assembly,
    points: &[AccessPoint],
    options: &MapOptions,
) -> Result<Vec<AccessMap>, ContactError> {
    let location = points.first().map_or(Point3::ZERO, |point| point.point);
    options.validate(location)?;
    let radius = assembly.cutter().profile().max_radius() + options.tolerance;
    if !radius.is_finite() {
        return Err(invalid(
            location,
            "The intended contact ball exceeds the supported coordinate range",
        ));
    }
    let tool = prepare_assembly(assembly)?;
    let query = MapQuery {
        scene,
        tool: &tool,
        options: *options,
        radius,
    };
    let chunks: Vec<_> = points
        .par_chunks(POINT_CHUNK)
        .map(|points| -> Result<_, ContactError> {
            let mut maps = Vec::with_capacity(points.len());
            let mut previous = Previous::default();
            for &point in points {
                let (map, certificates) = query.map(point, &previous)?;
                previous = certificates;
                maps.push(map);
            }
            Ok(maps)
        })
        .collect();
    let mut maps = Vec::with_capacity(points.len());
    for chunk in chunks {
        maps.extend(chunk?);
    }
    Ok(maps)
}

#[derive(Clone, Copy)]
struct Triangle {
    id: AccessCellId,
    vertices: [Unit3; 3],
    center: Unit3,
    radius: f64,
    depth: u8,
}

impl Triangle {
    fn new(id: AccessCellId, vertices: [Unit3; 3], depth: u8) -> Self {
        let [a, b, c] = vertices.map(Unit3::get);
        // Every triangle remains within one closed octant. Its positive
        // combinations of vertices cannot have a zero length.
        let center = Unit3::new(a + b + c).unwrap_or(vertices[0]);
        // The positive cone over the vertices is contained in this cap:
        // normalizing a convex combination of unit vectors can only
        // increase its (positive) dot product with the cap center.
        let radius = vertices
            .iter()
            .map(|v| center.angle_to(v))
            .fold(0.0, f64::max)
            + ANGULAR_PAD;
        Self {
            id,
            vertices,
            center,
            radius,
            depth,
        }
    }

    fn children(self) -> [Self; 4] {
        let [a, b, c] = self.vertices;
        let midpoint = |a: Unit3, b: Unit3| Unit3::new(a.get() + b.get()).unwrap_or(a);
        let ab = midpoint(a, b);
        let bc = midpoint(b, c);
        let ca = midpoint(c, a);
        let children = [[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]];
        std::array::from_fn(|index| {
            Self::new(self.id.child(index), children[index], self.depth + 1)
        })
    }

    fn intersects(self, normal: Unit3, max_angle: f64) -> bool {
        normal.angle_to(&self.center) <= max_angle + self.radius + ANGULAR_PAD
    }
}

fn roots() -> &'static [Triangle; 8] {
    static ROOTS: OnceLock<[Triangle; 8]> = OnceLock::new();
    ROOTS.get_or_init(|| {
        std::array::from_fn(|index| {
            let mut vertices = [
                if index & 1 == 0 {
                    Unit3::X
                } else {
                    Unit3::NEG_X
                },
                if index & 2 == 0 {
                    Unit3::Y
                } else {
                    Unit3::NEG_Y
                },
                if index & 4 == 0 {
                    Unit3::Z
                } else {
                    Unit3::NEG_Z
                },
            ];
            if index.count_ones() % 2 == 1 {
                vertices.swap(1, 2);
            }
            Triangle::new(AccessCellId(8 + index as u32), vertices, 0)
        })
    })
}

fn contains(vertices: [Unit3; 3], direction: Unit3) -> bool {
    let [a, b, c] = vertices.map(Unit3::get);
    let d = direction.get();
    [a.cross(b), b.cross(c), c.cross(a)]
        .into_iter()
        .all(|edge| edge.dot(d) >= -ANGULAR_PAD)
}

fn inside_cone(normal: Unit3, direction: Unit3, maximum: f64) -> bool {
    normal.angle_to(&direction) <= maximum
}

#[derive(Default)]
struct Previous {
    tip: Point3,
    margins: BTreeMap<AccessCellId, f64>,
}

struct MapQuery<'a, 'scene> {
    scene: &'a ClearanceScene<'scene>,
    tool: &'a Prepared,
    options: MapOptions,
    radius: f64,
}

struct PointQuery<'query, 'scene> {
    query: &'query MapQuery<'query, 'scene>,
    point: AccessPoint,
    tip: Point3,
    ball: Exclusion,
    previous: &'query Previous,
    displacement: f64,
}

impl MapQuery<'_, '_> {
    fn map(
        &self,
        point: AccessPoint,
        previous: &Previous,
    ) -> Result<(AccessMap, Previous), ContactError> {
        let offset = point.tip_offset.unwrap_or(Vec3::ZERO);
        let tip = point.point + offset;
        if !point.point.is_finite()
            || point.point.abs().max_element() > MAX_COORDINATE
            || !offset.is_finite()
        {
            return Err(invalid(
                point.point,
                "Supply a finite accessibility point and tip offset within the supported coordinate range",
            ));
        }
        validate_pose(
            ToolPose {
                tip,
                axis: point.normal,
            },
            self.options.tolerance,
        )?;
        let query = PointQuery {
            query: self,
            point,
            tip,
            ball: Exclusion {
                center: point.point,
                radius: self.radius,
            },
            previous,
            displacement: if tip == previous.tip {
                0.0
            } else {
                (tip - previous.tip).length()
                    + ANGULAR_PAD * (1.0 + tip.abs().max(previous.tip.abs()).max_element())
            },
        };
        let mut next = Previous {
            tip,
            margins: BTreeMap::new(),
        };
        let normal = query.evaluate(point.normal, 0.0)?;
        let mut map = AccessMap {
            point,
            cells: Vec::new(),
            counters: MapCounters::default(),
            options: self.options,
            normal_margin: normal.center_margin,
            leaves: BTreeMap::new(),
        };
        if self.options.max_angle > 0.0 {
            for &cell in roots() {
                query.cell(cell, &mut map, &mut next)?;
            }
        }
        Ok((map, next))
    }
}

struct Evaluation {
    cap_margin: f64,
    center_margin: Option<f64>,
    blocker: Option<Contact>,
    wholly_blocked: bool,
    reusable: bool,
}

impl PointQuery<'_, '_> {
    fn cell(
        &self,
        cell: Triangle,
        map: &mut AccessMap,
        next: &mut Previous,
    ) -> Result<(), ContactError> {
        if !cell.intersects(self.point.normal, self.query.options.max_angle) {
            map.counters.cells_pruned += 1;
            return Ok(());
        }
        let result = if let Some(cap_margin) = self
            .previous
            .margins
            .get(&cell.id)
            .map(|margin| margin - self.displacement)
            .filter(|margin| *margin >= 0.0)
        {
            map.counters.cells_reused += 1;
            Evaluation {
                cap_margin,
                center_margin: Some(cap_margin),
                blocker: None,
                wholly_blocked: false,
                reusable: true,
            }
        } else {
            map.counters.cells_tested += 1;
            self.evaluate(cell.center, cell.radius)?
        };
        let status = if result.cap_margin >= 0.0 {
            if result.reusable {
                next.margins.insert(cell.id, result.cap_margin);
            }
            AccessStatus::Clear {
                min_margin: result.cap_margin,
            }
        } else if !result.wholly_blocked
            && cell.radius > self.query.options.resolution
            && cell.depth < MAX_DEPTH
        {
            map.counters.cells_refined += 1;
            for child in cell.children() {
                self.cell(child, map, next)?;
            }
            return Ok(());
        } else if let Some(witness) = result.blocker {
            AccessStatus::Blocked { witness }
        } else {
            AccessStatus::Unknown
        };

        map.leaves.insert(cell.id, map.cells.len());
        map.cells.push(AccessCell {
            id: cell.id,
            center: cell.center,
            vertices: cell.vertices,
            radius: cell.radius,
            status,
            center_margin: result.center_margin.filter(|_| {
                inside_cone(self.point.normal, cell.center, self.query.options.max_angle)
            }),
        });
        Ok(())
    }

    fn evaluate(&self, direction: Unit3, angle: f64) -> Result<Evaluation, ContactError> {
        let scene = self.query.scene;
        let pose = ToolPose {
            tip: self.tip,
            axis: direction,
        };
        let placed = PlacedTool::new(pose);
        let tolerance = self.query.options.tolerance;
        let mode = Query::Access(self.ball);
        let separation = Separation {
            canceled: None,
            threshold_only: false,
            stop_below_cutoff: false,
            axial: None,
            cartesian: super::threshold::enabled(),
            simd: scene.backend() == crate::ContactBackend::Simd,
        };
        let mut cap_margin = f64::INFINITY;
        let mut center_margin = f64::INFINITY;
        let mut blocker = None;
        let mut reusable = true;
        for obstacle in &scene.obstacles {
            let Some(bounds) = obstacle.source.bounds() else {
                continue;
            };
            if !bounds.min.is_finite()
                || !bounds.max.is_finite()
                || !bounds.min.cmple(bounds.max).all()
            {
                return Err(invalid(
                    self.point.point,
                    "Invalid obstacle bounds in accessibility map",
                ));
            }
            let closed = obstacle.source.signed_distance_is_lipschitz();
            for (solids, cutting) in mode.solids(self.query.tool, obstacle.kind) {
                for solid in solids {
                    let (debit, penetration) = if cutting {
                        (obstacle.allowance, tolerance)
                    } else {
                        (obstacle.required_clearance, 0.0)
                    };
                    let threshold = debit - penetration;
                    // Exterior boundary distances use the Hausdorff bound
                    // between the two tool solids. When an obstacle point
                    // is inside either tool, its radius about the fixed tip
                    // is at most R, so its motion in the inverse tool frame
                    // obeys the same chord bound.
                    let travel = 2.0 * solid.radius_from_tip() * chipwise_trig::sin(angle / 2.0);
                    if closed {
                        let broad = plane_margin(bounds, solid, &placed, direction, angle, travel)
                            - threshold;
                        if broad >= 0.0 {
                            cap_margin = cap_margin.min(broad);
                            center_margin = center_margin.min(broad);
                            continue;
                        }
                    }

                    reusable = false;
                    // At zero offset, tool rotation leaves the contact ball
                    // invariant in tool coordinates. Each burial probe moves
                    // rigidly with its original clipped component. A shifted
                    // mask can change the probe set as the tool tilts.
                    let bounded_probes = !cutting
                        || (self.ball.center == self.tip && scene.authorized_removal.is_empty());
                    let precision = Precision {
                        tolerance,
                        cutoff: threshold + if bounded_probes { travel } else { 0.0 },
                        motion: angle > 0.0 && bounded_probes,
                    };
                    let distance =
                        if cutting && intersects_convex_removal(scene, &placed, solid, tolerance) {
                            removal::distance(
                                obstacle.source.as_ref(),
                                &scene.authorized_removal,
                                &placed,
                                solid,
                                precision,
                            )
                        } else {
                            narrow::query_distance(
                                obstacle.source.as_ref(),
                                &placed,
                                solid,
                                cutting.then_some(self.ball),
                                precision,
                                separation,
                            )?
                        };
                    let sample_margin = distance.lower - threshold;
                    center_margin = center_margin.min(sample_margin);
                    let roundoff = solid.roundoff(self.tip.abs().max_element().max(travel));
                    let lower = if angle == 0.0 {
                        sample_margin
                    } else if !bounded_probes {
                        f64::NEG_INFINITY
                    } else {
                        let mut lower = distance.continuous_lower - travel - roundoff - threshold;
                        if let Some(probe) = distance.open_probe
                            && (probe.inside || probe.outside_radius <= travel + roundoff)
                        {
                            lower = lower.min(-probe.unsigned - travel - roundoff - threshold);
                        }
                        lower.min(sample_margin)
                    };
                    cap_margin = cap_margin.min(lower);
                    if let Some((witness, feature)) = distance.witness {
                        let pad = solid
                            .roundoff(witness.obstacle.abs().max(witness.tool.abs()).max_element());
                        let margin = witness.distance - threshold + pad;
                        if margin < 0.0 {
                            let contact = contact(witness, feature, obstacle, debit);
                            // A fixed boundary point remains outside the
                            // contact ball. Its signed distance to the tool
                            // can improve by at most the cap travel.
                            if !witness.buried
                                && (!cutting || scene.authorized_removal.is_empty())
                                && margin + travel + roundoff < 0.0
                            {
                                return Ok(Evaluation {
                                    cap_margin: f64::NEG_INFINITY,
                                    center_margin: None,
                                    blocker: Some(contact),
                                    wholly_blocked: true,
                                    reusable: false,
                                });
                            }
                            blocker.get_or_insert(contact);
                        }
                    }
                }
            }
        }
        Ok(Evaluation {
            cap_margin,
            center_margin: (center_margin >= 0.0).then_some(center_margin),
            blocker,
            wholly_blocked: false,
            reusable,
        })
    }
}

fn plane_margin(
    bounds: Aabb3,
    solid: &Solid,
    placed: &PlacedTool,
    axis: Unit3,
    angle: f64,
    travel: f64,
) -> f64 {
    let tool = placed.bounds(solid);
    let gap = (tool.min - bounds.max).max(bounds.min - tool.max);
    let scale = bounds
        .min
        .abs()
        .max(bounds.max.abs())
        .max(placed.tip().abs())
        .max_element();
    let roundoff = solid.roundoff(scale.max(travel));
    let coarse = gap.max_element() - travel - roundoff;
    if coarse > 0.0 {
        return coarse;
    }
    // Choose the six axis-aligned separating planes furnished by the body
    // box. One plane applies to the entire solid, including its burial probe.
    let mut best = coarse;
    for i in 0..3 {
        for (n, position) in [
            (Vec3::AXES[i], bounds.min[i]),
            (-Vec3::AXES[i], -bounds.max[i]),
        ] {
            let theta = chipwise_trig::atan2(axis.get().cross(n).length(), axis.get().dot(n));
            let lo = (theta - angle - ANGULAR_PAD).max(0.0);
            let hi = (theta + angle + ANGULAR_PAD).min(PI);
            let support = solid.support_over_angles(lo, hi);
            best = best.max(position - placed.tip().dot(n) - support - roundoff);
        }
    }
    best
}
