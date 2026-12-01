//! Twisted turbine-blade geometry and authored reference replay.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_camcore::link::WindingBalance;
use chipwise_geom::{FaceId, Point3, PointIn, Rigid, TriMesh, Unit3, Vec3, VecIn, glam::DQuat};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{
    Contact, Feed, InterpRule, MoveKind, MoveTag, OpId, PoseSample, Span, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, tool};
use crate::{
    Case, Error, Fixture, NamedTransform, Operation,
    benchmark::{CycleTimeModel, Limits},
    case::geom_error,
    cusp::{CuspSpec, CuspTarget},
    gate::Threshold,
    mutation::{ExpectedFailure, LocationWindow, Mutation, MutationKind},
};

/// Case ID used by the CLI and Lab.
pub const BLADE_CASE_ID: &str = "coupon/turbine-blade/ball4";
/// Named finishing targets, excluding the blend, platform and tip cap.
pub const AIRFOIL_FACES: [&str; 4] = [
    "airfoil-pressure",
    "airfoil-suction",
    "leading-edge",
    "trailing-edge",
];
/// Nominal finishing cutter radius in mm.
pub const BALL_RADIUS_MM: f64 = 2.0;
/// Relieved flat end mill for independent flank milling experiments.
pub const SWARF_TOOL_ID: &str = "blade-swarf-flat4";

const PRESSURE: u32 = 1;
const SUCTION: u32 = 2;
const LEADING: u32 = 3;
const TRAILING: u32 = 4;
const TIP: u32 = 5;
const PLATFORM: u32 = 6;
const ROOT: u32 = 7;
const BLEND: u32 = 8;
const SECTION_STEPS: usize = 120;
const SPAN_STEPS: usize = 24;
const THICKNESS_BIAS: f64 = 0.28;
const PLATFORM_DEPTH_MM: f64 = 4.0;
const ROOT_DEPTH_MM: f64 = 9.0;
const CUTTER: &str = "ball4";
const OPERATION: &str = "blade-finish";
const STOCK_PAD_MM: f64 = 0.35;
const REFERENCE_ALLOWANCE_MM: f64 = 0.035;

/// Analytic sections in the XY plane, stacked along +Z from the platform.
///
/// The oval chord coordinate has a sinusoidal thickness taper towards the
/// trailing edge and a parabolic camber line. Both edges are rounded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BladeParams {
    /// Platform to airfoil tip, default 70 mm.
    pub span_mm: f64,
    /// Section chord at the platform, default 34 mm.
    pub root_chord_mm: f64,
    /// Section chord at the tip, default 26 mm.
    pub tip_chord_mm: f64,
    /// Right-handed twist around +Z from root to tip, default 35 degrees.
    /// The mesh supports totals between −180 and +180 degrees.
    pub tip_twist_deg: f64,
    /// Thickness scale divided by chord, default 0.18.
    pub thickness_ratio: f64,
    /// Maximum camber divided by chord, default 0.018.
    pub camber_ratio: f64,
    /// Approximate quarter-round platform blend, default 2.5 mm. Zero disables it.
    pub root_blend_mm: f64,
}

impl Default for BladeParams {
    fn default() -> Self {
        Self {
            span_mm: 70.0,
            root_chord_mm: 34.0,
            tip_chord_mm: 26.0,
            tip_twist_deg: 35.0,
            thickness_ratio: 0.18,
            camber_ratio: 0.018,
            root_blend_mm: 2.5,
        }
    }
}

impl BladeParams {
    fn section(self, span_fraction: f64) -> (f64, f64) {
        let chord = self.root_chord_mm + (self.tip_chord_mm - self.root_chord_mm) * span_fraction;
        (chord, self.tip_twist_deg.to_radians() * span_fraction)
    }

    /// Point on the unblended airfoil at a span fraction from zero to one.
    /// Section angle is counterclockwise from the trailing edge towards the
    /// suction side when viewed from +Z.
    pub fn surface(self, span_fraction: f64, theta: f64) -> Point3 {
        let (chord, twist) = self.section(span_fraction);
        let (s, c) = theta.sin_cos();
        let x = 0.5 * c;
        let y =
            0.5 * self.thickness_ratio * (1.0 - THICKNESS_BIAS * c) * s + self.camber_ratio * s * s;
        rotate_xy(chord * Vec3::new(x, y, 0.0), twist) + Vec3::Z * (self.span_mm * span_fraction)
    }

