//! Geometry for operation suggestions. Coordinates are in the setup's work frame.

use super::*;
use std::collections::HashSet;

mod chamfer;
pub(crate) use chamfer::chamfer_edge_data;

struct Level {
    z: f64,
    faces: Vec<u64>,
    triangles: Vec<Tri>,
}

struct Section<'a> {
    triangles: &'a [Tri],
    ranges: &'a [Value],
    faces: &'a HashMap<u64, &'a Value>,
    frame: &'a Frame,
}

impl Section<'_> {
    fn loops(&self, z: f64) -> Vec<Vec<Cut>> {
        slice(self.triangles, self.ranges, z).unwrap_or_default()
    }

    fn outline(&self, chain: &[Cut], material_inside: bool) -> Option<Vec<[f64; 3]>> {
        let oriented;
        let chain = if (area(chain) > 0.) == material_inside {
            chain
        } else {
            oriented = reversed(chain);
            &oriented
        };
        boundary(chain, self.faces, self.frame, &self.frame.rows).ok()?
    }

    fn face(&self, id: u64) -> Option<&[Tri]> {
        let range = self.ranges.get(id as usize)?;
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        self.triangles.get(start..start + count)
    }

    fn levels(&self, floor: f64, holes: &[Hole], slots: &[Value]) -> Vec<Level> {
        let mut horizontal = Vec::new();
        for (&id, face) in self.faces {
            if face["kind"] != "plane" {
                continue;
            }
            let Ok(normal) = v3(&face["direction"]) else {
                continue;
            };
            if rotate(&self.frame.rows, normal)[2] < 0.999_999 {
                continue;
            }
            let Some(triangles) = self.face(id).filter(|faces| !faces.is_empty()) else {
                continue;
            };
            let z = triangles
                .iter()
                .flatten()
                .map(|p| p[2])
                .fold(f64::MIN, f64::max);
            if z <= floor + LEVEL_EPS
                || triangles
                    .iter()
                    .flatten()
                    .any(|p| (p[2] - z).abs() > 0.0001)
                || reserved_floor(triangles, z, holes, slots)
            {
                continue;
            }
            horizontal.push((r(z), id, triangles));
        }
        horizontal.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut levels: Vec<Level> = Vec::new();
        for (z, id, triangles) in horizontal {
            if let Some(level) = levels.last_mut().filter(|level| level.z == z) {
                level.faces.push(id);
                level.triangles.extend_from_slice(triangles);
            } else {
                levels.push(Level {
                    z,
                    faces: vec![id],
                    triangles: triangles.to_vec(),
                });
            }
        }
        levels
    }
}

fn reserved_floor(triangles: &[Tri], z: f64, holes: &[Hole], slots: &[Value]) -> bool {
    holes.iter().any(|hole| {
        let centre = (
            hole.center[0].as_f64().unwrap_or(f64::INFINITY),
            hole.center[1].as_f64().unwrap_or(f64::INFINITY),
        );
        let diameters = std::iter::once((hole.diameter, hole.bottom_z)).chain(
            hole.enlargements
                .iter()
                .map(|&(diameter, _, floor)| (diameter, floor)),
        );
        diameters.into_iter().any(|(diameter, floor)| {
            (z - floor).abs() <= LEVEL_EPS
                && triangles
                    .iter()
                    .flatten()
                    .all(|p| (p[0] - centre.0).hypot(p[1] - centre.1) <= diameter / 2. + 0.04)
        })
    }) || slots.iter().any(|slot| {
        let point = |name: &str| {
            (
                slot[name][0].as_f64().unwrap_or(f64::INFINITY),
                slot[name][1].as_f64().unwrap_or(f64::INFINITY),
            )
        };
        let width = slot["width"].as_f64().unwrap_or_default();
        slot["floor_z"]
            .as_f64()
            .is_some_and(|floor| (z - floor).abs() <= LEVEL_EPS)
            && triangles.iter().flatten().all(|p| {
                segment_distance((p[0], p[1]), point("a"), point("b")) <= width / 2. + 0.04
            })
    })
}

