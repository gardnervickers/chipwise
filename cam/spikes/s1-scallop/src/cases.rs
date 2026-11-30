//! Analytic coupons, deterministic tessellations, and the frozen mold fixture.

use crate::mesh_prep;
use crate::{Sample, Seeds};
use chipwise_geom::{Bvh, FaceId, FaceInfo, MeshBuildOptions, SurfaceHint, TriMesh, Unit3, Vec3};
use flate2::read::GzDecoder;
use serde::Serialize;
use serde_json::{Value, json};
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI, TAU};
use std::fmt::Write;
use std::sync::OnceLock;

mod unstructured;

const SPHERE_R: f64 = 30.0;
const SPHERE_CENTER: Vec3 = Vec3::new(0.0, 0.0, -18.0);
const SPHERE_RIM: f64 = 24.0;
const RAMP_R: f64 = 8.0;
const RAMP_WIDTH: f64 = 40.0;
const BLEND: f64 = RAMP_R * FRAC_PI_4;
const STRAIGHT: f64 = 20.0 / FRAC_1_SQRT_2;
const RAMP_CUTS: [f64; 6] = [
    0.0,
    30.0,
    30.0 + BLEND,
    30.0 + BLEND + STRAIGHT,
    30.0 + 2.0 * BLEND + STRAIGHT,
    60.0 + 2.0 * BLEND + STRAIGHT,
];
const LOBE_R: f64 = 9.0;
const LOBE_X: f64 = 20.0;
const RAMP_POINT: [f64; 2] = [41.713, -6.271];
const LOBE_POINT: [f64; 2] = [7.383, 0.381];
const MOLD_CAVITY_FACES: [u32; 10] = [2, 6, 7, 8, 17, 18, 19, 20, 21, 22];
const MOLD_MAX_SLOPE: f64 = 50.0;
const SEAM_GAP_MM: f64 = 0.004;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CaseId {
    Sphere,
    SphereApex,
    Ramp,
    RampPoint,
    RampTilted,
    Lobe,
    LobePoint,
    Mold,
    Sliver,
    Seam,
    Degenerate,
    NonManifold,
    Crease,
    Fin,
    Hole,
    Disjoint,
    Unseeded,
}

impl CaseId {
    pub const MAIN: [Self; 8] = [
        Self::Sphere,
        Self::SphereApex,
        Self::Ramp,
        Self::RampPoint,
        Self::RampTilted,
        Self::Lobe,
        Self::LobePoint,
        Self::Mold,
    ];
    pub const FAILURES: [Self; 9] = [
        Self::Sliver,
        Self::Seam,
        Self::Degenerate,
        Self::NonManifold,
        Self::Crease,
        Self::Fin,
        Self::Hole,
        Self::Disjoint,
        Self::Unseeded,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Sphere => "sphere",
            Self::SphereApex => "sphere-apex",
            Self::Ramp => "ramp",
            Self::RampPoint => "ramp-point",
            Self::RampTilted => "ramp-tilted",
            Self::Lobe => "lobe",
            Self::LobePoint => "lobe-point",
            Self::Mold => "mold",
            Self::Sliver => "sliver",
            Self::Seam => "seam",
            Self::Degenerate => "degenerate",
            Self::NonManifold => "nonmanifold",
            Self::Crease => "crease",
            Self::Fin => "fin",
            Self::Hole => "hole",
            Self::Disjoint => "disjoint",
            Self::Unseeded => "unseeded",
        }
    }

    pub fn parse(name: &str) -> Result<Self, String> {
        Self::MAIN
            .into_iter()
            .chain(Self::FAILURES)
            .find(|id| id.name() == name)
            .ok_or_else(|| format!("unknown case {name}"))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Tessellation {
    Good,
    Cad,
    Strip,
    Unstructured,
}

impl Tessellation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Good => "good",
            Self::Cad => "cad",
            Self::Strip => "strip",
            Self::Unstructured => "unstructured",
        }
    }
}

pub struct Case {
    pub id: CaseId,
    pub mesh: TriMesh,
    pub seeds: Seeds,
    pub prep: Value,
    pub boundary_edges: Vec<[u32; 2]>,
    /// Closed chains repeat their starting vertex.
    pub boundary_chains: Vec<Vec<u32>>,
    /// The mold replay uses the original selected surface and its physical
    /// boundary candidates, with the original vertex indices.
    pub oracle_mesh: Option<(TriMesh, Vec<[u32; 2]>)>,
}

#[cfg(test)]
pub(crate) fn prepare(
    id: CaseId,
    tess: Tessellation,
    opened: bool,
    refinement: usize,
    tolerance: f64,
) -> Result<Case, String> {
    prepare_with(id, tess, opened, refinement, tolerance, Default::default())
}

