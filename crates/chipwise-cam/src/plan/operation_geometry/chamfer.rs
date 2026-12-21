use super::*;
use serde::Serialize;

mod import;
use import::EdgeGeometry;
pub(crate) use import::edge_data as chamfer_edge_data;

/// Recognized edge geometry before cutter compensation.
#[derive(Clone, Debug, Serialize)]
struct ChamferPath {
    edge_id: String,
    /// The top trim can select this modeled bevel's lower tool guide.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    upper_edges: Vec<String>,
    start: [f64; 2],
    end: [f64; 2],
    arc: Option<([f64; 2], f64)>,
    faces: Vec<u64>,
    features: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    wall_draft: Option<f64>,
}

impl ChamferPath {
    /// Geometry is oriented with the retained part on the left.
    fn reverse(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        if let Some((_, sweep)) = &mut self.arc {
            *sweep = -*sweep;
        }
    }

    fn tangent_midpoint(&self) -> ([f64; 2], [f64; 2]) {
        self.point_tangent(0.5)
    }

    fn length(&self) -> f64 {
        if let Some((center, sweep)) = self.arc {
            (self.start[0] - center[0]).hypot(self.start[1] - center[1]) * sweep.abs()
        } else {
            (self.end[0] - self.start[0]).hypot(self.end[1] - self.start[1])
        }
    }

    fn portion(&self, from: f64, to: f64) -> Self {
        let mut section = self.clone();
        section.start = self.point_tangent(from).0;
        section.end = self.point_tangent(to).0;
        section.arc = self
            .arc
            .map(|(center, sweep)| (center, sweep * (to - from)));
        section
    }

    fn point_tangent(&self, fraction: f64) -> ([f64; 2], [f64; 2]) {
        if let Some((center, sweep)) = self.arc {
            let radial = [self.start[0] - center[0], self.start[1] - center[1]];
            let (sin, cos) = (sweep * fraction).sin_cos();
            let [x, y] = [
                cos * radial[0] - sin * radial[1],
                sin * radial[0] + cos * radial[1],
            ];
            let sign = sweep.signum() / x.hypot(y);
            ([center[0] + x, center[1] + y], [-sign * y, sign * x])
        } else {
            let dx = self.end[0] - self.start[0];
            let dy = self.end[1] - self.start[1];
            let len = dx.hypot(dy);
            (
                [self.start[0] + dx * fraction, self.start[1] + dy * fraction],
                [dx / len, dy / len],
            )
        }
    }
}

struct Edge {
    id: String,
    points: Vec<V3>,
    z: f64,
    faces: Vec<u64>,
    sharp: Option<(ChamferPath, u64)>,
}

impl Edge {
    fn path(&self, center: Option<[f64; 2]>) -> Option<ChamferPath> {
        let [a, b] = [*self.points.first()?, *self.points.last()?];
        let start = [a[0], a[1]];
        let mut end = [b[0], b[1]];
        let arc = if self
            .points
            .iter()
            .all(|p| segment_distance((p[0], p[1]), (a[0], a[1]), (b[0], b[1])) < 0.002)
        {
            if segment_distance((a[0], a[1]), (b[0], b[1]), (b[0], b[1])) < 0.05 {
                return None;
            }
            None
        } else {
            let center = center.or_else(|| circle_center(&self.points))?;
            let radius = (a[0] - center[0]).hypot(a[1] - center[1]);
            if self
                .points
                .iter()
                .any(|p| ((p[0] - center[0]).hypot(p[1] - center[1]) - radius).abs() > 0.005)
            {
                return None;
            }
            let angle = |p: V3| (p[1] - center[1]).atan2(p[0] - center[0]);
            let sweep = self
                .points
                .windows(2)
                .map(|w| {
                    (angle(w[1]) - angle(w[0]) + std::f64::consts::PI)
                        .rem_euclid(std::f64::consts::TAU)
                        - std::f64::consts::PI
                })
                .sum::<f64>();
            if sweep.abs() < 1e-4 || sweep.abs() > std::f64::consts::TAU + 1e-6 {
                return None;
            }
            let sweep = sweep.clamp(-std::f64::consts::TAU, std::f64::consts::TAU);
            let end_angle = angle(a) + sweep;
            end = [
                center[0] + radius * end_angle.cos(),
                center[1] + radius * end_angle.sin(),
            ];
            Some((center, sweep))
        };
        Some(ChamferPath {
            edge_id: self.id.clone(),
            upper_edges: Vec::new(),
            start,
            end,
            arc,
            faces: self.faces.clone(),
            features: Vec::new(),
            wall_draft: None,
        })
    }
}