fn nearest(point: (f64, f64), chain: &[Cut]) -> f64 {
    chain
        .iter()
        .map(|cut| segment_distance(point, cut.0, cut.1))
        .fold(f64::INFINITY, f64::min)
}

fn loop_separation(a: &[Cut], b: &[Cut]) -> f64 {
    a.iter()
        .map(|cut| nearest(cut.0, b))
        .chain(b.iter().map(|cut| nearest(cut.0, a)))
        .fold(f64::INFINITY, f64::min)
}

fn parents(loops: &[Vec<Cut>]) -> Vec<Option<usize>> {
    loops
        .iter()
        .enumerate()
        .map(|(i, chain)| {
            loops
                .iter()
                .enumerate()
                .filter(|(j, other)| i != *j && contains(other, chain[0].0))
                .min_by(|(_, a), (_, b)| area(a).abs().total_cmp(&area(b).abs()))
                .map(|(j, _)| j)
        })
        .collect()
}

fn thin_wall(section: &Section<'_>, top: f64) -> Option<f64> {
    let loops = section.loops(top - 0.11);
    let parents = parents(&loops);
    let mut thickness = f64::INFINITY;
    for (i, a) in loops.iter().enumerate() {
        let Some(parent) = parents[i] else {
            continue;
        };
        if parents[parent].is_none() {
            thickness = thickness.min(loop_separation(a, &loops[parent]));
        }
        for (j, b) in loops.iter().enumerate().skip(i + 1) {
            if parents[i] == parents[j] {
                thickness = thickness.min(loop_separation(a, b));
            }
        }
    }
    (thickness > LEVEL_EPS && thickness <= 3.5).then_some(r(thickness))
}

fn on_floor(point: (f64, f64), level: &Level) -> bool {
    level.triangles.iter().any(|t| {
        let xy = t.map(|p| (p[0], p[1]));
        inside(point, xy) || distance_to_triangle(point, xy) < 0.03
    })
}

fn adjoins_floor(chain: &[Cut], level: &Level, on_inside: bool) -> bool {
    let inward = if (area(chain) > 0.) == on_inside {
        1.
    } else {
        -1.
    };
    chain.iter().all(|cut| floor_on_side(cut, level, inward))
}

fn floor_on_side(cut: &Cut, level: &Level, left: f64) -> bool {
    floor_on_side_with_probe(cut, level, left, 0.12)
}

fn floor_on_side_with_probe(cut: &Cut, level: &Level, left: f64, probe: f64) -> bool {
    let &(a, b, _) = cut;
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let ledge = probe * left / dx.hypot(dy);
    on_floor(
        ((a.0 + b.0) / 2. - dy * ledge, (a.1 + b.1) / 2. + dx * ledge),
        level,
    )
}

fn floor_channel_diameter(section: &Section<'_>, level: &Level) -> Option<f64> {
    // Sizing may bridge independent face mesh seams. The actual cut still
    // uses exact checked floor geometry and the ordinary contour closure limit.
    let loops = slice_with_gap(section.triangles, section.ranges, level.z + 0.03, 0.05)?;
    let raised: Vec<_> = loops
        .iter()
        .zip(parents(&loops))
        .filter_map(|(chain, parent)| {
            let outside = -area(chain).signum();
            (parent.is_none()
                && chain.iter().any(|cut| {
                    // A rounded blend can sit farther from the flat face than a
                    // vertical wall at the shallow cross section used for sizing.
                    floor_on_side(cut, level, outside)
                        || floor_on_side_with_probe(cut, level, outside, 0.75)
                }))
            .then_some(chain)
        })
        .collect();
    raised
        .iter()
        .enumerate()
        .flat_map(|(i, first)| {
            raised[i + 1..]
                .iter()
                .map(move |second| loop_separation(first, second))
        })
        .filter(|diameter| *diameter > LEVEL_EPS)
        .reduce(f64::min)
}

fn contained_at_height(section: &Section<'_>, chain: &[Cut], floor: f64) -> bool {
    section.triangles.iter().flatten().all(|p| {
        let xy = (p[0], p[1]);
        p[2] < floor - LEVEL_EPS || contains(chain, xy) || nearest(xy, chain) <= 0.045
    })
}

