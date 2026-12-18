//! Geometry for operation suggestions. Coordinates are in the setup's work frame.

use super::*;
use std::collections::HashSet;

mod chamfer;
mod wall;
pub(crate) use chamfer::chamfer_edge_data;
pub(crate) use wall::{picked_counterbore_walls, picked_exterior};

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
        self.face_in(self.triangles, id)
    }

    fn face_in<'t>(&self, triangles: &'t [Tri], id: u64) -> Option<&'t [Tri]> {
        let range = self.ranges.get(id as usize)?;
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        triangles.get(start..start + count)
    }

    fn levels(&self, floor: f64, holes: &[Hole], slots: &[Value]) -> Vec<Level> {
        self.floors(floor, holes, slots).0
    }

    /// The flats facing the tool down to `floor`, without the floors of
    /// `holes` and `slots`, and apart from them the floors of `holes`.
    fn floors(&self, floor: f64, holes: &[Hole], slots: &[Value]) -> (Vec<Level>, Vec<Level>) {
        let (mut horizontal, mut hole_floors) = (Vec::new(), Vec::new());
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
                    .any(|p| (p[2] - z).abs() > FLAT_SPREAD_MM)
                || slot_floor(triangles, z, slots)
            {
                continue;
            }
            if hole_floor(triangles, z, holes) {
                hole_floors.push((r(z), id, triangles));
            } else {
                horizontal.push((r(z), id, triangles));
            }
        }
        (by_height(horizontal), by_height(hole_floors))
    }
}

/// Faces grouped into levels by height, highest first.
fn by_height(mut horizontal: Vec<(f64, u64, &[Tri])>) -> Vec<Level> {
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

/// Reconstruct a section in the operation frame. A face restriction limits
/// floor candidates only. Enclosure and collision geometry need the whole part.
fn with_section<T>(
    part: &crate::Part,
    setup: &Value,
    picked: Option<&HashSet<u64>>,
    run: impl FnOnce(&Section<'_>) -> T,
) -> Result<T, String> {
    let frame = setup_frame(setup)?;
    let triangles = mesh_triangles(&part.mesh)?;
    let faces = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .filter(|(id, _)| picked.is_none_or(|ids| ids.contains(id)))
        .collect();
    let section = Section {
        triangles: frame.triangles(&triangles),
        ranges: part.mesh["faces"]
            .as_array()
            .ok_or("Missing mesh face ranges")?,
        faces: &faces,
        frame: &frame,
    };
    Ok(run(&section))
}

/// Whole-blank roughing in an oriented operation has no facing, hole or
/// slot pass reserved in that chart. Include the highest flat too.
pub fn indexed_roughing_floors(
    part: &crate::Part,
    setup: &Value,
    floor: f64,
) -> Result<Vec<chipwise_ops_prismatic::adaptive::PlanarFloor>, String> {
    with_section(part, setup, None, |section| {
        section
            .levels(floor, &[], &[])
            .into_iter()
            .map(|level| chipwise_ops_prismatic::adaptive::PlanarFloor {
                z: level.z,
                faces: level
                    .faces
                    .into_iter()
                    .map(|face| chipwise_geom::FaceId(face as u32))
                    .collect(),
            })
            .collect()
    })
}

/// Explicit picks can name planar bottoms and seats that the setup reserves
/// for other processes. Apply the same setup depth, stock and plane tests as
/// ordinary flats, without excluding a face because it belongs to a feature.
pub(crate) fn picked_flats(
    part: &crate::Part,
    setup: &Value,
    model: &Value,
    picked: &HashSet<u64>,
) -> Result<Vec<Value>, String> {
    let floor = model["floor_z"].as_f64().ok_or("Missing setup floor")?;
    with_section(part, setup, Some(picked), |section| {
        let top = section
            .triangles
            .iter()
            .flatten()
            .map(|p| p[2])
            .fold(f64::MIN, f64::max);
        section
            .levels(floor, &[], &[])
            .into_iter()
            .filter(|level| level.z < section.frame.stock.1[2] - LEVEL_EPS)
            .map(|level| regular_flat(model, section, &level, top, &level.faces))
            .collect()
    })
}

/// How far a plane's mesh vertices may stand from its level and still be
/// a floor. Mesh positions are stored to 0.1 µm per coordinate, so a plane
/// tilted to a frame, such as a 30° face seen from its own index, spreads
/// by more than that alone (0.12 µm on `angled-hole.step`).
const FLAT_SPREAD_MM: f64 = 0.0005;

fn hole_floor(triangles: &[Tri], z: f64, holes: &[Hole]) -> bool {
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
    })
}

