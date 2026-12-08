//! Twisted turbine-blade geometry and authored reference replay.

use std::collections::BTreeMap;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use chipwise_camcore::{
    axis::{CurvatureMatched, LeadLean},
    feeds::{SurfaceRatesInput, surface_rates},
    link::WindingBalance,
};
use chipwise_cutter::Cutter;
use chipwise_dexel::stock::StockShape;
use chipwise_geom::{
    FaceId, Point3, PointIn, Rigid, SurfaceCurvature, TriMesh, Unit3, Vec3, VecIn, glam::DQuat,
};
use chipwise_toolpath::{
    Contact, Feed, InterpRule, MachineEvent, MoveKind, MoveTag, OpId, PoseSample, Span,
    SpindleDirection, ToolId, Toolpath,
};
use chipwise_tools::ToolKind;

use super::{MeshBuilder, taper_barrel, tool};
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
/// Companion barrel finish on the same blade and blank.
pub const BARREL_CASE_ID: &str = "coupon/turbine-blade/taper-barrel";
/// Ball4 finish using the same prepared stock as the barrel comparison.
pub const PREPARED_BALL_CASE_ID: &str = "coupon/turbine-blade/prepared-ball4";
/// Common preform operation before either finishing path.
pub const STOCK_PREPARATION: &str = "blade-stock-preparation";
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
const CUSP_MM: f64 = 0.20;
const BARREL_TOOL_ID: &str = "blade-taper-barrel";
const BARREL_ROOT_MM: f64 = 3.15;
const BARREL_CONTACT_FRACTION: f64 = 0.16;
const BARREL_RING_STEPS: usize = 240;
// The original blade reach gate certifies coverage within 0.80 mm of a
// sampled contact line. Keep that requirement with a small sampling margin.
const BARREL_MAX_STEP_MM: f64 = 1.55;
const PREPARATION_ALLOWANCE_MM: f64 = 0.24;
const FEED: Feed = Feed::PerMinute(780.0);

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

    // Differentiate the analytic normal along the surface. The mixed
    // derivative retains twist, which rotates both principal directions.
    fn curvature(self, s: f64, theta: f64) -> Option<(SurfaceCurvature, Unit3)> {
        let normal = self.normal(s, theta);
        let tangent = self.tangent(s, theta);
        let along = Unit3::new(tangent)?;
        let across = normal.get().cross(along.get());
        let h = 1e-5;
        let du = (self.normal(s, theta + h).get() - self.normal(s, theta - h).get())
            / (2.0 * h * tangent.length());
        let dv = (self.normal(s + h, theta).get() - self.normal(s - h, theta).get()) / (2.0 * h);
        let span = (self.surface(s + h, theta) - self.surface(s - h, theta)) / (2.0 * h);
        let cross = (dv - du * span.dot(along.get())) / span.dot(across);
        let aa = du.dot(along.get());
        let bb = du.dot(across).midpoint(cross.dot(along.get()));
        let dd = cross.dot(across);
        let angle = 0.5 * (2.0 * bb).atan2(aa - dd);
        let (sin, cos) = angle.sin_cos();
        let dir = Unit3::new(cos * along.get() + sin * across)?;
        let mean = aa.midpoint(dd);
        let delta = (0.5 * (aa - dd)).hypot(bb);
        Some((
            SurfaceCurvature::new(normal, dir, [mean + delta, mean - delta])?,
            along,
        ))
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
            max_height_mm: CUSP_MM,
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
    offset_ball_operation(winding_balance, REFERENCE_ALLOWANCE_MM)
}