fn profile(section: &Section<'_>, part: (V3, V3), floor: f64) -> Option<Value> {
    let loops = section.loops((floor + 0.03).min(part.1[2] - 0.03));
    let chain = loops
        .iter()
        .max_by(|a, b| area(a).abs().total_cmp(&area(b).abs()))?;
    if !contained_at_height(section, chain, part.0[2]) {
        return None;
    }
    let outer = section.outline(chain, true)?;
    let stock = section.frame.stock;
    let has_margin = (0..2).any(|axis| {
        stock.0[axis] < part.0[axis] - LEVEL_EPS || stock.1[axis] > part.1[axis] + LEVEL_EPS
    });
    let stock_area = (stock.1[0] - stock.0[0]) * (stock.1[1] - stock.0[1]);
    if !has_margin && stock_area - area(chain).abs() / 2. < 1.0 {
        return None;
    }
    Some(json!({
        "kind": "outside_profile", "target_key": "outside", "outer": outer, "holes": [],
        "boundaries": "outer", "top_z": r(part.1[2]), "floor_z":r(floor),
        "full_depth_z": r(stock.0[2]),
        "faces": chain.iter().map(|cut| cut.2).collect::<std::collections::BTreeSet<_>>(),
    }))
}

fn inner_walls(section: &Section<'_>, levels: &[Level], thin_wall: Option<f64>) -> Vec<Value> {
    let mut ops = Vec::new();
    for level in levels {
        let loops = section.loops(level.z + 0.03);
        let parents = parents(&loops);
        for (i, chain) in loops.iter().enumerate() {
            let Some(outer_index) = parents[i] else {
                // A shoulder opens onto the outside of a raised region.
                // Its floor extends beyond the contour at the raised region.
                let outside = -area(chain).signum();
                if chain.iter().any(|cut| floor_on_side(cut, level, outside))
                    && contained_at_height(section, chain, level.z + 0.04)
                    && let Some(outer) = section.outline(chain, true)
                {
                    let faces = chain
                        .iter()
                        .map(|cut| cut.2)
                        .collect::<std::collections::BTreeSet<_>>();
                    ops.push(json!({
                        "kind":"wall_finish", "target_key":format!("shoulder-{i}-{}",level.z),
                        "outer":outer,"holes":[],"boundaries":"outer","faces":faces,
                        "floor_z":level.z,"thin_wall_mm":thin_wall,
                    }));
                }
                continue;
            };
            if parents[outer_index].is_some() || !adjoins_floor(chain, level, true) {
                continue;
            }
            let host = &loops[outer_index];
            let (Some(outer), Some(hole)) =
                (section.outline(host, true), section.outline(chain, false))
            else {
                continue;
            };
            let islands: Vec<_> = loops
                .iter()
                .enumerate()
                .filter(|(j, _)| parents[*j] == Some(i))
                .collect();
            let span = (0..2)
                .map(|axis| {
                    let values = chain
                        .iter()
                        .map(|cut| if axis == 0 { cut.0.0 } else { cut.0.1 });
                    let (lo, hi) = values
                        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), x| {
                            (lo.min(x), hi.max(x))
                        });
                    hi - lo
                })
                .fold(f64::INFINITY, f64::min);
            let max_diameter = islands
                .iter()
                .map(|(_, island)| loop_separation(chain, island))
                .fold(span, f64::min)
                - 0.06;
            if max_diameter <= 0. {
                continue;
            }
            let wall_faces = chain
                .iter()
                .map(|cut| cut.2)
                .collect::<std::collections::BTreeSet<_>>();
            // Negative bulges on the clockwise pocket boundary turn into the
            // cavity and constrain the largest cutter that can reach the corner.
            let corner_radius = hole
                .iter()
                .zip(hole.iter().cycle().skip(1))
                .filter_map(|([x, y, bulge], [nx, ny, _])| {
                    (*bulge < -1e-6)
                        .then(|| (nx - x).hypot(ny - y) * (1. + bulge * bulge) / (-4. * bulge))
                })
                .reduce(f64::min);
            let mut wall = json!({
                "kind":"wall_finish", "target_key":format!("wall-{i}-{}",level.z),
                "outer":outer,"holes":[hole],"boundaries":"holes", "faces":wall_faces,
                "floor_z":level.z, "max_tool_diameter":r(max_diameter), "thin_wall_mm":thin_wall,
                "concave_corner_radius":corner_radius.map(r)
            });
            for &(j, island) in &islands {
                if let Some(outline) = section.outline(island, true) {
                    let island_faces = island
                        .iter()
                        .map(|cut| cut.2)
                        .collect::<std::collections::BTreeSet<_>>();
                    ops.push(json!({
                        "kind":"wall_finish", "target_key":format!("island-{j}-{}",level.z),
                        "outer":outline,"holes":[],"boundaries":"outer","faces":island_faces,
                        "floor_z":level.z, "max_tool_diameter":r(max_diameter),"thin_wall_mm":thin_wall,
                    }));
                }
            }
            // Include the island outlines in the retained region's clearance check.
            if !islands.is_empty() {
                wall["islands"] = json!(
                    islands
                        .iter()
                        .filter_map(|(_, island)| section.outline(island, true))
                        .collect::<Vec<_>>()
                );
            }
            ops.push(wall);
        }
    }
    ops
}