    /// Recover the periodic section angle in radians from a section point.
    /// At a chord interpolant this gives a nearby angle on the analytic skin.
    pub fn section_angle(self, span_fraction: f64, point: Point3) -> f64 {
        let (chord, twist) = self.section(span_fraction);
        let local = rotate_xy(point, -twist) / chord;
        let cos = (2.0 * local.x).clamp(-1.0, 1.0);
        let center_y = self.camber_ratio * (1.0 - cos * cos);
        let thickness = 0.5 * self.thickness_ratio * (1.0 - THICKNESS_BIAS * cos);
        ((local.y - center_y) / thickness)
            .atan2(cos)
            .rem_euclid(TAU)
    }

    fn tangent(self, span_fraction: f64, theta: f64) -> Vec3 {
        let (chord, twist) = self.section(span_fraction);
        let (s, c) = theta.sin_cos();
        let dx = -0.5 * s;
        let dy = 0.5 * self.thickness_ratio * (c - THICKNESS_BIAS * (c * c - s * s))
            + 2.0 * self.camber_ratio * s * c;
        rotate_xy(chord * Vec3::new(dx, dy, 0.0), twist)
    }

    /// Unit outward normal of the unblended airfoil, including twist and taper.
    pub fn normal(self, span_fraction: f64, theta: f64) -> Unit3 {
        let (chord, _) = self.section(span_fraction);
        let planar = self.surface(span_fraction, theta).with_z(0.0);
        let span_tangent = planar * ((self.tip_chord_mm - self.root_chord_mm) / chord)
            + Vec3::Z.cross(planar) * self.tip_twist_deg.to_radians()
            + Vec3::Z * self.span_mm;
        Unit3::new(self.tangent(span_fraction, theta).cross(span_tangent))
            .expect("valid airfoil parameters yield a nonzero normal")
    }

    fn blended(self, z: f64, theta: f64) -> Point3 {
        let fraction = z / self.span_mm;
        let point = self.surface(fraction, theta);
        let r = self.root_blend_mm;
        if z >= r {
            return point;
        }
        let offset = r - (r * r - (z - r).powi(2)).max(0.0).sqrt();
        point + offset * self.tangent(fraction, theta).cross(Vec3::Z).normalize()
    }

    fn validate(self) -> Result<(), Error> {
        let dimensions = [self.span_mm, self.root_chord_mm, self.tip_chord_mm];
        if dimensions.iter().any(|v| !v.is_finite() || *v <= 0.0)
            || !(-180.0..=180.0).contains(&self.tip_twist_deg)
            || !(0.02..=0.40).contains(&self.thickness_ratio)
            || !(0.0..=self.thickness_ratio * 0.2).contains(&self.camber_ratio)
            || !(0.0..self.span_mm).contains(&self.root_blend_mm)
        {
            return Err(Error::Invalid("invalid turbine blade parameters".into()));
        }
        Ok(())
    }

