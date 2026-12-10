//! Parse and validate machine collision geometry in each mount's zero frame.

use std::{
    collections::{BTreeSet, HashSet},
    f64::consts::{PI, TAU},
    fmt,
    fs::File,
    path::{Path, PathBuf},
    sync::Arc,
};

use chipwise_geom::{
    FaceId, FaceInfo, MeshBuildOptions, Point3, SurfaceHint, TriMesh, Unit3, Vec3,
    mesh::io::read_stl,
};
use chipwise_tools::Machine;
use serde::{Deserialize, de::DeserializeOwned};

use crate::{Joint, JointName};

/// Chain frame carrying a collision body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyMount {
    /// Stationary frame at the zero-angle work origin.
    Fixed,
    /// This Cartesian stage and its outer linear stages on the same side.
    Linear(JointName),
    /// This rotary and the outer stages on the same side.
    Rotary(JointName),
}

/// Validated solid representing one named machine component.
#[derive(Clone, Debug)]
pub struct MachineBody {
    /// Unique profile name used in collision reports.
    pub name: String,
    /// Chain frame carrying the geometry.
    pub mount: BodyMount,
    /// Closed collision mesh in the mount's zero frame, in mm.
    pub mesh: TriMesh,
    /// Additional clearance to require around this solid, in mm.
    pub clearance_mm: f64,
}

/// Invalid data in a machine body profile.
#[derive(Debug)]
pub enum BodyProfileError {
    /// A profile field could not be decoded.
    Schema {
        /// Profile field that failed to decode.
        field: &'static str,
        /// Decoder detail.
        detail: String,
    },
    /// Body names must be unique and nonempty.
    InvalidName(String),
    /// The body mount is neither fixed nor an installed joint.
    UnknownMount {
        /// Affected body.
        body: String,
        /// Unrecognized mount address.
        mount: String,
    },
    /// A primitive had invalid dimensions or geometric parameters.
    DegenerateSize(String),
    /// The body clearance must be finite and nonnegative.
    InvalidClearance(String),
    /// An STL path or its contents were invalid.
    BadMesh {
        /// Affected body.
        body: String,
        /// Profile-relative mesh file name.
        path: PathBuf,
        /// File or geometry error.
        detail: String,
    },
    /// A table stage must be a distinct installed linear axis.
    InvalidTableAxis(String),
    /// An exclusion must name two distinct bodies and occur only once.
    InvalidExclusion([String; 2]),
}

impl fmt::Display for BodyProfileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Schema { field, detail } => write!(f, "Invalid {field}: {detail}"),
            Self::InvalidName(name) => write!(f, "Invalid or duplicate body name {name:?}"),
            Self::UnknownMount { body, mount } => {
                write!(f, "Machine body {body:?} has unknown mount {mount:?}")
            }
            Self::DegenerateSize(body) => {
                write!(f, "Machine body {body:?} has invalid geometry dimensions")
            }
            Self::InvalidClearance(body) => {
                write!(
                    f,
                    "Machine body {body:?} needs finite nonnegative clearance_mm"
                )
            }
            Self::BadMesh { body, path, detail } => {
                write!(
                    f,
                    "Machine body {body:?}, mesh {}: {detail}",
                    path.display()
                )
            }
            Self::InvalidTableAxis(axis) => {
                write!(f, "Invalid or duplicate table linear axis {axis:?}")
            }
            Self::InvalidExclusion(pair) => {
                write!(f, "Invalid or duplicate body exclusion {pair:?}")
            }
        }
    }
}

impl std::error::Error for BodyProfileError {}

#[derive(Clone, Debug)]
pub(super) struct BodyProfile {
    pub bodies: Arc<[MachineBody]>,
    pub table_linear: [bool; 3],
    /// Gap in mm between the supporting table body and the seated work.
    pub work_standoff_mm: f64,
    exclusions: Vec<[String; 2]>,
}

