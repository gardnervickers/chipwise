//! Resolve fixed-axis wall bands from floor boundaries in the setup frame.

use std::collections::BTreeSet;

use chipwise_geom::plane2d::{Contour2, OffsetOptions, OffsetSide, Region2, Seg2};
use serde::Serialize;

use super::*;

const SLICE_ABOVE_FLOOR: f64 = 0.03;
const GEOMETRY_TOLERANCE: f64 = 0.0002;

#[derive(Serialize)]
struct WallBand {
    profile: Vec<[f64; 3]>,
    closed: bool,
    side: &'static str,
    top_z: f64,
    floor_z: f64,
    faces: BTreeSet<usize>,
    draft_mm: f64,
    concave_corner_radius: Option<f64>,
    #[serde(skip)]
    spline: bool,
}

fn z_range(triangles: &[Tri]) -> (f64, f64) {
    triangles
        .iter()
        .flatten()
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
            (lo.min(p[2]), hi.max(p[2]))
        })
}

impl WallBand {
    /// The ordered section keeps material on the left for all wall kinds.
    fn from_chain(
        section: &Section<'_>,
        chain: &[Cut],
        closed: bool,
        slice_z: f64,
        floor_z: f64,
    ) -> Option<Self> {
        let side = if closed && area(chain) < 0.0 {
            "inside"
        } else {
            "outside"
        };
        let mut profile = Vec::new();
        // Rounding either endpoint changes the centre reconstructed from a
        // bulge. Keep cylindrical sections at STEP precision through seams.
        let coordinate: fn(f64) -> f64 = if chain.iter().all(|cut| {
            section
                .faces
                .get(&(cut.2 as u64))
                .is_some_and(|face| face["kind"] == "cylinder")
        }) {
            std::convert::identity
        } else {
            r
        };
        let mut spline = false;
        let mut top_z = floor_z;
        // Normal displacement from the low section, on the clear and material sides.
        let (mut outward, mut inward) = (0.0_f64, 0.0_f64);
        for run in cuts_by_face(chain, closed) {
            let [a, b] = [run[0].0, run.last()?.1];
            let id = run[0].2 as u64;
            let face = section.faces.get(&id)?;
            let triangles = section.face(id)?;
            let (lo, hi) = z_range(triangles);
            let direction = v3(&face["direction"])
                .ok()
                .map(|d| rotate(&section.frame.rows, d));
            let mut end = [r(b.0), r(b.1), 0.0];
            let drift_per_z = match (face["kind"].as_str()?, direction) {
                ("other", _) => {
                    let (bottom, top) = spline_walls::vertical_span(face, section.frame)?;
                    if (lo - bottom).abs() > GEOMETRY_TOLERANCE
                        || (hi - top).abs() > GEOMETRY_TOLERANCE
                        || (lo - floor_z).abs() > GEOMETRY_TOLERANCE
                    {
                        return None;
                    }
                    spline = true;
                    profile.extend(run.iter().map(|&((x, y), _, _)| [x, y, 0.0]));
                    0.0
                }
                ("plane", Some(direction)) if direction[2].abs() < 0.45 => {
                    profile.push([r(a.0), r(a.1), 0.0]);
                    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
                    let right_normal = (direction[0] * dy - direction[1] * dx) / dx.hypot(dy);
                    -direction[2] / right_normal
                }
                (kind @ ("cylinder" | "cone"), Some(direction))
                    if direction[0].hypot(direction[1]) <= 1e-8 =>
                {
                    let centre = section.frame.point(v3(&face["origin"]).ok()?);
                    let radial = |p: V3| (p[0] - centre[0]).hypot(p[1] - centre[1]);
                    let (radius, slope) = if kind == "cylinder" {
                        (f(face, "radius").ok()?, 0.0)
                    } else {
                        // A coaxial cone's vertex radii vary linearly with setup Z.
                        let low = triangles
                            .iter()
                            .flatten()
                            .min_by(|a, b| a[2].total_cmp(&b[2]))?;
                        let high = triangles
                            .iter()
                            .flatten()
                            .max_by(|a, b| a[2].total_cmp(&b[2]))?;
                        let slope = (radial(*high) - radial(*low)) / (hi - lo);
                        (radial(*low) + slope * (slice_z - lo), slope)
                    };
                    if radius <= 0.0 || slope.abs() > 0.5 {
                        return None;
                    }
                    let (vertices, sweep) = arc_vertices(&run, centre, radius, coordinate);
                    profile.extend(vertices);
                    let angle = (b.1 - centre[1]).atan2(b.0 - centre[0]);
                    end = [
                        coordinate(centre[0] + radius * angle.cos()),
                        coordinate(centre[1] + radius * angle.sin()),
                        0.0,
                    ];
                    slope * sweep.signum()
                }
                _ => return None,
            };
            if !drift_per_z.is_finite() {
                return None;
            }
            top_z = top_z.max(hi);
            for z in [floor_z.max(lo), hi] {
                let drift = drift_per_z * (z - slice_z);
                outward = outward.max(drift);
                inward = inward.max(-drift);
            }
            if !closed && b == chain.last()?.1 {
                profile.push(end);
            }
        }

        let contour = Contour2::from_bulges(&profile, closed, GEOMETRY_TOLERANCE).ok()?;
        let corner_radius = concave_corner(&contour);
        let draft_mm = outward + inward;
        // Use the low profile if it already encloses the retained wall. For
        // reverse draft, move the guide onto the clear side by the measured
        // normal displacement. Whole-part collision checks still apply at joins.
        // A larger displacement already exceeds every supported job tolerance.
        let concave_corner_radius = if outward > 1e-8 && draft_mm <= 1.0 {
            let outline = pull_clear(contour, side, outward)?;
            profile = outline.to_bulges();
            corner_radius
                .into_iter()
                .chain(concave_corner(&outline))
                .reduce(f64::min)
        } else {
            corner_radius
        };
        Some(Self {
            profile,
            closed,
            side,
            top_z: r(top_z),
            floor_z,
            faces: chain.iter().map(|cut| cut.2).collect(),
            draft_mm,
            concave_corner_radius,
            spline,
        })
    }
}