fn slot_floor(triangles: &[Tri], z: f64, slots: &[Value]) -> bool {
    slots.iter().any(|slot| {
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

/// How far around a floor patch the part must stand above it. A wall
/// thinner than this less twice [`ENCLOSURE_GAP_MM`] reads as open.
const ENCLOSURE_BAND_MM: f64 = 0.05;
/// Openings narrower than twice this are closed: no cutter passes them.
const ENCLOSURE_GAP_MM: f64 = 0.01;

/// The faces of each separate patch of a floor at `z` that the part walls
/// in, and whether it walls in every patch.
///
/// A patch is walled in when everything within [`ENCLOSURE_BAND_MM`] of
/// it is floor at this level or lies under part surface that rises above
/// the floor without dipping below it, up to an opening narrower than
/// twice [`ENCLOSURE_GAP_MM`]. Walls count through the faces above them
/// and blends of any radius through their own projection. A step down or
/// an opening is open, so a cutter may overhang it. Any construction
/// failure counts as open.
fn floor_enclosure(part: &[Tri], z: f64, faces: &[(u64, &[Tri])]) -> (Vec<Vec<u64>>, bool) {
    use chipwise_geom::{BooleanOp, OffsetOptions, Point2, Region2};
    let options = OffsetOptions {
        tolerance_mm: 0.005,
    };
    let flat = |triangle: &Tri| triangle.map(|[x, y, _]| Point2::new(x, y));
    let open = (Vec::new(), false);
    let footprint: Vec<_> = faces.iter().flat_map(|(_, t)| t.iter().map(flat)).collect();
    let Ok(floor) = Region2::union_triangles(&footprint, options) else {
        return open;
    };
    if floor.components().is_empty() {
        return open;
    }
    let near = floor
        .bounds()
        .expanded(ENCLOSURE_BAND_MM + ENCLOSURE_GAP_MM + 0.1);
    let raised: Vec<_> = part
        .iter()
        .filter(|triangle| {
            let [low, high] = triangle
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], p| {
                    [lo.min(p[2]), hi.max(p[2])]
                });
            low >= z - LEVEL_EPS && high > z + 2.0 * FLAT_SPREAD_MM
        })
        .map(flat)
        .filter(|t| {
            let bounds = chipwise_geom::Aabb2::from_points(t.iter().copied());
            bounds.intersects(&near)
        })
        .collect();
    let covered = match Region2::union_triangles(&raised, options)
        .and_then(|raised| raised.offset(ENCLOSURE_GAP_MM, options))
    {
        Ok(covered) => covered.region,
        Err(_) => return open,
    };
    // A face belongs to the patch clearly holding one of its triangles.
    let mut patches = vec![Vec::new(); floor.components().len()];
    for (face, triangles) in faces {
        let Some(patch) = triangles.iter().map(flat).find_map(|[a, b, c]| {
            let centroid = Point2::new((a.x + b.x + c.x) / 3., (a.y + b.y + c.y) / 3.);
            floor.interior_component(centroid, 0.0)
        }) else {
            return open;
        };
        patches[patch].push(*face);
    }
    let walled = |component: &chipwise_geom::Component2| -> Result<bool, chipwise_geom::plane2d::Plane2dError> {
        let patch = Region2::from_contours(
            std::iter::once(&component.outer)
                .chain(&component.holes)
                .cloned()
                .collect(),
            options.tolerance_mm,
        )?;
        let band = patch
            .offset(ENCLOSURE_BAND_MM, options)?
            .region
            .boolean(&floor, BooleanOp::Difference, options)?
            .region;
        let exposed = band.boolean(&covered, BooleanOp::Difference, options)?.region;
        Ok(exposed
            .offset(-ENCLOSURE_GAP_MM, options)?
            .region
            .components()
            .is_empty())
    };
    let mut enclosed = Vec::new();
    let mut all = true;
    for (component, faces) in floor.components().iter().zip(patches) {
        if walled(component).unwrap_or(false) {
            enclosed.push(faces);
        } else {
            all = false;
        }
    }
    (enclosed, all)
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
        "kind": strategy_targets::OUTSIDE_PROFILE, "target_key": "outside", "outer": outer, "holes": [],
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
    model: &[Tri],
    model_bounds: &OnceCell<(V3, V3)>,
    level: &Level,
    face: u64,
) -> Option<SlotPocket> {
    // A rectangular blind slot is the same shape as an open pocket with
    // sharp corners; the recogniser only reports it in other terms.
    let blind_slot;
    let record = if feature["family"] == "rectangular_blind_slots" {
        blind_slot = blind_slot_as_pocket(&feature["record"])?;
        &blind_slot
    } else if feature["family"] == "pockets" {
        &feature["record"]
    } else {
        return None;
    };
    if !record["end_radius"].is_null() {
        return None;
    }
    let axis = |key: &str| ["x", "y", "z"].iter().position(|a| record[key] == *a);
    let (w, l) = (axis("width_axis")?, axis("long_axis")?);
    if w == l {
        return None;
    }
    let d = 3 - w - l;
    if section.frame.rows[2][d] * record["open_sign"].as_f64()? < 1. - AXIS_TOLERANCE {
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
    // The recognizer measures length, width and open ends in model axes.
    // A roll in the work plane changes the bounding box of a fillet and
    // does not necessarily align either edge with a work axis.
    let (floor_lo, floor_hi) = bounds(section.face_in(model, face)?.as_flattened());
    let area = section.faces.get(&face)?["area"].as_f64()?;
    let expected_area =
        width * length - (4. - std::f64::consts::PI) * fillet.unwrap_or_default().powi(2);
    if (level.z - corners[0][0][2]).abs() > LEVEL_EPS
        || (area - expected_area).abs() > LEVEL_EPS
        || (floor_lo[l] - along[0]).abs() > LEVEL_EPS
        || (floor_hi[l] - along[1]).abs() > LEVEL_EPS
        || (floor_lo[w] - (width_center - width / 2.)).abs() > LEVEL_EPS
        || (floor_hi[w] - (width_center + width / 2.)).abs() > LEVEL_EPS
    {
        return None;
    }
    let part = model_bounds.get_or_init(|| bounds(model.as_flattened()));
    let closed = match (
        (along[0] - part.0[l]).abs() <= LEVEL_EPS,
        (along[1] - part.1[l]).abs() <= LEVEL_EPS,
        fillet,
    ) {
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
            "kind": strategy_targets::SLOT,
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

/// A rectangular blind slot's record in the terms of a pocket's: its extent
/// along its axis, its centre across it, and its depth range, from its
/// centre and sizes.
fn blind_slot_as_pocket(slot: &Value) -> Option<Value> {
    let axis = |key: &str| ["x", "y", "z"].iter().position(|a| slot[key] == *a);
    let (l, w, d) = (axis("axis")?, axis("width_axis")?, axis("depth_axis")?);
    let at = |axis: usize| slot["at"][axis].as_f64();
    let (length, width, depth) = (
        slot["length"].as_f64()?,
        slot["width"].as_f64()?,
        slot["depth"].as_f64()?,
    );
    Some(json!({
        "width_axis": slot["width_axis"], "long_axis": slot["axis"],
        "width": width, "length": length, "depth": depth,
        "w_center": at(w)?,
        "lo": at(l)? - length / 2., "hi": at(l)? + length / 2.,
        "d_lo": at(d)? - depth / 2., "d_hi": at(d)? + depth / 2.,
        "open_sign": slot["depth_sign"],
        "end_radius": null, "corner_radius": null,
    }))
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
) -> (Vec<Value>, Option<Value>) {
    let Some(ranges) = mesh["faces"].as_array() else {
        return (vec![], None);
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
    let (levels, hole_floors) = section.floors(floor, holes, slots);
    let mut ops = Vec::new();
    let model_bounds = OnceCell::new();
    for level in &levels {
        if level.z >= frame.stock.1[2] - LEVEL_EPS {
            continue;
        }
        let mut regular = Vec::new();
        let mut pockets = Vec::new();
        let mut filleted_slots = Vec::new();
        for &face in &level.faces {
            match features.iter().find_map(|feature| {
                slot_pocket(feature, &section, triangles, &model_bounds, level, face)
            }) {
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
            let mut flat = regular_flat(roughing, &section, level, top, &regular);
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
    let floor_levels = |levels: &[Level]| {
        levels
            .iter()
            .filter(|level| level.z < top - LEVEL_EPS)
            .map(|level| json!({"z": level.z, "faces": level.faces}))
            .collect::<Vec<_>>()
    };
    roughing["flat_floor_levels"] = json!(floor_levels(&levels));
    // The floors of the holes the hole operations finish, for a roughing
    // that clears the holes too.
    roughing["hole_floor_levels"] = json!(floor_levels(&hole_floors));
    ops.extend(wall::inner_walls(
        &section,
        &levels,
        thickness,
        &roughing["surface_error_mm"],
    ));
    // Keep the stock outline separate from the pocket and shoulder contours.
    // Only the outline is deferred until the other operations have run.
    let outside = primary.then(|| profile(&section, part, floor)).flatten();
    (ops, outside)
}

fn regular_flat(
    roughing: &Value,
    section: &Section<'_>,
    level: &Level,
    top: f64,
    faces: &[u64],
) -> Value {
    let mut flat = flat_finish(roughing, section, level.z, top, faces);
    if let Some(width) = floor_channel_diameter(section, level) {
        flat["channel_tool_diameter"] = json!(r(width - 0.06));
    }
    flat
}

fn flat_finish(roughing: &Value, section: &Section<'_>, z: f64, top: f64, faces: &[u64]) -> Value {
    let mut flat = roughing.clone();
    flat["kind"] = json!(strategy_targets::FLAT_FINISH);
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
    let floor: Vec<_> = faces
        .iter()
        .filter_map(|&face| Some((face, section.face(face)?)))
        .collect();
    let (enclosed_patches, enclosed) = floor_enclosure(section.triangles, z, &floor);
    flat["flat_levels"] = json!([{
        "z": z, "faces": faces, "triangles": triangles, "triangles_by_face": triangles_by_face,
        "enclosed": enclosed, "enclosed_patches": enclosed_patches,
    }]);
    flat["faces"] = json!(faces);
    flat["target_faces"] = json!(faces);
    flat.as_object_mut().unwrap().remove("target_features");
    flat["top_z"] = json!(z);
    flat["top_face"] = json!((z - top).abs() <= LEVEL_EPS);
    flat
}

pub(super) fn is_recessed_floor(op: &Value) -> bool {
    crate::spec::OpKind::of(&op["kind"]).is_some_and(strategy_targets::owns_flat_faces)
        && op["top_face"] != true
}

/// Drill the bores whose reserved stock meets a recessed finishing surface.
/// The roughing operation still leaves the bore for its dedicated strategy.
pub(super) fn bores_next_to_finishes<'a>(ops: &[Value], holes: &'a [Hole]) -> HashSet<&'a str> {
    let floors: Vec<_> = ops
        .iter()
        .filter(|op| is_recessed_floor(op))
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
            // A countersink seat is spotted whole from its rim. Otherwise the
            // pilot's mouth is the seat floor in a stepped hole.
            let seat = &hole["seat"];
            let z = seat["top_z"]
                .as_f64()
                .or_else(|| hole["bore_top_z"].as_f64())
                .or_else(|| hole["top_z"].as_f64())?;
            let diameter = seat["diameter"]
                .as_f64()
                .or_else(|| hole["diameter"].as_f64())?;
            let depth = match seat["included_angle"].as_f64() {
                Some(angle) => diameter / 2. / chipwise_trig::tan(angle.to_radians() / 2.),
                None => (diameter * 0.1).clamp(0.1, 0.8),
            };
            let mut spot = json!({
                "kind": strategy_targets::SPOT, "target_key": format!("spot-{z}-{diameter}"),
                "diameter":diameter, "top_z":z, "depth_z":r(z - depth),
                "centers":hole["centers"], "features":hole["features"],
            });
            if seat.is_object() {
                spot["included_angle"] = seat["included_angle"].clone();
            }
            if hole["thread"]["optional_thread"] == false {
                spot["thread"] = hole["thread"].clone();
            }
            Some(spot)
        })
        .collect()
}

/// A stock outline and its finishing pass have independent qualifications.
/// An indexed profile only needs the outline.
pub(super) struct Exterior {
    pub outline: Value,
    pub wall: Value,
}

/// Recognize a bottom silhouette enclosed by its vertical outline.
pub(super) fn outer_wall_target(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    faces: &HashMap<u64, &Value>,
    floor: f64,
    surface_error: f64,
) -> Result<Option<Exterior>, String> {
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
    // The outline must be convex, within the mesh error, so that no triangle
    // crossing a wall can pass a vertices-only test; then every vertex must
    // lie inside it or within the mesh error of it. The convexity test
    // allows the mesh error: a section through faces joined at a seam can
    // wobble by a chord's sagitta.
    let margin = surface_error + 0.002;
    let points: Vec<(f64, f64)> = outer.iter().map(|cut| cut.0).collect();
    let perimeter: f64 = outer
        .iter()
        .map(|&(a, b, _)| (b.0 - a.0).hypot(b.1 - a.1))
        .sum();
    if convex_hull_area(&points) - area(&outer).abs() / 2. > perimeter * margin {
        return Ok(None);
    }
    let outside = |point: (f64, f64)| {
        !contains(&outer, point)
            && outer
                .iter()
                .all(|&(a, b, _)| segment_distance(point, a, b) > margin)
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
        let mut outline = json!({
            "kind":strategy_targets::OUTSIDE_PROFILE,
            "outer":outline,
            "floor_z":r(floor),
            "profile_stock_mm":(surface_error * 1000.).ceil() / 1000.,
            "needs_roughing":true,
            "target_faces":target_faces,
        });
        let mut wall = outline.clone();
        wall::exterior(
            &section,
            &mut wall,
            &outer,
            floor + 0.05,
            r(floor),
            Some(&json!(surface_error)),
        );
        if let Some(top) = wall.get("top_z") {
            outline["top_z"] = top.clone();
        }
        Exterior { outline, wall }
    }))
}

/// Area of the convex hull of `points` (Andrew's monotone chain).
fn convex_hull_area(points: &[(f64, f64)]) -> f64 {
    let mut sorted = points.to_vec();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    sorted.dedup();
    if sorted.len() < 3 {
        return 0.;
    }
    let turn = |o: (f64, f64), a: (f64, f64), b: (f64, f64)| {
        (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0)
    };
    let mut hull: Vec<(f64, f64)> = Vec::new();
    for pass in [false, true] {
        let start = hull.len();
        let points: Box<dyn Iterator<Item = &(f64, f64)>> = if pass {
            Box::new(sorted.iter().rev())
        } else {
            Box::new(sorted.iter())
        };
        for &p in points {
            while hull.len() >= start + 2
                && turn(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.
            {
                hull.pop();
            }
            hull.push(p);
        }
        hull.pop();
    }
    let n = hull.len();
    (0..n)
        .map(|i| {
            let (a, b) = (hull[i], hull[(i + 1) % n]);
            a.0 * b.1 - b.0 * a.1
        })
        .sum::<f64>()
        .abs()
        / 2.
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
        wall::exterior(&section, geometry, chain, slice_z, floor, None);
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

#[cfg(test)]
mod blind_slot_tests {
    use super::*;

    /// A 12 mm slot, 28 mm long and 11 mm deep, centred at X-6, Y0, Z10.5
    /// and open upward, reads as a pocket from X-20 to X8 and Z5 to Z16.
    #[test]
    fn a_rectangular_blind_slot_reads_as_a_sharp_cornered_pocket() {
        let slot = json!({
            "axis": "x", "open_sign": -1, "length": 28.0, "width_axis": "y",
            "depth_axis": "z", "depth_sign": 1, "width": 12.0, "depth": 11.0,
            "at": [-6.0, 0.0, 10.5],
        });
        assert_eq!(
            blind_slot_as_pocket(&slot),
            Some(json!({
                "width_axis": "y", "long_axis": "x",
                "width": 12.0, "length": 28.0, "depth": 11.0,
                "w_center": 0.0, "lo": -20.0, "hi": 8.0, "d_lo": 5.0, "d_hi": 16.0,
                "open_sign": 1, "end_radius": null, "corner_radius": null,
            }))
        );
        // Along another axis the same sizes land on the other coordinates.
        let turned = json!({
            "axis": "y", "length": 28.0, "width_axis": "x", "depth_axis": "z",
            "depth_sign": 1, "width": 12.0, "depth": 11.0, "at": [3.0, -6.0, 10.5],
        });
        let pocket = blind_slot_as_pocket(&turned).unwrap();
        assert_eq!(pocket["long_axis"], "y");
        assert_eq!(pocket["w_center"], 3.0);
        assert_eq!(
            (pocket["lo"].as_f64(), pocket["hi"].as_f64()),
            (Some(-20.0), Some(8.0))
        );
        // A record without its centre is not a slot to plan.
        assert_eq!(
            blind_slot_as_pocket(&json!({"axis": "x", "width_axis": "y"})),
            None
        );
    }
}

#[cfg(test)]
mod enclosure_boundary_tests {
    use super::{Tri, floor_enclosure};

    /// A rectangle as two triangles, sloping from `z0` at x0 to `z1` at x1.
    fn quad(x0: f64, y0: f64, x1: f64, y1: f64, z0: f64, z1: f64) -> Vec<Tri> {
        vec![
            [[x0, y0, z0], [x1, y0, z1], [x1, y1, z1]],
            [[x0, y0, z0], [x1, y1, z1], [x0, y1, z0]],
        ]
    }

    fn flat(x0: f64, y0: f64, x1: f64, y1: f64, z: f64) -> Vec<Tri> {
        quad(x0, y0, x1, y1, z, z)
    }

    /// The top of a frame `width` wide at Z5 around a 10 mm floor at Z0,
    /// with its +X side replaced by `east`.
    fn frame(width: f64, east: Vec<Tri>) -> Vec<Tri> {
        let w = width;
        [
            flat(-w, -w, 10. + w, 0., 5.),
            flat(-w, 10., 10. + w, 10. + w, 5.),
            flat(-w, 0., 0., 10., 5.),
            east,
        ]
        .concat()
    }

    fn enclosure(surround: Vec<Tri>) -> (Vec<Vec<u64>>, bool) {
        let floor = flat(0., 0., 10., 10., 0.);
        let part = [floor.clone(), surround].concat();
        floor_enclosure(&part, 0., &[(7, floor.as_slice())])
    }

    #[test]
    fn a_floor_is_walled_in_only_where_the_part_stands_above_it_all_round() {
        let walled = (vec![vec![7]], true);
        let open = (Vec::new(), false);
        // A closed pocket, and walls only 0.2 mm thick above a lower step.
        assert_eq!(enclosure(frame(5., flat(10., 0., 15., 10., 5.))), walled);
        let mut thin = frame(0.2, flat(10., 0., 10.2, 10., 5.));
        thin.extend(flat(-3., -3., 13., -0.2, -3.));
        assert_eq!(enclosure(thin), walled);
        // A blend at the foot of any radius: here rising 0.002 mm over 2 mm.
        let blend = [
            flat(12., 0., 15., 10., 5.),
            quad(10., 0., 12., 10., 0., 0.002),
        ]
        .concat();
        assert_eq!(enclosure(frame(5., blend)), walled);
        // A 0.1 mm opening down to a lower floor, and a step down.
        let slot = [
            flat(10., 0., 15., 5., 5.),
            flat(10., 5.1, 15., 10., 5.),
            flat(10., 5., 15., 5.1, -1.),
        ]
        .concat();
        assert_eq!(enclosure(frame(5., slot)), open);
        assert_eq!(enclosure(frame(5., quad(10., 0., 12., 10., 0., -2.))), open);
        // A wall too thin to cover the band reads as open: the cutter is
        // not held to the patch's span there.
        assert_eq!(enclosure(frame(0.01, flat(10., 0., 10.01, 10., 5.))), open);
        // A seam crack narrower than 0.02 mm in the face above is closed.
        let crack = [flat(10., 0., 15., 5., 5.), flat(10., 5.01, 15., 10., 5.)].concat();
        assert_eq!(enclosure(frame(5., crack)), walled);
    }

    /// Two pockets at one level: the closed one is walled in, the one open
    /// to a step is not, and the level as a whole is not.
    #[test]
    fn each_separate_patch_is_judged_on_its_own() {
        let closed = flat(0., 0., 10., 10., 0.);
        let notched = flat(20., 0., 30., 10., 0.);
        let part = [
            closed.clone(),
            notched.clone(),
            frame(5., flat(10., 0., 15., 10., 5.)),
            flat(15., -5., 35., 0., 5.),
            flat(15., 10., 35., 15., 5.),
            flat(15., 0., 20., 10., 5.),
            flat(30., 0., 35., 10., -2.),
        ]
        .concat();
        let faces = [(1, closed.as_slice()), (2, notched.as_slice())];
        assert_eq!(floor_enclosure(&part, 0., &faces), (vec![vec![1]], false));
    }
}

#[cfg(test)]
mod enclosed_floor_tests {
    /// Each default flat finish's floor as (top face, enclosed).
    fn floors(step: &[u8]) -> Vec<(bool, bool)> {
        let part = crate::analyse_step(step).unwrap();
        let plan = crate::plan::plan(
            &part.analysis,
            Some(&part.mesh),
            &crate::plan::Options {
                setups: vec![crate::Setup::default()],
                ..Default::default()
            },
        )
        .unwrap();
        plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|op| op["kind"] == crate::spec::OpKind::FlatFinish)
            .map(|op| {
                (
                    op["top_face"] == true,
                    op["flat_levels"][0]["enclosed"] == true,
                )
            })
            .collect::<Vec<_>>()
    }

    /// A closed pocket's floor and the two lobes around a boss are walled
    /// in on every side; a step open along the part's edge and the top face
    /// are not, so a cutter may overhang them.
    #[test]
    fn only_floors_walled_in_on_every_side_are_enclosed() {
        let recessed = |floors: Vec<(bool, bool)>| -> Vec<bool> {
            assert!(
                floors
                    .iter()
                    .filter(|(top, _)| *top)
                    .all(|(_, enclosed)| !enclosed)
            );
            floors
                .into_iter()
                .filter(|(top, _)| !top)
                .map(|(_, enclosed)| enclosed)
                .collect()
        };
        for (step, enclosed) in [
            (
                include_bytes!("../../../../cam/fixtures/coupons/pocket.step").as_slice(),
                true,
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/deep-boss-pocket.step").as_slice(),
                true,
            ),
            (
                include_bytes!("../../../../cam/fixtures/coupons/profile.step").as_slice(),
                false,
            ),
        ] {
            let floors = recessed(floors(step));
            assert!(!floors.is_empty());
            assert!(floors.iter().all(|e| *e == enclosed), "{floors:?}");
        }
    }
}

#[cfg(test)]
mod convex_tests {
    use super::convex_hull_area;

    /// A square with a sagitta's wobble on one side has the square's hull;
    /// a notch takes area from the outline but not from the hull.
    #[test]
    fn hull_area_ignores_inner_points() {
        let square = [(0., 0.), (10., 0.), (10., 10.), (0., 10.)];
        assert!((convex_hull_area(&square) - 100.).abs() < 1e-9);
        let wobble = [(0., 0.), (5., 0.005), (10., 0.), (10., 10.), (0., 10.)];
        assert!((convex_hull_area(&wobble) - 100.).abs() < 1e-9);
    }
}