impl BodyProfile {
    pub fn load(
        machine: &Machine,
        joints: &[Joint],
        directory: Option<&Path>,
    ) -> Result<Self, BodyProfileError> {
        let mut table_linear = [false; 3];
        let installed = |name: &str| {
            JointName::parse(name).filter(|name| joints.iter().any(|j| j.name == *name))
        };
        for name in field::<Vec<String>>(machine, "table_linear")? {
            let Some(axis) = installed(&name).filter(|axis| !axis.is_rotary()) else {
                return Err(BodyProfileError::InvalidTableAxis(name));
            };
            if std::mem::replace(&mut table_linear[axis.index()], true) {
                return Err(BodyProfileError::InvalidTableAxis(name));
            }
        }

        let mut names = HashSet::new();
        let bodies = field::<Vec<BodyRecord>>(machine, "bodies")?
            .into_iter()
            .map(|record| {
                if record.name.trim().is_empty() || !names.insert(record.name.clone()) {
                    return Err(BodyProfileError::InvalidName(record.name));
                }
                let mount = if record.mount == "fixed" {
                    BodyMount::Fixed
                } else {
                    match installed(&record.mount) {
                        Some(joint) if joint.is_rotary() => BodyMount::Rotary(joint),
                        Some(joint) => BodyMount::Linear(joint),
                        None => {
                            return Err(BodyProfileError::UnknownMount {
                                body: record.name,
                                mount: record.mount,
                            });
                        }
                    }
                };
                if !record.clearance_mm.is_finite() || record.clearance_mm < 0.0 {
                    return Err(BodyProfileError::InvalidClearance(record.name));
                }
                let mesh = record.mesh(directory)?;
                Ok(MachineBody {
                    name: record.name,
                    mount,
                    mesh,
                    clearance_mm: record.clearance_mm,
                })
            })
            .collect::<Result<Arc<[_]>, _>>()?;
        let mut exclusions = BTreeSet::new();
        for mut pair in field::<Vec<[String; 2]>>(machine, "body_collision_exclusions")? {
            pair.sort();
            if pair[0] == pair[1]
                || !pair.iter().all(|name| names.contains(name))
                || !exclusions.insert(pair.clone())
            {
                return Err(BodyProfileError::InvalidExclusion(pair));
            }
        }
        let work_standoff_mm = field::<f64>(machine, "work_standoff_mm")?;
        if !work_standoff_mm.is_finite() || work_standoff_mm < 0.0 {
            return Err(BodyProfileError::Schema {
                field: "work_standoff_mm",
                detail: "expected a finite, nonnegative length".into(),
            });
        }
        Ok(Self {
            bodies,
            table_linear,
            work_standoff_mm,
            exclusions: exclusions.into_iter().collect(),
        })
    }

    pub fn excludes(&self, a: &str, b: &str) -> bool {
        let key = if a < b { [a, b] } else { [b, a] };
        self.exclusions
            .binary_search_by_key(&key, |pair| pair.each_ref().map(String::as_str))
            .is_ok()
    }
}

fn field<T: DeserializeOwned + Default>(
    machine: &Machine,
    key: &'static str,
) -> Result<T, BodyProfileError> {
    machine.additional_fields.get(key).map_or_else(
        || Ok(T::default()),
        |value| {
            serde_yaml::from_value(value.clone()).map_err(|error| BodyProfileError::Schema {
                field: key,
                detail: error.to_string(),
            })
        },
    )
}