fn pull_clear(contour: Contour2, side: &str, offset: f64) -> Option<Contour2> {
    let options = OffsetOptions {
        tolerance_mm: GEOMETRY_TOLERANCE,
    };
    if !contour.is_closed() {
        let contours = contour
            .offset_open_with_options(offset, OffsetSide::Right, options)
            .ok()?;
        let [contour]: [Contour2; 1] = contours.try_into().ok()?;
        return Some(contour);
    }
    let sign = if side == "inside" { -1.0 } else { 1.0 };
    let offset = Region2::from_contours(vec![contour], GEOMETRY_TOLERANCE)
        .ok()?
        .offset(sign * offset, options)
        .ok()?;
    let [component] = offset.region.components() else {
        return None;
    };
    if !component.holes.is_empty() {
        return None;
    }
    Some(if side == "inside" {
        component.outer.reversed()
    } else {
        component.outer.clone()
    })
}

fn concave_corner(contour: &Contour2) -> Option<f64> {
    let segments = contour.segments();
    let joins = segments.len() - usize::from(!contour.is_closed());
    for (&before, &after) in segments
        .iter()
        .zip(segments.iter().cycle().skip(1))
        .take(joins)
    {
        let a = before.tangent_at(1.0).ok()?.get();
        let b = after.tangent_at(0.0).ok()?.get();
        // Ignore roundoff at tangent STEP seams.
        if a.perp_dot(b) < -0.001 {
            return Some(0.0);
        }
    }
    segments
        .iter()
        .filter_map(|seg| match seg {
            Seg2::Arc {
                from,
                center,
                ccw: false,
                ..
            } => Some((*from - *center).length()),
            _ => None,
        })
        .reduce(f64::min)
}

fn set_bands(
    geometry: &mut Value,
    bands: &[WallBand],
    width: Option<f64>,
    mesh_error: Option<&Value>,
) {
    geometry["top_z"] = json!(bands.iter().map(|band| band.top_z).reduce(f64::max));
    geometry["target_faces"] = json!(
        bands
            .iter()
            .flat_map(|band| &band.faces)
            .collect::<BTreeSet<_>>()
    );
    let corner = bands
        .iter()
        .filter_map(|band| band.concave_corner_radius)
        .reduce(f64::min);
    geometry["concave_corner_radius"] = json!(corner);
    geometry["max_tool_diameter"] = json!(
        width
            .into_iter()
            .chain(bands.iter().filter_map(open_channel_width))
            .chain(
                corner
                    .filter(|corner| *corner > 0.0)
                    .map(|corner| 2.0 * corner)
            )
            .reduce(f64::min)
    );
    // Keep the fallback bound with its own source band through shoulder
    // merging and rim selection. The final guide can prove a smaller offset.
    geometry["wall_bands"] = Value::Array(
        bands
            .iter()
            .map(|band| {
                let mut record = json!(band);
                if let Some(error) = mesh_error
                    && (band.spline || band.profile.iter().any(|vertex| vertex[2] != 0.0))
                {
                    record["wall_mesh_reserve_mm"] = error.clone();
                }
                record
            })
            .collect(),
    );
}