pub fn prepare_with(
    id: CaseId,
    tess: Tessellation,
    opened: bool,
    refinement: usize,
    tolerance: f64,
    mut options: mesh_prep::WorkingOptions,
) -> Result<Case, String> {
    if refinement == 0 || refinement > 8 {
        return Err("coupon refinement must be in 1..=8".into());
    }
    let generated;
    let raw = if tess == Tessellation::Unstructured {
        if opened {
            return Err("unstructured coupons require closed patch boundaries".into());
        }
        generated = match id {
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
                unstructured::ramp(refinement)?
            }
            CaseId::Lobe | CaseId::LobePoint => unstructured::lobe(refinement)?,
            _ => {
                return Err(
                    "unstructured tessellation is available for ramp and lobe coupons".into(),
                );
            }
        };
        &generated
    } else if id == CaseId::Mold {
        mold()?
    } else {
        generated = match id {
            CaseId::Sphere | CaseId::SphereApex => sphere_mesh(tess, opened, refinement)?,
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
                ramp_mesh(tess, opened, refinement)?
            }
            CaseId::Lobe | CaseId::LobePoint => lobe_mesh(tess, opened, refinement)?,
            _ => failure_mesh(id, opened)?,
        };
        &generated
    };
    let welded = mesh_prep::weld(raw, tolerance)?;
    let all_degenerate = raw.triangles().len() - welded.triangles().len();
    let original = working_region(id, &welded)?;
    options.retain_oracle = id == CaseId::Mold;
    let mesh_prep::Working {
        mesh,
        source_edges,
        oracle,
        diagnostics,
    } = mesh_prep::working(original, options)?;
    let inspection = mesh_prep::inspect(&mesh);
    let boundary_edges = source_edges.unwrap_or_else(|| inspection.edges.clone());
    let seed = |p: Vec3| match id {
        CaseId::Sphere => p.z.abs() < 1e-7,
        CaseId::Ramp | CaseId::RampTilted | CaseId::Lobe => p.x.abs() < 1e-7,
        CaseId::Fin => p.x.abs() < 1e-7 && p.y < 0.0,
        CaseId::Unseeded => p.x.abs() < 1e-7 && p.y < 5.0,
        CaseId::Mold => true,
        _ => p.x.abs() < 1e-7,
    };
    let mut seeds = Seeds::default();
    match id {
        CaseId::SphereApex => seeds.points.push(SPHERE_CENTER + SPHERE_R * Vec3::Z),
        CaseId::RampPoint => {
            let mut point = ramp_at(RAMP_POINT[0]).0;
            point.y = RAMP_POINT[1];
            seeds.points.push(point);
        }
        CaseId::LobePoint => {
            let [x, theta] = LOBE_POINT;
            let (s, c) = theta.sin_cos();
            seeds
                .points
                .push(Vec3::new(x, 2.0 + LOBE_R * c, LOBE_R * s));
        }
        _ => {
            seeds.edges = boundary_edges
                .iter()
                .copied()
                .filter(|edge| edge.iter().all(|&v| seed(mesh.vertices()[v as usize])))
                .collect();
        }
    }

    let faces: Vec<_> = mesh.faces().iter().map(|face| face.id.0).collect();
    let sag = match id {
        CaseId::Sphere
        | CaseId::SphereApex
        | CaseId::Ramp
        | CaseId::RampPoint
        | CaseId::RampTilted
        | CaseId::Lobe
        | CaseId::LobePoint => Some(max_sampled_sag(id, &mesh)),
        _ => None,
    };
    let prep = json!({
        "raw_vertices": raw.vertices().len(),
        "raw_triangles": raw.triangles().len(),
        "raw_zero_area_triangles": (0..raw.triangles().len() as u32)
            .filter(|&index| raw.triangle_normal(index).is_none()).count(),
        "removed_degenerate_triangles_after_weld": all_degenerate,
        "weld_tolerance_mm": tolerance,
        "tessellation": tess,
        "seams_opened": opened,
        "nominal_max_seam_gap_mm": opened.then_some(SEAM_GAP_MM),
        "refinement": refinement,
        "region_face_ids": faces,
        "region_slope_limit_deg": (id == CaseId::Mold).then_some(MOLD_MAX_SLOPE),
        "region_area_mm2": (0..mesh.triangles().len() as u32)
            .filter_map(|index| mesh.triangle_area(index)).sum::<f64>(),
        "sampled_analytic_sag_mm": sag,
        "seed_edges": seeds.edges.len(),
        "seed_vertices": seeds.vertices.len(),
        "seed_points": seeds.points.len(),
        "seed_point_positions_mm": seeds.points.iter().map(|p|p.to_array()).collect::<Vec<_>>(),
        "source_resolution": mesh_prep::source_resolution(&mesh, &seeds, crate::nominal_spacing(id)),
        "working_mesh": diagnostics,
        "raw_seams": diagnostics["original_seam_mask"],
        "topology": inspection.topology,
        "quality": inspection.quality,
    });
    Ok(Case {
        id,
        mesh,
        seeds,
        prep,
        boundary_edges,
        boundary_chains: inspection.chains,
        oracle_mesh: oracle,
    })
}

fn mold() -> Result<&'static TriMesh, String> {
    static FIXTURE: OnceLock<Result<TriMesh, String>> = OnceLock::new();
    FIXTURE
        .get_or_init(|| {
            let bytes =
                include_bytes!("../../../../crates/chipwise-geom/tests/fixtures/mesh/mold.json.gz");
            serde_json::from_reader(GzDecoder::new(bytes.as_slice()))
                .map_err(|error| error.to_string())
        })
        .as_ref()
        .map_err(Clone::clone)
}

fn working_region(id: CaseId, mesh: &TriMesh) -> Result<TriMesh, String> {
    match id {
        CaseId::Mold => {
            mesh_prep::restrict(mesh, &MOLD_CAVITY_FACES.map(FaceId), Some(MOLD_MAX_SLOPE))
        }
        CaseId::Sphere | CaseId::SphereApex => {
            mesh_prep::restrict(mesh, &[FaceId(0), FaceId(1), FaceId(2), FaceId(3)], None)
        }
        _ => mesh_prep::restrict(mesh, &[], None),
    }
}

pub fn mold_weld_sweep() -> Result<Value, String> {
    let raw = mold()?;
    let mut rows = Vec::new();
    for tolerance in mesh_prep::WELD_SWEEP_MM {
        let welded = mesh_prep::weld(raw, tolerance)?;
        let full = mesh_prep::inspect(&welded);
        let region = mesh_prep::inspect(&working_region(CaseId::Mold, &welded)?);
        rows.push(json!({
            "weld_tolerance_mm": tolerance,
            "removed_degenerate_triangles": raw.triangles().len() - welded.triangles().len(),
            "full_mesh": full.topology,
            "full_mesh_quality": full.quality,
            "region": region.topology,
            "region_quality": region.quality,
        }));
    }
    Ok(json!(rows))
}

pub fn mold_boundary_map() -> Result<Value, String> {
    let welded = mesh_prep::weld(mold()?, 0.005)?;
    let selected = working_region(CaseId::Mold, &welded)?;
    Ok(mesh_prep::seam_boundary_map(&selected))
}