fn sharp_path(
    frame: &Frame,
    edge_id: &str,
    faces: &[u64],
    geometry: EdgeGeometry,
) -> Option<(ChamferPath, u64)> {
    let axis = frame.rows[2];
    let side = geometry
        .sides
        .iter()
        .find(|side| dot(axis, side.top_normal) >= 1.0 - AXIS_TOLERANCE)?;
    let [a, b] = [frame.point(geometry.start), frame.point(geometry.end)];
    if (a[2] - b[2]).abs() > LEVEL_EPS {
        return None;
    }
    let arc = if let Some(circle) = geometry.circle {
        let alignment = dot(circle.axis, axis);
        if alignment.abs() < 1.0 - AXIS_TOLERANCE {
            return None;
        }
        let [x, y, _] = frame.point(circle.center);
        Some(([x, y], circle.sweep * alignment.signum()))
    } else {
        None
    };
    let mut path = ChamferPath {
        edge_id: edge_id.to_owned(),
        upper_edges: Vec::new(),
        start: [a[0], a[1]],
        end: [b[0], b[1]],
        arc,
        faces: faces.to_vec(),
        features: Vec::new(),
        wall_draft: Some(side.wall_draft),
    };
    if !side.forward {
        path.reverse();
    }
    Some((path, side.wall))
}

fn circle_center(points: &[V3]) -> Option<[f64; 2]> {
    if points.len() < 3 {
        return None;
    }
    let [a, b, c] = [
        points[0],
        points[points.len() / 3],
        points[2 * points.len() / 3],
    ];
    let [dx, dy] = [b[0] - a[0], b[1] - a[1]];
    let [ex, ey] = [c[0] - a[0], c[1] - a[1]];
    let denominator = 2. * (dx * ey - dy * ex);
    if denominator.abs() < 1e-5 {
        return None;
    }
    let [d2, e2] = [dx * dx + dy * dy, ex * ex + ey * ey];
    Some([
        a[0] + (d2 * ey - e2 * dy) / denominator,
        a[1] + (e2 * dx - d2 * ex) / denominator,
    ])
}

#[derive(Default)]
struct Group {
    top: f64,
    width: f64,
    angle: f64,
    filter: &'static str,
    modeled: bool,
    paths: Vec<ChamferPath>,
    machining_paths: Option<Vec<ChamferPath>>,
    clipped: Vec<String>,
    features: Vec<String>,
    max_tool_diameter: Option<f64>,
    opening_radial_clearance: Option<f64>,
    hole_diameter: Option<f64>,
    path_labels: std::collections::BTreeMap<String, String>,
}

impl Group {
    fn operation(self) -> Value {
        let faces: std::collections::BTreeSet<_> = self
            .paths
            .iter()
            .flat_map(|path| path.faces.iter().copied())
            .collect();
        let mut result = json!({
            "kind": "edge_chamfer",
            "target_key": format!("{}-{}-{}-{}", self.filter, self.top, self.width, self.angle),
            "outer":[], "holes":[], "boundaries":"outer",
            "top_z": self.top, "width": self.width, "angle": self.angle,
            "target_filter": self.filter,
            "auto_deburr": !self.modeled,
            "modeled": self.modeled,
            "edge_ids": self.paths.iter().map(|path| &path.edge_id).collect::<Vec<_>>(),
            "edge_labels": self.path_labels,
            "faces": faces,
            "features": self.features,
            "chamfer_paths": self.paths,
        });
        if self.modeled {
            let upper_edges: std::collections::BTreeSet<_> = self
                .paths
                .iter()
                .flat_map(|path| &path.upper_edges)
                .collect();
            if !upper_edges.is_empty() {
                result["upper_edge_ids"] = json!(upper_edges);
            }
        }
        if let Some(paths) = self.machining_paths {
            result["machining_paths"] = json!(paths);
        }
        if let Some(diameter) = self.max_tool_diameter {
            result["max_tool_diameter"] = json!(diameter);
        }
        if let Some(clearance) = self.opening_radial_clearance {
            result["opening_radial_clearance"] = json!(clearance);
        }
        if let Some(diameter) = self.hole_diameter {
            result["hole_diameter"] = json!(diameter);
        }
        if !self.clipped.is_empty() {
            result["edge_stop_limits"] = json!(self.clipped);
        }
        result
    }
}