fn open_channel_width(band: &WallBand) -> Option<f64> {
    if band.closed {
        return None;
    }
    let contour = Contour2::from_bulges(&band.profile, false, GEOMETRY_TOLERANCE).ok()?;
    let segments = contour.segments();
    let [first, .., last] = segments else {
        return None;
    };
    let (&Seg2::Line { from: a, to: b }, &Seg2::Line { from: c, to: d }) = (first, last) else {
        return None;
    };
    let length = a.distance(b);
    let along = (b - a) / length;
    if along.dot((d - c).normalize()) > -0.999_999 {
        return None;
    }
    let lo = (d - a).dot(along);
    let hi = (c - a).dot(along);
    if lo.max(0.0) >= hi.min(length) {
        return None;
    }
    // The section keeps retained material on the left. Opposing runs on
    // the right of the first line bound the cutter at an open pocket mouth.
    let width = -along.perp_dot(c - a);
    (width > 0.06).then_some(width - 0.06)
}

fn chain_faces(chain: &[Cut]) -> BTreeSet<usize> {
    chain.iter().map(|cut| cut.2).collect()
}

fn unresolved(geometry: &mut Value) {
    geometry["refusal"] = json!(
        "The fixed-axis strategy cannot resolve the complete wall band at this floor. Select a supported vertical wall or a surface finishing strategy."
    );
}

pub(super) fn inner_walls(
    section: &Section<'_>,
    levels: &[Level],
    thin_wall: Option<f64>,
    mesh_error: &Value,
) -> Vec<Value> {
    let mut ops = Vec::new();
    for level in levels {
        let slice_z = level.z + SLICE_ABOVE_FLOOR;
        let loops = section.loops(slice_z);
        let parents = parents(&loops);
        for (i, chain) in loops.iter().enumerate() {
            let Some(host_index) = parents[i] else {
                let chain = oriented(chain, true);
                let bands = shoulder_bands(section, &chain, level, slice_z);
                let outline = section.outline(&chain, true);
                let legacy_faces = (outline.is_some()
                    && chain.iter().any(|cut| floor_on_side(cut, level, -1.0))
                    && contained_at_height(section, &chain, level.z + 0.04))
                .then(|| chain_faces(&chain));
                if bands.is_empty() && legacy_faces.is_none() {
                    continue;
                }
                let faces = if bands.is_empty() {
                    legacy_faces.clone().unwrap_or_default()
                } else {
                    bands
                        .iter()
                        .flat_map(|band| band.faces.iter().copied())
                        .collect()
                };
                let mut shoulder = json!({
                    "kind":strategy_targets::OUTSIDE_PROFILE, "target_key":format!("shoulder-{i}-{}",level.z),
                    "outer":outline,"holes":[],"boundaries":"outer",
                    "faces":faces,"floor_z":level.z,"thin_wall_mm":thin_wall,
                });
                // Existing jobs fingerprint the full shoulder slice. Preserve that
                // identity while using only the faces that belong to the riser.
                if let Some(legacy) = legacy_faces.filter(|legacy| *legacy != faces) {
                    shoulder["identity_faces"] = json!(legacy);
                }
                if bands.is_empty() {
                    unresolved(&mut shoulder);
                } else {
                    set_bands(&mut shoulder, &bands, None, Some(mesh_error));
                }
                ops.push(shoulder);
                continue;
            };
            if parents[host_index].is_some() || !adjoins_floor(chain, level, true) {
                continue;
            }
            let chain = oriented(chain, false);
            let pocket = WallBand::from_chain(section, &chain, true, slice_z, level.z);
            let outer = section.outline(&loops[host_index], true);
            let Some(outline) = pocket
                .as_ref()
                .map(|band| band.profile.clone())
                .or_else(|| outer.as_ref().and_then(|_| section.outline(&chain, false)))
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
            let width = islands
                .iter()
                .map(|(_, island)| loop_separation(&chain, island))
                .fold(span, f64::min)
                - 0.06;
            if width <= 0.0 {
                continue;
            }
            let mut island_outlines = Vec::new();
            for (j, island) in islands {
                let island = oriented(island, true);
                let band = adjoins_floor(&island, level, false)
                    .then(|| WallBand::from_chain(section, &island, true, slice_z, level.z))
                    .flatten();
                let Some(outline) = band
                    .as_ref()
                    .map(|band| band.profile.clone())
                    .or_else(|| section.outline(&island, true))
                else {
                    continue;
                };
                island_outlines.push(outline.clone());
                let mut target = json!({
                    "kind":strategy_targets::OUTSIDE_PROFILE, "target_key":format!("island-{j}-{}",level.z),
                    "outer":outline,"holes":[],"boundaries":"outer","faces":chain_faces(&island),
                    "floor_z":level.z,"thin_wall_mm":thin_wall,
                });
                if let Some(band) = band {
                    set_bands(&mut target, &[band], Some(width), Some(mesh_error));
                    if let Some(host) = &pocket {
                        target["island_pocket"] = json!(host.profile);
                        if let Some(radius) = host.concave_corner_radius.filter(|r| *r > 0.0) {
                            target["pocket_tool_diameter"] = json!(2.0 * radius - 0.06);
                        }
                    }
                } else {
                    unresolved(&mut target);
                }
                ops.push(target);
            }
            let mut target = json!({
                "kind":strategy_targets::OUTSIDE_PROFILE, "target_key":format!("wall-{i}-{}",level.z),
                "outer":outer, "holes":[outline],
                "boundaries":"holes", "faces":chain_faces(&chain), "floor_z":level.z,
                "thin_wall_mm":thin_wall,
            });
            if !island_outlines.is_empty() {
                target["islands"] = json!(island_outlines);
            }
            if let Some(pocket) = pocket {
                set_bands(&mut target, &[pocket], Some(width), Some(mesh_error));
            } else {
                unresolved(&mut target);
            }
            ops.push(target);
        }
    }
    merge_shoulders(ops)
}