/// Top view of the actual welded slope selection inside the untouched stock.
pub fn mold_region_svg() -> Result<String, String> {
    let full = mesh_prep::weld(mold()?, 0.005)?;
    let region = working_region(CaseId::Mold, &full)?;
    let full_bvh = Bvh::new(&full);
    let region_bvh = Bvh::new(&region);
    let down = Unit3::new(-Vec3::Z).unwrap();
    let mut chosen = String::new();
    let mut steep = String::new();
    for row in 0..320 {
        let y = 40.0 - (row as f64 + 0.5) * 0.25;
        let mut active = 0;
        let mut start = 0;
        for col in 0..=440 {
            let x = -55.0 + (col as f64 + 0.5) * 0.25;
            let origin = Vec3::new(x, y, 36.0);
            let class = if col < 440 {
                let upper = full_bvh.ray_cast(origin, down, 37.0);
                let selected = region_bvh.ray_cast(origin, down, 37.0);
                if upper
                    .zip(selected)
                    .is_some_and(|(a, b)| (a.t - b.t).abs() < 1e-6)
                {
                    1
                } else if upper.is_some_and(|hit| MOLD_CAVITY_FACES.contains(&hit.face.0)) {
                    2
                } else {
                    0
                }
            } else {
                0
            };
            if class == active {
                continue;
            }
            let y = row + 44;
            let x = start + 20;
            let width = col - start;
            match active {
                1 => write!(chosen, "M{x} {y}h{width}").unwrap(),
                2 => write!(steep, "M{x} {y}h{width}").unwrap(),
                _ => (),
            }
            active = class;
            start = col;
        }
    }
    Ok(format!(
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 480 414\">",
            "<rect width=\"480\" height=\"414\" fill=\"white\"/>",
            "<g font-family=\"system-ui,sans-serif\" fill=\"#17232b\">",
            "<text x=\"20\" y=\"23\" font-size=\"16\">Mold cavity selection from +Z</text>",
            "<rect x=\"20\" y=\"43.5\" width=\"440\" height=\"320\" fill=\"#e3e6e9\" stroke=\"#b8c1c8\"/>",
            "<path fill=\"none\" stroke=\"#007e99\" d=\"{}\"/>",
            "<path fill=\"none\" stroke=\"#bd8134\" d=\"{}\"/>",
            "<text x=\"20\" y=\"385\" font-size=\"12\" fill=\"#007e99\">Selected recessed triangles at slopes up to 50°</text>",
            "<text x=\"20\" y=\"403\" font-size=\"12\" fill=\"#8b5a22\">Excluded cavity walls</text>",
            "<text x=\"246\" y=\"403\" font-size=\"12\">110 × 80 mm, 0.25 mm display pitch</text>",
            "</g></svg>\n"
        ),
        chosen, steep
    ))
}

impl Case {
    pub fn truth(&self, p: Vec3) -> Option<f64> {
        match self.id {
            CaseId::Sphere => Some(SPHERE_R * (cap_angle() - sphere_parameter(p).0).max(0.0)),
            CaseId::SphereApex => Some(SPHERE_R * sphere_parameter(p).0),
            CaseId::Ramp | CaseId::RampTilted => Some(ramp_parameter(p)),
            CaseId::RampPoint => {
                Some((ramp_parameter(p) - RAMP_POINT[0]).hypot(p.y - RAMP_POINT[1]))
            }
            // An end loop initializes every circumferential coordinate to zero.
            // Its distance on the unrolled rectangle is exactly the axial coordinate.
            CaseId::Lobe => Some(p.x),
            CaseId::LobePoint => {
                let delta = p.z.atan2(p.y - 2.0) - LOBE_POINT[1];
                let wrapped = (delta + PI).rem_euclid(TAU) - PI;
                Some((p.x - LOBE_POINT[0]).hypot(LOBE_R * wrapped))
            }
            CaseId::Sliver | CaseId::Seam | CaseId::Degenerate | CaseId::Disjoint => Some(p.x),
            CaseId::Crease => Some(if p.z > 0.0 {
                8.0 + (p.x - 8.0).hypot(p.z)
            } else {
                p.x
            }),
            CaseId::Fin => Some(if p.x < 12.0 - 1e-8 {
                if p.y < 0.0 { p.x } else { 25.0 - p.x }
            } else {
                12.0 + (p.y + 0.5)
            }),
            CaseId::Hole => Some(if p.x >= 8.0 && p.y > 3.0 && p.y < 7.0 {
                8.0 + (p.x - 8.0).hypot((p.y - 3.0).min(7.0 - p.y))
            } else {
                p.x
            }),
            CaseId::Mold | CaseId::NonManifold | CaseId::Unseeded => None,
        }
    }

    pub fn normal(&self, p: Vec3) -> Option<Vec3> {
        match self.id {
            CaseId::Sphere | CaseId::SphereApex => Some((p - SPHERE_CENTER).normalize()),
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
                Some(ramp_at(ramp_parameter(p)).1)
            }
            CaseId::Lobe | CaseId::LobePoint => Some(Vec3::new(0.0, p.y - 2.0, p.z).normalize()),
            _ => None,
        }
    }

    pub fn project(&self, p: Vec3) -> Option<Vec3> {
        project_analytic(self.id, p)
    }

    pub fn vertical_sample(&self, x: f64, y: f64) -> Option<Vec3> {
        match self.id {
            CaseId::Sphere | CaseId::SphereApex if x.hypot(y) <= SPHERE_RIM + 1e-10 => {
                Some(Vec3::new(
                    x,
                    y,
                    SPHERE_CENTER.z + (SPHERE_R * SPHERE_R - x * x - y * y).sqrt(),
                ))
            }
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted
                if y.abs() <= RAMP_WIDTH / 2.0 + 1e-10
                    && x >= 0.0
                    && x <= ramp_at(RAMP_CUTS[5]).0.x + 1e-10 =>
            {
                let mut p = ramp_at(ramp_parameter_from_x(x)).0;
                p.y = y;
                Some(p)
            }
            _ => None,
        }
    }

    pub fn curvature(&self, p: Vec3, cross: Vec3) -> Option<f64> {
        match self.id {
            CaseId::Sphere | CaseId::SphereApex => Some(1.0 / SPHERE_R),
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
                let (_, normal, k) = ramp_at(ramp_parameter(p));
                Some(k * cross.dot(Vec3::Y.cross(normal)).powi(2))
            }
            CaseId::Lobe | CaseId::LobePoint => {
                let n = self.normal(p)?;
                Some(cross.dot(Vec3::X.cross(n)).powi(2) / LOBE_R)
            }
            _ => None,
        }
    }

    pub fn unrolled(&self, p: Vec3) -> Option<[f64; 2]> {
        matches!(self.id, CaseId::Lobe | CaseId::LobePoint)
            .then(|| [p.x, LOBE_R * p.z.atan2(p.y - 2.0).rem_euclid(TAU)])
    }

    /// Area-weighted midpoint samples with a deterministic structured index.
    /// Meridional/axial or unfolded slope direction has spacing at most step.
    /// Along the nominal guides, sample at twice that spacing. Point sources
    /// use the smaller spacing in both directions because cross-feed rotates.
    pub fn samples(&self, step: f64) -> Vec<Sample> {
        match self.id {
            CaseId::Sphere | CaseId::SphereApex => {
                let cap = cap_angle();
                let nr = (SPHERE_R * cap / step).ceil() as usize;
                let nt = (TAU * SPHERE_RIM / (2.0 * step)).ceil() as usize;
                let da = cap / nr as f64;
                let dt = TAU / nt as f64;
                let mut rows = Vec::with_capacity(nr * nt);
                for i in 0..nr {
                    let a = (i as f64 + 0.5) * da;
                    let area = SPHERE_R.powi(2)
                        * dt
                        * ((i as f64 * da).cos() - ((i + 1) as f64 * da).cos());
                    for j in 0..nt {
                        let n = sphere_normal(a, (j as f64 + 0.5) * dt);
                        rows.push(Sample {
                            p: SPHERE_CENTER + n * SPHERE_R,
                            n,
                            area,
                            boundary_mm: (cap - a) * SPHERE_R,
                            key: [i as i32, j as i32],
                        });
                    }
                }
                rows
            }
            CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
                let length = RAMP_CUTS[5];
                let along = if self.id == CaseId::RampPoint {
                    step
                } else {
                    2.0 * step
                };
                sample_rectangle(length, RAMP_WIDTH, [step, along], |s, t| {
                    let (mut p, n, _) = ramp_at(s);
                    p.y = t - RAMP_WIDTH / 2.0;
                    (p, n, s.min(length - s).min(t).min(RAMP_WIDTH - t))
                })
            }
            CaseId::Lobe | CaseId::LobePoint => {
                let along = if self.id == CaseId::LobePoint {
                    step
                } else {
                    2.0 * step
                };
                sample_rectangle(LOBE_X, LOBE_R * TAU, [step, along], |x, t| {
                    let theta = t / LOBE_R;
                    let (s, c) = theta.sin_cos();
                    (
                        Vec3::new(x, 2.0 + LOBE_R * c, LOBE_R * s),
                        Vec3::new(0.0, c, s),
                        x.min(LOBE_X - x),
                    )
                })
            }
            _ => Vec::new(),
        }
    }
}