fn near_footprint(edge: &Edge, triangles: &[Tri]) -> bool {
    edge.points.iter().all(|point| {
        triangles.iter().any(|triangle| {
            let tri = triangle.map(|p| (p[0], p[1]));
            distance_to_triangle((point[0], point[1]), tri) < 0.045
        })
    })
}

/// Whether the outward area-weighted normal of these triangles points up.
fn faces_up(triangles: &[Tri]) -> bool {
    let z: f64 = triangles
        .iter()
        .map(|[a, b, c]| (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]))
        .sum();
    z > 0.0
}

/// Resolve explicit strip bevels from the retained STEP faces. The reported
/// feature inventory can depend on other solids in the imported product.
pub(crate) fn picked_planar_chamfers(
    part: &crate::Part,
    setup: &Value,
    picked_faces: &[u64],
    picked_edges: impl Iterator<Item = usize>,
) -> Vec<Value> {
    let edges: std::collections::BTreeSet<_> = picked_edges.collect();
    if (picked_faces.is_empty() && edges.is_empty()) || part.mesh.get("face_wires").is_none() {
        return Vec::new();
    }
    // Already-resolved templates may be queried without a setup transform.
    // An explicit proof from the STEP geometry needs that transform.
    let Ok(project) = setup_transform(setup) else {
        return Vec::new();
    };
    let Ok(rows) = serde_json::from_value(setup["rotation"].clone()) else {
        return Vec::new();
    };
    let faces: HashMap<_, _> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| Some((face["id"].as_u64()?, face)))
        .collect();
    let candidates: std::collections::BTreeSet<_> = picked_faces
        .iter()
        .copied()
        .chain(edges.iter().flat_map(|&edge| {
            part.mesh["edge_face_ids"][edge]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
        }))
        .collect();
    candidates
        .into_iter()
        .filter_map(|face| {
            let (lower, upper, group) = planar_strip(part, &faces, face, rows, &project)?;
            (picked_faces.contains(&face) || edges.contains(&lower) || edges.contains(&upper))
                .then(|| group.operation())
        })
        .collect()
}