/// One stepped-shoulder finish per riser and floor. A section can meet the
/// same riser in two separate loops, such as on both sides of a slot; their
/// bands are one finish, and the operation is known by its faces.
fn merge_shoulders(ops: Vec<Value>) -> Vec<Value> {
    let mut merged: Vec<Value> = Vec::with_capacity(ops.len());
    for op in ops {
        let shoulder = |op: &Value| {
            op["target_key"]
                .as_str()
                .is_some_and(|key| key.starts_with("shoulder-"))
        };
        let same = merged.iter_mut().find(|other| {
            shoulder(other)
                && shoulder(&op)
                && other["faces"] == op["faces"]
                && other["floor_z"] == op["floor_z"]
        });
        let Some(first) = same else {
            merged.push(op);
            continue;
        };
        if first.get("refusal").is_some() {
            *first = op;
            continue;
        }
        if op.get("refusal").is_some() {
            continue;
        }
        let mut bands = first["wall_bands"].as_array().cloned().unwrap_or_default();
        bands.extend(op["wall_bands"].as_array().into_iter().flatten().cloned());
        first["wall_bands"] = json!(bands);
        first["top_z"] = json!(
            [&first["top_z"], &op["top_z"]]
                .into_iter()
                .filter_map(Value::as_f64)
                .reduce(f64::max)
        );
        for key in ["concave_corner_radius", "max_tool_diameter"] {
            if let Some(value) = [&first[key], &op[key]]
                .into_iter()
                .filter_map(Value::as_f64)
                .reduce(f64::min)
            {
                first[key] = json!(value);
            }
        }
    }
    merged
}

fn oriented(chain: &[Cut], ccw: bool) -> std::borrow::Cow<'_, [Cut]> {
    if (area(chain) > 0.0) == ccw {
        std::borrow::Cow::Borrowed(chain)
    } else {
        std::borrow::Cow::Owned(reversed(chain))
    }
}

fn shoulder_bands(
    section: &Section<'_>,
    chain: &[Cut],
    level: &Level,
    slice_z: f64,
) -> Vec<WallBand> {
    let mut floors = HashMap::new();
    let mut reaches_floor = |cut: &Cut| {
        let wall_bottom = *floors.entry(cut.2).or_insert_with(|| {
            section
                .face(cut.2 as u64)
                .map_or(f64::NEG_INFINITY, |tris| z_range(tris).0)
        });
        // The outside profile continues below the shoulder and must be excluded.
        wall_bottom >= level.z - LEVEL_EPS && floor_on_side(cut, level, -1.0)
    };
    let wanted: Vec<_> = chain.iter().map(&mut reaches_floor).collect();
    selected_bands(section, chain, &wanted, slice_z, level.z)
}