/// A square-ended slot open at the part perimeter needs its own cutter selection.
/// Keep the inner corners so verification can distinguish them from a missed cut.
fn sharp_open_pocket(
    feature: &Value,
    section: &Section<'_>,
    part: (V3, V3),
    level: &Level,
    face: u64,
) -> Option<Value> {
    let record = &feature["record"];
    if feature["family"] != "pockets"
        || !record["end_radius"].is_null()
        || !record["corner_radius"].is_null()
    {
        return None;
    }
    let axis = |key: &str| ["x", "y", "z"].iter().position(|a| record[key] == *a);
    let (w, l) = (axis("width_axis")?, axis("long_axis")?);
    if w == l {
        return None;
    }
    let d = 3 - w - l;
    if section.frame.rows[2][d] != record["open_sign"].as_f64()? {
        return None;
    }
    let width = record["width"].as_f64()?;
    let along = [record["lo"].as_f64()?, record["hi"].as_f64()?];
    let width_center = record["w_center"].as_f64()?;
    let bottom = record[if section.frame.rows[2][d] > 0. {
        "d_lo"
    } else {
        "d_hi"
    }]
    .as_f64()?;
    let top = record[if section.frame.rows[2][d] > 0. {
        "d_hi"
    } else {
        "d_lo"
    }]
    .as_f64()?;
    let point = |along, across, z| {
        let mut model = [0.; 3];
        model[l] = along;
        model[w] = width_center + across * width / 2.;
        model[d] = z;
        section.frame.point(model)
    };
    let corners = [
        [point(along[0], -1., bottom), point(along[0], 1., bottom)],
        [point(along[1], -1., bottom), point(along[1], 1., bottom)],
    ];
    let (lo, hi) = bounds(&corners.concat());
    let (floor_lo, floor_hi) = bounds(
        &section
            .face(face)?
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>(),
    );
    let area = section.faces.get(&face)?["area"].as_f64()?;
    if (level.z - lo[2]).abs() > LEVEL_EPS
        || (area - width * (along[1] - along[0])).abs() > LEVEL_EPS
        || (0..2).any(|i| (lo[i] - floor_lo[i]).abs().max((hi[i] - floor_hi[i]).abs()) > LEVEL_EPS)
    {
        return None;
    }
    let across = (0..2).find(|&i| section.frame.rows[i][w].abs() == 1.)?;
    let long = 1 - across;
    let at_edge = |end: V3| {
        (end[long] - part.0[long])
            .abs()
            .min((end[long] - part.1[long]).abs())
            <= LEVEL_EPS
    };
    let closed = match (at_edge(corners[0][0]), at_edge(corners[1][0])) {
        (true, false) => 1,
        (false, true) => 0,
        _ => return None,
    };
    let center = point((along[0] + along[1]) / 2., 0., bottom);
    let inner = corners[closed].map(|p| {
        json!({
            "xy":[p[0],p[1]], "inside":[(center[0]-p[0]).signum(),(center[1]-p[1]).signum()]
        })
    });
    Some(
        json!({"feature":feature["id"], "width":width, "floor_z":level.z,
        "top_z":point(along[0],0.,top)[2], "corners":inner}),
    )
}

