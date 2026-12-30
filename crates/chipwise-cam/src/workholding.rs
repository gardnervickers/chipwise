//! Static screening of the resolved seat and the checked cutting paths.
//! Defaults and the limits of the model are documented in cam/workholding-adequacy.md.

mod grip;
pub(crate) use grip::grip_findings;

use crate::{BarBlank, Bounds, Operation, SetupProgram, fixtures, plan};
use chipwise_finding::{Class, Code, Finding, Severity, code};
use chipwise_geom::{Aabb2, Aabb3, Point2, Point3, Unit3, Vec2};
use chipwise_stockview::StockSnapshot;
use chipwise_toolpath::{MoveKind, Span, Toolpath};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;

const MIN_SUPPORT_PERCENT: f64 = 8.;
const MIN_COG_MARGIN_MM: f64 = 1.;
const MAX_OVERHANG_MM: f64 = 25.;
const MAX_AXIAL_OVERHANG_MM: f64 = 15.;
const MIN_FACTOR: f64 = 2.;
const MIN_NOMINAL_GRIP_MM: f64 = 3.;
const PLATE_CLAMP_N: f64 = 1500.;
const CONTACT_TOLERANCE_MM: f64 = 0.05;

fn caution(code: Code, detail: impl Into<String>) -> Finding {
    Finding {
        detail: Some(detail.into()),
        ..Finding::new(code, Class::Inconclusive, Severity::Warning)
    }
}

fn threshold(code: Code, observed: f64, limit: f64, detail: impl Into<String>) -> Finding {
    Finding {
        observed: Some(observed),
        limit: Some(limit),
        ..caution(code, detail)
    }
}

pub(crate) fn carried_center(setup: &Value, stock: &dyn StockSnapshot) -> Option<[f64; 3]> {
    let center = stock.center_of_volume()?.to_array();
    Some(plan::setup_transform(setup).ok()?(center))
}

#[derive(Clone, Copy)]
struct Material {
    friction: f64,
    bearing_mpa: f64,
    provisional_capacity: bool,
    peak_reserve: f64,
    axial_ratio: f64,
}

impl Material {
    fn for_stock(name: &str) -> Self {
        let (friction, bearing_mpa, peak_reserve, axial_ratio) = match name {
            "acetal" => (0.20, 30., 1.25, 0.40),
            "machinable_wax" => (0.10, 4., 1.25, 0.40),
            "aluminum" | "aluminum_cast_high_silicon" => (0.18, 85., 1.20, 0.45),
            "brass" => (0.16, 75., 1.25, 0.45),
            _ => (0.15, 100., 1.35, 0.50),
        };
        Self {
            friction,
            bearing_mpa,
            provisional_capacity: name == "machinable_wax",
            peak_reserve,
            axial_ratio,
        }
    }
}

#[derive(Clone, Copy)]
struct Contact {
    xy: Point2,
    normal_n: f64,
    local_yaw_arm_mm: f64,
}

struct Holding {
    contacts: Vec<Contact>,
    // For vise jaws take a lower bound on longitudinal contact length and
    // use the transverse jaw separation for the yaw couple.
    grip_mm: Option<f64>,
    contact_area_mm2: f64,
    jaw_reaction_z: Option<f64>,
}

impl Holding {
    fn vise(setup: &Value, footprint: Bounds, material: Material) -> Option<Self> {
        let vise = &setup["vise"];
        let width = vise["jawWidth"].as_f64()?;
        let grip = vise["gripDepth"].as_f64()?;
        let along = usize::from(vise["axis"] == "Y");
        let across = 1 - along;
        let contact = footprint;
        let length = (contact.max[along] - contact.min[along]).min(width);
        let area = grip * length;
        let rated_n = if width <= 80. {
            4000.
        } else if width <= 120. {
            8000.
        } else {
            12_000.
        };
        let normal_n =
            (rated_n * (grip / MIN_NOMINAL_GRIP_MM).min(1.)).min(material.bearing_mpa * area);
        let contacts = [contact.min[across], contact.max[across]]
            .map(|at| {
                let mut xy = midpoint(contact).truncate();
                xy[across] = at;
                Contact {
                    xy,
                    normal_n,
                    local_yaw_arm_mm: 0.,
                }
            })
            .to_vec();
        Some(Self {
            contacts,
            grip_mm: Some(grip),
            contact_area_mm2: 2. * area,
            jaw_reaction_z: Some(footprint.min[2] + grip / 2.),
        })
    }

    fn clamps(setup: &Value, stock: Bounds, material: Material, op: &str) -> Option<Self> {
        let footprint = xy_bounds(stock);
        let mut contact_area_mm2 = 0.;
        let contacts: Vec<_> = rows(&setup["fixtures"])
            .filter(|box_| box_["kind"] == "clamp" && fixtures::applies_to(box_, op))
            .filter_map(|box_| {
                let clamp = bounds(box_)?;
                if (clamp.min[2] - stock.max[2]).abs() > CONTACT_TOLERANCE_MM {
                    return None;
                }
                let patch = intersection(xy_bounds(clamp), footprint)?;
                let area = area(patch);
                contact_area_mm2 += area;
                Some(Contact {
                    xy: patch.min.midpoint(patch.max),
                    normal_n: PLATE_CLAMP_N.min(material.bearing_mpa * area),
                    local_yaw_arm_mm: (patch.max - patch.min).max_element() / 4.,
                })
            })
            .collect();
        (!contacts.is_empty()).then_some(Self {
            contacts,
            grip_mm: None,
            contact_area_mm2,
            jaw_reaction_z: None,
        })
    }

    fn normal_n(&self) -> f64 {
        self.contacts.iter().map(|contact| contact.normal_n).sum()
    }

    fn center(&self) -> Point2 {
        let total = self.normal_n();
        if total > 0. {
            self.contacts
                .iter()
                .map(|c| c.xy * c.normal_n)
                .sum::<Vec2>()
                / total
        } else {
            self.contacts.iter().map(|c| c.xy).sum::<Vec2>() / self.contacts.len() as f64
        }
    }

    fn yaw_capacity(&self, friction: f64) -> f64 {
        // A pair of opposite friction forces is a pure couple. Credit the
        // strongest pair for clamps of unequal force or with more than two toes.
        let pair = self
            .contacts
            .iter()
            .enumerate()
            .flat_map(|(i, a)| {
                self.contacts[i + 1..]
                    .iter()
                    .map(move |b| friction * a.normal_n.min(b.normal_n) * a.xy.distance(b.xy))
            })
            .fold(0., f64::max);
        self.contacts
            .iter()
            .map(|c| friction * c.normal_n * c.local_yaw_arm_mm)
            .fold(pair, f64::max)
    }

    fn tip_capacity(&self, edge: Edge, friction: f64) -> f64 {
        self.contacts
            .iter()
            .map(|contact| {
                let lever = edge.margin(contact.xy);
                if self.jaw_reaction_z.is_some() {
                    friction * contact.normal_n * lever.abs()
                } else {
                    contact.normal_n * lever.max(0.)
                }
            })
            .sum()
    }
}

fn bounds(value: &Value) -> Option<Bounds> {
    Bounds::deserialize(value).ok()
}