fn selected_bands(
    section: &Section<'_>,
    chain: &[Cut],
    wanted: &[bool],
    slice_z: f64,
    floor: f64,
) -> Vec<WallBand> {
    let Some(gap) = wanted.iter().position(|wanted| !wanted) else {
        return WallBand::from_chain(section, chain, true, slice_z, floor)
            .into_iter()
            .collect();
    };
    let mut bands = Vec::new();
    let mut run = Vec::new();
    for i in 1..=chain.len() {
        let at = (gap + i) % chain.len();
        if wanted[at] {
            run.push(chain[at]);
        } else if !run.is_empty() {
            bands.extend(WallBand::from_chain(section, &run, false, slice_z, floor));
            run.clear();
        }
    }
    bands
}

/// Automatic wall discovery reserves hole floors for axial processes. For
/// explicit seat picks run the same inside-wall qualification on those
/// shoulder levels, even in a setup that has no roughing operation.
pub(crate) fn picked_counterbore_walls(
    part: &crate::Part,
    setup: &Value,
    seats: &[(BTreeSet<usize>, f64, f64)],
) -> Result<Vec<Value>, String> {
    if seats.is_empty() || truthy(part.mesh.get("missing")) {
        return Ok(vec![]);
    }
    with_section(part, setup, None, |section| {
        // Enclosed seats have their own shoulders. The vise's side-grip
        // plane limits the exterior profile, not the inside of a bore.
        // Keep fixture clearance on the tool assembly and linked moves.
        let mut levels = section.levels(section.frame.stock.0[2], &[], &[]);
        levels.retain(|level| seats.iter().any(|(_, floor, _)| *floor == level.z));
        let error = surface_error(&part.mesh, section.faces, f(&part.mesh, "deflection_mm")?)?;
        let reserve = json!((error * 1e4).ceil() / 1e4);
        let mut walls = inner_walls(section, &levels, None, &reserve);
        walls.retain(|wall| {
            let band = &wall["wall_bands"][0];
            band["closed"] == true
                && band["side"] == "inside"
                && seats.iter().any(|(members, floor, top)| {
                    band["floor_z"] == *floor
                        && band["top_z"] == *top
                        && band["faces"] == json!(members)
                })
        });
        Ok(walls)
    })?
}

/// A wall ending at the bottom of the part has no adjacent floor. For
/// explicit picks take only the chosen runs of the outside section. The
/// setup's roughing limit and the vise still bound the depth.
pub(crate) fn picked_exterior(
    part: &crate::Part,
    setup: &Value,
    model: &Value,
    picked: &[u64],
) -> Option<Value> {
    let floor = model["floor_z"]
        .as_f64()?
        .max(crate::fixtures::lowest_side_depth(setup).unwrap_or(f64::NEG_INFINITY));
    let frame = setup_frame(setup).ok()?;
    let faces = part.analysis["faces"]
        .as_array()?
        .iter()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    let section = Section {
        triangles: frame.triangles(&mesh_triangles(&part.mesh).ok()?),
        ranges: part.mesh["faces"].as_array()?,
        faces: &faces,
        frame: &frame,
    };
    for &id in picked {
        if z_range(section.face(id)?).0 > floor + LEVEL_EPS {
            return None;
        }
    }
    // The largest closed loop is an exterior, even when its outline
    // includes finger scallops. A through bore is a different loop.
    let slice_z = floor + SLICE_ABOVE_FLOOR;
    let outer = section
        .loops(slice_z)
        .into_iter()
        .max_by(|a, b| area(a).abs().total_cmp(&area(b).abs()))?;
    let chain = oriented(&outer, true);
    let picked: BTreeSet<_> = picked.iter().map(|&id| id as usize).collect();
    let wanted: Vec<_> = chain.iter().map(|cut| picked.contains(&cut.2)).collect();
    let bands = selected_bands(&section, &chain, &wanted, slice_z, floor);
    if bands.is_empty()
        || bands
            .iter()
            .flat_map(|b| b.faces.iter().copied())
            .collect::<BTreeSet<_>>()
            != picked
    {
        return None;
    }
    let mut geometry = json!({"kind":strategy_targets::OUTSIDE_PROFILE, "floor_z": floor});
    set_bands(
        &mut geometry,
        &bands,
        None,
        Some(&model["surface_error_mm"]),
    );
    Some(geometry)
}

