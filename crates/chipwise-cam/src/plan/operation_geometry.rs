//! Geometry for operation suggestions. Coordinates are in the setup's work frame.

use super::*;
use std::collections::HashSet;

mod chamfer;
mod wall;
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
            if z < floor - LEVEL_EPS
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

struct SlotPocket {
    sharp_floor: Option<Value>,
    slot: Option<Value>,
}

/// Resolve a sharp perimeter opening or a long pocket with four proved fillets.
fn slot_pocket(
    feature: &Value,
    section: &Section<'_>,
    part: (V3, V3),
    level: &Level,
    face: u64,
) -> Option<SlotPocket> {
    let record = &feature["record"];
    if feature["family"] != "pockets" || !record["end_radius"].is_null() {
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
    let length = along[1] - along[0];
    let fillet = record["corner_radius"].as_f64();
    // A long pocket with nearly semicircular ends is a slot. Small corner
    // fillets on an otherwise rectangular pocket keep the pocket strategies.
    if fillet
        .is_some_and(|radius| length < 2. * width || radius < width / 3. || radius >= width / 2.)
    {
        return None;
    }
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
    let expected_area =
        width * length - (4. - std::f64::consts::PI) * fillet.unwrap_or_default().powi(2);
    if (level.z - lo[2]).abs() > LEVEL_EPS
        || (area - expected_area).abs() > LEVEL_EPS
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
    let closed = match (at_edge(corners[0][0]), at_edge(corners[1][0]), fillet) {
        (true, false, None) => Some(1),
        (false, true, None) => Some(0),
        (false, false, Some(_)) => None,
        _ => return None,
    };
    let rim = point(along[0], 0., top)[2];
    let sharp_floor = closed.map(|closed| {
        let center = point((along[0] + along[1]) / 2., 0., bottom);
        let inner = corners[closed].map(|p| {
            json!({
                "xy":[p[0],p[1]], "inside":[(center[0]-p[0]).signum(),(center[1]-p[1]).signum()]
            })
        });
        json!({"feature":feature["id"], "width":width, "floor_z":level.z,
            "top_z":rim, "corners":inner})
    });
    let slot = (length >= 2. * width).then(|| {
        let ends = along.map(|end| point(end, 0., bottom));
        let shapes = match fillet {
            Some(radius) => [0, 1].map(|_| json!({"filleted": radius})),
            None => [0, 1].map(|i| json!(if Some(i) == closed { "square" } else { "open" })),
        };
        json!({
            "kind": "slot",
            "width": r(width),
            "length": r(length),
            "a": [r(ends[0][0]), r(ends[0][1])],
            "b": [r(ends[1][0]), r(ends[1][1])],
            "ends": shapes,
            "top_z": r(rim),
            "rim_z": r(rim),
            "floor_z": level.z,
            "bottom": "blind",
            "features": [feature["id"]],
            "faces": [face],
            "target_faces": [face],
        })
    });
    Some(SlotPocket { sharp_floor, slot })
}

fn replace_slot_floor(slot: &mut Value, floor: &mut Value) {
    slot["replaces_slot_floor"] = json!({
        "features":floor["features"], "faces":floor["faces"], "boundaries":floor["boundaries"],
    });
    floor["slot_floor_fallback"] = json!(true);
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
        let mut filleted_slots = Vec::new();
        for &face in &level.faces {
            match features
                .iter()
                .find_map(|feature| slot_pocket(feature, &section, part, level, face))
            {
                Some(SlotPocket {
                    sharp_floor: Some(floor),
                    slot,
                }) => {
                    pockets.push((face, floor, slot));
                }
                other => {
                    regular.push(face);
                    if let Some(mut slot) = other.and_then(|pocket| pocket.slot) {
                        // The analytic fillets extend beyond the tessellated
                        // pocket used by stock verification.
                        slot["slot_mesh_reserve_mm"] = roughing["surface_error_mm"].clone();
                        filleted_slots.push(slot);
                    }
                }
            }
        }
        if !regular.is_empty() {
            let mut flat = flat_finish(roughing, &section, level.z, top, &regular);
            if let Some(width) = floor_channel_diameter(&section, level) {
                flat["channel_tool_diameter"] = json!(r(width - 0.06));
            }
            if regular.len() == 1
                && let [slot] = filleted_slots.as_mut_slice()
            {
                replace_slot_floor(slot, &mut flat);
            }
            ops.extend(filleted_slots);
            ops.push(flat);
        }
        for (face, floor, slot) in pockets {
            let mut flat = flat_finish(roughing, &section, level.z, top, &[face]);
            flat["target_key"] = json!(format!("open-pocket-{face}"));
            flat["features"] = json!([floor["feature"]]);
            flat["sharp_pocket"] = floor;
            if let Some(mut slot) = slot {
                replace_slot_floor(&mut slot, &mut flat);
                ops.push(slot);
            }
            ops.push(flat);
        }
    }
    roughing["flat_floor_levels"] = json!(
        levels
            .iter()
            .filter(|level| level.z < top - LEVEL_EPS)
            .map(|level| json!({"z": level.z, "faces": level.faces}))
            .collect::<Vec<_>>()
    );
    ops.extend(
        wall::inner_walls(&section, &levels, thickness)
            .into_iter()
            .map(|mut wall| {
                set_wall_mesh_reserve(&mut wall, &roughing["surface_error_mm"]);
                wall
            }),
    );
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

fn set_wall_mesh_reserve(wall: &mut Value, error: &Value) {
    let curved = wall["wall_bands"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|band| band["profile"].as_array().into_iter().flatten())
        .any(|vertex| vertex[2].as_f64().is_some_and(|bulge| bulge != 0.0));
    if curved {
        wall["wall_mesh_reserve_mm"] = error.clone();
    }
}

/// Drill the bores whose reserved stock meets a recessed finishing surface.
/// The roughing operation still leaves the bore for its dedicated strategy.
pub(super) fn bores_next_to_finishes<'a>(ops: &[Value], holes: &'a [Hole]) -> HashSet<&'a str> {
    let floors: Vec<_> = ops
        .iter()
        .filter(|op| op["kind"] == "flat_finish" && op["top_face"] != true)
        .flat_map(|op| op["flat_levels"].as_array().into_iter().flatten())
        .filter_map(|level| {
            let z = level["z"].as_f64()?;
            let triangles = serde_json::from_value::<Vec<Tri>>(level["triangles"].clone()).ok()?;
            Some((z, triangles))
        })
        .collect();
    holes
        .iter()
        .filter_map(|hole| {
            let centre = (hole.center[0].as_f64()?, hole.center[1].as_f64()?);
            let stages = std::iter::once((hole.diameter, hole.bore_top_z, hole.bottom_z))
                .chain(hole.enlargements.iter().copied());
            stages
                .into_iter()
                .any(|(diameter, top, bottom)| {
                    floors.iter().any(|(z, triangles)| {
                        *z >= bottom - LEVEL_EPS
                            && *z <= top + LEVEL_EPS
                            && triangles.iter().any(|triangle| {
                                disk_meets(centre, diameter / 2.0 + LEVEL_EPS, triangle)
                            })
                    })
                })
                .then_some(hole.feature.as_str())
        })
        .collect()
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
            let mut spot = json!({
                "kind": "spot", "target_key": format!("spot-{z}-{diameter}"),
                "diameter":diameter, "top_z":z, "depth_z":r(z - depth),
                "centers":hole["centers"], "features":hole["features"],
            });
            if hole["thread"]["optional_thread"] == false {
                spot["thread"] = hole["thread"].clone();
            }
            Some(spot)
        })
        .collect()
}