fn sample_rectangle(
    length: f64,
    width: f64,
    [step_u, step_v]: [f64; 2],
    at: impl Fn(f64, f64) -> (Vec3, Vec3, f64),
) -> Vec<Sample> {
    let nrow = (length / step_u).ceil() as usize;
    let ncol = (width / step_v).ceil() as usize;
    let dx = length / nrow as f64;
    let dy = width / ncol as f64;
    let mut result = Vec::with_capacity(nrow * ncol);
    for i in 0..nrow {
        for j in 0..ncol {
            let (p, n, boundary_mm) = at((i as f64 + 0.5) * dx, (j as f64 + 0.5) * dy);
            result.push(Sample {
                p,
                n,
                area: dx * dy,
                boundary_mm,
                key: [i as i32, j as i32],
            });
        }
    }
    result
}

fn cap_angle() -> f64 {
    0.6_f64.acos()
}

fn sphere_parameter(p: Vec3) -> (f64, f64) {
    let d = p - SPHERE_CENTER;
    (d.x.hypot(d.y).atan2(d.z), d.y.atan2(d.x))
}

fn sphere_normal(a: f64, theta: f64) -> Vec3 {
    let (st, ct) = theta.sin_cos();
    let (sa, ca) = a.sin_cos();
    Vec3::new(sa * ct, sa * st, ca)
}

fn ramp_at(s: f64) -> (Vec3, Vec3, f64) {
    let blend_dx = RAMP_R * FRAC_1_SQRT_2;
    let blend_dz = RAMP_R * (1.0 - FRAC_1_SQRT_2);
    let (x, z, angle, curvature) = if s < RAMP_CUTS[1] {
        (s, 0.0, 0.0, 0.0)
    } else if s < RAMP_CUTS[2] {
        let a = (s - RAMP_CUTS[1]) / RAMP_R;
        (
            RAMP_CUTS[1] + RAMP_R * a.sin(),
            RAMP_R * (1.0 - a.cos()),
            a,
            -1.0 / RAMP_R,
        )
    } else if s < RAMP_CUTS[3] {
        let ds = (s - RAMP_CUTS[2]) * FRAC_1_SQRT_2;
        (30.0 + blend_dx + ds, blend_dz + ds, FRAC_PI_4, 0.0)
    } else if s < RAMP_CUTS[4] {
        let a = (RAMP_CUTS[4] - s) / RAMP_R;
        (
            30.0 + 2.0 * blend_dx + 20.0 - RAMP_R * a.sin(),
            2.0 * blend_dz + 20.0 - RAMP_R * (1.0 - a.cos()),
            a,
            1.0 / RAMP_R,
        )
    } else {
        (
            30.0 + 2.0 * blend_dx + 20.0 + s - RAMP_CUTS[4],
            2.0 * blend_dz + 20.0,
            0.0,
            0.0,
        )
    };
    (
        Vec3::new(x, 0.0, z),
        Vec3::new(-angle.sin(), 0.0, angle.cos()),
        curvature,
    )
}

fn ramp_parameter_from_x(x: f64) -> f64 {
    let dx = RAMP_R * FRAC_1_SQRT_2;
    if x <= 30.0 {
        x
    } else if x < 30.0 + dx {
        30.0 + RAMP_R * ((x - 30.0) / RAMP_R).asin()
    } else if x <= 50.0 + dx {
        RAMP_CUTS[2] + (x - 30.0 - dx) / FRAC_1_SQRT_2
    } else if x < 50.0 + 2.0 * dx {
        RAMP_CUTS[4] - RAMP_R * ((50.0 + 2.0 * dx - x) / RAMP_R).asin()
    } else {
        RAMP_CUTS[4] + x - 50.0 - 2.0 * dx
    }
}

// Orthogonally correct the X-based inverse for small mesh chord deviations.
fn ramp_parameter(p: Vec3) -> f64 {
    let s = ramp_parameter_from_x(p.x).clamp(0.0, RAMP_CUTS[5]);
    let (q, n, _) = ramp_at(s);
    (s + (p - q).dot(Vec3::Y.cross(n))).clamp(0.0, RAMP_CUTS[5])
}