    /// Tessellate the part with outward winding and shared welded edges.
    ///
    /// The root blend offsets each local section along its in-plane normal.
    /// This is a quarter-round approximation on the twisted/tapered loft.
    pub fn mesh(self) -> Result<TriMesh, Error> {
        self.validate()?;
        let ring = |z| {
            (0..SECTION_STEPS)
                .map(|i| self.blended(z, section_theta(i)))
                .collect::<Vec<_>>()
        };
        let root_ring = ring(0.0);
        let (platform_x, platform_y) = block_extents(&root_ring);
        let top = rectangle(platform_x, platform_y, 0.0);
        let base = rectangle(platform_x, platform_y, -PLATFORM_DEPTH_MM);
        let root_x = (platform_x - 2.0).max(platform_x * 0.5);
        let root_y = (platform_y - 2.0).max(platform_y * 0.5);
        let root_top = rectangle(root_x, root_y, -PLATFORM_DEPTH_MM);
        let root_bottom = rectangle(root_x, root_y, -PLATFORM_DEPTH_MM - ROOT_DEPTH_MM);
        let mut mesh = MeshBuilder::default();
        connect(&mut mesh, &top, &root_ring, |_| PLATFORM);
        connect(&mut mesh, &base, &top, |_| PLATFORM);
        connect(&mut mesh, &root_top, &base, |_| PLATFORM);
        connect(&mut mesh, &root_bottom, &root_top, |_| ROOT);
        for i in 0..SECTION_STEPS {
            let j = (i + 1) % SECTION_STEPS;
            mesh.tri(
                [
                    Vec3::new(0.0, 0.0, root_bottom[0].z),
                    root_bottom[j],
                    root_bottom[i],
                ],
                ROOT,
            );
        }

        let mut previous = root_ring;
        if self.root_blend_mm > 0.0 {
            for i in 1..=8 {
                let angle = (PI / 2.0) * f64::from(i) / 8.0;
                let next = ring(self.root_blend_mm * (1.0 - angle.cos()));
                connect(&mut mesh, &previous, &next, |_| BLEND);
                previous = next;
            }
        }
        for i in 1..=SPAN_STEPS {
            let z = self.root_blend_mm
                + (self.span_mm - self.root_blend_mm) * i as f64 / SPAN_STEPS as f64;
            let next = ring(z);
            connect(&mut mesh, &previous, &next, |j| {
                face(section_theta(j) + PI / SECTION_STEPS as f64)
            });
            previous = next;
        }
        for i in 0..SECTION_STEPS {
            let j = (i + 1) % SECTION_STEPS;
            mesh.tri([Vec3::Z * self.span_mm, previous[i], previous[j]], TIP);
        }
        mesh.build()
    }
}

fn rotate_xy(v: Vec3, angle: f64) -> Vec3 {
    let (s, c) = angle.sin_cos();
    Vec3::new(c * v.x - s * v.y, s * v.x + c * v.y, v.z)
}

fn section_theta(index: usize) -> f64 {
    TAU * index as f64 / SECTION_STEPS as f64
}

fn face(theta: f64) -> u32 {
    let theta = theta.rem_euclid(TAU);
    let half_edge = TAU * 5.0 / SECTION_STEPS as f64;
    if theta < half_edge || theta > TAU - half_edge {
        TRAILING
    } else if (theta - PI).abs() < half_edge {
        LEADING
    } else if theta < PI {
        SUCTION
    } else {
        PRESSURE
    }
}

fn block_extents(root_ring: &[Point3]) -> (f64, f64) {
    let max = root_ring.iter().fold(Vec3::ZERO, |max, p| max.max(p.abs()));
    (max.x + 1.5, max.y + 2.5)
}

fn rectangle(x: f64, y: f64, z: f64) -> Vec<Point3> {
    (0..SECTION_STEPS)
        .map(|i| {
            let (s, c) = section_theta(i).sin_cos();
            let scale = s.abs().max(c.abs());
            Vec3::new(x * c / scale, y * s / scale, z)
        })
        .collect()
}

fn connect(
    mesh: &mut MeshBuilder,
    low: &[Point3],
    high: &[Point3],
    face_at: impl Fn(usize) -> u32,
) {
    for i in 0..SECTION_STEPS {
        let j = (i + 1) % SECTION_STEPS;
        mesh.quad([low[i], low[j], high[j], high[i]], face_at(i));
    }
}