pub(super) fn default_sample_thread(
    analysis: &Value,
    record: &Value,
    guess: &chipwise_part_insight::ThreadGuess,
) -> Option<&'static str> {
    // The example jobs intentionally thread only their known tap-drill holes.
    // Other diameter-inferred features remain available for explicit selection.
    let (designation, spec) = match analysis["binding"]["source_sha256"].as_str() {
        Some("118a654a7f4e7d6e785a3ad91130f636d32a9db59b8e359142c476f12139bbaf") => {
            ("M5×0.8", "M5")
        }
        Some("00076182e0a5488ab1c2200235d182e58a6e028860585df1d63a591cf0ad5028") => {
            ("M8×1.25", "M8")
        }
        _ => return None,
    };
    (record["bottom"] != "through"
        && guess.basis == chipwise_part_insight::ThreadBasis::TapDrillDiameter
        && guess.designation == designation)
        .then_some(spec)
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
    let section = Section {
        triangles,
        ranges,
        faces,
        frame,
    };
    Ok(boundary(&outer, faces, frame, &frame.rows)?.map(|outline| {
        let mut geometry = json!({
            "kind":"wall_finish",
            "outer":outline,
            "floor_z":r(floor),
            "profile_stock_mm":(surface_error * 1000.).ceil() / 1000.,
            "needs_roughing":true,
            "target_faces":target_faces,
        });
        wall::exterior(&section, &mut geometry, &outer, floor + 0.05, r(floor));
        set_wall_mesh_reserve(&mut geometry, &json!(surface_error));
        geometry
    }))
}

pub(super) fn attach_exterior_wall_band(
    geometry: &mut Value,
    triangles: &[Tri],
    ranges: &[Value],
    faces: &HashMap<u64, &Value>,
    frame: &Frame,
    chain: &[Cut],
    slice_z: f64,
) {
    let section = Section {
        triangles,
        ranges,
        faces,
        frame,
    };
    if let Some(floor) = geometry["floor_z"].as_f64() {
        wall::exterior(&section, geometry, chain, slice_z, floor);
    }
}

/// Find the STEP edges where the selected exterior walls meet the face now up.
/// The lower wall section still defines the cutter boundary for the contour.
pub(super) fn exterior_contour_edges(
    mesh: &Value,
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    profile: &Value,
    top: f64,
) -> Vec<String> {
    let walls = &profile["target_faces"];
    mesh["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(id, edge)| {
            let mut owners = mesh["edge_face_ids"][id].as_array()?.iter();
            let [a, b] = [owners.next()?, owners.next()?];
            if owners.next().is_some() {
                return None;
            }
            let is_up = |owner: &Value| {
                owner
                    .as_u64()
                    .and_then(|id| faces.get(&id))
                    .filter(|face| face["kind"] == "plane")
                    .and_then(|face| v3(&face["direction"]).ok())
                    .is_some_and(|normal| dot(normal, frame.rows[2]) > 1. - AXIS_TOLERANCE)
            };
            if !walls
                .as_array()
                .is_some_and(|walls| walls.contains(a) && is_up(b) || walls.contains(b) && is_up(a))
            {
                return None;
            }
            let points = nums(edge).ok()?;
            (points.len() >= 6
                && points
                    .chunks_exact(3)
                    .all(|p| (frame.point([p[0], p[1], p[2]])[2] - top).abs() <= LEVEL_EPS))
            .then(|| id.to_string())
        })
        .collect()
}