fn project_analytic(id: CaseId, p: Vec3) -> Option<Vec3> {
    match id {
        CaseId::Sphere | CaseId::SphereApex => {
            let (a, theta) = sphere_parameter(p);
            Some(SPHERE_CENTER + SPHERE_R * sphere_normal(a.min(cap_angle()), theta))
        }
        CaseId::Ramp | CaseId::RampPoint | CaseId::RampTilted => {
            let mut q = ramp_at(ramp_parameter(p)).0;
            q.y = p.y.clamp(-RAMP_WIDTH / 2.0, RAMP_WIDTH / 2.0);
            Some(q)
        }
        CaseId::Lobe | CaseId::LobePoint => {
            let d = Vec3::new(0.0, p.y - 2.0, p.z).normalize();
            Some(Vec3::new(p.x.clamp(0.0, LOBE_X), 2.0, 0.0) + LOBE_R * d)
        }
        _ => None,
    }
}

fn max_sampled_sag(id: CaseId, mesh: &TriMesh) -> f64 {
    let mut maximum: f64 = 0.0;
    for triangle in mesh.triangles() {
        let [a, b, c] = triangle.map(|i| mesh.vertices()[i as usize]);
        for p in [
            (a + b) / 2.0,
            (b + c) / 2.0,
            (c + a) / 2.0,
            (a + b + c) / 3.0,
        ] {
            maximum = maximum.max(p.distance(project_analytic(id, p).unwrap()));
        }
    }
    maximum
}

#[derive(Default)]
struct RawMesh {
    vertices: Vec<Vec3>,
    triangles: Vec<[u32; 3]>,
    face_of: Vec<FaceId>,
    faces: Vec<FaceInfo>,
}

impl RawMesh {
    fn add(&mut self, vertices: Vec<Vec3>, triangles: Vec<[u32; 3]>, hint: SurfaceHint) {
        let base = self.vertices.len() as u32;
        let id = FaceId(self.faces.len() as u32);
        self.face_of
            .extend(std::iter::repeat_n(id, triangles.len()));
        self.faces.push(FaceInfo { id, hint });
        self.vertices.extend(vertices);
        self.triangles
            .extend(triangles.into_iter().map(|tri| tri.map(|i| i + base)));
    }

    fn build(self) -> Result<TriMesh, String> {
        TriMesh::new(
            self.vertices,
            self.triangles,
            self.face_of,
            self.faces,
            MeshBuildOptions::default(),
        )
        .map_err(|error| error.to_string())
    }
}

// Quantized strip widths deliberately include short links and long fan edges.
// Units are millimetres before rescaling each patch to its exact boundary.
const CAD_CURVE_PATTERN: [f64; 12] = [
    0.010, 0.023, 0.035, 0.041, 0.049, 0.054, 0.065, 0.084, 0.130, 0.240, 0.380, 0.420,
];
const CAD_RAMP_PATTERN: [f64; 12] = [
    0.013, 0.022, 0.035, 0.050, 0.074, 0.095, 0.120, 0.165, 0.240, 0.320, 0.380, 0.420,
];

fn linear(start: f64, end: f64, intervals: usize) -> Vec<f64> {
    (0..=intervals)
        .map(|i| {
            if i == intervals {
                end
            } else {
                start + (end - start) * (i as f64 / intervals as f64)
            }
        })
        .collect()
}

fn patterned(length: f64, pattern: &[f64], factor: usize) -> Vec<f64> {
    let period: f64 = pattern.iter().sum();
    let repeats = (length / period).ceil() as usize * factor;
    let interval_scale = length / (period * repeats as f64);
    let mut result = Vec::with_capacity(repeats * pattern.len() + 1);
    result.push(0.0);
    let mut u = 0.0;
    for _ in 0..repeats {
        for &du in pattern {
            u += interval_scale * du;
            result.push(u);
        }
    }
    *result.last_mut().unwrap() = length;
    result
}

fn unwrap_theta(theta: f64) -> f64 {
    if theta == TAU { 0.0 } else { theta }
}

// Alternate coarse arc boundaries and subdivided arc boundaries. Each coarse
// interval meets five fine intervals across the band, producing a fan with no
// interior vertices in the panel. A doubly curved cap needs local panels to
// preserve chord tolerance. A single apex-to-rim fan would change the part.
fn cap_strip_angles(from: f64, to: f64, row: usize, refinement: usize) -> Vec<f64> {
    let panels = ((to - from) * SPHERE_RIM / 0.55).ceil() as usize * refinement;
    let coarse = linear(from, to, panels);
    if row % 2 == 0 {
        return coarse;
    }
    let mut fine = Vec::with_capacity(5 * panels + 1);
    fine.push(from);
    for pair in coarse.windows(2) {
        for t in [0.04, 0.10, 0.25, 0.55] {
            fine.push(pair[0] + t * (pair[1] - pair[0]));
        }
        fine.push(pair[1]);
    }
    fine
}

fn sphere_mesh(tess: Tessellation, opened: bool, refinement: usize) -> Result<TriMesh, String> {
    let mut raw = RawMesh::default();
    let mut plate_patches = Vec::new();
    let cap = cap_angle();
    let radial_step = match tess {
        Tessellation::Good => 0.60,
        Tessellation::Cad => 0.73,
        Tessellation::Strip => 0.58,
        Tessellation::Unstructured => unreachable!(),
    };
    let nr = (SPHERE_R * cap / radial_step).ceil() as usize * refinement;
    for sector in 0..4 {
        let from = sector as f64 * FRAC_PI_2;
        let to = (sector + 1) as f64 * FRAC_PI_2;
        let gap = if opened {
            // Adjacent patch offsets differ by 0.0028 mm. The opposite apex
            // copies are 0.004 mm apart and also fit in the 0.005 mm weld.
            let (s, c) = (from + to).mul_add(0.5, 0.0).sin_cos();
            Vec3::new(c, s, 0.0) * (SEAM_GAP_MM / 2.0)
        } else {
            Vec3::ZERO
        };
        let mut vertices = vec![SPHERE_CENTER + SPHERE_R * Vec3::Z + gap];
        let mut triangles = Vec::new();
        let mut inner_angles = Vec::new();
        let mut inner_start = 0;
        for row in 1..=nr {
            let a = cap * row as f64 / nr as f64;
            let horizontal_r = if row == nr {
                SPHERE_RIM
            } else {
                SPHERE_R * a.sin()
            };
            let arc = horizontal_r * FRAC_PI_2;
            let angles = match tess {
                Tessellation::Good => {
                    linear(from, to, (arc / (0.62 / refinement as f64)).ceil() as usize)
                }
                Tessellation::Cad => {
                    let mut angles: Vec<_> = patterned(arc, &CAD_CURVE_PATTERN, refinement)
                        .into_iter()
                        .map(|s| from + s / horizontal_r)
                        .collect();
                    *angles.last_mut().unwrap() = to;
                    angles
                }
                Tessellation::Strip => cap_strip_angles(from, to, row, refinement),
                Tessellation::Unstructured => unreachable!(),
            };
            let outer_start = vertices.len() as u32;
            for &theta in &angles {
                let theta = unwrap_theta(theta);
                let p = if row == nr {
                    let (s, c) = theta.sin_cos();
                    Vec3::new(SPHERE_RIM * c, SPHERE_RIM * s, 0.0)
                } else {
                    SPHERE_CENTER + SPHERE_R * sphere_normal(a, theta)
                };
                vertices.push(p + gap);
            }
            if row == 1 {
                for i in 0..angles.len() as u32 - 1 {
                    triangles.push([0, outer_start + i, outer_start + i + 1]);
                }
            } else {
                join_rings(
                    &inner_angles,
                    &angles,
                    inner_start,
                    outer_start,
                    &mut triangles,
                );
            }
            inner_angles = angles;
            inner_start = outer_start;
        }
        let mut plate_vertices = Vec::new();
        for radius in [SPHERE_RIM, SPHERE_RIM + 8.0] {
            plate_vertices.extend(inner_angles.iter().map(|&theta| {
                let (s, c) = unwrap_theta(theta).sin_cos();
                Vec3::new(radius * c, radius * s, 0.0) + gap
            }));
        }
        let mut plate_triangles = Vec::new();
        let n = inner_angles.len() as u32;
        for i in 0..n - 1 {
            plate_triangles.extend([[i, n + i, n + i + 1], [i, n + i + 1, i + 1]]);
        }
        plate_patches.push((plate_vertices, plate_triangles));
        raw.add(
            vertices,
            triangles,
            SurfaceHint::Sphere {
                center: SPHERE_CENTER,
                radius_mm: SPHERE_R,
            },
        );
    }
    for (vertices, triangles) in plate_patches {
        raw.add(vertices, triangles, SurfaceHint::Freeform);
    }
    raw.build()
}