pub(super) fn build() -> Result<Case, Error> {
    let blade = BladeParams::default();
    let part = blade.mesh()?;
    // The rectangular blank covers the airfoil. Its platform, blend and
    // fixtured stem are preformed, and remain in the target solid.
    let mut min = Vec3::splat(f64::INFINITY);
    let mut max = Vec3::splat(f64::NEG_INFINITY);
    for point in part
        .vertices()
        .iter()
        .filter(|p| p.z >= blade.root_blend_mm - 1e-9)
    {
        min = min.min(*point);
        max = max.max(*point);
    }
    let pad = Vec3::new(STOCK_PAD_MM, STOCK_PAD_MM, 0.0);
    let stock = StockShape::Box {
        min: (min - pad).to_array(),
        max: (max + pad).to_array(),
    };
    let mut case = Case::from_mesh(BLADE_CASE_ID, "Twisted turbine blade", part, stock);
    case.tags = ["5-axis", "benchmark", "simultaneous", "ball"]
        .map(str::to_owned)
        .into();
    case.face_sets = BTreeMap::from([
        (AIRFOIL_FACES[0].into(), [FaceId(PRESSURE)].into()),
        (AIRFOIL_FACES[1].into(), [FaceId(SUCTION)].into()),
        (AIRFOIL_FACES[2].into(), [FaceId(LEADING)].into()),
        (AIRFOIL_FACES[3].into(), [FaceId(TRAILING)].into()),
        ("tip".into(), [FaceId(TIP)].into()),
        ("platform".into(), [FaceId(PLATFORM)].into()),
        ("root".into(), [FaceId(ROOT)].into()),
        ("root-blend".into(), [FaceId(BLEND)].into()),
    ]);
    let root_ring = (0..SECTION_STEPS)
        .map(|i| blade.blended(0.0, section_theta(i)))
        .collect::<Vec<_>>();
    let (x, y) = block_extents(&root_ring);
    let jaw = y - 2.0;
    let z0 = -PLATFORM_DEPTH_MM - ROOT_DEPTH_MM;
    let z1 = -PLATFORM_DEPTH_MM - 0.5;
    case.fixtures = vec![
        Fixture::box_from_bounds(
            "pressure-jaw",
            Vec3::new(-x, -jaw - 4.0, z0),
            Vec3::new(x, -jaw, z1),
        )?,
        Fixture::box_from_bounds(
            "suction-jaw",
            Vec3::new(-x, jaw, z0),
            Vec3::new(x, jaw + 4.0, z1),
        )?,
    ];
    case.tools = vec![tool(
        CUTTER,
        1,
        ToolKind::BallEndmill,
        4.0,
        27.0,
        31.0,
        Some((12.0, 10.0)),
    )];
    let mut flank_tool = tool(
        SWARF_TOOL_ID,
        2,
        ToolKind::FlatEndmill,
        4.0,
        72.0,
        76.0,
        Some((12.0, 10.0)),
    );
    flank_tool.definition.geometry.shank_diameter = Some(1.5);
    case.tools.push(flank_tool);
    case.tolerance_mm = 0.10;
    case.operations
        .push(reference_operation(Some(WindingBalance { axis: Unit3::Z })));
    case.benchmark = Some(Limits {
        leftover_mean: Threshold::with_spacing(0.20, 1.0),
        cut_axis_step_deg: 10.0,
        cut_rotary_acceleration_deg_s2: 500.0,
        cut_rotary_step_deg: 35.0,
        rewind_count: 0,
        cycle_time_s: 1800.0,
        cycle_time_model: CycleTimeModel::Achievable,
    });
    case.cusp = [
        (AIRFOIL_FACES[0], Unit3::NEG_Y),
        (AIRFOIL_FACES[1], Unit3::Y),
    ]
    .map(|(face, chart_axis)| CuspSpec {
        operation: OPERATION.into(),
        face_set: face.into(),
        origin_mm: Point3::ZERO,
        along_hint: Unit3::X,
        chart_axis,
        stations_mm: vec![-7.0, 0.0, 7.0],
        max_gap_mm: 1.65,
        reach_mm: 0.80,
        probe_mm: 0.75,
        min_coverage: 0.95,
        spacing_factor: 1.5,
        target: CuspTarget::AtMost {
            max_height_mm: 0.20,
        },
    })
    .into();
    let jaw_entry = Point3::new(x - 2.0, jaw + 2.0, z0.midpoint(z1));
    case.mutations = mutations(case.operations[0].path.spans.len(), jaw_entry);
    case.transforms = vec![NamedTransform {
        name: "upright-index-90-z".into(),
        rigid: Rigid::from_rotation_translation(DQuat::from_rotation_z(FRAC_PI_2), Vec3::ZERO)
            .map_err(geom_error)?,
    }];
    Ok(case)
}