pub(super) fn exterior(
    section: &Section<'_>,
    geometry: &mut Value,
    chain: &[Cut],
    slice_z: f64,
    floor: f64,
    mesh_error: Option<&Value>,
) {
    let chain = oriented(chain, true);
    if let Some(band) = WallBand::from_chain(section, &chain, true, slice_z, floor) {
        set_bands(geometry, &[band], None, mesh_error);
    } else {
        unresolved(geometry);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_grid_section_preserves_the_cylinder_across_a_split_and_at_open_ends() {
        let bounds = Bounds {
            min: [0., 0., -5.],
            max: [20., 20., 0.],
        };
        let frame = Frame::new(face_rows("top"), bounds, bounds, bounds, Origin::default());
        let origin = [10.124578, 8.555555, 0.];
        let [x, y, _] = frame.point(origin);
        let radius = 5.123456;
        let data =
            json!({"kind":"cylinder","direction":[0.,0.,1.],"origin":origin,"radius":radius});
        let triangles = [[
            [x + radius, y, -5.],
            [x, y + radius, -5.],
            [x + radius, y, 0.],
        ]];
        let section = Section {
            triangles: &triangles,
            ranges: &[json!([0, 1]), json!([0, 1])],
            faces: &HashMap::from([(0, &data), (1, &data)]),
            frame: &frame,
        };
        let [a, b, c, d] = [
            (x + radius, y),
            (x, y + radius),
            (x - radius, y),
            (x, y - radius),
        ];
        let chain = [(a, b, 0), (b, c, 1), (c, d, 1), (d, a, 0)];
        for (n, closed) in [(3, false), (4, true)] {
            let wall = WallBand::from_chain(&section, &chain[..n], closed, -4.97, -5.).unwrap();
            let profile = Contour2::from_bulges(&wall.profile, closed, 1e-8).unwrap();
            let length = n as f64 * std::f64::consts::FRAC_PI_2 * radius;
            assert!((profile.length() - length).abs() < 1e-9);
            for &seg in profile.segments() {
                let Seg2::Arc {
                    center, from, to, ..
                } = seg
                else {
                    panic!("lost analytic rim")
                };
                assert!(chipwise_trig::hypot(center.x - x, center.y - y) < 1e-9);
                for p in [from, to] {
                    assert!((p.distance(center) - radius).abs() < 1e-9);
                }
            }
        }
    }

    #[test]
    fn spline_wall_requires_matching_setup_and_full_extent_and_retains_mesh_reserve() {
        let bounds = Bounds {
            min: [10., 0., 0.],
            max: [20., 4., 4.],
        };
        let frame = Frame::new(
            [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]],
            bounds,
            bounds,
            bounds,
            Origin::default(),
        );
        let triangles = [[[4., 0., -8.], [0., 4., -8.], [4., 0., -2.]]];
        let chain = [((4., 0.), (2.828, 2.828), 0), ((2.828, 2.828), (0., 4.), 0)];
        let band = |end: V3, floor| {
            let data = json!({"kind":"other","extrusion_span":[[12.,4.,0.],end]});
            let section = Section {
                triangles: &triangles,
                ranges: &[json!([0, 1])],
                faces: &HashMap::from([(0, &data)]),
                frame: &frame,
            };
            WallBand::from_chain(&section, &chain, false, floor + SLICE_ABOVE_FLOOR, floor)
        };
        let wall = band([18., 4., 0.], -8.).unwrap();
        assert_eq!(
            (wall.side, wall.floor_z, wall.top_z, wall.draft_mm),
            ("outside", -8., -2., 0.)
        );
        assert_eq!(wall.profile.len(), 3);
        let mut target = json!({});
        set_bands(&mut target, &[wall], None, Some(&json!(0.01)));
        assert_eq!(target["wall_bands"][0]["wall_mesh_reserve_mm"], 0.01);
        assert!(band([18., 4.00001, 0.], -8.).is_none());
        assert!(band([17., 4., 0.], -8.).is_none());
        assert!(band([18., 4., 0.], -8.01).is_none());
    }

    /// A riser met by two section loops, as on both sides of a slot, is one
    /// finish with both bands; another riser keeps its own.
    #[test]
    fn a_riser_met_by_two_loops_is_one_shoulder_finish() {
        let shoulder = |key: &str, faces: &[u64], band: f64, tool: f64| {
            json!({"kind":strategy_targets::OUTSIDE_PROFILE, "target_key":key, "faces":faces, "floor_z":0.0,
                   "top_z":band, "max_tool_diameter":tool, "wall_bands":[{"top_z":band}]})
        };
        let merged = merge_shoulders(vec![
            shoulder("shoulder-1-0", &[4], 9.0, 12.0),
            shoulder("shoulder-2-0", &[4], 7.0, 8.0),
            shoulder("shoulder-3-0", &[5], 9.0, 12.0),
        ]);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0]["wall_bands"].as_array().unwrap().len(), 2);
        assert_eq!(merged[0]["top_z"], 9.0);
        assert_eq!(merged[0]["max_tool_diameter"], 8.0);
        assert_eq!(merged[1]["faces"], json!([5]));
    }

    #[test]
    fn open_shoulder_excludes_outer_edges_and_uses_the_clear_side_of_draft() {
        let bounds = Bounds {
            min: [0.0, 0.0, -10.0],
            max: [10.0, 10.0, 0.0],
        };
        let frame = Frame::new(face_rows("top"), bounds, bounds, bounds, Origin::default());
        let low = [0.0, 4.0, -4.0];
        let high = [0.0, 4.04, 0.0];
        let triangles = [
            [[0.0, 0.0, -10.0], [10.0, 0.0, -10.0], [10.0, 0.0, 0.0]],
            [[10.0, 0.0, -10.0], [10.0, 4.0, -10.0], [10.0, 4.0, 0.0]],
            [low, [10.0, 4.0, -4.0], [10.0, 4.04, 0.0]],
            [low, [10.0, 4.04, 0.0], high],
            [[0.0, 4.0, -10.0], [0.0, 0.0, -10.0], [0.0, 4.0, 0.0]],
        ];
        let riser = json!({"kind":"plane","direction":[0.0,1.0,-0.01]});
        let ranges = [json!([0, 1]), json!([1, 1]), json!([2, 2]), json!([4, 1])];
        let section = Section {
            triangles: &triangles,
            ranges: &ranges,
            faces: &HashMap::from([(2, &riser)]),
            frame: &frame,
        };
        let level = Level {
            z: -4.0,
            faces: vec![4],
            triangles: vec![
                [low, [10.0, 4.0, -4.0], [10.0, 10.0, -4.0]],
                [low, [10.0, 10.0, -4.0], [0.0, 10.0, -4.0]],
            ],
        };
        let section_y = 4.0003;
        let chain = [
            ((0.0, 0.0), (10.0, 0.0), 0),
            ((10.0, 0.0), (10.0, section_y), 1),
            ((10.0, section_y), (0.0, section_y), 2),
            ((0.0, section_y), (0.0, 0.0), 3),
        ];
        let bands = shoulder_bands(&section, &chain, &level, -3.97);
        let [band] = bands.as_slice() else {
            panic!("expected one open riser band");
        };
        assert!(!band.closed);
        assert_eq!(band.side, "outside");
        assert_eq!(band.faces, BTreeSet::from([2]));
        assert_eq!((band.top_z, band.floor_z), (0.0, -4.0));
        assert!((band.draft_mm - 0.04).abs() < 1e-8);
        assert!(band.profile.iter().all(|p| (p[1] - 4.04).abs() < 1e-8));
        assert_eq!(band.concave_corner_radius, None);
    }

    #[test]
    fn corner_limits_follow_the_material_side() {
        let closed = |vertices: &[[f64; 3]]| {
            Contour2::from_bulges(vertices, true, GEOMETRY_TOLERANCE).unwrap()
        };
        let square = closed(&[
            [0.0, 0.0, 0.0],
            [0.0, 4.0, 0.0],
            [4.0, 4.0, 0.0],
            [4.0, 0.0, 0.0],
        ]);
        let circle = closed(&[[3.0, 0.0, -1.0], [-3.0, 0.0, -1.0]]);
        assert_eq!(concave_corner(&square), Some(0.0));
        assert_eq!(concave_corner(&circle), Some(3.0));
        assert_eq!(concave_corner(&square.reversed()), None);
        assert_eq!(concave_corner(&circle.reversed()), None);
    }
}