fn join_rings(inner: &[f64], outer: &[f64], a: u32, b: u32, tris: &mut Vec<[u32; 3]>) {
    let mut i = 0_u32;
    let mut j = 0_u32;
    while (i as usize + 1) < inner.len() || (j as usize + 1) < outer.len() {
        let next_i = inner.get(i as usize + 1).copied().unwrap_or(f64::INFINITY);
        let next_j = outer.get(j as usize + 1).copied().unwrap_or(f64::INFINITY);
        if next_j <= next_i {
            tris.push([a + i, b + j, b + j + 1]);
            j += 1;
        } else {
            tris.push([a + i, b + j, a + i + 1]);
            i += 1;
        }
    }
}

fn ramp_mesh(tess: Tessellation, opened: bool, refinement: usize) -> Result<TriMesh, String> {
    let mut raw = RawMesh::default();
    let ny = match tess {
        Tessellation::Good => 64 * refinement,
        Tessellation::Cad => 20 * refinement,
        Tessellation::Strip => 1,
        Tessellation::Unstructured => unreachable!(),
    };
    let v = linear(-RAMP_WIDTH / 2.0, RAMP_WIDTH / 2.0, ny);
    for (face, bounds) in RAMP_CUTS.windows(2).enumerate() {
        let [mut start, mut end] = [bounds[0], bounds[1]];
        if opened {
            if face > 0 {
                start += SEAM_GAP_MM / 2.0;
            }
            if face < RAMP_CUTS.len() - 2 {
                end -= SEAM_GAP_MM / 2.0;
            }
        }
        let curved = face == 1 || face == 3;
        let length = end - start;
        let u = match tess {
            Tessellation::Good => {
                let interval = if curved { 0.42 } else { 0.62 };
                linear(start, end, (length / interval).ceil() as usize * refinement)
            }
            Tessellation::Strip if !curved => vec![start, end],
            Tessellation::Cad | Tessellation::Strip => {
                let pattern = if curved { 1.0 } else { 1.5 };
                let pattern = CAD_RAMP_PATTERN.map(|x| x * pattern);
                let mut u: Vec<_> = patterned(length, &pattern, refinement)
                    .into_iter()
                    .map(|s| start + s)
                    .collect();
                *u.last_mut().unwrap() = end;
                u
            }
            Tessellation::Unstructured => unreachable!(),
        };
        let (vertices, triangles) = grid(
            &u,
            &v,
            |i, j, s, t| {
                let mut p = ramp_at(s).0;
                // Shear the interior strip vertices while retaining matching seam
                // samples. The profile remains the same developable surface.
                let shear =
                    if tess == Tessellation::Cad && i > 0 && i + 1 < u.len() && j > 0 && j < ny {
                        (0.13 / refinement as f64) * ((i * 7 + j * 3) as f64).sin()
                    } else {
                        0.0
                    };
                p.y = t + shear;
                p
            },
            |_, _| true,
            false,
        );
        raw.add(vertices, triangles, SurfaceHint::Freeform);
    }
    raw.build()
}

fn lobe_mesh(tess: Tessellation, opened: bool, refinement: usize) -> Result<TriMesh, String> {
    let mut raw = RawMesh::default();
    let nx = match tess {
        Tessellation::Good => 40 * refinement,
        Tessellation::Cad => 20 * refinement,
        Tessellation::Strip => 1,
        Tessellation::Unstructured => unreachable!(),
    };
    let u = linear(0.0, LOBE_X, nx);
    for sector in 0..4 {
        let from = sector as f64 * FRAC_PI_2;
        let to = (sector + 1) as f64 * FRAC_PI_2;
        let gap_angle = if opened {
            SEAM_GAP_MM / (2.0 * LOBE_R)
        } else {
            0.0
        };
        let from = from + gap_angle;
        let to = to - gap_angle;
        let arc = (to - from) * LOBE_R;
        let theta = if tess == Tessellation::Good {
            linear(from, to, (arc / 0.42).ceil() as usize * refinement)
        } else {
            let mut v: Vec<_> = patterned(arc, &CAD_CURVE_PATTERN, refinement)
                .into_iter()
                .map(|s| from + s / LOBE_R)
                .collect();
            *v.last_mut().unwrap() = to;
            v
        };
        let (vertices, triangles) = grid(
            &u,
            &theta,
            |i, j, x, t| {
                let (s, c) = unwrap_theta(t).sin_cos();
                let shear =
                    if tess == Tessellation::Cad && i > 0 && i < nx && j > 0 && j + 1 < theta.len()
                    {
                        (0.10 / refinement as f64) * ((i * 3 + j * 7) as f64).sin()
                    } else {
                        0.0
                    };
                Vec3::new(x + shear, 2.0 + LOBE_R * c, LOBE_R * s)
            },
            |_, _| true,
            true,
        );
        raw.add(vertices, triangles, SurfaceHint::Freeform);
    }
    raw.build()
}