/// Build the authored finishing rings with optional direction balancing.
/// Pass `None` to replay the original one-direction reference.
pub fn reference_operation(winding_balance: Option<WindingBalance>) -> Operation {
    const FEED: Feed = Feed::PerMinute(780.0);
    const ROOT_CONTACT_Z: f64 = 2.55;
    const RING_STEP_MM: f64 = 1.30;
    const AZIMUTH_STEPS: usize = 240;
    let blade = BladeParams::default();
    // The long flutes cut away from the ball towards the outside of the
    // blank. Keeping the orientation horizontal protects the platform even
    // where taper or twist gives the local surface normal a vertical component.
    let stations = ((blade.span_mm - ROOT_CONTACT_Z) / RING_STEP_MM).ceil() as usize;
    let angles: Vec<_> = (0..=AZIMUTH_STEPS)
        .map(|i| theta_at_azimuth(blade, TAU * i as f64 / AZIMUTH_STEPS as f64))
        .collect();
    let mut spans = Vec::new();
    let mut previous: Option<PoseSample> = None;
    let mut turns = 0.0;
    for ring in 0..=stations {
        let z = blade.span_mm - (blade.span_mm - ROOT_CONTACT_Z) * ring as f64 / stations as f64;
        let s = z / blade.span_mm;
        let mut samples: Vec<_> = angles
            .iter()
            .map(|&theta| {
                let surface = blade.surface(s, theta);
                let normal = blade.normal(s, theta);
                let axis = Unit3::new(normal.get().with_z(0.0)).unwrap();
                let center = surface + normal.get() * (BALL_RADIUS_MM + REFERENCE_ALLOWANCE_MM);
                PoseSample {
                    tip: center - axis.get() * BALL_RADIUS_MM,
                    axis,
                    kind: MoveKind::Cut,
                    feed: FEED,
                    contact: Some(Contact {
                        point: surface,
                        normal,
                    }),
                    tag: MoveTag {
                        pass: Some(ring as u32),
                        ..MoveTag::default()
                    },
                }
            })
            .collect();
        // Either milling direction is permitted on this finishing operation.
        let reversed = winding_balance
            .and_then(|balance| balance.ring_direction(&samples, 1e-8, true, &mut turns))
            .unwrap_or(false);
        if reversed {
            samples.reverse();
        }
        let angle = |i| angles[if reversed { AZIMUTH_STEPS - i } else { i }];
        for (i, sample) in samples.iter_mut().enumerate() {
            sample.tag.source = vec![face(angle(i.saturating_sub(1)).midpoint(angle(i)))];
        }
        let mut first = samples[0].clone();
        first.kind = MoveKind::Lead;
        let mut last = samples.last().unwrap().clone();
        last.kind = MoveKind::Lead;
        let clear_at = |pose: &PoseSample| PoseSample {
            tip: pose.tip + pose.axis.get() * 25.0,
            contact: None,
            tag: MoveTag::default(),
            ..pose.clone()
        };
        let entry = clear_at(&first);
        let exit = clear_at(&last);
        if let Some(mut from) = previous {
            from.kind = MoveKind::Rapid;
            from.feed = Feed::Rapid;
            let mut to = entry.clone();
            to.kind = MoveKind::Rapid;
            to.feed = Feed::Rapid;
            spans.push(simultaneous(vec![from, to]));
        }
        spans.push(simultaneous(vec![entry, first]));
        spans.push(simultaneous(samples));
        spans.push(simultaneous(vec![last, exit.clone()]));
        previous = Some(exit);
    }
    Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(CUTTER.into()),
            spans,
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: AIRFOIL_FACES.map(str::to_owned).into(),
    }
}

fn theta_at_azimuth(blade: BladeParams, azimuth: f64) -> f64 {
    // The default section is strictly convex, so its unwrapped normal angle
    // is monotone. Equal azimuth steps keep the cutter direction smooth even
    // at the narrowly rounded trailing edge.
    let (mut low, mut high) = (0.0_f64, TAU);
    for _ in 0..48 {
        let mid = low.midpoint(high);
        let tangent = blade.tangent(0.0, mid);
        let angle = (-tangent.x).atan2(tangent.y).rem_euclid(TAU);
        if angle < azimuth {
            low = mid;
        } else {
            high = mid;
        }
    }
    low.midpoint(high)
}