fn planar_strip(
    part: &crate::Part,
    faces: &HashMap<u64, &Value>,
    face: u64,
    rows: Rows,
    project: &impl Fn(V3) -> V3,
) -> Option<(usize, usize, Group)> {
    // These endpoints and convex-side records come from the B-rep, not
    // the display polyline. Allow rounding in the setup transform only.
    const POINT_EPS: f64 = 1e-6;
    let normal = |id| {
        let surface = faces.get(&id)?;
        (surface["kind"] == "plane")
            .then(|| v3(&surface["direction"]).ok())
            .flatten()
            .map(|normal| rotate(&rows, normal))
    };
    let slope = normal(face)?;
    if slope[2] <= 0.01 || slope[2] >= 0.9999 {
        return None;
    }
    let outward = unit([slope[0], slope[1], 0.]).ok()?;
    let [wire] = part.mesh["face_wires"][face as usize]
        .as_array()?
        .as_slice()
    else {
        return None;
    };
    let [a, b, c, d] = wire.as_array()?.as_slice() else {
        return None;
    };
    let mut level = Vec::new();
    for edge in [a, b, c, d] {
        let id = usize::try_from(edge[0].as_u64()?).ok()?;
        let geometry: EdgeGeometry =
            serde_json::from_value(part.mesh["chamfer_edges"][id].clone()).ok()?;
        if geometry.circle.is_some() {
            return None;
        }
        let [a, b] = [project(geometry.start), project(geometry.end)];
        if (a[2] - b[2]).abs() <= POINT_EPS {
            level.push((id, a, b, geometry.sides));
        }
    }
    level.sort_by(|a, b| a.1[2].total_cmp(&b.1[2]));
    let Ok(
        [
            (lower, mut a, mut b, lower_sides),
            (upper, mut c, mut d, upper_sides),
        ],
    ): Result<[_; 2], _> = level.try_into()
    else {
        return None;
    };
    let along = [-outward[1], outward[0], 0.];
    if dot(along, a) > dot(along, b) {
        std::mem::swap(&mut a, &mut b);
    }
    if dot(along, c) > dot(along, d) {
        std::mem::swap(&mut c, &mut d);
    }
    let depth = c[2] - a[2];
    let width = dot(outward, a) - dot(outward, c);
    if depth <= POINT_EPS
        || width <= POINT_EPS
        || dot(along, b) - dot(along, a) <= POINT_EPS
        || (dot(along, a) - dot(along, c)).abs() > POINT_EPS
        || (dot(along, b) - dot(along, d)).abs() > POINT_EPS
    {
        return None;
    }
    let angle = chipwise_trig::atan2(width, depth).to_degrees();
    if !(1. ..89.).contains(&angle)
        || !upper_sides
            .iter()
            .any(|side| side.wall == face && dot(rows[2], side.top_normal) >= 1. - AXIS_TOLERANCE)
        || !lower_sides.iter().any(|side| {
            dot(rotate(&rows, side.top_normal), slope) >= 1. - AXIS_TOLERANCE
                && normal(side.wall).is_some_and(|n| dot(n, outward) >= 1. - AXIS_TOLERANCE)
        })
    {
        return None;
    }
    // This direction leaves the material on the left of the lower trim.
    let path = ChamferPath {
        edge_id: lower.to_string(),
        upper_edges: vec![upper.to_string()],
        start: [a[0], a[1]],
        end: [b[0], b[1]],
        arc: None,
        faces: vec![face],
        features: Vec::new(),
        wall_draft: None,
    };
    Some((
        lower,
        upper,
        Group {
            top: c[2],
            width,
            angle,
            filter: "edgeSelection",
            modeled: true,
            paths: vec![path],
            ..Group::default()
        },
    ))
}