fn grid(
    u: &[f64],
    v: &[f64],
    point: impl Fn(usize, usize, f64, f64) -> Vec3,
    keep: impl Fn(usize, usize) -> bool,
    reverse: bool,
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mut vertices = Vec::with_capacity(u.len() * v.len());
    let mut triangles = Vec::new();
    for (i, &s) in u.iter().enumerate() {
        for (j, &t) in v.iter().enumerate() {
            vertices.push(point(i, j, s, t));
            if i + 1 >= u.len() || j + 1 >= v.len() || !keep(i, j) {
                continue;
            }
            let a = (i * v.len() + j) as u32;
            let b = a + v.len() as u32;
            let c = b + 1;
            let d = a + 1;
            let mut pair = if (i + j) % 2 == 0 {
                [[a, b, c], [a, c, d]]
            } else {
                [[a, b, d], [b, c, d]]
            };
            if reverse {
                for t in &mut pair {
                    t.swap(1, 2);
                }
            }
            triangles.extend(pair);
        }
    }
    (vertices, triangles)
}

fn failure_mesh(id: CaseId, opened: bool) -> Result<TriMesh, String> {
    let mut raw = RawMesh::default();
    let u = linear(0.0, 12.0, 24);
    let w = linear(0.0, 6.0, 12);
    let mut region = |u: &[f64], v: &[f64], surface: fn(f64, f64) -> Vec3, reverse: bool| {
        let (vertices, faces) = grid(u, v, |_, _, s, t| surface(s, t), |_, _| true, reverse);
        raw.add(vertices, faces, SurfaceHint::Freeform);
    };
    let xy = |s, t| Vec3::new(s, t, 0.0);
    match id {
        CaseId::Sliver => {
            let mut u = u.clone();
            u.insert(12, u[12] - 0.006);
            let (mut vertices, mut faces) = grid(&u, &w, |_, _, s, t| xy(s, t), |_, _| true, false);
            let [a, b, c] = faces.swap_remove(0);
            let near_edge = 1e-7;
            let ab = (vertices[a as usize] + vertices[b as usize]) / 2.0;
            let p = ab.lerp(vertices[c as usize], near_edge);
            let i = vertices.len() as u32;
            vertices.push(p);
            faces.extend([[a, b, i], [b, c, i], [c, a, i]]);
            raw.add(vertices, faces, SurfaceHint::Freeform);
        }
        CaseId::Seam => {
            let gap = if opened { SEAM_GAP_MM } else { 0.0 };
            region(&linear(0.0, 6.0 - gap / 2.0, 12), &w, xy, false);
            region(&linear(6.0 + gap / 2.0, 12.0, 12), &w, xy, false);
        }
        CaseId::Degenerate => {
            region(&u, &w, xy, false);
            raw.add(
                vec![Vec3::ZERO, Vec3::X, Vec3::X * 2.0],
                vec![[0, 1, 2]],
                SurfaceHint::Freeform,
            );
        }
        CaseId::NonManifold => {
            region(&linear(0.0, 6.0, 12), &w, xy, false);
            let after = linear(6.0, 12.0, 12);
            region(&after, &w, xy, false);
            region(&after, &w, |s, t| Vec3::new(6.0, t, s - 6.0), false);
        }
        CaseId::Crease => {
            region(&linear(0.0, 8.0, 16), &w, xy, false);
            region(
                &linear(0.0, 8.0, 16),
                &w,
                |s, t| {
                    let (a, b) = 70.0_f64.to_radians().sin_cos();
                    Vec3::new(8.0 + b * s, t, a * s)
                },
                false,
            );
        }
        CaseId::Fin => {
            region(&u, &w, |s, t| Vec3::new(s, -0.5, t), false);
            region(
                &linear(-0.5, 0.5, 2),
                &w,
                |s, t| Vec3::new(12.0, s, t),
                false,
            );
            region(&u, &w, |s, t| Vec3::new(s, 0.5, t), true);
        }
        CaseId::Hole => {
            let w = linear(0.0, 10.0, 20);
            let (vertices, faces) = grid(
                &u,
                &w,
                |_, _, s, t| xy(s, t),
                |i, j| !((8..16).contains(&i) && (6..14).contains(&j)),
                false,
            );
            raw.add(vertices, faces, SurfaceHint::Freeform);
        }
        CaseId::Disjoint | CaseId::Unseeded => {
            region(&u, &w, xy, false);
            region(&u, &w, |s, t| Vec3::new(s, t + 9.0, 0.0), false);
        }
        _ => return Err(format!("{} is not a diagnostic coupon", id.name())),
    }
    raw.build()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_unfolds_and_curvature_changes_sign_between_fillets() {
        for cut in RAMP_CUTS.windows(2) {
            let s = (cut[0] + cut[1]) / 2.0;
            assert!((ramp_parameter(ramp_at(s).0) - s).abs() < 1e-12);
        }
        assert!(ramp_at(32.0).2 < 0.0);
        assert!(ramp_at(RAMP_CUTS[3] + 2.0).2 > 0.0);
        assert!((ramp_at(RAMP_CUTS[5]).0.z - (20.0 + 16.0 * (1.0 - FRAC_1_SQRT_2))).abs() < 1e-12);
    }

    #[test]
    fn revolved_lobe_formula_is_an_offset_circle() {
        let case = prepare(CaseId::Lobe, Tessellation::Good, false, 1, 0.0).unwrap();
        for &p in case.mesh.vertices() {
            let theta = p.z.atan2(p.y);
            let radius = 2.0 * theta.cos() + (81.0 - 4.0 * theta.sin().powi(2)).sqrt();
            assert!((radius - p.y.hypot(p.z)).abs() < 1e-12);
        }
        assert_eq!(case.boundary_chains.len(), 2);
        assert!(
            case.boundary_chains
                .iter()
                .all(|chain| chain.first() == chain.last())
        );
    }

    #[test]
    fn fine_unrolled_lobe_reference_agrees_with_exact_distance() {
        let original_polar_point = |theta: f64| {
            let (s, c) = theta.sin_cos();
            let r = 2.0 * c + (81.0 - 4.0 * s * s).sqrt();
            Vec3::new(0.0, r * c, r * s)
        };
        let mut perimeter = 0.0;
        let n = 65_536;
        let mut previous = original_polar_point(0.0);
        for i in 1..=n {
            let p = original_polar_point(TAU * i as f64 / n as f64);
            perimeter += p.distance(previous);
            previous = p;
        }
        assert!((perimeter - TAU * LOBE_R).abs() < 3e-8);

        // Every circumferential column has the same frozen arrival time.
        // The rectangular upwind solve consequently reduces to adding the
        // 0.01 mm cell width at each accepted axial row, with periodic columns.
        let hx = 0.01;
        let mut arrival = vec![0.0];
        for i in 0..(LOBE_X / hx) as usize {
            arrival.push(arrival[i] + hx);
        }
        let case = prepare(CaseId::Lobe, Tessellation::Cad, false, 1, 0.005).unwrap();
        for &p in case.mesh.vertices() {
            let col = p.x / hx;
            let i = (col.floor() as usize).min(arrival.len() - 2);
            let discrete = arrival[i] + (arrival[i + 1] - arrival[i]) * (col - i as f64);
            assert!((case.truth(p).unwrap() - discrete).abs() < 5e-13);
        }
    }

    #[test]
    fn opened_ramp_seams_weld_at_five_microns() {
        let unwelded = prepare(CaseId::Ramp, Tessellation::Good, true, 1, 0.0).unwrap();
        let welded = prepare(CaseId::Ramp, Tessellation::Good, true, 1, 0.005).unwrap();
        assert_eq!(unwelded.prep["topology"]["edge_connected_components"], 5);
        assert_eq!(welded.prep["topology"]["edge_connected_components"], 1);
        assert_eq!(welded.prep["topology"]["closed_boundary_chains"], 1);
    }

    #[test]
    fn strip_ramp_and_lobe_keep_full_length_facets() {
        let ramp = ramp_mesh(Tessellation::Strip, false, 1).unwrap();
        for face in [0, 2, 4] {
            assert_eq!(ramp.face_of().iter().filter(|id| id.0 == face).count(), 2);
        }
        for (triangle, face) in ramp.triangles().iter().zip(ramp.face_of()) {
            if [1, 3].contains(&face.0) {
                let y = triangle.map(|v| ramp.vertices()[v as usize].y);
                assert_eq!(y.into_iter().reduce(f64::max).unwrap(), RAMP_WIDTH / 2.0);
                assert_eq!(y.into_iter().reduce(f64::min).unwrap(), -RAMP_WIDTH / 2.0);
            }
        }
        let lobe = lobe_mesh(Tessellation::Strip, false, 1).unwrap();
        for triangle in lobe.triangles() {
            let x = triangle.map(|v| lobe.vertices()[v as usize].x);
            assert_eq!(x.into_iter().reduce(f64::max).unwrap(), LOBE_X);
            assert_eq!(x.into_iter().reduce(f64::min).unwrap(), 0.0);
        }
    }

    #[test]
    fn strip_sphere_fan_respects_the_chord_budget() {
        let cap = prepare(CaseId::Sphere, Tessellation::Strip, false, 1, 0.005).unwrap();
        assert!(cap.prep["sampled_analytic_sag_mm"].as_f64().unwrap() < 0.003);
        assert!(cap.prep["quality"]["below_5_degrees"].as_u64().unwrap() > 0);
    }

    #[test]
    fn strip_seams_isolate_opening_at_one_weld_tolerance() {
        for (id, opened_components) in [(CaseId::Ramp, 5), (CaseId::Lobe, 4), (CaseId::Sphere, 4)] {
            let closed = prepare(id, Tessellation::Strip, false, 1, 0.0).unwrap();
            let opened = prepare(id, Tessellation::Strip, true, 1, 0.0).unwrap();
            assert_eq!(
                closed.prep["topology"]["edge_connected_components"], 1,
                "{id:?}"
            );
            assert_eq!(
                opened.prep["topology"]["edge_connected_components"], opened_components,
                "{id:?}"
            );
            assert_eq!(closed.prep["topology"]["nonmanifold_edges"], 0, "{id:?}");
        }
    }

    #[test]
    fn unstructured_developments_are_reproducible_and_respect_boundaries_and_sag() {
        for (id, boundary_loops) in [(CaseId::RampPoint, 1), (CaseId::LobePoint, 2)] {
            let coupon = prepare(id, Tessellation::Unstructured, false, 1, 0.0).unwrap();
            let second = prepare(id, Tessellation::Unstructured, false, 1, 0.0).unwrap();
            assert_eq!(coupon.mesh.vertices(), second.mesh.vertices());
            assert_eq!(coupon.mesh.triangles(), second.mesh.triangles());
            assert_eq!(
                coupon.prep["topology"]["closed_boundary_chains"],
                boundary_loops
            );
            assert_eq!(coupon.prep["topology"]["edge_connected_components"], 1);
            assert_eq!(coupon.prep["topology"]["nonmanifold_edges"], 0);
            assert_eq!(coupon.prep["quality"]["below_5_degrees"], 0);
            let sag = coupon.prep["sampled_analytic_sag_mm"].as_f64().unwrap();
            assert!(sag < 0.003, "{id:?} sag {sag}");
        }
    }

    #[test]
    fn oblique_point_oracles_use_planar_and_wrapped_development() {
        let ramp = prepare(CaseId::RampPoint, Tessellation::Strip, false, 1, 0.005).unwrap();
        let p = ramp.seeds.points[0];
        assert!(ramp.truth(p).unwrap() < 1e-12);
        let mut q = ramp_at(RAMP_POINT[0] + 12.0).0;
        q.y = RAMP_POINT[1] + 5.0;
        assert!((ramp.truth(q).unwrap() - 13.0).abs() < 1e-12);

        let lobe = prepare(CaseId::LobePoint, Tessellation::Strip, false, 1, 0.005).unwrap();
        assert!(lobe.truth(lobe.seeds.points[0]).unwrap() < 1e-12);
        let theta = LOBE_POINT[1] + TAU - 0.5;
        let (s, c) = theta.sin_cos();
        let q = Vec3::new(LOBE_POINT[0] + 5.0, 2.0 + LOBE_R * c, LOBE_R * s);
        assert!((lobe.truth(q).unwrap() - 5.0_f64.hypot(4.5)).abs() < 1e-12);
    }
}