#[derive(Deserialize)]
struct BodyRecord {
    name: String,
    mount: String,
    #[serde(default)]
    center: [f64; 3],
    #[serde(default)]
    units: Units,
    #[serde(default)]
    clearance_mm: f64,
    #[serde(flatten)]
    shape: Shape,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Units {
    #[default]
    Mm,
    Inch,
}

#[derive(Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case")]
enum Shape {
    Box {
        size: [f64; 3],
    },
    Cylinder {
        diameter: f64,
        length: f64,
        #[serde(default = "default_cylinder_axis")]
        axis: [f64; 3],
    },
    Mesh {
        path: PathBuf,
    },
}

fn default_cylinder_axis() -> [f64; 3] {
    [0.0, 0.0, 1.0]
}

impl BodyRecord {
    fn mesh(&self, directory: Option<&Path>) -> Result<TriMesh, BodyProfileError> {
        let factor = match self.units {
            Units::Mm => 1.0,
            Units::Inch => 25.4,
        };
        let center = Point3::from_array(self.center) * factor;
        let valid_size = |size: f64| size.is_finite() && size > 0.0;
        let mesh = match &self.shape {
            Shape::Box { size } if size.iter().copied().all(valid_size) => {
                box_mesh(center, Vec3::from_array(*size) * factor)
            }
            Shape::Cylinder {
                diameter,
                length,
                axis,
            } if valid_size(*diameter) && valid_size(*length) => {
                Unit3::new(Vec3::from_array(*axis)).and_then(|axis| {
                    cylinder_mesh(center, axis, *diameter * factor, *length * factor)
                })
            }
            Shape::Mesh { path } => {
                return stl_mesh(directory, path, center, factor).map_err(|detail| {
                    BodyProfileError::BadMesh {
                        body: self.name.clone(),
                        path: path.clone(),
                        detail,
                    }
                });
            }
            _ => None,
        };
        mesh.filter(valid_mesh)
            .ok_or_else(|| BodyProfileError::DegenerateSize(self.name.clone()))
    }
}

fn box_mesh(center: Point3, size: Vec3) -> Option<TriMesh> {
    let vertices = [
        [-1., -1., -1.],
        [1., -1., -1.],
        [1., 1., -1.],
        [-1., 1., -1.],
        [-1., -1., 1.],
        [1., -1., 1.],
        [1., 1., 1.],
        [-1., 1., 1.],
    ]
    .map(|point| center + Point3::from_array(point) * size * 0.5);
    let triangles = [
        [3, 2, 1, 0],
        [4, 5, 6, 7],
        [0, 1, 5, 4],
        [1, 2, 6, 5],
        [2, 3, 7, 6],
        [3, 0, 4, 7],
    ]
    .into_iter()
    .flat_map(|[a, b, c, d]| [[a, b, c], [a, c, d]])
    .collect();
    solid_mesh(vertices.to_vec(), triangles)
}

fn cylinder_mesh(center: Point3, axis: Unit3, diameter: f64, length: f64) -> Option<TriMesh> {
    const SIDES: u32 = 32;
    // Circumscribe the requested cylinder so the facet approximation cannot
    // miss contact near the curved surface.
    let radius = diameter * 0.5 / chipwise_trig::cos(PI / f64::from(SIDES));
    let (u, v) = axis.any_orthonormal_pair();
    let vertices = [-0.5, 0.5]
        .into_iter()
        .flat_map(|z| {
            (0..SIDES).map(move |i| {
                let (sin, cos) =
                    chipwise_trig::sin_cos((f64::from(i) + 0.5) * TAU / f64::from(SIDES));
                center + (u.get() * cos + v.get() * sin) * radius + axis.get() * (z * length)
            })
        })
        .collect();
    let mut triangles = Vec::with_capacity((4 * SIDES - 4) as usize);
    for i in 0..SIDES {
        let j = (i + 1) % SIDES;
        triangles.extend([[i, j, j + SIDES], [i, j + SIDES, i + SIDES]]);
    }
    for i in 1..SIDES - 1 {
        triangles.extend([[0, i + 1, i], [SIDES, SIDES + i, SIDES + i + 1]]);
    }
    solid_mesh(vertices, triangles)
}

fn solid_mesh(vertices: Vec<Point3>, triangles: Vec<[u32; 3]>) -> Option<TriMesh> {
    let face_of = vec![FaceId(0); triangles.len()];
    TriMesh::new(
        vertices,
        triangles,
        face_of,
        vec![FaceInfo {
            id: FaceId(0),
            hint: SurfaceHint::Freeform,
        }],
        MeshBuildOptions::default(),
    )
    .ok()
}

fn stl_mesh(
    directory: Option<&Path>,
    path: &Path,
    center: Point3,
    factor: f64,
) -> Result<TriMesh, String> {
    if !path.is_relative()
        || !path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("stl"))
    {
        return Err("expected a relative STL path".into());
    }
    let directory =
        directory.ok_or("a file-backed profile or explicit mesh directory is required")?;
    let input = File::open(directory.join(path)).map_err(|error| error.to_string())?;
    let raw = read_stl(input).map_err(|error| error.to_string())?;
    let mesh = solid_mesh(
        raw.vertices()
            .iter()
            .map(|vertex| *vertex * factor + center)
            .collect(),
        raw.triangles().to_vec(),
    )
    .filter(valid_mesh)
    .ok_or("expected a nondegenerate closed solid with outward-facing triangles")?;
    Ok(mesh)
}

fn valid_mesh(mesh: &TriMesh) -> bool {
    let bounds = mesh.bounds();
    let extent = bounds.extent();
    if extent.min_element() <= 0.0 || !mesh.is_closed() {
        return false;
    }
    let center = bounds.center();
    let scale = extent.max_element();
    let position = |i: u32| (mesh.vertices()[i as usize] - center) / scale;
    let volume: f64 = mesh
        .triangles()
        .iter()
        .map(|triangle| {
            let [a, b, c] = triangle.map(position);
            a.dot(b.cross(c))
        })
        .sum();
    volume.is_finite() && volume > 0.0
}