fn modeled(
    section: &Section<'_>,
    edges: &[Edge],
    features: &[Value],
) -> (Vec<Group>, HashSet<String>) {
    let mut groups: Vec<Group> = Vec::new();
    let mut all_modeled_edges = HashSet::new();
    let beveled_faces = features
        .iter()
        .filter(|f| {
            matches!(
                f["family"].as_str(),
                Some("chamfers" | "oriented_chamfers" | "countersinks")
            )
        })
        .flat_map(|feature| {
            feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .map(move |face| (feature, face))
        });
    for (feature, id) in beveled_faces {
        let Some(triangles) = section.face(id).filter(|triangles| !triangles.is_empty()) else {
            continue;
        };
        let Some(face) = section.faces.get(&id) else {
            continue;
        };
        let [low, top] = triangles
            .iter()
            .flatten()
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                [lo.min(p[2]), hi.max(p[2])]
            })
            .map(r);
        let delta = top - low;
        if delta < LEVEL_EPS {
            continue;
        }
        let normal = face["direction"]
            .as_array()
            .and_then(|_| v3(&face["direction"]).ok())
            .map(|model| rotate(&section.frame.rows, model));
        let (center, planar_outward) = match (face["kind"].as_str(), normal) {
            (Some("plane"), Some(n)) if n[2] > 0.01 && n[2] < 0.9999 => (None, Some([n[0], n[1]])),
            // A cone's direction is its axis, so check that the bevel itself
            // faces the spindle. Upside down it belongs to the other setup.
            (Some("cone"), Some(n)) if n[2].abs() > 0.999 && faces_up(triangles) => {
                let Ok(origin) = v3(&face["origin"]) else {
                    continue;
                };
                let [x, y, _] = section.frame.point(origin);
                (Some([x, y]), None)
            }
            _ => continue,
        };
        let radius_at = |z: f64, center: [f64; 2]| {
            triangles
                .iter()
                .flatten()
                .filter(|p| (p[2] - z).abs() < LEVEL_EPS)
                .map(|p| (p[0] - center[0]).hypot(p[1] - center[1]))
                .reduce(f64::max)
        };
        // Measure the profile in the setup frame. The bevel angle is the
        // cutter's half included angle, measured from its Z axis.
        let (width, outside_cone) = if let Some([x, y]) = planar_outward {
            (
                delta * normal.expect("planar normal")[2] / x.hypot(y),
                false,
            )
        } else {
            let origin = center.expect("conical origin");
            let Some((bottom_radius, top_radius)) =
                radius_at(low, origin).zip(radius_at(top, origin))
            else {
                continue;
            };
            (
                (bottom_radius - top_radius).abs(),
                bottom_radius > top_radius,
            )
        };
        let width = (width * 1000.).round() / 1000.;
        let angle = r(width.atan2(delta).to_degrees());
        if width <= LEVEL_EPS || !(1. ..89.).contains(&angle) {
            continue;
        }
        // An explicitly picked seat is a modeled bevel. Its rim is already
        // tangent to a matching cutter, so treating it as a sharp edge would
        // have no finite solution. Keep seats out of ordinary suggestions
        // even when a nearby bevel has the same dimensions.
        let seat = feature["family"] == "countersinks";
        if seat && (center.is_none() || outside_cone) {
            continue;
        }
        let filter = if seat {
            "edgeSelection"
        } else {
            "modeledChamfers"
        };
        let upper_edges = edges
            .iter()
            .filter(|edge| (edge.z - top).abs() < LEVEL_EPS && edge.faces.contains(&id))
            .map(|edge| edge.id.clone())
            .collect::<Vec<_>>();
        for edge in edges
            .iter()
            .filter(|edge| (edge.z - top).abs() < LEVEL_EPS || (edge.z - low).abs() < LEVEL_EPS)
        {
            if (!edge.faces.is_empty() && !edge.faces.contains(&id))
                || !near_footprint(edge, triangles)
            {
                continue;
            }
            all_modeled_edges.insert(edge.id.clone());
            if (edge.z - low).abs() >= LEVEL_EPS {
                continue;
            }
            let Some(mut path) = edge.path(center) else {
                continue;
            };
            if seat {
                // A pick on the pilot wall alone does not request a seat.
                path.faces = vec![id];
            }
            // An upper-trim pick belongs to this exact bevel face. The
            // plotted path continues to follow its lower-edge geometry.
            if upper_edges.len() == 1 && edge.faces.contains(&id) {
                path.upper_edges.clone_from(&upper_edges);
            }
            if let Some([nx, ny]) = planar_outward {
                let (_, [tx, ty]) = path.tangent_midpoint();
                if ty * nx - tx * ny < 0. {
                    path.reverse();
                }
            } else if let Some((_, sweep)) = path.arc {
                if outside_cone != (sweep > 0.) {
                    path.reverse();
                }
            } else {
                continue;
            }
            let group = if let Some(group) = groups.iter_mut().find(|g| {
                g.top == top && g.width == width && g.angle == angle && g.filter == filter
            }) {
                group
            } else {
                groups.push(Group {
                    top,
                    width,
                    angle,
                    filter,
                    modeled: true,
                    ..Group::default()
                });
                groups.last_mut().expect("inserted group")
            };
            if group.paths.iter().any(|p| p.edge_id == edge.id) {
                continue;
            }
            if let Some(id) = feature["id"].as_str() {
                path.features.push(id.into());
                if !group.features.iter().any(|feature| feature == id) {
                    group.features.push(id.into());
                }
            }
            group.paths.push(path);
        }
    }
    (groups, all_modeled_edges)
}