fn midpoint(bounds: Bounds) -> Point3 {
    Point3::from_array(bounds.min).midpoint(Point3::from_array(bounds.max))
}

fn xy_bounds(bounds: Bounds) -> Aabb2 {
    Aabb2 {
        min: Point3::from_array(bounds.min).truncate(),
        max: Point3::from_array(bounds.max).truncate(),
    }
}

fn intersection(a: Aabb2, b: Aabb2) -> Option<Aabb2> {
    let overlap = Aabb2 {
        min: a.min.max(b.min),
        max: a.max.min(b.max),
    };
    (overlap.min.cmplt(overlap.max).all()).then_some(overlap)
}

fn area(rect: Aabb2) -> f64 {
    let size = rect.max - rect.min;
    size.x * size.y
}

fn corners(rect: Aabb2) -> [Point2; 4] {
    [
        rect.min,
        Point2::new(rect.min.x, rect.max.y),
        rect.max,
        Point2::new(rect.max.x, rect.min.y),
    ]
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

struct Seat {
    source: &'static str,
    z: f64,
    contact_area_mm2: f64,
    footprint_mm2: f64,
    polygon: Vec<Point2>,
    edges: Vec<Edge>,
}

impl Seat {
    fn resolve(setup: &Value, footprint: Bounds) -> Self {
        let mode = setup["workholding"]["value"].as_str().unwrap_or("");
        let z = footprint.min[2];
        let rect = xy_bounds(footprint);
        // An explicitly separated plate cannot support the work, even if
        // the gap is smaller than the contact tolerance. Count actual support
        // boxes independently and keep missing support visible.
        let separated = |item: &Value| item["stockBottomGap"].as_f64().is_some_and(|gap| gap > 0.);
        let mut patches: Vec<_> = rows(&setup["fixtures"])
            .filter(|box_| box_["kind"] == "box" && box_["appliesTo"].as_array().is_none())
            .filter(|item| !separated(item))
            .filter_map(bounds)
            .filter(|patch| (patch.max[2] - z).abs() <= CONTACT_TOLERANCE_MM)
            .collect();
        let source = if !patches.is_empty() {
            "resolved supports"
        } else if mode == "vise"
            && setup["parallels"] != false
            && setup["vise"]["underStockClearance"].as_f64().unwrap_or(0.) == 0.
        {
            // The bare vise model has no separate geometry for nominal parallels.
            let (along, across) = if setup["vise"]["axis"] == "Y" {
                (1, 0)
            } else {
                (0, 1)
            };
            let width = setup["vise"]["jawWidth"].as_f64().unwrap_or(0.);
            let half_length = (rect.max[along] - rect.min[along]).min(width) / 2.;
            let center = rect.min[along].midpoint(rect.max[along]);
            let strip = 6.0_f64.min((rect.max[across] - rect.min[across]) / 4.);
            for (low, high) in [
                (rect.min[across], rect.min[across] + strip),
                (rect.max[across] - strip, rect.max[across]),
            ] {
                let (mut min, mut max) = (footprint.min, footprint.max);
                (min[along], max[along]) = (center - half_length, center + half_length);
                (min[across], max[across]) = (low, high);
                patches.push(Bounds { min, max });
            }
            "nominal edge parallels"
        } else if matches!(mode, "clamps" | "plate") && !rows(&setup["fixtures"]).any(separated) {
            patches.push(footprint);
            "nominal flat plate"
        } else {
            "unresolved"
        };
        let patches: Vec<_> = patches
            .into_iter()
            .filter_map(|patch| intersection(rect, xy_bounds(patch)))
            .collect();
        let polygon = hull(patches.iter().flat_map(|patch| corners(*patch)).collect());
        let edges = polygon
            .iter()
            .copied()
            .zip(polygon.iter().copied().cycle().skip(1))
            .map(|(a, b)| Edge {
                a,
                b,
                direction: (b - a).normalize(),
            })
            .collect();
        Self {
            source,
            z,
            contact_area_mm2: union_area(&patches),
            footprint_mm2: area(rect),
            polygon,
            edges,
        }
    }

    fn cog_margin(&self, point: Point2) -> Option<f64> {
        let nearest_edge = self
            .edges
            .iter()
            .map(|edge| edge.margin(point))
            .reduce(f64::min)?;
        Some(if nearest_edge < 0. {
            -self.overhang(point)
        } else {
            nearest_edge
        })
    }

    fn overhang(&self, point: Point2) -> f64 {
        if self.edges.iter().all(|edge| edge.margin(point) >= 0.) {
            0.
        } else {
            self.edges
                .iter()
                .map(|edge| edge.distance(point))
                .fold(f64::INFINITY, f64::min)
        }
    }
}

#[derive(Clone, Copy)]
struct Edge {
    a: Point2,
    b: Point2,
    direction: Vec2,
}

impl Edge {
    fn margin(self, p: Point2) -> f64 {
        self.direction.perp_dot(p - self.a)
    }

    fn distance(self, p: Point2) -> f64 {
        let along = (p - self.a)
            .dot(self.direction)
            .clamp(0., self.a.distance(self.b));
        p.distance(self.a + along * self.direction)
    }
}

fn hull(mut points: Vec<Point2>) -> Vec<Point2> {
    points.sort_by(|a, b| a.x.total_cmp(&b.x).then_with(|| a.y.total_cmp(&b.y)));
    points.dedup();
    if points.len() < 3 {
        return Vec::new();
    }
    fn half(points: impl Iterator<Item = Point2>) -> Vec<Point2> {
        let mut hull = Vec::<Point2>::new();
        for point in points {
            while let [.., a, b] = hull.as_slice() {
                if (*b - *a).perp_dot(point - *b) > 0. {
                    break;
                }
                hull.pop();
            }
            hull.push(point);
        }
        hull.pop();
        hull
    }
    let mut hull = half(points.iter().copied());
    hull.extend(half(points.into_iter().rev()));
    hull
}

fn union_area(patches: &[Aabb2]) -> f64 {
    // An empty floating-point sum would print as negative zero.
    if patches.is_empty() {
        return 0.;
    }
    let mut xs: Vec<_> = patches
        .iter()
        .flat_map(|patch| [patch.min.x, patch.max.x])
        .collect();
    xs.sort_by(f64::total_cmp);
    xs.dedup();
    xs.windows(2)
        .map(|x| {
            let mut intervals: Vec<_> = patches
                .iter()
                .filter(|patch| patch.min.x <= x[0] && patch.max.x >= x[1])
                .map(|patch| [patch.min.y, patch.max.y])
                .collect();
            intervals.sort_by(|a, b| a[0].total_cmp(&b[0]));
            let mut end = f64::NEG_INFINITY;
            let mut length = 0.;
            for [lo, hi] in intervals {
                length += (hi - end.max(lo)).max(0.);
                end = end.max(hi);
            }
            length * (x[1] - x[0])
        })
        .sum()
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub(crate) enum Classification {
    Ok,
    Unrated,
    Warn,
    Refuse,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Assessment {
    pub classification: Classification,
    pub summary: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Finding>,
    seat_source: &'static str,
    support_contact_mm2: Option<f64>,
    footprint_mm2: Option<f64>,
    support_percent: Option<f64>,
    support_polygon_mm: Vec<Point2>,
    cog_projection_mm: Option<Point2>,
    cog_source: &'static str,
    cog_margin_mm: Option<f64>,
    pub overhang_mm: Option<f64>,
    axial_overhang_mm: Option<f64>,
    safety_factor: Option<f64>,
    pub heaviest_operation: Option<OperationLoad>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationLoad {
    pub id: String,
    pub name: String,
    tangential_n: f64,
    axial_n: f64,
    lateral_n: f64,
    pull_out_n: f64,
    clamp_normal_n: Option<f64>,
    grip_mm: Option<f64>,
    holding_contact_mm2: Option<f64>,
    friction_coefficient: f64,
    sliding_capacity_n: Option<f64>,
    seat_moment_nm: Option<f64>,
    seat_moment_capacity_nm: Option<f64>,
    yaw_moment_nm: Option<f64>,
    yaw_moment_capacity_nm: Option<f64>,
    safety_factor: Option<f64>,
}

#[derive(Clone, Copy)]
enum CutMode {
    Milling,
    Facing,
    Entry,
    Cycle,
    Tap,
}

struct Force {
    tangential: f64,
    lateral: f64,
    axial: f64,
    torque_nmm: f64,
    height_bias: f64,
}

impl CutMode {
    fn is_cycle(self) -> bool {
        matches!(self, Self::Cycle | Self::Tap)
    }
}

impl Force {
    fn estimate(readouts: &Value, radius: f64, material: Material, mode: CutMode) -> Option<Self> {
        let load = &readouts["cuttingLoad"];
        let radius = load["effectiveDiameterMm"]
            .as_f64()
            .map_or(radius, |d| d / 2.);
        let torque = load["torqueNm"]
            .as_f64()
            .or_else(|| readouts["torqueNm"].as_f64())
            .unwrap_or(0.)
            * 1000.;
        let surface_speed = readouts["surfaceSpeed"].as_f64().filter(|v| *v > 0.);
        let power_kw = readouts["peakPowerKw"]
            .as_f64()
            .or_else(|| readouts["powerKw"].as_f64());
        let mean = surface_speed
            .zip(power_kw)
            .map_or(0., |(speed, power)| 60_000. * power / speed)
            .max(torque / radius);
        let resultant_factor = chipwise_feeds::engine::RESULTANT_FORCE_FACTOR;
        let resultant = load["peakResultantN"]
            .as_f64()
            .unwrap_or(mean * resultant_factor);
        let tangential = mean.max(resultant / resultant_factor) * material.peak_reserve;
        if !tangential.is_finite() || tangential <= 0. {
            return None;
        }
        let axial = match mode {
            CutMode::Cycle | CutMode::Tap => (1.25 * tangential)
                .max(load["thrustN"].as_f64().unwrap_or(0.) * material.peak_reserve),
            CutMode::Entry => tangential * 0.70_f64.max(material.axial_ratio),
            CutMode::Facing => tangential * 0.60_f64.max(material.axial_ratio),
            CutMode::Milling => tangential * material.axial_ratio,
        };
        Some(Self {
            tangential,
            lateral: if mode.is_cycle() {
                0.25 * tangential
            } else {
                resultant_factor * tangential
            },
            axial,
            torque_nmm: tangential * radius,
            height_bias: if mode.is_cycle() {
                0.
            } else {
                load["axialEngagementMm"].as_f64().unwrap_or(0.) / 2.
            },
        })
    }
}

#[derive(Default)]
struct Demand {
    slide: f64,
    lift: f64,
    jaw_traction: f64,
    tipping: Vec<f64>,
    yaw: f64,
    overhang: f64,
    axial_overhang: f64,
    has_cut: bool,
    missing_load: bool,
    force: Option<Force>,
}

impl Demand {
    fn observe(
        &mut self,
        footprint: Aabb2,
        cut_z: f64,
        tilt: f64,
        mode: CutMode,
        force: Option<&Force>,
        seat: &Seat,
        holding: Option<&Holding>,
    ) {
        self.has_cut = true;
        self.missing_load |= force.is_none();
        let tilt_sine = (1. - tilt * tilt).max(0.).sqrt();
        // This is the largest possible support-frame component of each force
        // with unknown cutter engagement azimuth.
        let lateral = force.map_or(0., |f| f.lateral + f.axial * tilt_sine);
        // Positive vertical force presses into the seat. Flute pull on a side
        // cut and a tap reversal may change the sign of the axial component.
        let [min_down, max_down] = force.map_or([0., 0.], |f| {
            let lateral_vertical = f.lateral * tilt_sine;
            if matches!(mode, CutMode::Milling | CutMode::Tap) {
                let magnitude = f.axial * tilt.abs() + lateral_vertical;
                [-magnitude, magnitude]
            } else {
                let thrust = f.axial * tilt;
                [thrust - lateral_vertical, thrust + lateral_vertical]
            }
        });
        let lift = (-min_down).max(0.);
        self.slide = self.slide.max(lateral);
        self.lift = self.lift.max(lift);
        self.jaw_traction = self.jaw_traction.max(lateral.hypot(lift));
        let axial = !matches!(mode, CutMode::Milling);
        let reaction_z = holding
            .and_then(|holding| holding.jaw_reaction_z)
            .unwrap_or(seat.z);
        let height = (cut_z - reaction_z).abs();
        let center = holding.map(Holding::center);
        for point in corners(footprint) {
            let overhang = seat.overhang(point);
            self.overhang = self.overhang.max(overhang);
            if axial {
                self.axial_overhang = self.axial_overhang.max(overhang);
            }
            for (load, edge) in self.tipping.iter_mut().zip(&seat.edges) {
                let margin = edge.margin(point);
                let axial_moment = (-min_down * margin).max(-max_down * margin);
                *load = load.max(lateral * height + axial_moment);
            }
            if !mode.is_cycle()
                && let Some(center) = center
            {
                // This point already includes the cutter radius. Applying the
                // tangential force here includes its local spindle moment.
                self.yaw = self.yaw.max(lateral * center.distance(point));
            }
        }
        if let Some(force) = force {
            let governing_force = self.force.get_or_insert(Force {
                tangential: 0.,
                lateral: 0.,
                axial: 0.,
                torque_nmm: 0.,
                height_bias: 0.,
            });
            governing_force.tangential = governing_force.tangential.max(force.tangential);
            governing_force.lateral = governing_force.lateral.max(lateral);
            governing_force.axial = governing_force.axial.max(max_down.max(lift));
        }
    }

    fn rate(
        &self,
        op: &Operation,
        seat: &Seat,
        holding: Option<&Holding>,
        friction: f64,
    ) -> Option<OperationLoad> {
        let force = self.force.as_ref()?;
        let slide = holding.map(|holding| holding.normal_n() * friction);
        let yaw = holding.map(|holding| holding.yaw_capacity(friction));
        let tipping = holding.and_then(|holding| {
            self.tipping
                .iter()
                .zip(&seat.edges)
                .map(|(&demand, &edge)| {
                    let capacity = holding.tip_capacity(edge, friction);
                    (demand, capacity, utilization(demand, capacity))
                })
                .max_by(|a, b| a.2.total_cmp(&b.2))
        });
        let safety_factor = holding
            .zip(slide.zip(yaw))
            .map(|(holding, (slide, yaw))| {
                let tip = tipping.map_or(0., |(_, _, usage)| usage);
                let translation = if holding.jaw_reaction_z.is_some() {
                    utilization(self.jaw_traction, slide)
                } else {
                    // Upward force unloads the plate. Downward thrust is
                    // carried by the supports and gets no friction credit here.
                    let normal = holding.normal_n();
                    utilization(self.slide, friction * (normal - self.lift).max(0.))
                        .max(utilization(self.lift, normal))
                };
                // These are independent limit cases. Their peak demands may
                // come from different locations or cutting force directions.
                1. / translation.max(tip).max(utilization(self.yaw, yaw))
            })
            .filter(|v| v.is_finite());
        Some(OperationLoad {
            id: op.id.clone(),
            name: op.name.clone(),
            tangential_n: force.tangential,
            axial_n: force.axial,
            lateral_n: force.lateral,
            pull_out_n: self.lift,
            clamp_normal_n: holding.map(Holding::normal_n),
            grip_mm: holding.and_then(|holding| holding.grip_mm),
            holding_contact_mm2: holding.map(|holding| holding.contact_area_mm2),
            friction_coefficient: friction,
            sliding_capacity_n: slide,
            seat_moment_nm: tipping.map(|(demand, _, _)| demand / 1000.),
            seat_moment_capacity_nm: tipping.map(|(_, capacity, _)| capacity / 1000.),
            yaw_moment_nm: holding.map(|_| self.yaw / 1000.),
            yaw_moment_capacity_nm: yaw.map(|nmm| nmm / 1000.),
            safety_factor,
        })
    }
}

fn utilization(demand: f64, capacity: f64) -> f64 {
    if demand == 0. { 0. } else { demand / capacity }
}

struct Paths<'a> {
    seat: &'a Seat,
    stock: Bounds,
    part_to_work: &'a dyn Fn([f64; 3]) -> [f64; 3],
    material: Material,
}

impl Paths<'_> {
    fn demand(
        &self,
        path: &Toolpath,
        readouts: &Value,
        radius: f64,
        facing: bool,
        holding: Option<&Holding>,
    ) -> Demand {
        let mut demand = Demand {
            tipping: vec![0.; self.seat.edges.len()],
            ..Demand::default()
        };
        let stock_xy = xy_bounds(self.stock);
        let origin = Point3::from_array((self.part_to_work)([0.; 3]));
        let cutting = if facing {
            CutMode::Facing
        } else {
            CutMode::Milling
        };
        let forces = [cutting, CutMode::Entry, CutMode::Cycle, CutMode::Tap]
            .map(|mode| Force::estimate(readouts, radius, self.material, mode));
        let mut observe = |envelope: Aabb3, axis: Unit3, mode: CutMode| {
            // Principal setup frames permute model axes. For other frames,
            // transform all eight corners to retain a conservative envelope.
            let mut work = Aabb3::empty();
            for x in [envelope.min.x, envelope.max.x] {
                for y in [envelope.min.y, envelope.max.y] {
                    for z in [envelope.min.z, envelope.max.z] {
                        work.include_point(Point3::from_array((self.part_to_work)([x, y, z])));
                    }
                }
            }
            let axial = (Point3::from_array((self.part_to_work)(axis.get().to_array())) - origin)
                .z
                .clamp(-1., 1.);
            // A tilted cutter may engage off the tip in XY as well as in Z.
            let index = match mode {
                CutMode::Entry => 1,
                CutMode::Cycle => 2,
                CutMode::Tap => 3,
                _ => 0,
            };
            let force = forces[index].as_ref();
            let length = force.map_or(0., |force| force.height_bias * 2.);
            let inflation = radius + length * (1. - axial * axial).max(0.).sqrt();
            let xy = Aabb2 {
                min: work.min.truncate(),
                max: work.max.truncate(),
            }
            .expanded(inflation);
            if let Some(xy) = intersection(xy, stock_xy) {
                let height_bias = force.map_or(0., |f| f.height_bias);
                let cut_z = (work.max.z + height_bias).clamp(self.stock.min[2], self.stock.max[2]);
                demand.observe(xy, cut_z, axial, mode, force, self.seat, holding);
                if mode.is_cycle()
                    && let (Some(holding), Some(force)) = (holding, force)
                {
                    // Opposed edges transmit a couple even at zero offset.
                    // The lateral imbalance acts at the hole axis.
                    let center = holding.center();
                    let spindle_xy = Aabb2 {
                        min: work.min.truncate(),
                        max: work.max.truncate(),
                    };
                    let lever = corners(spindle_xy)
                        .into_iter()
                        .map(|p| center.distance(p))
                        .fold(0., f64::max);
                    let lateral = force.lateral + force.axial * (1. - axial * axial).max(0.).sqrt();
                    demand.yaw = demand
                        .yaw
                        .max(lateral * lever + force.torque_nmm * axial.abs());
                }
            }
        };
        let mode = |kind| match kind {
            // Explicit drilling still produces drill thrust. The hole
            // planner records these depths for drilling only.
            MoveKind::Plunge if readouts["drillDepths"].is_object() => CutMode::Cycle,
            MoveKind::Plunge | MoveKind::Ramp => CutMode::Entry,
            _ => cutting,
        };
        for span in &path.spans {
            match span {
                Span::ConstantAxis { axis, moves } => {
                    for motion in moves.iter().filter(|motion| motion.kind.is_cutting()) {
                        observe(motion.curve.bounds(), *axis, mode(motion.kind));
                    }
                }
                Span::Spline {
                    axis, curve, kind, ..
                } if kind.is_cutting() => {
                    observe(curve.bounds(), *axis, mode(*kind));
                }
                Span::Simultaneous { samples, .. } => {
                    for pair in samples.windows(2).filter(|pair| pair[1].kind.is_cutting()) {
                        let bounds = Aabb3::from_points([pair[0].tip, pair[1].tip]);
                        observe(bounds, pair[0].axis, mode(pair[1].kind));
                        observe(bounds, pair[1].axis, mode(pair[1].kind));
                    }
                }
                Span::Cycle { axis, cycle, holes } => {
                    let mode = if cycle.kind == chipwise_toolpath::CycleKind::RigidTap {
                        CutMode::Tap
                    } else {
                        CutMode::Cycle
                    };
                    for hole in holes {
                        observe(
                            Aabb3::from_points([hole.top, hole.top - axis.get() * hole.depth]),
                            *axis,
                            mode,
                        );
                    }
                }
                _ => {}
            }
        }
        demand
    }
}

// A shop screening limit for a blank sticking out of the chuck.
const MAX_CHUCK_STICK_OUT_DIAMETERS: f64 = 4.;

fn chuck_assessment(
    setup: &Value,
    setup_id: &str,
    stock: Bounds,
    part_to_work: &dyn Fn([f64; 3]) -> [f64; 3],
    round_blank: Option<BarBlank>,
) -> Assessment {
    let chuck_fixture = |id: &str| {
        rows(&setup["fixtures"]).find(|item| item["source"] == "chuck" && item["id"] == id)
    };
    let read_point = |value: &Value| <[f64; 3]>::deserialize(value).ok().map(Point3::from_array);
    let has_jaws =
        rows(&setup["fixtures"]).any(|item| item["source"] == "chuck" && item["partOf"] == "chuck");
    let has_tailstock = setup["chuck"]["tailstock"] == true;
    let tip = chuck_fixture("tailstock").and_then(|item| read_point(&item["liveCentre"]["tip"]));
    let from_blank = setup["incoming_stock_source"] == "blank";
    let round_ends = round_blank.filter(|_| from_blank).map(|bar| {
        (
            [bar.start, bar.end].map(|p| Point3::from_array(part_to_work(p))),
            bar.radius,
        )
    });

    let mut tailstock_misses = false;
    let mut summary = String::from("Chuck holding capacity is unrated.");
    if !has_jaws {
        summary.push_str(" No chuck grip band was resolved.");
    }
    if has_tailstock && setup["chuck"]["sleeve"].is_object() {
        // The mounting resolver has checked the original blank and axis.
        // Carried stock need not have the original section at this end.
        summary.push_str(if round_ends.is_some() {
            " The OD sleeve encloses the far end of the round blank. Seating is unverified."
        } else {
            " Verify that the OD sleeve still seats on the remaining material."
        });
    } else if has_tailstock {
        // Only the round blank describes exact end faces here. Even a point
        // on a face does not establish seating in a centre hole or preload.
        let support = match (tip, round_ends) {
            (Some(tip), Some(([a, b], radius))) => {
                let axis = (b - a).normalize();
                let touches_end = [a, b].into_iter().any(|end| {
                    let offset = tip - end;
                    let axial = offset.dot(axis);
                    axial.abs() <= CONTACT_TOLERANCE_MM
                        && (offset - axial * axis).length() <= radius + CONTACT_TOLERANCE_MM
                });
                tailstock_misses = !touches_end;
                if touches_end {
                    " The modeled tailstock tip meets a blank end face. Tailstock seating is unverified."
                } else {
                    " The modeled tailstock tip misses both blank end faces."
                }
            }
            (Some(tip), None) => {
                // The blank envelope also bounds carried material. Rounded
                // carried face bounds cannot prove that a tip misses it.
                tailstock_misses = bounds(&setup["stock"])
                    .or_else(|| from_blank.then_some(stock))
                    .is_some_and(|blank| {
                        let tolerance = Point3::splat(CONTACT_TOLERANCE_MM);
                        let lo = Point3::from_array(blank.min) - tolerance;
                        let hi = Point3::from_array(blank.max) + tolerance;
                        !(tip.cmpge(lo).all() && tip.cmple(hi).all())
                    });
                if tailstock_misses {
                    " The modeled tailstock tip falls outside the blank envelope."
                } else {
                    " Tailstock contact is unverified."
                }
            }
            (None, _) => " The tailstock tip location is unresolved.",
        };
        summary.push_str(support);
    }

    let overhang = || {
        if !from_blank || !has_jaws || (has_tailstock && !tailstock_misses) {
            return None;
        }
        let cylinder = &chuck_fixture("chuck")?["cylinder"];
        let front = read_point(&cylinder["end"])?;
        let axis = (front - read_point(&cylinder["start"])?).try_normalize()?;
        let (reach, diameter, dimension) = if let Some(([a, b], radius)) = round_ends {
            // Only a coaxial, cylindrical blank supplies the axial bar
            // dimensions for this check.
            let along = [a, b].map(|centre| (centre - front).dot(axis));
            if [a, b]
                .into_iter()
                .zip(along)
                .any(|(centre, t)| (centre - front - t * axis).length() > CONTACT_TOLERANCE_MM)
            {
                return None;
            }
            (along[0].max(along[1]), 2. * radius, "bar diameter")
        } else {
            // Use the swept envelope as the scale for other blanks. It
            // bounds the width but cannot establish section stiffness.
            let line = &setup["rotary_line"];
            let point = read_point(&line["point"])?;
            let direction = read_point(&line["direction"])?;
            let [_, far] = <[f64; 2]>::deserialize(&line["along"]).ok()?;
            let end = Point3::from_array(part_to_work((point + far * direction).to_array()));
            let diameter = 2. * line["stock_radius"].as_f64()?;
            ((end - front).dot(axis), diameter, "swept stock diameter")
        };
        let limit = MAX_CHUCK_STICK_OUT_DIAMETERS * diameter;
        (diameter > 0. && reach > limit).then(|| {
            threshold(
                code::CHUCK_OVERHANG,
                reach,
                limit,
                format!(
                    "Stock reaches {reach:.1} mm beyond the modeled jaws, more than {MAX_CHUCK_STICK_OUT_DIAMETERS:.0} times its {diameter:.1} mm {dimension}. Check end support."
                ),
            )
        })
    };
    let mut findings = Vec::new();
    if let Some(mut finding) = overhang() {
        summary.push(' ');
        summary.push_str(&finding.text());
        finding.setup = Some(setup_id.into());
        findings.push(finding);
    }
    Assessment {
        classification: if findings.is_empty() {
            Classification::Unrated
        } else {
            Classification::Warn
        },
        summary,
        findings,
        seat_source: "not applicable",
        support_contact_mm2: None,
        footprint_mm2: None,
        support_percent: None,
        support_polygon_mm: Vec::new(),
        cog_projection_mm: None,
        cog_source: "not applicable",
        cog_margin_mm: None,
        overhang_mm: None,
        axial_overhang_mm: None,
        safety_factor: None,
        heaviest_operation: None,
    }
}

pub(crate) fn assess(
    setup: &Value,
    program: &SetupProgram,
    operations: &HashMap<&str, &Operation>,
    tools: &Value,
    material: &str,
    carried_center: Option<[f64; 3]>,
    round_blank: Option<BarBlank>,
) -> Option<Assessment> {
    let stock = bounds(&setup["incoming_stock"])?;
    let part_to_work = plan::setup_transform(setup).ok()?;
    if setup["chuck"].is_object() {
        return Some(chuck_assessment(
            setup,
            &program.setup,
            stock,
            &part_to_work,
            round_blank,
        ));
    }
    let footprint = stock;
    let (cog, cog_source) = if let Some(center) = carried_center {
        (
            Some(Point3::from_array(center).truncate()),
            "carried stock replay",
        )
    } else {
        (Some(midpoint(stock).truncate()), "rectangular stock model")
    };
    let seat = Seat::resolve(setup, footprint);
    let cog_margin = cog.and_then(|center| seat.cog_margin(center));
    let support_percent = 100. * seat.contact_area_mm2 / seat.footprint_mm2;
    let material = Material::for_stock(material);
    let paths = Paths {
        seat: &seat,
        stock,
        part_to_work: &part_to_work,
        material,
    };
    let vise = Holding::vise(setup, footprint, material);
    let mut heaviest: Option<OperationLoad> = None;
    let (mut overhang, mut axial_overhang) = (0.0_f64, 0.0_f64);
    let mut has_cut = false;
    let mut missing_load = false;
    let mut unmodeled_cut = false;
    let mut missing_holding = false;
    let mut tabs = false;
    for path in &program.toolpaths {
        let id = path.op.0.as_str();
        let Some(op) = operations.get(id) else {
            continue;
        };
        let tool = rows(&tools["tools"]).find(|tool| tool["id"] == path.tool.0);
        let Some(radius) = tool
            .and_then(|tool| tool["diameter"].as_f64())
            .map(|d| d / 2.)
        else {
            missing_load = true;
            continue;
        };
        let clamps = vise
            .is_none()
            .then(|| Holding::clamps(setup, stock, material, id))
            .flatten();
        let holding = vise.as_ref().or(clamps.as_ref());
        let demand = paths.demand(
            path,
            &op.readouts,
            radius,
            crate::spec::targets::face_mills(op.kind),
            holding,
        );
        if demand.has_cut {
            has_cut = true;
            // A cutter recipe contains no force prediction. Preserve checks
            // on physical contact, support and overhang independently.
            if demand.missing_load
                && op
                    .calculated
                    .as_ref()
                    .is_some_and(|cut| cut["recipe"].is_string())
            {
                unmodeled_cut = true;
            } else {
                missing_load |= demand.missing_load;
            }
            missing_holding |= holding.is_none();
            tabs |= op.overrides.get("tabs").is_some_and(Value::is_object);
            overhang = overhang.max(demand.overhang);
            axial_overhang = axial_overhang.max(demand.axial_overhang);
            if let Some(load) = demand.rate(op, &seat, holding, material.friction)
                && heaviest.as_ref().is_none_or(|current| {
                    match (load.safety_factor, current.safety_factor) {
                        (Some(a), Some(b)) => a < b,
                        (Some(_), None) => true,
                        (None, Some(_)) => false,
                        (None, None) => {
                            load.lateral_n.hypot(load.axial_n)
                                > current.lateral_n.hypot(current.axial_n)
                        }
                    }
                })
            {
                heaviest = Some(load);
            }
        }
    }
    let safety_factor = heaviest.as_ref().and_then(|load| load.safety_factor);
    let overload = safety_factor.is_some_and(|factor| factor < 1.);
    let zero_contact = heaviest
        .as_ref()
        .is_some_and(|load| load.holding_contact_mm2 == Some(0.));
    let provisional_overload = overload && material.provisional_capacity && !zero_contact;
    let mut findings = Vec::new();
    if seat.edges.is_empty() {
        findings.push(Finding {
            observed: Some(support_percent),
            ..caution(code::SUPPORT_MISSING, "No support contact was established.")
        });
    } else if support_percent < MIN_SUPPORT_PERCENT {
        findings.push(threshold(
            code::SUPPORT_PERCENT,
            support_percent,
            MIN_SUPPORT_PERCENT,
            format!(
                "Support contact is {:.2} percentage points below {MIN_SUPPORT_PERCENT:.0}%.",
                MIN_SUPPORT_PERCENT - support_percent
            ),
        ));
    }
    if let Some(margin) = cog_margin {
        if margin < 0. {
            findings.push(threshold(
                code::COG_OUTSIDE,
                margin,
                0.,
                format!("CoG is {:.2} mm outside the support polygon.", -margin),
            ));
        } else if margin < MIN_COG_MARGIN_MM {
            findings.push(threshold(
                code::COG_MARGIN,
                margin,
                MIN_COG_MARGIN_MM,
                format!(
                    "CoG margin is {:.2} mm below {MIN_COG_MARGIN_MM:.0} mm.",
                    MIN_COG_MARGIN_MM - margin
                ),
            ));
        }
    } else if !seat.edges.is_empty() {
        findings.push(caution(
            code::COG_UNKNOWN,
            "The CoG margin is unestablished.",
        ));
    }
    if overhang > MAX_OVERHANG_MM {
        findings.push(threshold(
            code::CUT_OVERHANG,
            overhang,
            MAX_OVERHANG_MM,
            format!(
                "Cut overhang exceeds {MAX_OVERHANG_MM:.0} mm by {:.2} mm.",
                overhang - MAX_OVERHANG_MM
            ),
        ));
    }
    if axial_overhang > MAX_AXIAL_OVERHANG_MM {
        findings.push(threshold(
            code::AXIAL_OVERHANG,
            axial_overhang,
            MAX_AXIAL_OVERHANG_MM,
            format!(
                "Axial cut overhang exceeds {MAX_AXIAL_OVERHANG_MM:.0} mm by {:.2} mm.",
                axial_overhang - MAX_AXIAL_OVERHANG_MM
            ),
        ));
    }
    if let Some(factor) = safety_factor.filter(|factor| *factor < MIN_FACTOR) {
        let limit = if factor < 1. { 1. } else { MIN_FACTOR };
        findings.push(Finding {
            op: heaviest.as_ref().map(|load| load.id.clone()),
            ..threshold(
                code::HOLDING_FACTOR,
                factor,
                limit,
                format!("Holding factor is {:.2} below {limit:.0}.", limit - factor),
            )
        });
    }
    if missing_holding {
        findings.push(caution(
            code::HOLDING_UNKNOWN,
            "Clamp contact and preload could not be established for every cut.",
        ));
    }
    if missing_load {
        findings.push(caution(
            code::LOAD_UNKNOWN,
            "Cutting load is unavailable for one or more operations.",
        ));
    }
    if provisional_overload {
        findings.push(caution(
            code::PROVISIONAL_CAPACITY,
            "The generic wax profile lacks a measured jaw friction and pressure limit. Verify holding capacity for the selected wax blend.",
        ));
    }
    let classification =
        if cog_margin.is_some_and(|margin| margin < 0.) || (overload && !provisional_overload) {
            Classification::Refuse
        } else if !findings.is_empty() {
            Classification::Warn
        } else if unmodeled_cut {
            Classification::Unrated
        } else if safety_factor.is_none() {
            Classification::Warn
        } else {
            Classification::Ok
        };
    let mut summary = format!(
        "Support {support_percent:.2}% ({:.1}/{:.1} mm^2, {}).",
        seat.contact_area_mm2, seat.footprint_mm2, seat.source,
    );
    if let Some(margin) = cog_margin {
        summary.push_str(&format!(" CoG margin {margin:.2} mm."));
    }
    if has_cut && !seat.edges.is_empty() {
        summary.push_str(&format!(
            " Cut overhang {overhang:.2} mm, axial overhang {axial_overhang:.2} mm."
        ));
    }
    if let Some(load) = &heaviest {
        summary.push_str(&format!(
            " Heaviest op {} at {:.0} N tangential and {:.0} N axial.",
            load.id, load.tangential_n, load.axial_n
        ));
        if let Some(moment) = load.seat_moment_nm {
            summary.push_str(&format!(" Seat moment {moment:.2} N m."));
        }
        if let Some(factor) = safety_factor {
            let qualifier = if seat.edges.is_empty() {
                " (upper bound)"
            } else {
                ""
            };
            summary.push_str(&format!(" Holding factor {factor:.2}{qualifier}."));
        }
    }
    if !has_cut {
        summary.push_str(" No checked cuts to rate.");
    } else if unmodeled_cut {
        summary.push_str(" Cutting load was not calculated for every cut.");
    } else if safety_factor.is_none() {
        summary.push_str(" Holding factor unavailable.");
    }
    for finding in &findings {
        summary.push(' ');
        summary.push_str(&finding.text());
    }
    if !has_cut {
        findings.push(Finding {
            class: Class::Skipped,
            ..caution(code::NO_CHECKED_CUTS, "No checked cuts to rate.")
        });
    } else if unmodeled_cut {
        findings.push(Finding {
            class: Class::Skipped,
            ..caution(
                code::HOLDING_FACTOR_UNKNOWN,
                "Holding factor was not calculated for every cut.",
            )
        });
    } else if safety_factor.is_none() {
        findings.push(caution(
            code::HOLDING_FACTOR_UNKNOWN,
            "Holding factor unavailable.",
        ));
    }
    if classification == Classification::Warn && has_cut {
        summary.push_str(" Light clamping only / add support.");
    }
    if tabs {
        summary.push_str(" Tab strength is outside this check.");
    }
    for finding in &mut findings {
        finding.setup = Some(program.setup.clone());
    }
    Some(Assessment {
        classification,
        summary,
        findings,
        seat_source: seat.source,
        support_contact_mm2: Some(seat.contact_area_mm2),
        footprint_mm2: Some(seat.footprint_mm2),
        support_percent: Some(support_percent),
        support_polygon_mm: seat.polygon,
        cog_projection_mm: cog,
        cog_source,
        cog_margin_mm: cog_margin,
        overhang_mm: (has_cut && !seat.edges.is_empty()).then_some(overhang),
        axial_overhang_mm: (has_cut && !seat.edges.is_empty()).then_some(axial_overhang),
        safety_factor,
        heaviest_operation: heaviest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ValidatedPaths;
    use crate::publication::tests::program;
    use serde_json::json;

    fn close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-8, "{actual} != {expected}");
    }

    #[test]
    fn plate_gap_never_implies_support_even_within_contact_tolerance() {
        let (_, stock) = plate();
        for mode in ["plate", "clamps"] {
            let mut setup = json!({"workholding":{"value":mode},"fixtures":[
                {"kind":"box","stockBottomGap":0.01,"min":[-10.,-10.,-4.],"max":[10.,10.,-0.01]}
            ]});
            let seat = Seat::resolve(&setup, stock);
            assert_eq!(seat.source, "unresolved");
            assert_eq!(seat.contact_area_mm2, 0.);
            setup["fixtures"].as_array_mut().unwrap().push(json!({
                "kind":"box", "min":[-5.,-2.,-0.01],"max":[5.,2.,0.]
            }));
            let seat = Seat::resolve(&setup, stock);
            assert_eq!(seat.source, "resolved supports");
            assert_eq!(seat.contact_area_mm2, 40.);
        }
    }

    #[test]
    fn raised_stock_without_modeled_supports_has_positive_zero_contact() {
        let setup = json!({"workholding":{"value":"vise"},"vise":{"underStockClearance":2.},
            "incoming_stock":{"min":[0.,0.,0.],"max":[44.,34.,12.]},
            "origin_model":[0.,0.,0.],"rotation":[[1.,0.,0.],[0.,1.,0.],[0.,0.,1.]]});
        let program = program(ValidatedPaths::default());
        let report = assess(
            &setup,
            &program,
            &HashMap::new(),
            &Value::Null,
            "aluminum",
            None,
            None,
        )
        .unwrap();
        assert!(
            report.summary.starts_with("Support 0.00% (0.0/1496.0 mm^2"),
            "{}",
            report.summary
        );
        assert!(report.summary.contains("No support contact"));
        assert!(!report.summary.contains("percentage points"));
        assert_eq!(report.findings[0].code, code::SUPPORT_MISSING);
        assert_eq!(report.findings[0].observed, Some(0.));
        assert_eq!(report.findings[1].code, code::NO_CHECKED_CUTS);
        assert_eq!(report.findings[1].class, Class::Skipped);
        assert_eq!(report.findings[1].severity, Severity::Warning);
        assert_eq!(report.findings[1].setup.as_deref(), Some("top"));
    }

    fn plate() -> (Seat, Bounds) {
        let bounds = Bounds {
            min: [-10., -10., 0.],
            max: [10., 10., 30.],
        };
        let setup = json!({"workholding":{"value":"plate"}});
        (Seat::resolve(&setup, bounds), bounds)
    }

    // An off-centre setup origin and reversed work X put the jaws near the
    // positive end of the work chart and the tailstock near zero.
    fn rotary_setup(length: f64, radius: f64, tip: Option<[f64; 3]>) -> Value {
        let mut setup = json!({
            "incoming_stock": {"min": [0., -16., -16.], "max": [length, 16., 16.]},
            "incoming_stock_source": "blank",
            "origin_model": [93., 0., 0.],
            "rotation": [[-1., 0., 0.], [0., -1., 0.], [0., 0., 1.]],
            "chuck": {"tailstock": tip.is_some()},
            "rotary_line": {
                "point": [46., 0., 0.], "direction": [1., 0., 0.],
                "along": [47. - length, 47.], "stock_radius": radius,
            },
            "fixtures": [
                {"source": "chuck", "id": "chuck",
                 "cylinder": {"start": [length + 60., 0., 0.], "end": [length - 10., 0., 0.]}},
                {"source": "chuck", "id": "chuck-jaw-0", "partOf": "chuck"},
            ],
        });
        if let Some(tip) = tip {
            setup["fixtures"].as_array_mut().unwrap().push(json!({
                "source": "chuck", "id": "tailstock", "liveCentre": {"tip": tip},
            }));
        }
        setup
    }

    fn rotary_report(setup: &Value, bar: Option<BarBlank>) -> Assessment {
        assess(
            setup,
            &program(ValidatedPaths::default()),
            &HashMap::new(),
            &Value::Null,
            "aluminum",
            None,
            bar,
        )
        .unwrap()
    }

    #[test]
    fn square_blank_with_a_tailstock_has_no_planar_seat_or_rated_support() {
        let setup = rotary_setup(129., 16. * 2_f64.sqrt(), Some([0., 0., 0.]));
        let report = rotary_report(&setup, None);
        assert_eq!(report.classification, Classification::Unrated);
        assert!(report.summary.contains("Tailstock contact is unverified"));
        assert!(report.findings.is_empty());
        let serialized = json!(report);
        assert_eq!(serialized["seatSource"], "not applicable");
        assert!(serialized["supportPercent"].is_null());
        assert!(serialized["supportContactMm2"].is_null());
        assert!(serialized["safetyFactor"].is_null());
    }

    #[test]
    fn round_blank_checks_end_face_placement_without_rating_capacity() {
        let bar = BarBlank {
            start: [-57., 0., 0.],
            end: [93., 0., 0.],
            radius: 12.,
        };
        let setup = rotary_setup(150., 12., Some([0., 0., 0.]));
        let report = rotary_report(&setup, Some(bar));
        assert_eq!(report.classification, Classification::Unrated);
        assert!(report.summary.contains("meets a blank end face"));
        assert!(report.summary.contains("Tailstock seating is unverified"));

        let mut missing = setup.clone();
        missing["fixtures"].as_array_mut().unwrap().pop();
        let report = rotary_report(&missing, Some(bar));
        assert_eq!(report.classification, Classification::Unrated);
        assert!(report.summary.contains("tip location is unresolved"));

        let displaced = rotary_setup(150., 12., Some([0., 13., 0.]));
        let report = rotary_report(&displaced, Some(bar));
        assert_eq!(report.classification, Classification::Warn);
        assert!(report.summary.contains("misses both blank end faces"));
        assert_eq!(report.findings[0].code, code::CHUCK_OVERHANG);
        assert_eq!(report.findings[0].observed, Some(140.));
        assert_eq!(report.findings[0].limit, Some(96.));
        assert_eq!(report.findings[0].setup.as_deref(), Some("top"));
    }

    #[test]
    fn chuck_reach_starts_at_the_jaw_front_for_round_and_prismatic_blanks() {
        let bar = |length| BarBlank {
            start: [93. - length, 0., 0.],
            end: [93., 0., 0.],
            radius: 12.,
        };
        for (length, class) in [
            (106., Classification::Unrated),
            (107., Classification::Warn),
        ] {
            let setup = rotary_setup(length, 12., None);
            assert_eq!(
                rotary_report(&setup, Some(bar(length))).classification,
                class
            );
        }
        let mut setup = rotary_setup(210., 16. * 2_f64.sqrt(), None);
        let report = rotary_report(&setup, None);
        assert_eq!(report.classification, Classification::Warn);
        assert_eq!(report.findings[0].observed, Some(200.));
        close(report.findings[0].limit.unwrap(), 4. * 32. * 2_f64.sqrt());
        assert!(report.summary.contains("swept stock diameter"));

        setup["incoming_stock_source"] = json!("carried");
        assert_eq!(
            rotary_report(&setup, None).classification,
            Classification::Unrated
        );
    }

    #[test]
    fn calculator_force_conversion_and_drill_thrust() {
        let resultant = chipwise_feeds::engine::RESULTANT_FORCE_FACTOR;
        let readouts = json!({
            "surfaceSpeed":60., "powerKw":0.1,
            "cuttingLoad":{"torqueNm":0.5, "peakResultantN":200. * resultant, "thrustN":400., "axialEngagementMm":4.}
        });
        let alu = Material::for_stock("aluminum");
        let facing = Force::estimate(&readouts, 5., alu, CutMode::Facing).unwrap();
        close(facing.tangential, 240.);
        close(facing.axial, 144.);
        close(facing.lateral, 240. * resultant);
        close(facing.torque_nmm, 1200.);
        close(facing.height_bias, 2.);
        let drill = Force::estimate(&readouts, 5., alu, CutMode::Cycle).unwrap();
        close(drill.axial, 480.);
        close(drill.lateral, 60.);

        // A scheduled drill exports ordinary plunges. Classifying those as
        // a mill entry would drop the thrust term and inflate lateral load.
        let (seat, stock) = plate();
        let paths = Paths {
            seat: &seat,
            stock,
            part_to_work: &|p| p,
            material: alu,
        };
        let mut scheduled = readouts;
        scheduled["drillDepths"] = json!({"tipTravelMm":8.});
        let path = Toolpath {
            op: chipwise_toolpath::OpId("drill".into()),
            tool: chipwise_toolpath::ToolId("tool".into()),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves: vec![chipwise_toolpath::Move {
                    curve: chipwise_geom::Curve3::line(Point3::Z * 30., Point3::Z * 22.).unwrap(),
                    kind: MoveKind::Plunge,
                    feed: chipwise_toolpath::Feed::PerMinute(80.),
                    tag: Default::default(),
                }],
            }],
            tolerance: Default::default(),
        };
        let explicit = paths
            .demand(&path, &scheduled, 5., false, None)
            .force
            .unwrap();
        close(explicit.axial, drill.axial);
        close(explicit.lateral, drill.lateral);
    }

    #[test]
    fn jaw_friction_and_moments_about_seat_edges() {
        let (seat, _) = plate();
        let holding = Holding {
            contacts: [-10., 10.]
                .map(|y| Contact {
                    xy: Point2::new(0., y),
                    normal_n: 1000.,
                    local_yaw_arm_mm: 0.,
                })
                .to_vec(),
            jaw_reaction_z: Some(3.),
            grip_mm: Some(5.),
            contact_area_mm2: 200.,
        };
        close(holding.normal_n() * 0.2, 400.);
        close(holding.yaw_capacity(0.2), 4000.);
        for edge in &seat.edges {
            close(holding.tip_capacity(*edge, 0.2), 4000.);
        }
        let force = Force {
            tangential: 100.,
            lateral: 100.,
            axial: 100.,
            torque_nmm: 500.,
            height_bias: 0.,
        };
        let mut demand = Demand {
            tipping: vec![0.; 4],
            ..Demand::default()
        };
        demand.observe(
            Aabb2 {
                min: Point2::new(15., 0.),
                max: Point2::new(15., 0.),
            },
            13.,
            1.,
            CutMode::Facing,
            Some(&force),
            &seat,
            Some(&holding),
        );
        // 100 N × 10 mm lateral height plus 100 N × 5 mm overhang.
        // Slide uses 1/4 of friction. The yaw and tip cases each use 3/8.
        let load = demand
            .rate(
                &Operation::new(crate::spec::OpKind::Roughing),
                &seat,
                Some(&holding),
                0.2,
            )
            .unwrap();
        close(load.seat_moment_nm.unwrap(), 1.5);
        close(load.seat_moment_capacity_nm.unwrap(), 4.);
        close(load.yaw_moment_nm.unwrap(), 1.5);
        close(load.safety_factor.unwrap(), 8. / 3.);
        close(load.pull_out_n, 0.);

        let mut centered = Demand {
            tipping: vec![0.; 4],
            ..Demand::default()
        };
        centered.observe(
            Aabb2::from_points([Point2::ZERO]),
            13.,
            1.,
            CutMode::Entry,
            Some(&force),
            &seat,
            Some(&holding),
        );
        let load = centered
            .rate(
                &Operation::new(crate::spec::OpKind::Roughing),
                &seat,
                Some(&holding),
                0.2,
            )
            .unwrap();
        // 100 N downward at X0 Y0 stabilizes each edge by 1000 N mm.
        // The separate lateral slip check still sees 100 N.
        close(load.seat_moment_nm.unwrap(), 0.);
        close(load.pull_out_n, 0.);
        close(load.safety_factor.unwrap(), 4.);
    }

    #[test]
    fn seat_area_counts_overlaps_once_and_margin_is_signed() {
        let (_, work) = plate();
        let setup = json!({
            "fixtures":[
                {"kind":"box","min":[1.,-5.,-2.],"max":[6.,5.,0.]},
                {"kind":"box","min":[4.,-5.,-2.],"max":[9.,5.,0.]}
            ]
        });
        let seat = Seat::resolve(&setup, work);
        close(seat.contact_area_mm2, 80.);
        close(seat.cog_margin(Point2::ZERO).unwrap(), -1.);
        close(seat.cog_margin(Point2::new(4., 0.)).unwrap(), 3.);
        close(seat.overhang(Point2::new(0., 6.)), 2.0_f64.sqrt());
    }
}