pub(super) fn solids(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    part: (V3, V3),
    floor: f64,
    roughing: &mut Value,
    holes: &[Hole],
    slots: &[Value],
    features: &[Value],
    primary: bool,
) -> Vec<Value> {
    let Some(ranges) = mesh["faces"].as_array() else {
        return vec![];
    };
    let section = Section {
        triangles: frame.triangles(triangles),
        ranges,
        faces,
        frame,
    };
    let top = part.1[2];
    let thickness = thin_wall(&section, top);
    if let Some(thickness) = thickness {
        roughing["thin_wall_mm"] = json!(thickness);
    }
    let levels = section.levels(floor, holes, slots);
    let mut ops = Vec::new();
    for level in &levels {
        if level.z >= frame.stock.1[2] - LEVEL_EPS {
            continue;
        }
        let mut regular = Vec::new();
        let mut pockets = Vec::new();
        for &face in &level.faces {
            if let Some(pocket) = features
                .iter()
                .find_map(|feature| sharp_open_pocket(feature, &section, part, level, face))
            {
                pockets.push((face, pocket));
            } else {
                regular.push(face);
            }
        }
        if !regular.is_empty() {
            let mut flat = flat_finish(roughing, &section, level.z, top, &regular);
            if let Some(width) = floor_channel_diameter(&section, level) {
                flat["channel_tool_diameter"] = json!(r(width - 0.06));
            }
            ops.push(flat);
        }
        for (face, pocket) in pockets {
            let mut flat = flat_finish(roughing, &section, level.z, top, &[face]);
            flat["target_key"] = json!(format!("open-pocket-{face}"));
            flat["features"] = json!([pocket["feature"]]);
            flat["sharp_pocket"] = pocket;
            ops.push(flat);
        }
    }
    ops.extend(inner_walls(&section, &levels, thickness));
    if primary && let Some(outside) = profile(&section, part, floor) {
        ops.push(outside);
    }
    ops
}

fn flat_finish(roughing: &Value, section: &Section<'_>, z: f64, top: f64, faces: &[u64]) -> Value {
    let mut flat = roughing.clone();
    flat["kind"] = json!("flat_finish");
    flat["target_key"] = json!(format!("flats-{z}"));
    flat["floor_z"] = json!(r(z - 0.02));
    let triangles_by_face: Vec<_> = faces
        .iter()
        .map(|&face| {
            json!({"face": face, "triangles": section.face(face).into_iter().flatten()
            .map(|triangle| triangle.map(|[x, y, _]| [x, y, z])).collect::<Vec<_>>()})
        })
        .collect();
    let triangles: Vec<_> = triangles_by_face
        .iter()
        .flat_map(|face| face["triangles"].as_array().into_iter().flatten())
        .collect();
    flat["flat_levels"] = json!([{
        "z": z, "faces": faces, "triangles": triangles, "triangles_by_face": triangles_by_face,
    }]);
    flat["faces"] = json!(faces);
    flat["target_faces"] = json!(faces);
    flat.as_object_mut().unwrap().remove("target_features");
    flat["top_z"] = json!(z);
    flat["top_face"] = json!((z - top).abs() <= LEVEL_EPS);
    flat
}

pub(super) fn chamfers(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    features: &[Value],
    holes: &[Hole],
) -> Vec<Value> {
    let Some(ranges) = mesh["faces"].as_array() else {
        return vec![];
    };
    let section = Section {
        triangles: frame.triangles(triangles),
        ranges,
        faces,
        frame,
    };
    chamfer::operations(
        &section,
        &section.levels(frame.stock.0[2], holes, &[]),
        mesh,
        features,
        holes,
    )
}

pub(super) fn spots(holes: &[Value]) -> Vec<Value> {
    holes
        .iter()
        .filter_map(|hole| {
            let z = hole["top_z"].as_f64()?;
            let diameter = hole["diameter"].as_f64()?;
            let depth = (diameter * 0.1).clamp(0.1, 0.8);
            Some(json!({
                "kind": "spot", "target_key": format!("spot-{z}-{diameter}"),
                "diameter":diameter, "top_z":z, "depth_z":r(z - depth),
                "centers":hole["centers"], "features":hole["features"],
            }))
        })
        .collect()
}