fn hole_groups(
    edges: &[Edge],
    holes: &[Hole],
    modeled_edges: &HashSet<String>,
    imported: bool,
) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for hole in holes {
        let (Some(x), Some(y)) = (hole.center[0].as_f64(), hole.center[1].as_f64()) else {
            continue;
        };
        // The lip of each smaller bore is an edge on the floor of the
        // preceding counterbore. The shoulder's outer corner is concave and
        // cannot be broken with a chamfer mill from this setup.
        let rims = hole
            .enlargements
            .iter()
            .map(|&(diameter, top, _)| (diameter, top))
            .chain([(hole.diameter, hole.bore_top_z)]);
        let mut opening = None;
        for (diameter, top) in rims {
            let radius = diameter / 2.;
            let clearance = opening.map(|opening: f64| (opening - diameter) / 2.);
            for edge in edges.iter().filter(|edge| {
                (edge.z - top).abs() <= LEVEL_EPS && !modeled_edges.contains(&edge.id)
            }) {
                if edge.points.len() < 3
                    || edge
                        .points
                        .iter()
                        .any(|p| ((p[0] - x).hypot(p[1] - y) - radius).abs() > 0.005)
                {
                    continue;
                }
                let path = if imported {
                    edge.sharp.as_ref().map(|(path, _)| path.clone())
                } else {
                    edge.path(Some([x, y]))
                };
                let Some(mut path) = path else {
                    continue;
                };
                let Some((_, sweep)) = path.arc else {
                    continue;
                };
                if sweep > 0. {
                    if imported {
                        continue;
                    }
                    path.reverse();
                }
                path.features.push(hole.feature.clone());
                let group = if let Some(group) = groups.iter_mut().find(|group| {
                    group.top == edge.z
                        && group.opening_radial_clearance == clearance
                        && group.hole_diameter == Some(diameter)
                }) {
                    group
                } else {
                    groups.push(Group {
                        top: edge.z,
                        width: 0.5,
                        angle: 45.,
                        filter: "allHoleEdges",
                        hole_diameter: Some(diameter),
                        opening_radial_clearance: clearance,
                        ..Group::default()
                    });
                    groups.last_mut().expect("inserted group")
                };
                let position = if opening.is_some() {
                    "counterbore floor edge"
                } else {
                    "top edge"
                };
                group.path_labels.insert(
                    path.edge_id.clone(),
                    format!("Hole Ø{diameter} {position} @Z{}", edge.z),
                );
                if !group
                    .paths
                    .iter()
                    .any(|existing| existing.edge_id == path.edge_id)
                {
                    group.paths.push(path);
                }
                if !group.features.contains(&hole.feature) {
                    group.features.push(hole.feature.clone());
                }
            }
            opening = Some(diameter);
        }
    }
    groups
}