fn offset_ball_operation(winding_balance: Option<WindingBalance>, offset_mm: f64) -> Operation {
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
                let center = surface + normal.get() * (BALL_RADIUS_MM + offset_mm);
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

/// Plan the barrel rings on the analytic blade surface with a curvature match at each sample.
pub fn barrel_case() -> Result<Case, Error> {
    build_barrel(false)
}

/// Build the Ball4 finish with the same stock preparation as [`barrel_case`].
pub fn prepared_ball_case() -> Result<Case, Error> {
    let mut case = build()?;
    case.id = PREPARED_BALL_CASE_ID.into();
    case.title = "Twisted turbine blade, Ball4 finish on prepared stock".into();
    prepend_stock_preparation(&mut case);
    Ok(case)
}

/// Plan the same blade with optional surface-speed and chipload scheduling at barrel contact.
/// Uses the surface speed and chipload of a 4 mm cutter at 6000 rpm and 780 mm/min.
pub fn barrel_case_with_contact_rates() -> Result<Case, Error> {
    build_barrel(true)
}

fn build_barrel(contact_rates: bool) -> Result<Case, Error> {
    let mut case = build()?;
    case.id = BARREL_CASE_ID.into();
    case.title = "Twisted turbine blade, curvature-matched barrel finish".into();
    case.tags.retain(|tag| tag != "ball");
    case.tags.push("barrel".into());
    let mut tool = taper_barrel(BARREL_TOOL_ID, 3.4, 35.0, 6.0, 5.8);
    let holder = case.tools[0].holder.clone().map(|mut holder| {
        holder.id = format!("{BARREL_TOOL_ID}-holder");
        holder.name = format!("{BARREL_TOOL_ID} holder");
        holder
    });
    tool.definition.number = Some(3);
    tool.tool_number = 3;
    tool.definition.stickout = Some(31.0);
    tool.holder = holder;
    let cutter = Cutter::from_tool(&tool.definition)
        .map_err(|error| Error::Invalid(format!("{BARREL_TOOL_ID}: {error}")))?
        .cutter;
    case.tools.truncate(1);
    case.tools.push(tool);
    let operation = barrel_operation(&cutter, contact_rates, BARREL_RING_STEPS)?;
    case.operations = vec![operation];
    prepend_stock_preparation(&mut case);
    Ok(case)
}

fn prepend_stock_preparation(case: &mut Case) {
    // The rectangular blank has deep material at the corners. A long-flute
    // Ball4 cut clears those shoulders to a common allowance before either
    // finishing cutter runs. The finishing benchmark scores its own targets.
    let mut prep = offset_ball_operation(
        Some(WindingBalance { axis: Unit3::Z }),
        PREPARATION_ALLOWANCE_MM,
    );
    prep.path.op = OpId(STOCK_PREPARATION.into());
    prep.target_faces.clear();
    case.operations.insert(0, prep);
    case.mutations.clear();
}

fn barrel_operation(
    cutter: &Cutter,
    contact_rates: bool,
    ring_steps: usize,
) -> Result<Operation, Error> {
    // Equal normal azimuth oversamples the rounded edges and leaves long
    // chords across the faces. The barrel's spanwise axis changes pitch
    // along those chords as the blade twists. Sampling at uniform steps in
    // the mean of section angle and normal azimuth resolves both effects at
    // the same number of samples per ring as the ball tool.
    const STEP_PROBE_AZIMUTH_STEPS: usize = 144;
    let blade = BladeParams::default();
    let policy = CurvatureMatched::new(
        BARREL_CONTACT_FRACTION,
        LeadLean {
            lead: 0.0,
            lean: 0.0,
        },
    )
    .map_err(|error| Error::Invalid(error.to_string()))?;
    let match_at = |s: f64, theta: f64| {
        let error_at = |message: &str| {
            Error::Invalid(format!(
                "{BARREL_CASE_ID} at span {s:.6}, section angle {theta:.6}: {message}"
            ))
        };
        let (surface, direction) = blade
            .curvature(s, theta)
            .ok_or_else(|| error_at("surface curvature unavailable"))?;
        policy
            .sample(cutter, surface, direction, None)
            .map_err(|error| error_at(&error.to_string()))
    };
    let angles: Vec<_> = (0..=ring_steps)
        .map(|i| theta_at_phase(blade, TAU * i as f64 / ring_steps as f64, 0.5))
        .collect();
    let probe_angles: Vec<_> = (0..=STEP_PROBE_AZIMUTH_STEPS)
        .map(|i| theta_at_azimuth(blade, TAU * i as f64 / STEP_PROBE_AZIMUTH_STEPS as f64))
        .collect();
    let extent = blade.span_mm - BARREL_ROOT_MM;
    let mut step_mm: f64 = BARREL_MAX_STEP_MM;
    for band in 0..=8 {
        let s = (BARREL_ROOT_MM + extent * f64::from(band) / 8.0) / blade.span_mm;
        for &theta in &probe_angles {
            let matched = match_at(s, theta)?;
            let step = matched.stepover_mm(CUSP_MM).map_err(|error| {
                Error::Invalid(format!(
                    "{BARREL_CASE_ID} step at {s:.6}, {theta:.6}: {error}"
                ))
            })?;
            step_mm = step_mm.min(step);
        }
    }
    let stations = (extent / step_mm).ceil() as usize;
    let step_mm = extent / stations as f64;
    let mut spans = Vec::new();
    let feed = if contact_rates {
        // Every unrestricted match controls the same location on this arc.
        let nominal_rpm = 6000.0;
        let diameter = match_at(1.0, angles[0])?.effective_diameter_mm();
        let rates = surface_rates(SurfaceRatesInput {
            nominal_diameter_mm: 2.0 * cutter.profile().max_radius(),
            contact_diameter_mm: Some(diameter),
            surface_speed_m_min: nominal_rpm * 2.0 * BALL_RADIUS_MM * (PI / 1000.0),
            chipload_mm: 780.0 / (4.0 * nominal_rpm),
            flutes: 4,
            min_rpm: 0.0,
            max_rpm: 12_000.0,
            max_feed_mm_min: 1200.0,
        })
        .map_err(|error| Error::Invalid(format!("{BARREL_CASE_ID} cutting rates: {error}")))?;
        spans.push(Span::Event(MachineEvent::Spindle {
            rpm: rates.rpm,
            direction: SpindleDirection::Cw,
        }));
        Feed::PerMinute(rates.feed_mm_min)
    } else {
        FEED
    };
    let mut previous: Option<PoseSample> = None;
    let mut turns = 0.0;
    let balance = WindingBalance { axis: Unit3::Z };
    for ring in 0..=stations {
        let s = (blade.span_mm - step_mm * ring as f64) / blade.span_mm;
        let mut samples = Vec::with_capacity(angles.len());
        for &theta in &angles {
            let point = blade.surface(s, theta);
            let normal = blade.normal(s, theta);
            let matched = match_at(s, theta)?;
            samples.push(PoseSample {
                tip: matched.tip(point + normal.get() * REFERENCE_ALLOWANCE_MM),
                axis: matched.axis,
                kind: MoveKind::Cut,
                feed,
                contact: Some(Contact { point, normal }),
                tag: MoveTag {
                    pass: Some(ring as u32),
                    ..Default::default()
                },
            });
        }
        let reversed = balance
            .ring_direction(&samples, 1e-8, true, &mut turns)
            .unwrap_or(false);
        if reversed {
            samples.reverse();
        }
        let angle = |i| angles[if reversed { ring_steps - i } else { i }];
        for (i, sample) in samples.iter_mut().enumerate() {
            sample.tag.source = vec![face(angle(i.saturating_sub(1)).midpoint(angle(i)))];
        }
        let mut first = samples[0].clone();
        first.kind = MoveKind::Lead;
        let mut last = samples[ring_steps].clone();
        last.kind = MoveKind::Lead;
        // Retract outward from the blade near the seam before traversing
        // along its span. An axial retract would drag the flank up the skin.
        let clear = |pose: &PoseSample| {
            let outward = pose.contact.map_or(Unit3::X, |contact| contact.normal);
            PoseSample {
                tip: pose.tip + outward.get().with_z(0.0).normalize() * 25.0,
                contact: None,
                tag: MoveTag::default(),
                ..pose.clone()
            }
        };
        let entry = clear(&first);
        let exit = clear(&last);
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
    Ok(Operation {
        path: Toolpath {
            op: OpId(OPERATION.into()),
            tool: ToolId(BARREL_TOOL_ID.into()),
            spans,
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: AIRFOIL_FACES.map(str::to_owned).into(),
    })
}

fn theta_at_azimuth(blade: BladeParams, azimuth: f64) -> f64 {
    theta_at_phase(blade, azimuth, 0.0)
}

fn theta_at_phase(blade: BladeParams, phase: f64, section_weight: f64) -> f64 {
    // The default section is strictly convex, so both the section angle
    // and the unwrapped in-plane normal azimuth increase around the ring.
    let (mut low, mut high) = (0.0_f64, TAU);
    for _ in 0..48 {
        let mid = low.midpoint(high);
        let tangent = blade.tangent(0.0, mid);
        let azimuth = (-tangent.x).atan2(tangent.y).rem_euclid(TAU);
        if section_weight.mul_add(mid - azimuth, azimuth) < phase {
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

fn simultaneous(samples: Vec<PoseSample>) -> Span {
    Span::Simultaneous {
        samples,
        rule: InterpRule::TipLinearAxisSlerp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::tolerance::{ToleranceBudget, ToleranceStage};

    #[test]
    fn barrel_ring_chords_fit_contact_and_orientation_budgets() {
        const PROBE_STEPS: usize = 4;
        let case = barrel_case().unwrap();
        let finish = &case.operations[1];
        let tool = case.tool(&finish.path.tool.0).unwrap();
        let reach = tool.assembly().unwrap().reach();
        let cutter = Cutter::from_tool(&tool.definition).unwrap().cutter;
        let dense = barrel_operation(&cutter, false, BARREL_RING_STEPS * PROBE_STEPS).unwrap();
        let budget = ToleranceBudget::finishing()
            .scaled_to(case.tolerance_mm)
            .unwrap();
        let limits = case.benchmark.unwrap();
        let mut max_tip_error: f64 = 0.0;
        let mut max_axis_error: f64 = 0.0;
        assert_eq!(finish.path.spans.len(), dense.path.spans.len());
        for (finish_span, dense_span) in finish.path.spans.iter().zip(&dense.path.spans) {
            let (
                Span::Simultaneous { samples, .. },
                Span::Simultaneous {
                    samples: probes, ..
                },
            ) = (finish_span, dense_span)
            else {
                continue;
            };
            if samples[0].kind != MoveKind::Cut {
                continue;
            }
            assert_eq!(probes.len(), (samples.len() - 1) * PROBE_STEPS + 1);
            for (index, block) in samples.windows(2).enumerate() {
                let [from, to] = [&block[0], &block[1]];
                let axes = DQuat::from_rotation_arc(from.axis.get(), to.axis.get());
                assert!(from.axis.angle_to(&to.axis).to_degrees() <= limits.cut_axis_step_deg);
                let start = index * PROBE_STEPS;
                assert_eq!(probes[start].tip, from.tip);
                for (i, probe) in probes[start + 1..start + PROBE_STEPS].iter().enumerate() {
                    let fraction = (i + 1) as f64 / PROBE_STEPS as f64;
                    let tip = from.tip.lerp(to.tip, fraction);
                    let axis = DQuat::IDENTITY.slerp(axes, fraction) * from.axis.get();
                    max_tip_error = max_tip_error.max(tip.distance(probe.tip));
                    max_axis_error =
                        max_axis_error.max(axis.angle_between(probe.axis.get()) * reach);
                }
            }
        }
        eprintln!("Barrel chord probes: tip {max_tip_error:.6} mm, axis {max_axis_error:.6} mm");
        assert!(max_tip_error <= budget.share(ToleranceStage::Contact));
        assert!(max_axis_error <= budget.share(ToleranceStage::Orientation));
    }

    #[test]
    fn barrel_contact_rates_keep_geometry_and_calibrated_chipload() {
        let fixed = barrel_case().unwrap();
        let scheduled = barrel_case_with_contact_rates().unwrap();
        let fixed = &fixed.operations[1].path.spans;
        let [
            Span::Event(MachineEvent::Spindle { rpm, .. }),
            scheduled @ ..,
        ] = scheduled.operations[1].path.spans.as_slice()
        else {
            panic!("the rate option must program spindle speed before finishing")
        };
        assert_eq!(scheduled.len(), fixed.len());
        for (before, after) in fixed.iter().zip(scheduled) {
            let (
                Span::Simultaneous {
                    samples: before, ..
                },
                Span::Simultaneous { samples: after, .. },
            ) = (before, after)
            else {
                panic!("blade geometry uses sampled pose spans")
            };
            assert_eq!(after.len(), before.len());
            for (before, after) in before.iter().zip(after) {
                assert_eq!((before.tip, before.axis), (after.tip, after.axis));
                if after.kind == MoveKind::Cut {
                    let Feed::PerMinute(feed) = after.feed else {
                        panic!("expected linear feed")
                    };
                    assert!((feed / rpm - 0.13).abs() < 1e-10);
                }
            }
        }
        eprintln!(
            "Effective barrel contact D{:.6} mm at {rpm:.3} rpm, {:.3} mm/min",
            4.0 * 6000.0 / rpm,
            0.13 * rpm
        );
    }

    #[test]
    #[ignore = "full blade blank replay; run explicitly for canonical evidence"]
    fn barrel_blade_l3() {
        let baseline: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../cam/acceptance/metrics/barrel/turbine-blade.l3.fast.baseline.json"
        ))
        .unwrap();
        for case in [barrel_case().unwrap(), prepared_ball_case().unwrap()] {
            let report = crate::run_case(&case, &crate::RunOptions::default()).unwrap();
            let metrics = report
                .metrics
                .as_ref()
                .unwrap_or_else(|| panic!("{:?}", report.validation));
            eprintln!(
                "{} gouge {:.6}, {} collisions, first {:?}, cusp {:?}",
                case.id,
                metrics.gouge_max_mm,
                metrics.collisions.len(),
                metrics.collisions.first(),
                metrics
                    .cusp_height_mm
                    .values()
                    .map(|value| (value.max_mm, value.coverage))
                    .collect::<Vec<_>>()
            );
            assert!(
                report.passed,
                "{}: {:?}",
                case.id,
                report.gates.iter().filter(|g| !g.pass).collect::<Vec<_>>()
            );
            if case.id == BARREL_CASE_ID {
                assert_eq!(report.spacing_mm, baseline["pitch_mm"].as_f64().unwrap());
                assert_eq!(
                    metrics.sweep_move_count as u64,
                    baseline["sweep_move_count"].as_u64().unwrap()
                );
                assert_eq!(
                    metrics.collisions.len() as u64,
                    baseline["collisions"].as_u64().unwrap()
                );
                for (face, actual) in &metrics.cusp_height_mm {
                    let expected = &baseline["cusp_height_mm"][face];
                    assert_eq!(actual.coverage, expected["coverage"].as_f64().unwrap());
                    let crest = actual.max_mm.unwrap();
                    assert!((crest - expected["max_mm"].as_f64().unwrap()).abs() <= 0.002);
                }
            }
        }
    }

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