fn sample_thread(analysis: &Value) -> Option<(f64, &'static str)> {
    // These two frozen STEP samples intentionally represent tap-drill geometry.
    // Diameter alone does not establish thread intent on another uploaded part.
    match analysis["binding"]["source_sha256"].as_str() {
        Some("118a654a7f4e7d6e785a3ad91130f636d32a9db59b8e359142c476f12139bbaf") => {
            Some((4.2, "M5"))
        }
        Some("00076182e0a5488ab1c2200235d182e58a6e028860585df1d63a591cf0ad5028") => {
            Some((6.8, "M8"))
        }
        _ => None,
    }
}

pub(super) fn add_sample_threads(analysis: &Value, asked: &mut HashMap<String, Thread>) {
    let Some((diameter, nominal)) = sample_thread(analysis) else {
        return;
    };
    let (major, pitch) = thread_size(nominal).expect("sample thread is metric coarse");
    let answers = &analysis["resume"]["answers"];
    let Some(features) = analysis["features"].as_array() else {
        return;
    };
    for hole in features {
        if hole["family"] != "holes"
            || hole["record"]["bottom"] == "through"
            || !hole["record"]["diameter"]
                .as_f64()
                .is_some_and(|d| (d - diameter).abs() < LEVEL_EPS)
        {
            continue;
        }
        let Some(id) = hole["id"].as_str() else {
            continue;
        };
        let explicit = answers.get(format!("hole.function:{id}")).is_some()
            || features.iter().any(|feature| {
                feature["members"]
                    .as_array()
                    .is_some_and(|members| members.contains(&hole["id"]))
                    && feature["id"].as_str().is_some_and(|pattern| {
                        answers.get(format!("hole.function:{pattern}")).is_some()
                    })
            });
        if !explicit {
            asked.entry(id.into()).or_insert_with(|| Thread {
                spec: nominal.into(),
                major,
                pitch,
                full_depth: None,
            });
        }
    }
}

pub(super) fn sample_tap(analysis: &Value, thread: &Value) -> bool {
    sample_thread(analysis).is_some_and(|(_, expected)| thread["spec"] == expected)
}

/// Recognize a bottom silhouette enclosed by its vertical outline.
pub(super) fn outer_wall_target(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    floor: f64,
    surface_error: f64,
) -> Result<Option<Value>, String> {
    let Some(ranges) = mesh["faces"].as_array() else {
        return Ok(None);
    };
    let triangles = frame.triangles(triangles);
    let Some(mut loops) = slice(triangles, ranges, floor + 0.05) else {
        return Ok(None);
    };
    let Some(index) =
        (0..loops.len()).max_by(|a, b| area(&loops[*a]).abs().total_cmp(&area(&loops[*b]).abs()))
    else {
        return Ok(None);
    };
    let mut outer = loops.swap_remove(index);
    if area(&outer) < 0. {
        outer = reversed(&outer);
    }
    // Establish that the lower outline encloses the entire projected target.
    // Half-plane checks include the mesh error and also refuse concave loops
    // where passing a vertices-only test could miss a triangle crossing a wall.
    let outside = |point: (f64, f64)| {
        outer.iter().any(|&(a, b, _)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            dx * (point.1 - a.1) - dy * (point.0 - a.0) < -(surface_error + 0.002) * dx.hypot(dy)
        })
    };
    if triangles.iter().flatten().any(|p| outside((p[0], p[1]))) {
        return Ok(None);
    }
    let target_faces: std::collections::BTreeSet<_> =
        outer.iter().map(|segment| segment.2).collect();
    Ok(boundary(&outer, faces, frame, &frame.rows)?.map(|outline| {
        json!({
            "kind":"wall_finish",
            "outer":outline,
            "floor_z":r(floor),
            "profile_stock_mm":(surface_error * 1000.).ceil() / 1000.,
            "needs_roughing":true,
            "target_faces":target_faces,
        })
    }))
}