/// Leave space for the cutter's flank where a recessed rim approaches a
/// taller step. The stock verifier checks the actual cutter and committed
/// stock after this geometric screen.
fn recessed_segments(section: &Section<'_>, path: &ChamferPath, top: f64) -> Vec<ChamferPath> {
    let length = path.length();
    let count = (length / 0.25).ceil().clamp(1., 4096.) as usize;
    let fraction = |index| index as f64 / count as f64;
    let mut spans = Vec::new();
    let mut start = None;
    for i in 0..count {
        let t = (fraction(i) + fraction(i + 1)) / 2.;
        let ([x, y], [u, v]) = path.point_tangent(t);
        let tip = (x + v * 0.755, y - u * 0.755);
        // Include diagonal reach of the stock verifier's enclosing XY box,
        // plus a reserve for roughing allowance and the stock grid.
        let footprint = 3.6 + length / (2. * count as f64);
        if blocked_above(section.triangles, tip, top + 0.75, footprint) {
            if let Some(from) = start.take() {
                spans.push(path.portion(fraction(from), fraction(i)));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(from) = start {
        spans.push(path.portion(fraction(from), 1.));
    }
    spans
}

fn sharp_groups(
    section: &Section<'_>,
    levels: &[Level],
    edges: &[Edge],
    existing: &HashSet<String>,
    imported: bool,
) -> Vec<Group> {
    let mut groups = Vec::new();
    let bottom = section
        .triangles
        .iter()
        .flatten()
        .map(|point| point[2])
        .fold(f64::INFINITY, f64::min);
    let exterior = section.loops(bottom + 0.08);
    let exterior = exterior
        .iter()
        .max_by(|a, b| area(a).abs().total_cmp(&area(b).abs()));
    let highest = section
        .triangles
        .iter()
        .flatten()
        .map(|point| point[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let mut heights: Vec<_> = if imported {
        edges
            .iter()
            .filter(|edge| edge.sharp.is_some() && !existing.contains(&edge.id))
            .map(|edge| edge.z)
            .collect()
    } else {
        levels.iter().map(|level| level.z).collect()
    };
    heights.sort_by(|a, b| b.total_cmp(a));
    heights.dedup();
    for top in heights {
        let legacy_level = (!imported)
            .then(|| levels.iter().find(|level| level.z == top))
            .flatten();
        let legacy_walls = legacy_level
            .map(|_| section.loops(top - 0.06))
            .unwrap_or_default();
        let parents = parents(&legacy_walls);
        let recessed = top < highest - LEVEL_EPS;
        let mut outer = Group {
            top,
            width: 0.5,
            angle: 45.,
            filter: "allOuterTopEdges",
            machining_paths: recessed.then(Vec::new),
            max_tool_diameter: recessed.then_some(4.0),
            ..Group::default()
        };
        let mut inner = Group {
            top,
            width: 0.5,
            angle: 45.,
            filter: "edgeSelection",
            ..Group::default()
        };
        for edge in edges.iter().filter(|edge| {
            let same_level = if imported {
                edge.z == top
            } else {
                (edge.z - top).abs() < LEVEL_EPS
            };
            same_level && !existing.contains(&edge.id)
        }) {
            let selected = if let Some((path, wall)) = &edge.sharp {
                let rim = exterior.is_some_and(|outline| {
                    outline.iter().any(|cut| cut.2 as u64 == *wall)
                        || on_outline(edge, path, outline)
                });
                Some((path.clone(), rim))
            } else if let Some(level) = legacy_level {
                legacy_sharp_path(section, level, edge, &legacy_walls, &parents, exterior)
            } else {
                None
            };
            let Some((path, rim)) = selected else {
                continue;
            };
            if rim {
                if let Some(paths) = &mut outer.machining_paths {
                    let segments = recessed_segments(section, &path, top);
                    let length: f64 = segments.iter().map(ChamferPath::length).sum();
                    if length < path.length() - 0.01 {
                        outer.clipped.push(path.edge_id.clone());
                    }
                    paths.extend(segments);
                }
                outer.paths.push(path);
            } else {
                inner.paths.push(path);
            }
        }
        groups.extend([outer, inner].into_iter().filter(|g| {
            !g.paths.is_empty()
                && (imported
                    || g.machining_paths
                        .as_ref()
                        .is_none_or(|paths| !paths.is_empty()))
        }));
    }
    groups
}

fn on_outline(edge: &Edge, path: &ChamferPath, outline: &[Cut]) -> bool {
    let [x, y] = path.tangent_midpoint().0;
    nearest((x, y), outline) < 0.065
        && edge
            .points
            .iter()
            .all(|point| nearest((point[0], point[1]), outline) < 0.065)
}

// Compatibility with externally produced plan inputs that predate B-rep
// metadata. The native STEP importer always supplies the exact edge data.
fn legacy_sharp_path(
    section: &Section<'_>,
    level: &Level,
    edge: &Edge,
    walls: &[Vec<Cut>],
    parents: &[Option<usize>],
    exterior: Option<&Vec<Cut>>,
) -> Option<(ChamferPath, bool)> {
    let mut path = edge.path(None)?;
    let ([x, y], [dx, dy]) = path.tangent_midpoint();
    let is_outer = walls.iter().zip(parents).find_map(|(wall, parent)| {
        wall.iter()
            .any(|cut| {
                if segment_distance((x, y), cut.0, cut.1) >= 0.04 {
                    return false;
                }
                let Some(face) = section.faces.get(&(cut.2 as u64)) else {
                    return false;
                };
                let Ok(direction) = v3(&face["direction"]) else {
                    return false;
                };
                let n = rotate(&section.frame.rows, direction)[2].abs();
                face["kind"] == "plane" && n < 0.001 || face["kind"] == "cylinder" && n > 0.999
            })
            .then_some(parent.is_none())
    })?;
    let left = on_floor((x - dy * 0.11, y + dx * 0.11), level);
    let right = on_floor((x + dy * 0.11, y - dx * 0.11), level);
    if left == right {
        return None;
    }
    let outward = if left { 1. } else { -1. };
    if !left {
        path.reverse();
    }
    if blocked_above(
        section.triangles,
        (x + dy * outward * 0.9, y - dx * outward * 0.9),
        level.z,
        0.45,
    ) {
        return None;
    }
    let rim = is_outer && exterior.is_some_and(|outline| on_outline(edge, &path, outline));
    Some((path, rim))
}

pub(super) fn operations(
    section: &Section<'_>,
    levels: &[Level],
    mesh: &Value,
    features: &[Value],
    holes: &[Hole],
) -> Vec<Value> {
    let imported = mesh["chamfer_edges"].as_array();
    let edges: Vec<_> = mesh["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(id, edge)| {
            let points = nums(edge)
                .ok()?
                .chunks_exact(3)
                .map(|p| section.frame.point([p[0], p[1], p[2]]).map(r))
                .collect::<Vec<_>>();
            let z = points.first()?[2];
            if points.len() < 2 || points.iter().any(|p| (p[2] - z).abs() >= LEVEL_EPS) {
                return None;
            }
            let faces: Vec<_> =
                serde_json::from_value(mesh["edge_face_ids"][id].clone()).unwrap_or_default();
            let id_text = id.to_string();
            let sharp = imported
                .and_then(|records| records.get(id))
                .and_then(|record| serde_json::from_value(record.clone()).ok())
                .and_then(|geometry| sharp_path(section.frame, &id_text, &faces, geometry));
            Some(Edge {
                id: id_text,
                points,
                z,
                faces,
                sharp,
            })
        })
        .collect();
    let (mut groups, mut existing) = modeled(section, &edges, features);
    let holes = hole_groups(&edges, holes, &existing, imported.is_some());
    existing.extend(
        holes
            .iter()
            .flat_map(|g| g.paths.iter())
            .map(|p| p.edge_id.clone()),
    );
    groups.extend(holes);
    groups.extend(sharp_groups(
        section,
        levels,
        &edges,
        &existing,
        imported.is_some(),
    ));
    groups.into_iter().map(Group::operation).collect()
}

#[test]
fn a_selected_seat_keeps_its_own_guide_beside_an_equal_modeled_bevel() {
    // Two half annuli at the same height, each one mm wide with two mm
    // axial drop. Sharing the setup must not make the seat a suggestion.
    let frame = Frame {
        rows: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        zeroed_on: "custom",
        shift: [0.; 3],
        stock: ([-10.; 3], [10.; 3]),
        origin_model: [0.; 3],
        triangles: OnceCell::new(),
    };
    let mut triangles = vec![];
    let mut edges = vec![];
    let mut faces = vec![];
    for (id, x) in [(0, -5.), (1, 5.)] {
        let ring = |r, z| [[x + r, 0., z], [x, r, z], [x - r, 0., z]];
        let low = ring(2., -2.);
        let high = ring(3., 0.);
        for i in 0..2 {
            triangles.push([low[i], high[i], high[i + 1]]);
            triangles.push([low[i], high[i + 1], low[i + 1]]);
        }
        faces.push(json!({"kind":"cone", "direction":[0.,0.,1.], "origin":[x,0.,0.]}));
        for (tag, points) in [("low", low), ("high", high)] {
            edges.push(Edge {
                id: format!("{tag}{id}"),
                points: points.to_vec(),
                z: points[0][2],
                faces: vec![id, 9],
                sharp: None,
            });
        }
    }
    let section = Section {
        triangles: &triangles,
        ranges: &[json!([0, 4]), json!([4, 4])],
        faces: &HashMap::from([(0, &faces[0]), (1, &faces[1])]),
        frame: &frame,
    };
    let features = [
        json!({"family":"chamfers","faces":[0]}),
        json!({"family":"countersinks","faces":[1]}),
    ];
    let (groups, claimed) = modeled(&section, &edges, &features);
    assert_eq!(claimed.len(), 4);
    let [ordinary, seat] = groups.as_slice() else {
        panic!("distinct groups")
    };
    assert_eq!(ordinary.filter, "modeledChamfers");
    assert_eq!(seat.filter, "edgeSelection");
    assert!(seat.modeled);
    assert_eq!(seat.width, 1.);
    assert!((seat.angle - chipwise_trig::atan(0.5).to_degrees()).abs() < 1e-4);
    let path = &seat.paths[0];
    assert_eq!(path.edge_id, "low1");
    assert_eq!(path.upper_edges, ["high1"]);
    assert_eq!(path.faces, [1]);
    assert_eq!(path.arc, Some(([5., 0.], -std::f64::consts::PI)));
    assert_eq!(path.wall_draft, None);

    // Viewing the seat from underneath cannot make it reachable.
    let mut reversed = triangles.clone();
    for triangle in &mut reversed[4..] {
        triangle.swap(1, 2);
    }
    let section = Section {
        triangles: &reversed,
        ..section
    };
    assert!(modeled(&section, &edges, &features[1..]).0.is_empty());
}