fn mutations(rapid_span: usize, jaw_entry: Point3) -> Vec<Mutation> {
    let window = LocationWindow {
        op_id: Some(OPERATION.into()),
        ..Default::default()
    };
    vec![
        Mutation::new_in_frame(
            MutationKind::Other,
            "shift-work-offset-0.75-mm",
            vec![ExpectedFailure {
                gate: "gouge/tolerance".into(),
                window: window.clone(),
            }],
            |case, frame| {
                let offset = frame.apply_vec(VecIn::new(Vec3::Y * 0.75)).into_inner();
                for span in &mut case.operations[0].path.spans {
                    if let Span::Simultaneous { samples, .. } = span {
                        for sample in samples {
                            sample.tip += offset;
                            if let Some(contact) = &mut sample.contact {
                                contact.point += offset;
                            }
                        }
                    }
                }
                Ok(())
            },
        ),
        Mutation::new_in_frame(
            MutationKind::LinkThroughStockOrFixture,
            "rapid-into-suction-jaw",
            vec![ExpectedFailure {
                gate: "collisions".into(),
                window: LocationWindow {
                    spans: Some(rapid_span..=rapid_span),
                    ..window
                },
            }],
            move |case, frame| {
                let spans = &mut case.operations[0].path.spans;
                let Some(Span::Simultaneous { samples, .. }) = spans.last() else {
                    return Err(Error::Invalid(
                        "blade mutation needs a final clearance pose".into(),
                    ));
                };
                let Some(mut from) = samples.last().cloned() else {
                    return Err(Error::Invalid(
                        "blade mutation found an empty clearance span".into(),
                    ));
                };
                from.kind = MoveKind::Rapid;
                from.feed = Feed::Rapid;
                let to = PoseSample {
                    tip: frame.apply_point(PointIn::new(jaw_entry)).into_inner(),
                    ..from.clone()
                };
                spans.push(simultaneous(vec![from, to]));
                Ok(())
            },
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authored_balanced_rings_keep_net_winding_within_one_turn() {
        let measure = |operation: Operation| {
            let mut angle: f64 = 0.0;
            let mut peak: f64 = 0.0;
            for span in operation.path.spans {
                let Span::Simultaneous { samples, .. } = span else {
                    continue;
                };
                for pair in samples.windows(2) {
                    let a = pair[0].axis.get();
                    let b = pair[1].axis.get();
                    angle += a.cross(b).z.atan2(a.dot(b));
                    peak = peak.max(angle.abs());
                }
            }
            (angle.abs() / TAU, peak / TAU)
        };
        let (original, _) = measure(reference_operation(None));
        let (balanced, peak) =
            measure(reference_operation(Some(WindingBalance { axis: Unit3::Z })));
        assert!(original > 50.0, "original turns = {original}");
        assert!(balanced <= 1.0 + 1e-10, "balanced turns = {balanced}");
        assert!(peak <= 1.01, "peak turns = {peak}");
    }

    #[test]
    fn blade_mesh_is_closed_and_outward_with_or_without_blend() {
        for root_blend_mm in [0.0, BladeParams::default().root_blend_mm] {
            let params = BladeParams {
                root_blend_mm,
                ..Default::default()
            };
            let mesh = params.mesh().unwrap();
            assert!(mesh.is_closed());
            let volume: f64 = mesh
                .triangles()
                .iter()
                .map(|ids| {
                    let [a, b, c] = ids.map(|i| mesh.vertices()[i as usize]);
                    a.dot(b.cross(c)) / 6.0
                })
                .sum();
            assert!(volume > 0.0);
            assert_eq!(mesh.face_of().contains(&FaceId(BLEND)), root_blend_mm > 0.0);
            for ids in mesh.triangles() {
                let [a, b, c] = ids.map(|i| mesh.vertices()[i as usize]);
                if a.z == 0.0 && b.z == 0.0 && c.z == 0.0 {
                    assert!((b - a).cross(c - a).z > 0.0);
                }
            }
        }
    }
}

fn simultaneous(samples: Vec<PoseSample>) -> Span {
    Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }
}
