//! specify-core analysis (+ mesh) -> cam plan: what to cut, per setup, independent of tools and
//! machine. Each setup is the part turned so its tool comes down -Z. By default X0 Y0 is on the
//! minimum corner of the rotated original blank and Z0 is on its top.
use crate::model::{Bounds, Origin, OriginXY, OriginZ, Reference, Setup, Stock};
use crate::projection::{disk_meets, distance_to_triangle, inside, segment_distance};
use crate::spec::OpKind;
use crate::spec::targets::{self as strategy_targets, HOLE_FEATURE_FAMILY};
use crate::{PlanWarning, PlanWarningCode as Code};
use serde_json::{Map, Value, json};
use std::cell::OnceCell;
use std::collections::HashMap;

pub(crate) mod axial;
mod operation_geometry;
pub(crate) mod opposed;
mod picked_holes;
mod prongs;
pub(crate) mod spline_walls;
mod spot;
mod through_exit;
pub use operation_geometry::indexed_roughing_floors;
pub(crate) use operation_geometry::{
    chamfer_edge_data, picked_counterbore_walls, picked_exterior, picked_flats,
    picked_planar_chamfers,
};
pub(crate) use picked_holes::picked_seats;
pub(crate) use prongs::join_prongs;

pub const PLAN_FORMAT: &str = "specify-cam-plan";

type V3 = [f64; 3];
type Rows = [[f64; 3]; 3];
type Tri = [V3; 3];

/// An axis counts as along a setup direction within this (cosine); oblique holes are skipped.
const AXIS_TOLERANCE: f64 = 1e-6;
/// Families made on a lathe.
const TURNED: [&str; 3] = ["turned_bodies", "turned_steps", "face_grooves"];
/// Mesh points this close to a level count as on it (mm).
const LEVEL_EPS: f64 = 0.01;

/// Stock and setup choices.
#[derive(Clone, Debug, serde::Serialize)]
pub struct Options {
    pub margin: f64,
    pub top_stock: f64,
    pub bottom_stock: f64,
    pub skin: f64,
    /// Rough the part again from the opposite side, for pockets that open away from the
    /// rough-from setup. That setup faces off the bottom stock and the web as well.
    pub second_side: bool,
    pub stock: Option<Bounds>,
    pub finish_outer: bool,
    /// Height above the stock bottom where the first side's side cuts stop
    /// (the vise grip and its side clearance), for an opposite-side profile.
    pub second_side_grip: Option<f64>,
    pub setups: Vec<Setup>,
    /// In a setup discovery query, omit candidate setups with no work.
    pub omit_empty_setups: bool,
    /// Use rigid taps for the generated thread operations.
    pub tap_threads: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            margin: 2.,
            top_stock: 1.,
            bottom_stock: 0.,
            skin: 0.5,
            second_side: false,
            stock: None,
            finish_outer: false,
            second_side_grip: None,
            setups: Vec::new(),
            omit_empty_setups: false,
            tap_threads: false,
        }
    }
}

fn dot(a: V3, b: V3) -> f64 {
    let mut sum = 0.;
    for i in 0..3 {
        sum += a[i] * b[i];
    }
    sum
}
fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn scale(a: V3, k: f64) -> V3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn rotate(rows: &Rows, p: V3) -> V3 {
    [dot(rows[0], p), dot(rows[1], p), dot(rows[2], p)]
}
fn unit(v: V3) -> Result<V3, String> {
    let n = dot(v, v).sqrt();
    if n == 0. || !n.is_finite() {
        return Err(format!("axis {} has no direction", show3(v)));
    }
    Ok([v[0] / n, v[1] / n, v[2] / n])
}
/// Rounded for the plan, with no negative zero: the nearest 4-decimal value, as Python's round.
pub(crate) fn r(x: f64) -> f64 {
    format!("{x:.4}").parse::<f64>().unwrap_or(x) + 0.0
}
fn rp(p: V3) -> Value {
    json!([r(p[0]), r(p[1]), r(p[2])])
}
/// A number as messages show it.
pub(crate) fn show(x: f64) -> String {
    format!("{x:?}")
}
fn show3(p: V3) -> String {
    format!("[{}, {}, {}]", show(p[0]), show(p[1]), show(p[2]))
}
#[cfg(test)]
/// Rotation rows of a setup with the named part face toward the tool.
fn face_rows(name: &str) -> Rows {
    crate::model::SetupAxes::facing(name)
        .and_then(|axes| axes.rows().ok())
        .expect("a known part face")
}
fn box_corners(lo: V3, hi: V3) -> [V3; 8] {
    let mut out = [[0.; 3]; 8];
    let mut n = 0;
    for x in [lo[0], hi[0]] {
        for y in [lo[1], hi[1]] {
            for z in [lo[2], hi[2]] {
                out[n] = [x, y, z];
                n += 1;
            }
        }
    }
    out
}

/// Stock bounds and inverse-transform inputs in the primary setup's work frame.
pub struct SetupCoordinates {
    pub rotation: [[f64; 3]; 3],
    pub origin_model: [f64; 3],
    pub stock: Bounds,
}

pub fn setup_coordinates(
    part: Bounds,
    stock: &Stock,
    setup: &Setup,
) -> Result<SetupCoordinates, String> {
    let stock = stock.bounds(part)?;
    let frame = Frame::new(setup.axes.rows()?, stock, stock, part, setup.origin);
    Ok(SetupCoordinates {
        rotation: frame.rows,
        origin_model: frame.origin_model,
        stock: Bounds {
            min: frame.stock.0,
            max: frame.stock.1,
        },
    })
}
pub(crate) fn stock_bounds(stock: Bounds, setup: &Value, to_model: bool) -> Option<Bounds> {
    let origin = serde_json::from_value::<V3>(setup["origin_model"].clone()).ok()?;
    let rotation = serde_json::from_value::<Rows>(setup["rotation"].clone()).ok()?;
    let (min, max) = bounds(&box_corners(stock.min, stock.max).map(|point| {
        if to_model {
            std::array::from_fn(|axis| {
                origin[axis] + (0..3).map(|i| rotation[i][axis] * point[i]).sum::<f64>()
            })
        } else {
            rotate(
                &rotation,
                std::array::from_fn(|axis| point[axis] - origin[axis]),
            )
        }
    }));
    Some(Bounds { min, max })
}

/// The box round the part in a setup's frame; `point` takes a model point
/// into the frame. For a frame square to the model that is the model's box
/// turned. In a tilted frame the box round the turned model box reaches
/// past the part wherever the part does not fill the corners of its box, by
/// millimetres, and a facing to its top stops that far above the part.
/// There the part's own vertices give its extent, as an indexed operation
/// takes the part's top and bottom (`engine/indexed.rs`). The vertices lie
/// on the part's surface, so this is the part as every check knows it, to
/// the mesh's deflection. `vertices` is the mesh's flat position list;
/// without one the turned box stands.
pub(crate) fn part_extent(
    rows: &Rows,
    point: impl Fn(V3) -> V3,
    (lo, hi): (V3, V3),
    vertices: &Value,
) -> (V3, V3) {
    let boxed = bounds(&box_corners(lo, hi).map(&point));
    let square = rows.iter().flatten().all(|v| *v == 0.0 || v.abs() == 1.0);
    let positions: Vec<f64> = vertices
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_f64)
        .collect();
    if square || positions.len() < 9 || positions.len() % 3 != 0 {
        return boxed;
    }
    let turned: Vec<V3> = positions
        .chunks_exact(3)
        .map(|p| point([p[0], p[1], p[2]]))
        .collect();
    let tight = bounds(&turned);
    // The part is never outside the box round its model box.
    (
        std::array::from_fn(|axis| tight.0[axis].max(boxed.0[axis])),
        std::array::from_fn(|axis| tight.1[axis].min(boxed.1[axis])),
    )
}

fn bounds(points: &[V3]) -> (V3, V3) {
    let mut lo = points[0];
    let mut hi = points[0];
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

/// One setup's coordinates: model point -> rotate -> translate to the setup's zero.
struct Frame {
    rows: Rows,
    zeroed_on: &'static str,
    shift: V3,
    stock: (V3, V3),
    origin_model: V3,
    triangles: OnceCell<Vec<Tri>>,
}

impl Frame {
    fn new(
        rows: Rows,
        stock_box: Bounds,
        model_stock: Bounds,
        part: Bounds,
        origin: Origin,
    ) -> Self {
        let rows = &rows;
        let rotated = |b: Bounds| bounds(&box_corners(b.min, b.max).map(|p| rotate(rows, p)));
        let (lo, hi) = rotated(if origin.reference == Reference::Stock {
            model_stock
        } else {
            part
        });
        let mut xy = match origin.xy {
            OriginXY::Center => [(lo[0] + hi[0]) / 2., (lo[1] + hi[1]) / 2.],
            OriginXY::MinMin => [lo[0], lo[1]],
            OriginXY::MaxMin => [hi[0], lo[1]],
            OriginXY::MinMax => [lo[0], hi[1]],
            OriginXY::MaxMax => [hi[0], hi[1]],
        };
        for (i, axis) in [origin.x, origin.y].into_iter().enumerate() {
            if let Some(axis) = axis {
                xy[i] = axis.pick(lo[i], hi[i]);
            }
        }
        // A picked feature's centre, such as a hole's, sets X0 and Y0.
        if let Some(point) = origin.picked {
            let at = rotate(rows, point);
            xy = [at[0], at[1]];
        }
        let (zeroed_on, zero) = if let Some(custom) = origin.custom {
            ("custom", rotate(rows, custom))
        } else {
            let z = match origin.z {
                OriginZ::Top | OriginZ::Custom => hi[2],
                OriginZ::Bottom => lo[2],
                OriginZ::StockTop => rotated(model_stock).1[2],
                OriginZ::PartTop => rotated(part).1[2],
                OriginZ::Center => (lo[2] + hi[2]) / 2.,
            };
            let reference = match origin.z {
                OriginZ::StockTop => "stock",
                OriginZ::PartTop => "part",
                _ if origin.reference == Reference::Stock => "stock",
                _ => "part",
            };
            (reference, [xy[0], xy[1], z])
        };
        let zero = origin.offset.map_or(zero, |offset| add(zero, offset));
        let shift = zero.map(|v| -v);
        let point = |p: V3| add(rotate(rows, p), shift);
        let stock = bounds(&box_corners(stock_box.min, stock_box.max).map(point));
        // The rows are orthonormal, so the inverse is the transpose.
        let back = [-shift[0], -shift[1], -shift[2]];
        let mut origin_model = [0.; 3];
        for j in 0..3 {
            let mut sum = 0.;
            for i in 0..3 {
                sum += rows[i][j] * back[i];
            }
            origin_model[j] = sum;
        }
        Self {
            rows: *rows,
            zeroed_on,
            shift,
            stock,
            origin_model,
            triangles: OnceCell::new(),
        }
    }
    fn point(&self, p: V3) -> V3 {
        add(rotate(&self.rows, p), self.shift)
    }
    fn triangles(&self, mesh: &[Tri]) -> &[Tri] {
        self.triangles
            .get_or_init(|| mesh.iter().map(|t| t.map(|p| self.point(p))).collect())
    }
    fn describe(&self, out: &mut Map<String, Value>) {
        out.insert("zero".into(), json!(self.zeroed_on));
        // A square frame keeps its whole numbers; a tilted one its cosines.
        let rotation: Vec<Vec<Value>> = self
            .rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|v| {
                        if v.fract() == 0. {
                            json!(*v as i64)
                        } else {
                            json!(v)
                        }
                    })
                    .collect()
            })
            .collect();
        out.insert("rotation".into(), json!(rotation));
        out.insert("origin_model".into(), json!(self.origin_model));
        out.insert(
            "stock".into(),
            json!({"min": rp(self.stock.0), "max": rp(self.stock.1)}),
        );
    }
}

fn setup_frame(setup: &Value) -> Result<Frame, String> {
    let rows: Rows =
        serde_json::from_value(setup["rotation"].clone()).map_err(|e| e.to_string())?;
    let origin_model = v3(&setup["origin_model"])?;
    let stock: Bounds =
        serde_json::from_value(setup["stock"].clone()).map_err(|e| e.to_string())?;
    Ok(Frame {
        rows,
        zeroed_on: "custom",
        shift: scale(rotate(&rows, origin_model), -1.0),
        stock: (stock.min, stock.max),
        origin_model,
        triangles: OnceCell::new(),
    })
}

pub(crate) fn indexed_profile(
    part: &crate::Part,
    setup: &Value,
    floor: f64,
) -> Result<Option<Value>, String> {
    let frame = setup_frame(setup)?;
    let faces = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    let mesh = &part.mesh;
    let diagonal = (0..3)
        .map(|i| (part.bbox.max[i] - part.bbox.min[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    let error = surface_error(
        mesh,
        &faces,
        mesh["deflection_mm"].as_f64().unwrap_or(diagonal * 0.001),
    )?;
    operation_geometry::outer_wall_target(
        mesh,
        &mesh_triangles(mesh)?,
        &frame,
        &faces,
        floor,
        error,
    )
    .map(|exterior| exterior.map(|e| e.outline))
}

fn facing_template(frame: &Frame, part_top: f64, faces: &HashMap<u64, &Value>) -> Option<Value> {
    // The blank stands over the part's top here, so this side can be
    // faced, whichever way the setup turns the part.
    (frame.stock.1[2] - part_top > 1e-6).then(|| {
        let mut targets: Vec<_> = faces
            .iter()
            .filter_map(|(id, face)| {
                (face["kind"] == "plane"
                    && rotate(&frame.rows, v3(&face["direction"]).ok()?)[2] > 0.999
                    && (frame.point(v3(&face["centroid"]).ok()?)[2] - part_top).abs() <= LEVEL_EPS)
                    .then_some(*id)
            })
            .collect();
        targets.sort_unstable();
        json!({
            "kind": strategy_targets::FACING, "floor_z": r(part_top), "target_faces": targets
        })
    })
}

/// Resolve an explicit facing request in the operation's setup or index frame.
/// The engine will intersect it with stock carried from earlier operations.
pub(crate) fn authored_facing(part: &crate::Part, setup: &Value) -> Result<Option<Value>, String> {
    let frame = setup_frame(setup)?;
    let top = part_extent(
        &frame.rows,
        |p| frame.point(p),
        (part.bbox.min, part.bbox.max),
        &part.mesh["positions"],
    )
    .1[2];
    let faces = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    Ok(facing_template(&frame, top, &faces))
}

/// Re-section in the operation's chart. A picked edge may refer to a wall,
/// an exterior outline or the model silhouette. Their heights, sides and
/// profiles must come from the same section as the guide.
pub(crate) fn indexed_sections(
    part: &crate::Part,
    setup: &Value,
    kind: OpKind,
) -> Result<Vec<Value>, String> {
    let frame = setup_frame(setup)?;
    let faces = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    let mesh = &part.mesh;
    let all = mesh_triangles(mesh)?;
    let extent = bounds(
        &frame
            .triangles(&all)
            .iter()
            .flatten()
            .copied()
            .collect::<Vec<_>>(),
    );
    let diagonal = (0..3)
        .map(|i| (part.bbox.max[i] - part.bbox.min[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    let error = surface_error(
        mesh,
        &faces,
        mesh["deflection_mm"].as_f64().unwrap_or(diagonal * 0.001),
    )?;
    let floor = extent.0[2];
    let positions: Vec<f64> = nums(&mesh["positions"])?
        .chunks_exact(3)
        .flat_map(|p| frame.point([p[0], p[1], p[2]]).map(r))
        .collect();
    let mut roughing = json!({
        "kind": strategy_targets::ROUGHING,
        "top_z": r(frame.stock.1[2]),
        "floor_z": r(floor),
        "web_mm": 0.0,
        "surface_error_mm": (error * 1e4).ceil() / 1e4,
        "positions": positions,
        "indices": mesh["indices"].clone(),
        "face_ranges": mesh["faces"].clone(),
    });
    let contour = kind == OpKind::OutsideProfile;
    // Never copy a physical setup's slot coordinates into a different
    // cutting plane. Capsule slots and slots proved by floor trims both
    // need to be qualified against this view of the part.
    let features = part.analysis["features"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    let mut slots = Vec::new();
    if kind == OpKind::Slot {
        for feature in capsule_candidates(features) {
            if let Some(slot) = slot_operation(feature, features, &frame, &all, floor)? {
                slots.push(slot);
            }
        }
    }
    let (operations, exterior) = operation_geometry::solids(
        mesh,
        &all,
        &frame,
        &faces,
        extent,
        floor,
        &mut roughing,
        &[],
        &slots,
        if kind == OpKind::Slot { features } else { &[] },
        contour,
    );
    if kind == OpKind::Slot {
        slots.extend(
            operations
                .into_iter()
                .filter(|op| op["kind"] == OpKind::Slot),
        );
        return Ok(slots);
    }
    if contour {
        return Ok(operations
            .into_iter()
            .filter(|op| op["kind"] == OpKind::OutsideProfile)
            .chain(exterior)
            .chain([roughing])
            .collect());
    }
    Ok(operations
        .into_iter()
        .filter(|op| op["kind"] == strategy_targets::FLAT_FINISH)
        .collect())
}

/// Chamfer and deburr templates for the edges a setup document's chart (an
/// operation's index frame) sees, found as the setup's own are.
pub(crate) fn indexed_edges(part: &crate::Part, setup: &Value) -> Result<Vec<Value>, String> {
    let rows: Rows =
        serde_json::from_value(setup["rotation"].clone()).map_err(|e| e.to_string())?;
    let origin_model = v3(&setup["origin_model"])?;
    let stock: Bounds =
        serde_json::from_value(setup["stock"].clone()).map_err(|e| e.to_string())?;
    let frame = Frame {
        rows,
        zeroed_on: "custom",
        shift: scale(rotate(&rows, origin_model), -1.0),
        stock: (stock.min, stock.max),
        origin_model,
        triangles: OnceCell::new(),
    };
    let faces: HashMap<u64, &Value> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    let features = part.analysis["features"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let all = mesh_triangles(&part.mesh)?;
    let mut chamfers =
        operation_geometry::chamfers(&part.mesh, &all, &frame, &faces, &features, &[]);
    // A rim names the hole whose wall it bounds, so picking the hole picks it.
    let walls: Vec<(&str, Vec<u64>)> = features
        .iter()
        .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
        .filter_map(|feature| {
            let walls = feature["faces"]
                .as_array()?
                .iter()
                .filter_map(Value::as_u64);
            Some((feature["id"].as_str()?, walls.collect()))
        })
        .collect();
    for template in &mut chamfers {
        let mut named = Vec::new();
        for path in template["chamfer_paths"]
            .as_array_mut()
            .into_iter()
            .flatten()
        {
            let holes: Vec<&str> = walls
                .iter()
                .filter(|(_, walls)| {
                    path["faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_u64)
                        .any(|face| walls.contains(&face))
                })
                .map(|(id, _)| *id)
                .collect();
            for id in holes {
                if let Some(ids) = path["features"].as_array_mut()
                    && !ids.iter().any(|known| known == id)
                {
                    ids.push(json!(id));
                }
                named.push(id);
            }
        }
        if let Some(ids) = template["features"].as_array_mut() {
            for id in named {
                if !ids.iter().any(|known| known == id) {
                    ids.push(json!(id));
                }
            }
        }
    }
    Ok(chamfers)
}

/// Spot, drill and counterbore templates for the holes whose axis runs down
/// the chart Z of a setup document (an operation's index frame), placed in
/// that chart and marked as authored there. Each names its hole's wall
/// faces, so a face pick selects the hole as it does in a setup.
pub(crate) fn holes_along_axis(part: &crate::Part, setup: &Value) -> Result<Vec<Value>, String> {
    let rows: Rows =
        serde_json::from_value(setup["rotation"].clone()).map_err(|e| e.to_string())?;
    let faces: HashMap<u64, &Value> = part.analysis["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|face| face["id"].as_u64().map(|id| (id, face)))
        .collect();
    let transform = setup_transform(setup)?;
    let mut drills = Vec::new();
    let mut seats = Vec::new();
    let mut warnings = Vec::new();
    let requested = threads(&part.analysis, &mut warnings);
    let mut thread_targets = Vec::new();
    for feature in part.analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
    {
        let Some(id) = feature["id"].as_str() else {
            continue;
        };
        let record = &feature["record"];
        let Some(Entry {
            axis: inward,
            mouth,
            steps,
            ..
        }) = entries(record, requested.get(id), false)?
            .into_iter()
            .find(|entry| dot(rows[2], entry.axis) < AXIS_TOLERANCE - 1.)
        else {
            continue;
        };
        let [x, y, top] = transform(mouth);
        let place = |mut geometry: Value, key: &str| {
            let walls = picked_holes::walls(feature, &faces, &geometry, rows[2]);
            geometry["hole_faces"] = json!({id: walls});
            geometry["features"] = json!([id]);
            geometry["centers"] = json!([[x, y]]);
            geometry["index_chart"] = json!(true);
            geometry["target_key"] = json!(format!("axis-{key}-{id}"));
            geometry
        };
        let mut bore_z = top;
        for (i, (diameter, depth)) in steps.into_iter().enumerate() {
            let key = if i == 0 {
                "cbore".into()
            } else {
                format!("cbore-{i}")
            };
            seats.push(place(
                json!({"kind":strategy_targets::COUNTERBORE_KIND,
                "diameter":diameter,"top_z":bore_z,"floor_z":bore_z-depth}),
                &key,
            ));
            bore_z -= depth;
        }
        let mut drill = place(
            json!({"kind":strategy_targets::HOLES,"diameter":f(record,"diameter")?,
            "top_z":top,"bore_top_z":bore_z,"bottom_z":bore_z-f(record,"depth")?,"bottom":record["bottom"]}),
            "hole",
        );
        if record["bottom"] == "through" {
            drill["exit_clear_mm"] = Value::Null;
        }
        if let Some(thread) = requested.get(id) {
            // Use the same pilot and usable length as a conventional setup,
            // with depths and centres expressed in this operation's chart.
            let mut hole = Hole {
                feature: id.to_owned(),
                center: drill["centers"][0].clone(),
                top_z: f(&drill, "top_z")?,
                bore_top_z: f(&drill, "bore_top_z")?,
                bottom_z: f(&drill, "bottom_z")?,
                tip_limit_z: None,
                diameter: f(&drill, "diameter")?,
                bottom: record["bottom"].as_str().unwrap_or_default().into(),
                exit_clear: None,
                enlargements: Vec::new(),
                csink: false,
                seat: None,
                thread: None,
            };
            attach_thread(&mut hole, Some(thread), &mut warnings);
            if let Some(mut target) = thread_operations(std::slice::from_ref(&hole)).pop() {
                drill["thread"] = hole.thread.unwrap();
                if target["optional_thread"] != true && target["finished_thread_diameter"] == true {
                    drill["diameter"] = target["start_diameter"].clone();
                }
                target["target_key"] = json!(format!("axis-thread-{id}"));
                target["index_chart"] = json!(true);
                target["hole_faces"] = drill["hole_faces"].clone();
                thread_targets.push(target);
            }
        }
        let bore_top = add(mouth, scale(inward, top - bore_z));
        let analysed = part.analysis["features"]
            .as_array()
            .map_or(&[][..], Vec::as_slice);
        if let Some((rim, diameter, angle)) = entry_seat(record, analysed, inward, bore_top) {
            let top_z = f(&drill, "top_z")? + dot(rows[2], add(rim, scale(mouth, -1.)));
            drill["seat"] =
                json!({"top_z": r(top_z), "diameter": r(diameter), "included_angle": angle});
        }
        drills.push(drill);
    }
    let openings = spot::Openings::new(
        Some(&part.mesh),
        &faces,
        part.analysis["features"]
            .as_array()
            .map_or(&[], Vec::as_slice),
        setup_transform(setup)?,
    );
    let mut templates = openings.spots(&drills);
    for (spot, drill) in templates.iter_mut().zip(&drills) {
        for key in ["hole_faces", "index_chart"] {
            spot[key] = drill[key].clone();
        }
        spot["target_key"] = json!(format!(
            "axis-spot-{}",
            drill["features"][0].as_str().unwrap_or("")
        ));
    }
    templates.extend(drills);
    templates.extend(seats);
    templates.extend(thread_targets);
    Ok(templates)
}

fn nums(v: &Value) -> Result<Vec<f64>, String> {
    v.as_array()
        .ok_or("expected a list of numbers")?
        .iter()
        .map(|x| x.as_f64().ok_or_else(|| "expected a number".to_string()))
        .collect()
}
fn v3(v: &Value) -> Result<V3, String> {
    let n = nums(v)?;
    if n.len() != 3 {
        return Err("expected three numbers".into());
    }
    Ok([n[0], n[1], n[2]])
}
fn f(v: &Value, key: &str) -> Result<f64, String> {
    v.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("missing number {key}"))
}
/// Whether a record field says anything: present, and not null, false, empty or zero.
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Number(n)) => n.as_f64() != Some(0.),
    }
}

pub(crate) fn mesh_triangles(mesh: &Value) -> Result<Vec<Tri>, String> {
    let indices = mesh["indices"].as_array().ok_or("mesh has no indices")?;
    indexed_triangles(&mesh["positions"], indices)
}

pub(crate) fn indexed_triangles(positions: &Value, indices: &[Value]) -> Result<Vec<Tri>, String> {
    let positions = nums(positions)?;
    let point = |index: &Value| -> Result<V3, String> {
        let index = index
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
            .and_then(|index| index.checked_mul(3))
            .ok_or("invalid mesh index")?;
        let coords = positions
            .get(index..)
            .and_then(|rest| rest.first_chunk())
            .ok_or("mesh index out of range")?;
        Ok(*coords)
    };
    indices
        .chunks_exact(3)
        .map(|t| Ok([point(&t[0])?, point(&t[1])?, point(&t[2])?]))
        .collect()
}

pub(crate) fn setup_transform(setup: &Value) -> Result<impl Fn(V3) -> V3 + use<>, String> {
    let origin = v3(&setup["origin_model"])?;
    let rotation: Rows =
        serde_json::from_value(setup["rotation"].clone()).map_err(|error| error.to_string())?;
    Ok(move |point| rotate(&rotation, add(point, scale(origin, -1.))))
}

#[doc(hidden)]
pub fn disk_meets_for_test(c: (f64, f64), radius: f64, t: &[[f64; 3]; 3]) -> bool {
    disk_meets(c, radius, t)
}
/// Whether any part material lies above `z` within `radius` of `c` (setup frame).
fn blocked_above(triangles: &[Tri], c: (f64, f64), z: f64, radius: f64) -> bool {
    let radius = radius - LEVEL_EPS;
    triangles
        .iter()
        .any(|t| t[0][2].max(t[1][2]).max(t[2][2]) > z + LEVEL_EPS && disk_meets(c, radius, t))
}
/// How far below `z` the column at `c` is free of part material, or None if nothing is below.
pub(crate) fn clear_below(triangles: &[Tri], c: (f64, f64), z: f64, radius: f64) -> Option<f64> {
    let radius = radius - LEVEL_EPS;
    let mut found: Option<f64> = None;
    for t in triangles {
        if t[0][2].min(t[1][2]).min(t[2][2]) < z - LEVEL_EPS && disk_meets(c, radius, t) {
            let gap = (z - t[0][2].max(t[1][2]).max(t[2][2])).max(0.);
            found = Some(found.map_or(gap, |g| g.min(gap)));
        }
    }
    found
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
/// How far a cylinder face's flat triangles stray from the cylinder: its radius less the closest
/// any triangle comes to the axis.
fn cylinder_error(triangles: &[Tri], face: &Value) -> Result<f64, String> {
    let axis = unit(v3(&face["direction"])?)?;
    let helper = if axis[0].abs() < 0.9 {
        [1., 0., 0.]
    } else {
        [0., 1., 0.]
    };
    let u = unit(cross(axis, helper))?;
    let w = cross(axis, u);
    let origin = v3(&face["origin"])?;
    let radius = f(face, "radius")?;
    let mut worst: f64 = 0.;
    for t in triangles {
        let flat = t.map(|p| {
            let q = add(p, scale(origin, -1.));
            (dot(q, u), dot(q, w))
        });
        worst = worst.max(radius - distance_to_triangle((0., 0.), flat));
    }
    Ok(worst)
}
/// How far a torus face's flat triangles stray from the torus, sampled across each triangle; None
/// if the mesh does not fit a torus of the face's axis and (minor) radius. The analysis does not
/// give the major radius: it is the one the mesh's vertices agree on.
fn torus_error(triangles: &[Tri], face: &Value) -> Result<Option<f64>, String> {
    let axis = unit(v3(&face["direction"])?)?;
    let origin = v3(&face["origin"])?;
    let minor = f(face, "radius")?;
    let polar = |p: V3| {
        let q = add(p, scale(origin, -1.));
        let along = dot(q, axis);
        ((dot(q, q) - along * along).max(0.).sqrt(), along)
    };
    let fits = |major: f64| {
        triangles.iter().flatten().all(|p| {
            let (rho, h) = polar(*p);
            ((rho - major).hypot(h) - minor).abs() <= 1e-3
        })
    };
    let Some(first) = triangles.first().map(|t| polar(t[0])) else {
        return Ok(Some(0.));
    };
    let offset = minor.mul_add(minor, -first.1 * first.1).max(0.).sqrt();
    let Some(major) = [first.0 - offset, first.0 + offset]
        .into_iter()
        .find(|m| fits(*m))
    else {
        return Ok(None);
    };
    const STEPS: usize = 8;
    let mut worst: f64 = 0.;
    for t in triangles {
        for i in 0..=STEPS {
            for j in 0..=STEPS - i {
                let (u, v) = (i as f64 / STEPS as f64, j as f64 / STEPS as f64);
                let w = 1. - u - v;
                let p = [0, 1, 2].map(|k| u * t[0][k] + v * t[1][k] + w * t[2][k]);
                let (rho, h) = polar(p);
                worst = worst.max(((rho - major).hypot(h) - minor).abs());
            }
        }
    }
    Ok(Some(worst))
}

/// How far a cone face's flat triangles stray from the cone, sampled across each triangle; None if
/// its vertices do not lie on one. The analysis gives its axis: the slope is the vertices' own.
fn cone_error(triangles: &[Tri], face: &Value) -> Result<Option<f64>, String> {
    let axis = unit(v3(&face["direction"])?)?;
    let origin = v3(&face["origin"])?;
    let polar = |p: V3| {
        let q = add(p, scale(origin, -1.));
        let along = dot(q, axis);
        ((dot(q, q) - along * along).max(0.).sqrt(), along)
    };
    let points: Vec<(f64, f64)> = triangles.iter().flatten().map(|p| polar(*p)).collect();
    let (Some(low), Some(high)) = (
        points.iter().copied().min_by(|a, b| a.1.total_cmp(&b.1)),
        points.iter().copied().max_by(|a, b| a.1.total_cmp(&b.1)),
    ) else {
        return Ok(Some(0.));
    };
    if high.1 - low.1 < 1e-6 {
        return Ok(None);
    }
    let slope = (high.0 - low.0) / (high.1 - low.1);
    // Distance from the cone's line, in the plane through the axis.
    let off = |p: (f64, f64)| (p.0 - (low.0 + slope * (p.1 - low.1))).abs() / slope.hypot(1.);
    if points.iter().any(|p| off(*p) > 1e-3) {
        return Ok(None);
    }
    const STEPS: usize = 8;
    let mut worst: f64 = 0.;
    for t in triangles {
        for i in 0..=STEPS {
            for j in 0..=STEPS - i {
                let (u, v) = (i as f64 / STEPS as f64, j as f64 / STEPS as f64);
                let w = 1. - u - v;
                worst = worst.max(off(polar(
                    [0, 1, 2].map(|k| u * t[0][k] + v * t[1][k] + w * t[2][k]),
                )));
            }
        }
    }
    Ok(Some(worst))
}

/// The most the mesh strays from the part: none on flat faces, measured on cylinders, tori and cones, and
/// specify-core's chordal bound on other curved faces; plus coordinate rounding.
fn surface_error(
    mesh: &Value,
    faces: &HashMap<u64, &Value>,
    deflection: f64,
) -> Result<f64, String> {
    let triangles = mesh_triangles(mesh)?;
    let mut worst: f64 = 0.;
    let ranges = mesh["faces"].as_array().filter(|a| !a.is_empty());
    for (index, range) in ranges.into_iter().flatten().enumerate() {
        let (start, count) = (
            range[0].as_u64().unwrap_or(0) as usize,
            range[1].as_u64().unwrap_or(0) as usize,
        );
        if count == 0 {
            continue;
        }
        let face = faces.get(&(index as u64));
        let kind = face.and_then(|x| x["kind"].as_str());
        if kind == Some("plane") {
            continue;
        }
        let complete = face.is_some_and(|x| {
            ["direction", "origin", "radius"]
                .iter()
                .all(|k| x.get(*k).is_some())
        });
        if kind == Some("cylinder") && complete {
            worst = worst.max(cylinder_error(
                &triangles[start..start + count],
                face.unwrap(),
            )?);
        } else if kind == Some("cone")
            && ["direction", "origin"]
                .iter()
                .all(|k| face.is_some_and(|x| x.get(*k).is_some()))
        {
            worst = worst.max(
                cone_error(&triangles[start..start + count], face.unwrap())?.unwrap_or(deflection),
            );
        } else if kind == Some("torus") && complete {
            worst = worst.max(
                torus_error(&triangles[start..start + count], face.unwrap())?.unwrap_or(deflection),
            );
        } else {
            worst = worst.max(deflection);
        }
    }
    if ranges.is_none() {
        worst = deflection;
    }
    Ok(worst + coordinate_error())
}

fn coordinate_error() -> f64 {
    1e-4 * 3f64.sqrt()
}

struct Entry {
    axis: V3,
    mouth: V3,
    reversed: bool,
    steps: Vec<(f64, f64)>,
}

/// Entries share the pilot but own separate walls from mouth to shoulder.
/// An explicit pilot can also enter through a smaller plain opening.
fn entries(
    record: &Value,
    thread: Option<&Thread>,
    explicit_pilot: bool,
) -> Result<Vec<Entry>, String> {
    let axis = unit(v3(&record["axis"])?)?;
    let mouth = v3(&record["location"])?;
    let depth = f(record, "depth")?;
    let mut entries = vec![Entry {
        axis,
        mouth,
        reversed: false,
        steps: steps_of(record)?,
    }];
    let full_length = thread
        .and_then(|thread| thread.full_depth)
        .is_none_or(|full| full == 0. || full >= depth - LEVEL_EPS);
    if record["bottom"] == "through" && full_length && !truthy(record.get("exit_obstructions")) {
        if let Some(reverse) = record.get("reverse_entry") {
            entries.push(Entry {
                axis: scale(axis, -1.),
                mouth: v3(&reverse["location"])?,
                reversed: true,
                steps: steps_of(reverse)?,
            });
        } else if (entries[0].steps.is_empty() || explicit_pilot) && !truthy(record.get("csink")) {
            let length = depth + pilot_offset_mm(record)?;
            entries.push(Entry {
                axis: scale(axis, -1.),
                mouth: add(mouth, scale(axis, length)),
                reversed: true,
                steps: vec![],
            });
        }
    }
    Ok(entries)
}

/// The countersink seated on a bore's entry when entering along `axis`: its
/// rim point, rim diameter and included angle. It is the hole record's own
/// countersink, or a coaxial countersink the model recognizes whose cone ends
/// where this bore begins. Either way the rim is the countersink's own
/// location (the hole's location may be the bore below it), and a seat
/// facing the other way belongs to the other entry.
fn entry_seat(
    record: &Value,
    features: &[Value],
    axis: V3,
    bore_top: V3,
) -> Option<(V3, f64, f64)> {
    let bore = record["diameter"].as_f64()?;
    let found = features
        .iter()
        .filter(|feature| feature["family"] == "countersinks")
        .map(|feature| (&feature["record"], false));
    std::iter::once((&record["csink"], true))
        .chain(found)
        .find_map(|(seat, own)| {
            let rim = v3(&seat["location"]).ok()?;
            let along = unit(v3(&seat["axis"]).ok()?).ok()?;
            let meets_bore = || {
                let base = add(rim, scale(along, seat["depth"].as_f64()?));
                let gap = add(base, scale(bore_top, -1.));
                let drill = seat["drill_diameter"].as_f64()?;
                Some(dot(gap, gap).sqrt() < 0.1 && (drill - bore).abs() < 0.05)
            };
            (dot(along, axis) > 1. - AXIS_TOLERANCE && (own || meets_bore() == Some(true)))
                .then_some(())?;
            Some((
                rim,
                seat["major_diameter"].as_f64()?,
                seat["included_angle"].as_f64()?,
            ))
        })
}

/// The enlargements between a hole's opening and its bore, widest (outermost) first.
pub(crate) fn steps_of(record: &Value) -> Result<Vec<(f64, f64)>, String> {
    let mut steps: Vec<&Value> = record
        .get("outer_steps")
        .and_then(Value::as_array)
        .map(|a| a.iter().collect())
        .unwrap_or_default();
    for key in ["cbore", "spotface"] {
        if truthy(record.get(key)) {
            steps.push(&record[key]);
        }
    }
    let mut out = steps
        .iter()
        .map(|s| Ok((f(s, "diameter")?, f(s, "depth")?)))
        .collect::<Result<Vec<_>, String>>()?;
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    Ok(out)
}

/// Distance from the outer opening of a recognized hole to its pilot.
pub fn pilot_offset_mm(record: &Value) -> Result<f64, String> {
    Ok(steps_of(record)?.iter().map(|(_, depth)| depth).sum())
}

struct Hole {
    feature: String,
    center: Value,
    top_z: f64,
    bore_top_z: f64,
    bottom_z: f64,
    tip_limit_z: Option<f64>,
    diameter: f64,
    bottom: String,
    exit_clear: Option<Option<f64>>,
    enlargements: Vec<(f64, f64, f64)>,
    csink: bool,
    /// A countersink seated on the entry: rim level, diameter, included angle.
    seat: Option<(f64, f64, f64)>,
    thread: Option<Value>,
}

/// An authored or inferred internal thread on a hole.
#[derive(Clone)]
pub(crate) struct Thread {
    spec: String,
    pub(crate) designation: String,
    pub(crate) major: f64,
    pub(crate) pitch: f64,
    pub(crate) full_depth: Option<f64>,
    drill: Option<f64>,
    basis: crate::thread_recognition::ThreadBasis,
    confidence: crate::thread_recognition::Confidence,
    hand: Option<crate::thread_recognition::ThreadHand>,
    /// Only a candidate to pick: the hole merely has a tap drill's
    /// diameter. A Specify answer, a thread the STEP authors and a
    /// sample's known tap drill are not optional.
    pub(crate) optional: bool,
}

pub(crate) fn thread_hand(target: &Value) -> Option<crate::thread_recognition::ThreadHand> {
    use crate::thread_recognition::ThreadHand;

    match target.get("hand") {
        Some(Value::String(hand)) if hand == "left" => Some(ThreadHand::Left),
        Some(Value::String(hand)) if hand == "right" && target["left_hand"] != true => {
            Some(ThreadHand::Right)
        }
        // Older targets serialized false for both right and unstated.
        None | Some(Value::Null) if target["left_hand"] == true => Some(ThreadHand::Left),
        None | Some(Value::Null) => None,
        _ => Some(ThreadHand::Conflicting),
    }
}

/// Resolve explicit Specify answers before using STEP annotations or diameter evidence.
pub(crate) fn threads(
    analysis: &Value,
    warnings: &mut Vec<PlanWarning>,
) -> HashMap<String, Thread> {
    use crate::thread_recognition::{
        Confidence, ThreadBasis, ThreadGuess, recognize_thread_diameter, standard_tap_drill,
        thread_size,
    };

    let features: Vec<&Value> = analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .collect();
    let holes: Vec<&&Value> = features
        .iter()
        .filter(|f| f["family"] == HOLE_FEATURE_FAMILY)
        .collect();
    let faces_of = |f: &Value| -> Vec<u64> {
        f["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect()
    };
    let mut found = HashMap::new();
    let mut answered = std::collections::HashSet::<&str>::new();
    for (key, value) in analysis["resume"]["answers"]
        .as_object()
        .into_iter()
        .flatten()
    {
        let Some(target) = key.strip_prefix("hole.function:") else {
            continue;
        };
        let Some(feature) = features.iter().find(|f| f["id"].as_str() == Some(target)) else {
            if value
                .as_str()
                .is_some_and(|value| value.starts_with("tapped:"))
            {
                warnings.push(PlanWarning::feature(
                    Code::TappedSelectionUnmatched,
                    target,
                    "tapped hole selection has no matching feature",
                ));
            }
            continue;
        };
        let own = faces_of(feature);
        let affected = holes.iter().filter(|hole| {
            if feature["family"] == HOLE_FEATURE_FAMILY {
                feature["id"] == hole["id"]
            } else {
                let faces = faces_of(hole);
                feature["members"]
                    .as_array()
                    .is_some_and(|members| members.contains(&hole["id"]))
                    || !faces.is_empty() && faces.iter().all(|face| own.contains(face))
            }
        });
        let affected: Vec<_> = affected.filter_map(|hole| hole["id"].as_str()).collect();
        answered.extend(affected.iter().copied());
        let Some(answer) = value.as_str().and_then(|v| v.strip_prefix("tapped:")) else {
            continue;
        };
        let (spec, full) = answer
            .split_once('@')
            .map_or((answer, None), |(a, b)| (a, Some(b)));
        let Some((major, pitch)) = thread_size(spec) else {
            warnings.push(PlanWarning::feature(
                Code::ThreadSizeUnrecognized,
                target,
                format!("tapped {spec} has no recognized thread size or pitch"),
            ));
            continue;
        };
        let full_depth = match full.filter(|text| !text.is_empty()).map(str::parse::<f64>) {
            None => None,
            Some(Ok(depth)) if depth.is_finite() && depth >= 0. => Some(depth),
            _ => {
                warnings.push(PlanWarning::feature(
                    Code::ThreadDepthUnreadable,
                    target,
                    format!(
                        "tapped '{}' has an unreadable depth; not threaded",
                        value.as_str().unwrap_or("")
                    ),
                ));
                continue;
            }
        };
        let thread = Thread {
            spec: spec.into(),
            designation: spec.replace(['x', 'X'], "×"),
            major,
            pitch,
            full_depth,
            drill: standard_tap_drill(major, pitch),
            basis: ThreadBasis::AuthoredThread,
            confidence: Confidence::High,
            hand: None,
            optional: false,
        };
        for id in affected {
            let mut thread = thread.clone();
            thread.hand = thread_hand(&analysis["recognized_threads"][id]);
            found.insert(id.to_owned(), thread);
        }
    }
    for hole in holes {
        let Some(id) = hole["id"].as_str().filter(|id| !answered.contains(id)) else {
            continue;
        };
        let record = &hole["record"];
        if record["interrupted"] == true {
            continue;
        }
        let guess = analysis["recognized_threads"]
            .get(id)
            .and_then(|guess| serde_json::from_value::<ThreadGuess>(guess.clone()).ok())
            .or_else(|| {
                recognize_thread_diameter(
                    record["diameter"].as_f64()?,
                    record["depth"].as_f64()?,
                    record["bottom"] == "through",
                )
            });
        let Some(guess) = guess else { continue };
        let (Some(major), Some(pitch), Some(depth)) = (
            guess.major_diameter_mm,
            guess.pitch_mm,
            guess.thread_depth_mm,
        ) else {
            if guess.basis == ThreadBasis::AuthoredThread {
                warnings.push(PlanWarning::feature(
                    Code::ThreadDetailsMissing,
                    id,
                    "supply the STEP thread's size, pitch and usable length in Specify",
                ));
            }
            continue;
        };
        found.insert(
            id.to_owned(),
            Thread {
                spec: guess.designation.clone(),
                designation: guess.designation,
                major,
                pitch,
                full_depth: Some(depth),
                drill: guess.tap_drill_diameter_mm,
                basis: guess.basis,
                confidence: guess.confidence,
                hand: thread_hand(&analysis["recognized_threads"][id]),
                optional: guess.basis != ThreadBasis::AuthoredThread,
            },
        );
    }
    found
}

struct Context<'a> {
    frames: &'a HashMap<&'a str, Frame>,
    preferred: &'a [&'a str],
    triangles: Option<&'a [Tri]>,
    mesh: Option<&'a Value>,
    deflection: f64,
    faces: &'a HashMap<u64, &'a Value>,
    part_faces: &'a HashMap<&'a str, f64>,
    all_features: &'a [Value],
}

impl Context<'_> {
    /// The apex of a recognized drill-point cone, proven by its own mesh.
    fn drill_point_z(&self, feature: &Value, frame: &Frame, rim: V3) -> Option<f64> {
        let triangles = self.triangles?;
        let ranges = self.mesh?["faces"].as_array()?;
        feature["faces"]
            .as_array()?
            .iter()
            .filter_map(Value::as_u64)
            .filter(|id| {
                self.faces
                    .get(id)
                    .is_some_and(|face| face["kind"] == "cone")
            })
            .filter_map(|id| {
                let range = ranges.get(id as usize)?;
                let start = range[0].as_u64()? as usize;
                let end = start.checked_add(range[1].as_u64()? as usize)?;
                triangles.get(start..end)
            })
            .flatten()
            .flatten()
            .map(|point| frame.point(*point))
            .filter(|p| (p[0] - rim[0]).hypot(p[1] - rim[1]) < LEVEL_EPS)
            .map(|point| point[2])
            .filter(|z| *z < rim[2] - LEVEL_EPS)
            .max_by(f64::total_cmp)
            .map(|z| (z * 10_000.).ceil() / 10_000.)
    }
}

/// Test the open approach column. Facets on a flared entry can project
/// a chord into the opening even though their trims lie on its rim.
fn blocked_mouth(triangles: &[Tri], at: V3, radius: f64, deflection: f64) -> bool {
    use chipwise_geom::Vec3;
    let center = Vec3::from_array(at);
    triangles.iter().any(|t| {
        t.iter().any(|p| p[2] > at[2] + LEVEL_EPS)
            && crate::projection::bore_intrudes(
                t.map(|p| Vec3::from_array(p) - center),
                LEVEL_EPS,
                f64::INFINITY,
                radius,
                if t.iter().any(|p| (p[2] - at[2]).abs() <= LEVEL_EPS) {
                    deflection
                } else {
                    0.
                },
                |_| false,
            )
    })
}

/// A hole as setup-frame geometry, or why it is skipped.
fn hole_geometry<'a>(
    feature: &Value,
    cx: &Context<'a>,
    thread: Option<&Thread>,
    explicit_pilot: bool,
) -> Result<Result<(&'a str, Hole, Vec<PlanWarning>), String>, String> {
    hole_approach(feature, cx, thread, explicit_pilot, true)
}

fn hole_approach<'a>(
    feature: &Value,
    cx: &Context<'a>,
    thread: Option<&Thread>,
    explicit_pilot: bool,
    check_mouth: bool,
) -> Result<Result<(&'a str, Hole, Vec<PlanWarning>), String>, String> {
    let record = &feature["record"];
    let id = feature["id"].as_str().unwrap_or("").to_string();
    let depth = f(record, "depth")?;
    let diameter = f(record, "diameter")?;
    let mut options = vec![];
    let mut blocked: Vec<&str> = vec![];
    for entry in entries(record, thread, explicit_pilot)? {
        // The first setup whose tool comes down this axis. Setups that face
        // the same way see the same material above the opening.
        let Some(&setup) = cx
            .preferred
            .iter()
            .find(|name| dot(cx.frames[**name].rows[2], entry.axis) < AXIS_TOLERANCE - 1.)
        else {
            continue;
        };
        let widest = entry.steps.iter().map(|s| s.0).fold(diameter, f64::max);
        if check_mouth && let Some(mesh) = cx.triangles {
            let frame = &cx.frames[setup];
            let at = frame.point(entry.mouth);
            if blocked_mouth(frame.triangles(mesh), at, widest / 2., cx.deflection) {
                blocked.push(setup);
                continue;
            }
        }
        options.push((setup, entry));
    }
    if options.is_empty() {
        if !blocked.is_empty() {
            return Ok(Err(format!(
                "part material above its opening from {}: a three-axis tool cannot reach it",
                blocked.join(", ")
            )));
        }
        let axis = v3(&record["axis"])?;
        if unit(axis)?.iter().any(|v| v.abs() > 1. - AXIS_TOLERANCE) {
            return Ok(Err(
                "no setup's tool comes down its axis: add a setup facing it".into(),
            ));
        }
        return Ok(Err(format!(
            "oblique axis [{}, {}, {}]: needs a setup this bridge does not make",
            show(r(axis[0])),
            show(r(axis[1])),
            show(r(axis[2]))
        )));
    }
    let rank = |name: &str| {
        cx.preferred
            .iter()
            .position(|p| *p == name)
            .unwrap_or(usize::MAX)
    };
    let (name, chosen) = options
        .into_iter()
        .min_by_key(|(setup, _)| rank(setup))
        .expect("nonempty approaches");
    let frame = &cx.frames[name];

    // `location` is the axis point at the opening; `diameter`/`depth` describe the narrowest bore,
    // `depth` from the top of that bore to the deep end.
    let mut enlargements = vec![];
    let mut at = chosen.mouth;
    for (step_d, step_depth) in &chosen.steps {
        let floor = add(at, scale(chosen.axis, *step_depth));
        enlargements.push((r(*step_d), r(frame.point(at)[2]), r(frame.point(floor)[2])));
        at = floor;
    }
    let bore_top = at;
    let exit = add(bore_top, scale(chosen.axis, depth));
    let bottom = frame.point(exit);
    let centre = frame.point(chosen.mouth);
    let bottom_kind = record
        .get("bottom")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let tip_limit_z = (bottom_kind == "drill_point")
        .then(|| cx.drill_point_z(feature, frame, bottom))
        .flatten();
    let seat = entry_seat(record, cx.all_features, chosen.axis, bore_top)
        .map(|(rim, diameter, angle)| (r(frame.point(rim)[2]), r(diameter), angle));
    let mut hole = Hole {
        feature: id.clone(),
        center: json!([r(centre[0]), r(centre[1])]),
        top_z: r(centre[2]),
        bore_top_z: r(frame.point(bore_top)[2]),
        bottom_z: r(bottom[2]),
        tip_limit_z,
        diameter: r(diameter),
        bottom: bottom_kind.clone(),
        exit_clear: None,
        enlargements,
        csink: false,
        seat,
        thread: None,
    };
    let mut warnings = vec![];
    if bottom_kind == "through" {
        let part_bottom = cx.part_faces[name];
        let on_face = (bottom[2] - part_bottom).abs() <= LEVEL_EPS;
        let clear = match cx.triangles {
            Some(mesh) => clear_below(
                frame.triangles(mesh),
                (bottom[0], bottom[1]),
                bottom[2],
                diameter / 2.,
            ),
            None => {
                if on_face {
                    None
                } else {
                    Some(0.)
                }
            }
        };
        hole.exit_clear = Some(clear.map(r));
        let obstruction =
            (cx.triangles.is_some() && clear.is_some()) || truthy(record.get("exit_obstructions"));
        if !on_face && (obstruction || !cx.plain_exit(feature, exit, chosen.axis, diameter / 2.)) {
            let message = if obstruction {
                format!(
                    "Part geometry beyond the through hole may limit breakthrough in the {name} setup."
                )
            } else {
                format!(
                    "Check the through-hole exit in the {name} setup. A far-side chamfer, \
                     counterbore or shoulder may need a separate operation."
                )
            };
            warnings.push(
                PlanWarning::feature(Code::ThroughHoleShort, &id, message)
                    .named(Some(format!("Ø{} mm hole", hole.diameter))),
            );
        }
    }
    attach_thread(&mut hole, thread, &mut warnings);
    // A seat with a known size and angle is spotted; any other is not cut.
    hole.csink = truthy(record.get("csink")) && !chosen.reversed && hole.seat.is_none();
    Ok(Ok((name, hole, warnings)))
}

fn attach_thread(hole: &mut Hole, thread: Option<&Thread>, warnings: &mut Vec<PlanWarning>) {
    let id = &hole.feature;
    if let Some(thread) = thread {
        let top = hole.bore_top_z;
        let length = top - hole.bottom_z;
        let full = thread.full_depth.filter(|d| *d > 0.).or_else(|| {
            crate::thread_recognition::inferred_thread_depth(
                length,
                thread.pitch,
                hole.bottom == "through",
            )
        });
        if let Some(full) = full.filter(|full| *full <= length + LEVEL_EPS) {
            let nominal = thread.basis
                == crate::thread_recognition::ThreadBasis::NominalMajorDiameter
                || (hole.diameter - thread.major).abs() <= LEVEL_EPS;
            let pilot = if nominal {
                thread.drill
            } else {
                Some(hole.diameter)
            };
            if let Some(pilot) = pilot.filter(|pilot| *pilot < thread.major) {
                let mut target = json!({
                    "spec": thread.spec,
                    "designation": thread.designation,
                    "major": thread.major,
                    "pitch": thread.pitch,
                    "basis": thread.basis,
                    "confidence": thread.confidence,
                    "start_diameter": pilot,
                    "model_diameter": hole.diameter,
                    "thread_depth_mm": full,
                    "top_z": top,
                    "bottom_z": r(top - full),
                    "pilot_bottom_z": hole.bottom_z,
                    "through": hole.bottom == "through" && (length - full).abs() <= LEVEL_EPS,
                    "finished_thread_diameter": nominal,
                    "optional_thread": thread.optional,
                    "hand": thread.hand,
                });
                if let Some(limit) = hole.tip_limit_z {
                    target["tip_limit_z"] = json!(limit);
                }
                hole.thread = Some(target);
            } else if !thread.optional {
                warnings.push(PlanWarning::feature(
                    Code::ThreadPilotTooLarge,
                    id,
                    format!(
                        "{} needs a pilot smaller than its major diameter",
                        thread.spec
                    ),
                ));
            }
        } else if !thread.optional {
            warnings.push(PlanWarning::feature(
                Code::ThreadTooDeep,
                id,
                format!(
                    "{} thread depth exceeds the available {} mm bore or leaves no usable length",
                    thread.spec,
                    show(r(length))
                ),
            ));
        }
    }
}

/// Holes of one diameter, depth and ending as one operation over their centres, in the order of
/// those values.
fn hole_operations(holes: &[Hole]) -> Vec<Value> {
    struct Group<'a> {
        members: Vec<&'a Hole>,
    }
    let same = |a: &Hole, b: &Hole| {
        a.diameter == b.diameter
            && a.top_z == b.top_z
            && a.bore_top_z == b.bore_top_z
            && a.bottom_z == b.bottom_z
            && a.tip_limit_z == b.tip_limit_z
            && a.bottom == b.bottom
            && a.exit_clear.flatten() == b.exit_clear.flatten()
            && a.seat == b.seat
            && a.thread == b.thread
    };
    let mut groups: Vec<Group> = vec![];
    for h in holes {
        match groups.iter_mut().find(|g| same(g.members[0], h)) {
            Some(g) => g.members.push(h),
            None => groups.push(Group { members: vec![h] }),
        }
    }
    let clear_key = |h: &Hole| h.exit_clear.flatten().unwrap_or(-1e18);
    let tip_key = |h: &Hole| h.tip_limit_z.unwrap_or(f64::NEG_INFINITY);
    groups.sort_by(|a, b| {
        let (x, y) = (a.members[0], b.members[0]);
        x.diameter
            .total_cmp(&y.diameter)
            .then(x.top_z.total_cmp(&y.top_z))
            .then(x.bore_top_z.total_cmp(&y.bore_top_z))
            .then(x.bottom_z.total_cmp(&y.bottom_z))
            .then(tip_key(x).total_cmp(&tip_key(y)))
            .then(x.bottom.cmp(&y.bottom))
            .then(clear_key(x).total_cmp(&clear_key(y)))
    });
    groups
        .iter()
        .map(|g| {
            let h = g.members[0];
            let diameter = h
                .thread
                .as_ref()
                .filter(|thread| {
                    thread["optional_thread"] != true && thread["finished_thread_diameter"] == true
                })
                .and_then(|thread| thread["start_diameter"].as_f64())
                .unwrap_or(h.diameter);
            let mut op = json!({
                "kind": strategy_targets::HOLES, "diameter": diameter, "top_z": h.top_z, "bore_top_z": h.bore_top_z,
                "bottom_z": h.bottom_z, "bottom": h.bottom,
                "centers": g.members.iter().map(|m| m.center.clone()).collect::<Vec<_>>(),
                "features": g.members.iter().map(|m| m.feature.clone()).collect::<Vec<_>>(),
            });
            if h.bottom == "through" {
                op["exit_clear_mm"] = json!(h.exit_clear.flatten());
            }
            if let Some(limit) = h.tip_limit_z {
                op["tip_limit_z"] = json!(limit);
            }
            if let Some((top_z, diameter, angle)) = h.seat {
                op["seat"] = json!({"top_z": top_z, "diameter": diameter, "included_angle": angle});
            }
            if let Some(thread) = &h.thread {
                op["thread"] = thread.clone();
            }
            op
        })
        .collect()
}

fn counterbore_operations<'a>(holes: impl IntoIterator<Item = &'a Hole>) -> Vec<Value> {
    let mut groups: Vec<((f64, f64, f64), Vec<Value>, Vec<String>)> = vec![];
    for h in holes {
        for e in &h.enlargements {
            match groups.iter_mut().find(|g| g.0 == *e) {
                Some(g) => {
                    g.1.push(h.center.clone());
                    g.2.push(h.feature.clone());
                }
                None => groups.push((*e, vec![h.center.clone()], vec![h.feature.clone()])),
            }
        }
    }
    // Work from the mouth inward, including seats nested on one side.
    groups.sort_by(|a, b| {
        b.0.1
            .total_cmp(&a.0.1)
            .then(a.0.0.total_cmp(&b.0.0))
            .then(a.0.2.total_cmp(&b.0.2))
    });
    groups
        .into_iter()
        .map(|(e, centers, features)| {
            json!({"kind": strategy_targets::COUNTERBORE_KIND, "diameter": e.0, "top_z": e.1, "floor_z": e.2, "centers": centers, "features": features})
        })
        .collect()
}

fn thread_operations(holes: &[Hole]) -> Vec<Value> {
    let mut groups: Vec<(_, Vec<&Hole>)> = vec![];
    for h in holes {
        let Some(t) = &h.thread else { continue };
        match groups.iter_mut().find(|g| g.0 == t) {
            Some(g) => g.1.push(h),
            None => groups.push((t, vec![h])),
        }
    }
    groups.sort_by(|(a, _), (b, _)| {
        a["spec"].as_str().cmp(&b["spec"].as_str()).then_with(|| {
            ["major", "pitch", "start_diameter", "top_z", "bottom_z"]
                .iter()
                .map(|key| {
                    a[*key]
                        .as_f64()
                        .unwrap_or_default()
                        .total_cmp(&b[*key].as_f64().unwrap_or_default())
                })
                .find(|order| !order.is_eq())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    groups
        .into_iter()
        .map(|(thread, members)| {
            let mut target = thread.clone();
            target["kind"] = json!(strategy_targets::THREAD);
            target["centers"] = json!(members.iter().map(|hole| &hole.center).collect::<Vec<_>>());
            target["features"] =
                json!(members.iter().map(|hole| &hole.feature).collect::<Vec<_>>());
            target
        })
        .collect()
}

/// A feature's id, with those of the flat-wall features recognised from its own faces.
fn absorbed(feature: &Value, all_features: &[Value]) -> Vec<String> {
    let own: Vec<u64> = feature["faces"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .collect();
    let mut ids = vec![feature["id"].as_str().unwrap_or("").to_string()];
    for other in all_features {
        let faces: Vec<u64> = other["faces"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .collect();
        if other["family"] == "step_levels"
            && !faces.is_empty()
            && faces.iter().all(|x| own.contains(x))
        {
            ids.push(other["id"].as_str().unwrap_or("").to_string());
        }
    }
    ids
}

/// The same qualified capsule outlines serve setup and indexed selections.
fn capsule_candidates(features: &[Value]) -> impl Iterator<Item = &Value> {
    features.iter().filter(|x| {
        x["family"] == "slots" || x["family"] == "pockets" && x["record"]["end_radius"].is_number()
    })
}

/// All positions, heights and accessibility tests belong to this one cutting frame.
fn slot_operation(
    feature: &Value,
    all_features: &[Value],
    frame: &Frame,
    triangles: &[Tri],
    part_bottom: f64,
) -> Result<Option<Value>, String> {
    let record = &feature["record"];
    let index = |key: &str| {
        ["x", "y", "z"]
            .iter()
            .position(|a| record[key].as_str() == Some(a))
    };
    let (Some(w), Some(l)) = (index("width_axis"), index("long_axis")) else {
        return Ok(None);
    };
    if w == l {
        return Ok(None);
    }
    let depth_axis = 3 - w - l;
    let width = f(record, "width")?;
    let radius = width / 2.;
    let round_ends = record["end_radius"]
        .as_f64()
        .is_some_and(|e| (e - radius).abs() <= LEVEL_EPS);
    let (lo, hi) = (f(record, "lo")?, f(record, "hi")?);
    if !round_ends || hi - lo <= width + LEVEL_EPS {
        return Ok(None);
    }
    let (w_center, d_lo, d_hi) = (
        f(record, "w_center")?,
        f(record, "d_lo")?,
        f(record, "d_hi")?,
    );
    let model = |along: f64, down: f64| {
        let mut p = [0.; 3];
        p[w] = w_center;
        p[l] = along;
        p[depth_axis] = down;
        p
    };
    if frame.rows[2][depth_axis].abs() < 1. - AXIS_TOLERANCE {
        return Ok(None);
    }
    let mesh = frame.triangles(triangles);
    let (a, b) = (
        frame.point(model(lo + radius, d_lo)),
        frame.point(model(hi - radius, d_lo)),
    );
    let wall_top = frame.point(model(lo, d_lo))[2].max(frame.point(model(lo, d_hi))[2]);
    // The footprint, as discs along the centre line.
    let count = (((hi - lo - width) / (radius / 4.)).ceil() as usize).max(1);
    let centres: Vec<(f64, f64)> = (0..=count)
        .map(|i| {
            let t = i as f64 / count as f64;
            (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t)
        })
        .collect();
    // Well inside the walls: the mesh's flat facets cut inside their curved ends.
    let inner = radius * 0.8;
    if centres
        .iter()
        .any(|c| blocked_above(mesh, *c, wall_top, inner))
    {
        return Ok(None);
    }
    let gap = centres
        .iter()
        .filter_map(|c| clear_below(mesh, *c, wall_top, inner))
        .reduce(f64::min);

    let top = bounds(&mesh.iter().flatten().copied().collect::<Vec<_>>()).1[2];
    // With nothing under it, a slot ends where the part around it does: past any edge round.
    let exit = centres
        .iter()
        .flat_map(|c| mesh.iter().filter(|t| disk_meets(*c, radius + 1., t)))
        .flatten()
        .map(|p| p[2])
        .fold(wall_top, f64::min)
        .max(part_bottom);
    let floor = gap.map_or(exit, |g| wall_top - g);
    let features = absorbed(feature, all_features);
    Ok(Some(json!({
        "kind": strategy_targets::SLOT, "width": r(width), "length": r(hi - lo),
        "a": [r(a[0]), r(a[1])], "b": [r(b[0]), r(b[1])],
        "top_z": r(top), "rim_z": r(wall_top), "floor_z": r(floor),
        "bottom": if gap.is_some() { "blind" } else { "through" },
        "features": features,
    })))
}

/// One piece of a slice through the mesh: a segment, and the mesh face it lies on.
type Cut = ((f64, f64), (f64, f64), usize);

/// Where the mesh crosses the plane at `z`.
fn cuts_at(triangles: &[Tri], ranges: &[Value], z: f64) -> Option<Vec<Cut>> {
    let mut cuts: Vec<Cut> = vec![];
    for (face, range) in ranges.iter().enumerate() {
        let (start, count) = (range[0].as_u64()? as usize, range[1].as_u64()? as usize);
        for t in triangles.get(start..start + count)? {
            let mut points = vec![];
            for i in 0..3 {
                let (a, b) = (t[i], t[(i + 1) % 3]);
                if (a[2] < z) != (b[2] < z) {
                    let u = (z - a[2]) / (b[2] - a[2]);
                    points.push((a[0] + (b[0] - a[0]) * u, a[1] + (b[1] - a[1]) * u));
                }
            }
            if let [p, q] = points[..]
                && (p.0 - q.0).hypot(p.1 - q.1) > 1e-7
            {
                cuts.push((p, q, face));
            }
        }
    }
    Some(cuts)
}

/// The cuts at `z` as closed loops, or None if they do not close. Faces are meshed apart, so ends
/// that meet may differ by a little.
fn slice(triangles: &[Tri], ranges: &[Value], z: f64) -> Option<Vec<Vec<Cut>>> {
    slice_with_gap(triangles, ranges, z, 0.002)
}

fn slice_with_gap(triangles: &[Tri], ranges: &[Value], z: f64, meet: f64) -> Option<Vec<Vec<Cut>>> {
    let distance = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1);
    let cuts = cuts_at(triangles, ranges, z)?;
    let mut used = vec![false; cuts.len()];
    let mut loops = vec![];
    for first in 0..cuts.len() {
        if used[first] {
            continue;
        }
        used[first] = true;
        let mut chain = vec![cuts[first]];
        loop {
            let end = chain.last()?.1;
            let next = crate::ties::first_min(
                (0..cuts.len())
                    .filter(|i| !used[*i])
                    .map(|i| {
                        let a = distance(cuts[i].0, end);
                        let b = distance(cuts[i].1, end);
                        (i, a.min(b), a <= b)
                    })
                    .filter(|(_, gap, _)| *gap <= meet),
                |(_, gap, _)| *gap,
            );
            let closure = distance(end, chain[0].0);
            // A cut a little above a tessellation vertex can produce short
            // fragments. Prefer the coincident endpoint over a near closure.
            if closure <= meet && next.is_none_or(|(_, gap, _)| closure <= gap) {
                break;
            }
            let (next, _, forward) = next?;
            used[next] = true;
            let c = cuts[next];
            chain.push(if forward { c } else { (c.1, c.0, c.2) });
        }
        if chain.len() >= 3 && area(&chain).abs() > meet * meet {
            loops.push(chain);
        }
    }
    Some(loops)
}

/// Twice the area enclosed, positive when counter-clockwise.
fn area(chain: &[Cut]) -> f64 {
    chain.iter().map(|c| c.0.0 * c.1.1 - c.1.0 * c.0.1).sum()
}

fn reversed(chain: &[Cut]) -> Vec<Cut> {
    chain.iter().rev().map(|c| (c.1, c.0, c.2)).collect()
}

fn contains(chain: &[Cut], p: (f64, f64)) -> bool {
    chain
        .iter()
        .filter(|c| {
            (c.0.1 > p.1) != (c.1.1 > p.1)
                && p.0 < c.0.0 + (p.1 - c.0.1) / (c.1.1 - c.0.1) * (c.1.0 - c.0.0)
        })
        .count()
        % 2
        == 1
}

fn cuts_by_face(chain: &[Cut], closed: bool) -> Vec<Vec<Cut>> {
    let n = chain.len();
    let start = if closed {
        (0..n)
            .find(|i| chain[*i].2 != chain[(i + n - 1) % n].2)
            .unwrap_or(0)
    } else {
        0
    };
    let mut runs: Vec<Vec<Cut>> = vec![];
    for i in 0..n {
        let c = chain[(start + i) % n];
        match runs.last_mut() {
            Some(run) if run[0].2 == c.2 => run.push(c),
            _ => runs.push(vec![c]),
        }
    }
    runs
}

fn arc_vertices(
    run: &[Cut],
    centre: V3,
    radius: f64,
    coordinate: impl Fn(f64) -> f64,
) -> (Vec<[f64; 3]>, f64) {
    let angle = |p: (f64, f64)| (p.1 - centre[1]).atan2(p.0 - centre[0]);
    let mut sweep = 0.;
    for c in run {
        let mut step = angle(c.1) - angle(c.0);
        if step > std::f64::consts::PI {
            step -= std::f64::consts::TAU;
        } else if step < -std::f64::consts::PI {
            step += std::f64::consts::TAU;
        }
        sweep += step;
    }
    // A bulge is at most a half turn; more is written as equal arcs.
    let arcs = (sweep.abs() / std::f64::consts::PI).ceil().max(1.);
    let from = angle(run[0].0);
    let vertices = (0..arcs as usize)
        .map(|k| {
            let at = from + sweep * k as f64 / arcs;
            [
                coordinate(centre[0] + radius * at.cos()),
                coordinate(centre[1] + radius * at.sin()),
                (sweep / arcs / 4.).tan().clamp(-1., 1.),
            ]
        })
        .collect();
    (vertices, sweep)
}

/// A closed loop with its true lines and arcs: [x, y, bulge to the next vertex].
/// None if a wall is not a flat or a cylinder along the tool.
fn boundary(
    chain: &[Cut],
    faces: &HashMap<u64, &Value>,
    frame: &Frame,
    rows: &Rows,
) -> Result<Option<Vec<[f64; 3]>>, String> {
    let mut vertices = vec![];
    for run in cuts_by_face(chain, true) {
        let Some(face) = faces.get(&(run[0].2 as u64)) else {
            return Ok(None);
        };
        match face["kind"].as_str() {
            Some("plane") if rotate(rows, v3(&face["direction"])?)[2].abs() < 1e-5 => {
                vertices.push([r(run[0].0.0), r(run[0].0.1), 0.])
            }
            Some("cylinder") => {
                if rotate(rows, v3(&face["direction"])?)[2].abs() < 0.99 {
                    return Ok(None);
                }
                let centre = frame.point(v3(&face["origin"])?);
                let radius = f(face, "radius")?;
                vertices.extend(arc_vertices(&run, centre, radius, r).0);
            }
            _ => return Ok(None),
        }
    }
    Ok(Some(vertices))
}

/// Finishes the outside wall and chamfers the top edges that the model rounds, in the roughing
/// setup: (operations, ids of the rounds they stand for). A 45° chamfer meeting a round at its
/// middle never cuts into the part. A loop qualifies only if its whole top edge has the one radius
/// and its wall ends up at size: the outside (finished here) or a hole or slot's (already cut).
fn edge_operations(
    mesh: &Value,
    triangles: &[Tri],
    cx: &Context,
    faces: &HashMap<u64, &Value>,
    setup: &str,
    part_top: f64,
    floor: f64,
    holes: &[Hole],
    slots: &[Value],
) -> Result<(Vec<Value>, Vec<String>), String> {
    let nothing = (vec![], vec![]);
    let frame = &cx.frames[setup];
    let rows = &frame.rows;
    let Some(ranges) = mesh["faces"].as_array() else {
        return Ok(nothing);
    };
    let mut rounds: Vec<(&str, f64, V3)> = vec![];
    for feature in cx.all_features {
        if feature["family"] != "fillets"
            || feature["record"]["side"] != "convex"
            || upright(feature, faces, rows)?
        {
            continue;
        }
        let radius = f(&feature["record"], "radius")?;
        let Some(face) = feature["faces"][0].as_u64().and_then(|i| faces.get(&i)) else {
            continue;
        };
        let centre = frame.point(v3(&face["centroid"])?);
        if centre[2] > part_top - radius - LEVEL_EPS {
            rounds.push((feature["id"].as_str().unwrap_or(""), radius, centre));
        }
    }
    let Some(radius) = rounds.first().map(|x| x.1) else {
        return Ok(nothing);
    };
    if rounds.iter().any(|x| (x.1 - radius).abs() > LEVEL_EPS) {
        return Ok(nothing);
    }
    let triangles = frame.triangles(triangles);
    // Just below the round, the walls; at its middle, where a rounded edge has moved in.
    let inset = radius * (1. - std::f64::consts::FRAC_1_SQRT_2);
    let (Some(walls), Some(mids)) = (
        slice(triangles, ranges, part_top - radius - 0.05),
        cuts_at(triangles, ranges, part_top - inset),
    ) else {
        return Ok(nothing);
    };
    let Some(outer_at) =
        (0..walls.len()).max_by(|a, b| area(&walls[*a]).abs().total_cmp(&area(&walls[*b]).abs()))
    else {
        return Ok(nothing);
    };
    let rounded = |chain: &[Cut]| {
        chain.iter().all(|c| {
            let p = ((c.0.0 + c.1.0) / 2., (c.0.1 + c.1.1) / 2.);
            let near = mids
                .iter()
                .map(|m| segment_distance(p, m.0, m.1))
                .fold(f64::MAX, f64::min);
            (near - inset).abs() <= 0.08
        })
    };
    let outer = if area(&walls[outer_at]) > 0. {
        walls[outer_at].clone()
    } else {
        reversed(&walls[outer_at])
    };
    let cut_to_size = |p: (f64, f64)| {
        holes.iter().any(|h| {
            let c = (
                h.center[0].as_f64().unwrap_or(f64::MAX),
                h.center[1].as_f64().unwrap_or(f64::MAX),
            );
            (c.0 - p.0).hypot(c.1 - p.1) < h.diameter / 2.
        }) || slots.iter().any(|s| {
            let (a, b) = (
                (
                    s["a"][0].as_f64().unwrap_or(0.),
                    s["a"][1].as_f64().unwrap_or(0.),
                ),
                (
                    s["b"][0].as_f64().unwrap_or(0.),
                    s["b"][1].as_f64().unwrap_or(0.),
                ),
            );
            segment_distance(p, a, b) < s["width"].as_f64().unwrap_or(0.) / 2.
        })
    };
    let mut chamfered: Vec<Vec<Cut>> = vec![];
    let mut inner: Vec<Value> = vec![];
    for (i, chain) in walls.iter().enumerate() {
        let (count, sum) = (
            chain.len() as f64,
            chain
                .iter()
                .fold((0., 0.), |s, c| (s.0 + c.0.0, s.1 + c.0.1)),
        );
        let middle_of = (sum.0 / count, sum.1 / count);
        if i == outer_at || !contains(&outer, chain[0].0) {
            continue;
        }
        if rounded(chain) && cut_to_size(middle_of) {
            let clockwise = if area(chain) < 0. {
                chain.clone()
            } else {
                reversed(chain)
            };
            if let Some(vertices) = boundary(&clockwise, faces, frame, rows)? {
                inner.push(json!(vertices));
                chamfered.push(clockwise);
            }
        }
    }
    let Some(outline) = boundary(&outer, faces, frame, rows)? else {
        return Ok(nothing);
    };
    // The finish runs down to the floor, so the wall must too: on a stepped part this outline
    // is a raised part's, and following it down would cut what it stands on.
    let largest = |z: f64| {
        slice(triangles, ranges, z)
            .and_then(|l| l.iter().map(|c| area(c).abs()).max_by(f64::total_cmp))
    };
    let same =
        |z: f64| largest(z).is_some_and(|a| (a - area(&outer)).abs() <= 0.005 * area(&outer));
    let wall_low = floor + radius + 0.05;
    let outside = rounded(&outer) && same(wall_low) && same((wall_low + part_top - radius) / 2.);
    if outside {
        chamfered.push(outer.clone());
    } else if inner.is_empty() {
        return Ok(nothing);
    }
    let ids: Vec<String> = rounds
        .iter()
        .filter(|x| {
            chamfered
                .iter()
                .flatten()
                .any(|c| segment_distance((x.2[0], x.2[1]), c.0, c.1) <= radius + 0.5)
        })
        .map(|x| x.0.to_string())
        .collect();
    let mut ops = vec![];
    if outside {
        let targets: std::collections::BTreeSet<_> =
            outer.iter().map(|segment| segment.2).collect();
        let mut geometry = json!({
            "kind": strategy_targets::OUTSIDE_PROFILE, "outer": outline, "floor_z": r(floor), "target_faces": targets, "needs_roughing": true
        });
        operation_geometry::attach_exterior_wall_band(
            &mut geometry,
            triangles,
            ranges,
            faces,
            frame,
            &outer,
            part_top - radius - 0.05,
        );
        ops.push(geometry);
    }
    ops.push(json!({
        "kind": strategy_targets::EDGE_CHAMFER, "radius": r(radius), "width": r(radius * (2. - 2f64.sqrt())), "top_z": r(part_top),
        "outer": outline, "holes": inner, "boundaries": match (outside, inner.is_empty()) {
            (true, true) => "outer",
            (true, false) => "all",
            _ => "holes",
        },
        "features": ids,
    }));
    Ok((ops, ids))
}

const FINISH_SLOPE_SPLIT_DEG: f64 = 45.;

fn parallel_finish_surface(
    analysis: &Value,
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    part: (V3, V3),
) -> Option<(f64, Vec<u64>)> {
    let dedicated_faces: std::collections::HashSet<u64> = analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| {
            matches!(
                feature["family"].as_str(),
                Some(HOLE_FEATURE_FAMILY | "chamfers" | "oriented_chamfers")
            )
        })
        .flat_map(|feature| {
            feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
        })
        .collect();
    // Concave fillets and blends have no other finish. Convex rounds are
    // the edge chamfer's.
    let blends: std::collections::HashSet<u64> = analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| {
            matches!(feature["family"].as_str(), Some("fillets" | "blends"))
                && feature["record"]["side"] != "convex"
        })
        .flat_map(|feature| {
            feature["faces"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
        })
        .collect();
    let face_triangles = |face: &Value| {
        let id = face["id"].as_u64()?;
        if dedicated_faces.contains(&id) {
            return None;
        }
        let range = &mesh["faces"][id as usize];
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        triangles.get(start..start + count)
    };
    let vertical_component = |&[a, b, c]: &Tri| {
        let u = add(b, scale(a, -1.));
        let v = add(c, scale(a, -1.));
        let normal = rotate(&frame.rows, cross(u, v));
        let length = dot(normal, normal).sqrt();
        (length > 1e-12).then(|| normal[2].abs() / length)
    };
    let mut targets = Vec::new();
    let mut shoulders = Vec::new();
    let mut floor = f64::INFINITY;
    let mut steep = false;
    let mut shallow = false;
    let split = FINISH_SLOPE_SPLIT_DEG.to_radians().cos();
    for face in analysis["faces"].as_array()? {
        let Some(triangles) = face_triangles(face) else {
            continue;
        };
        let kind = face["kind"].as_str().unwrap_or("");
        // An ordinary 45-degree chamfer has a component near 0.7. A drafted
        // wall is close to vertical and belongs to the sculpted surface pass.
        let draft = || {
            triangles
                .iter()
                .filter_map(vertical_component)
                .any(|component| (0.03..0.42).contains(&component))
        };
        // A cylinder across the tool, such as a fillet between a floor and
        // a wall, curves in Z. One along the tool is a wall corner.
        let lying = || {
            kind == "cylinder"
                && face["id"].as_u64().is_some_and(|id| blends.contains(&id))
                && v3(&face["direction"])
                    .is_ok_and(|axis| rotate(&frame.rows, axis)[2].abs() < 0.99)
        };
        if matches!(kind, "other" | "sphere" | "torus" | "freeform")
            || kind.contains("spline")
            || matches!(kind, "cone" | "plane") && draft()
            || lying()
        {
            targets.extend(face["id"].as_u64());
            for triangle in triangles {
                floor = triangle
                    .iter()
                    .fold(floor, |floor, point| floor.min(frame.point(*point)[2]));
                if let Some(component) = vertical_component(triangle) {
                    steep |= component < split;
                    shallow |= component > split;
                }
            }
        } else if kind == "plane"
            && let Ok(direction) = v3(&face["direction"])
            && rotate(&frame.rows, direction)[2].abs() <= 1e-6
            && let Ok(centroid) = v3(&face["centroid"])
        {
            // At an internal shoulder the flat pass meets the form at a
            // vertical riser. Include that seam in a sculpted finish's scope.
            // The outer bounding walls are handled by the profile. A ring,
            // such as the wall of a groove around a bar, has its centroid in
            // its hole: it encircles the part and is no seam under this axis.
            let xy = frame.point(centroid);
            if (0..2).all(|axis| (part.0[axis] + 0.01..part.1[axis] - 0.01).contains(&xy[axis]))
                && triangles.iter().any(|triangle| covers(triangle, centroid))
            {
                shoulders.extend(face["id"].as_u64());
            }
        }
    }
    targets.extend(shoulders);
    // Mixed slopes previously used separate rows and levels in one pass.
    // Keep the automatic Parallel pass for surfaces within one slope band.
    (floor.is_finite() && !(steep && shallow)).then_some((floor, targets))
}

/// Whether a point in a triangle's plane lies inside it, edges included.
fn covers(&[a, b, c]: &Tri, p: V3) -> bool {
    let normal = cross(add(b, scale(a, -1.)), add(c, scale(a, -1.)));
    let area = dot(normal, normal).sqrt();
    area > 1e-12
        && [(a, b), (b, c), (c, a)].into_iter().all(|(from, to)| {
            let edge = cross(add(to, scale(from, -1.)), add(p, scale(from, -1.)));
            dot(edge, normal) >= -1e-9 * area
        })
}

/// Floors and upward-facing form surfaces are reachable from this tool axis.
/// Undersides and vertical exterior walls do not set the interior roughing depth.
fn rough_feature_floor(
    mesh: &Value,
    triangles: &[Tri],
    frame: &Frame,
    excluded: &std::collections::HashSet<u64>,
    faces: &HashMap<u64, &Value>,
    error: f64,
    below: f64,
) -> Option<f64> {
    let mut nominal = f64::INFINITY;
    let mut bottom = f64::INFINITY;
    for (index, range) in mesh["faces"].as_array()?.iter().enumerate() {
        let id = index as u64;
        if excluded.contains(&id) {
            continue;
        }
        // A level plane has only coordinate rounding along the tool axis,
        // even when its boundary is curved. Apply bounds before taking the
        // minimum so a nearby form surface can still control the depth.
        let level = faces.get(&id).is_some_and(|face| {
            face["kind"] == "plane"
                && v3(&face["direction"]).is_ok_and(|axis| {
                    let [x, y, z] = rotate(&frame.rows, axis);
                    chipwise_trig::hypot(x, y) < 1e-10 && z.abs() > 0.999
                })
        });
        let margin = if level { coordinate_error() } else { error };
        let start = range[0].as_u64()? as usize;
        let count = range[1].as_u64()? as usize;
        for triangle in triangles.get(start..start.checked_add(count)?)? {
            let [a, b, c] = triangle.map(|p| frame.point(p));
            if cross(add(b, scale(a, -1.)), add(c, scale(a, -1.)))[2] > 1e-9 {
                let z = a[2].min(b[2]).min(c[2]);
                nominal = nominal.min(z);
                bottom = bottom.min(z - margin);
            }
        }
    }
    (nominal < below).then_some(bottom)
}

/// A flat blind hole's defining faces can omit its planar bottom. Locate
/// the narrow bore's end after any steps between the mouth and narrow bore.
fn flat_hole_bottom(record: &Value, frame: &Frame) -> Option<(V3, f64)> {
    if record["bottom"] != "flat" {
        return None;
    }
    let axis = unit(v3(&record["axis"]).ok()?).ok()?;
    if rotate(&frame.rows, axis)[2] > -1.0 + AXIS_TOLERANCE {
        return None;
    }
    let mouth = v3(&record["location"]).ok()?;
    let steps = steps_of(record).ok()?;
    let depth = record["depth"].as_f64()? + steps.iter().map(|&(_, depth)| depth).sum::<f64>();
    let bottom = frame.point(add(mouth, scale(axis, depth)));
    Some((bottom, record["diameter"].as_f64()? / 2.0))
}

/// The part's box in model coordinates: quiddity gives `bounds` in its dimensioning `frame`.
fn model_bounds(dimensioning: &Value) -> Result<Option<(V3, V3)>, String> {
    let Some(b) = dimensioning.get("bounds").filter(|b| truthy(Some(b))) else {
        return Ok(None);
    };
    let (lo, hi) = (v3(&b[0])?, v3(&b[1])?);
    let Some(frame) = dimensioning.get("frame").filter(|x| truthy(Some(x))) else {
        return Ok(Some((lo, hi)));
    };
    let origin = v3(&frame["origin"])?;
    let axes = [v3(&frame["x"])?, v3(&frame["y"])?, v3(&frame["z"])?];
    let corners = box_corners(lo, hi).map(|c| {
        let mut p = origin;
        for k in 0..3 {
            p = add(p, scale(axes[k], c[k]));
        }
        p
    });
    Ok(Some(bounds(&corners)))
}

/// Whether roughing from a setup can reach a feature: none of its flat faces points down in it.
fn reachable(feature: &Value, faces: &HashMap<u64, &Value>, rows: &Rows) -> Result<bool, String> {
    for index in feature
        .get("faces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(face) = index.as_u64().and_then(|i| faces.get(&i))
            && face["kind"].as_str() == Some("plane")
            && truthy(face.get("direction"))
            && rotate(rows, v3(&face["direction"])?)[2] < -0.01
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a feature is all cylinders along a setup's tool: a corner of a wall, which that setup's
/// roughing follows, not a rounded edge.
fn upright(feature: &Value, faces: &HashMap<u64, &Value>, rows: &Rows) -> Result<bool, String> {
    for index in feature
        .get("faces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(face) = index.as_u64().and_then(|i| faces.get(&i)) else {
            return Ok(false);
        };
        if face["kind"].as_str() != Some("cylinder")
            || rotate(rows, v3(&face["direction"])?)[2].abs() < 0.99
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The cam plan for an analysis (and optionally its mesh).
pub fn plan(analysis: &Value, mesh: Option<&Value>, options: &Options) -> Result<Value, String> {
    plan_impl(analysis, mesh, options)
}

fn plan_impl(analysis: &Value, mesh: Option<&Value>, options: &Options) -> Result<Value, String> {
    if analysis.get("features").is_none() || analysis.get("dimensioning").is_none() {
        return Err("not a specify-core analysis".into());
    }
    let mut part_box = model_bounds(&analysis["dimensioning"])?;
    if let Some(m) = mesh {
        if m["format"].as_str() != Some("pmi-assist-mesh") {
            return Err("not a specify-core mesh".into());
        }
        if m.get("binding") != analysis.get("binding") {
            return Err("the mesh and the analysis are of different files or parts".into());
        }
        if truthy(m.get("bbox")) {
            part_box = Some((v3(&m["bbox"][0])?, v3(&m["bbox"][1])?));
        }
    }
    let (part_lo, part_hi) = part_box.ok_or("the analysis has no part bounds")?;
    let vertices = mesh.map_or(&Value::Null, |m| &m["positions"]);
    let part_in = |frame: &Frame| {
        part_extent(
            &frame.rows,
            |p| frame.point(p),
            (part_lo, part_hi),
            vertices,
        )
    };
    if options.setups.is_empty() {
        return Ok(plan_document(
            analysis,
            Bounds {
                min: part_lo,
                max: part_hi,
            },
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        ));
    }
    let setups = &options.setups;
    let rough_from: &str = &setups[0].id;

    // The stock is the part's box grown by the margins: top and bottom along the rough-from
    // direction, the margin across it.
    let up = setups[0].axes.rows()?[2];
    let (mut stock_lo, mut stock_hi) = (part_lo, part_hi);
    for i in 0..3 {
        let (grow_lo, grow_hi) = if up[i] > 0.5 {
            (options.bottom_stock, options.top_stock)
        } else if up[i] < -0.5 {
            (options.top_stock, options.bottom_stock)
        } else {
            (options.margin, options.margin)
        };
        stock_lo[i] -= grow_lo;
        stock_hi[i] += grow_hi;
    }
    let stock = options.stock.unwrap_or(Bounds {
        min: stock_lo,
        max: stock_hi,
    });
    let part = Bounds {
        min: part_lo,
        max: part_hi,
    };
    // A later setup starts from what the earlier ones leave, which is at
    // most the blank. Its heights clear the blank until the carried stock
    // reaches them (#119).
    let mut frames: HashMap<&str, Frame> = setups
        .iter()
        .map(|setup| {
            let rows = setup.axes.rows()?;
            Ok((
                setup.id.as_str(),
                Frame::new(rows, stock, stock, part, setup.origin),
            ))
        })
        .collect::<Result<_, String>>()?;
    // The setup that turns the part over from the rough-from setup.
    let opposite: Option<&str> = setups
        .iter()
        .find(|setup| frames[setup.id.as_str()].rows[2] == up.map(|v| -v))
        .map(|setup| setup.id.as_str());
    let part_faces: HashMap<&str, f64> = frames
        .iter()
        .map(|(n, fr)| (*n, part_in(fr).0[2]))
        .collect();
    let missing = mesh.is_some_and(|m| truthy(m.get("missing")));
    let triangles = match mesh {
        Some(m) if !missing => Some(mesh_triangles(m)?),
        _ => None,
    };
    // Second-side roughing: floors that face the opposite setup's tool, below the part's face
    // there, which roughing from the rough-from side cannot reach. Hole floors are drilled.
    let mut second_floor: Option<f64> = None;
    if let (true, Some(m), Some(all), Some(opposite)) =
        (options.second_side, mesh, triangles.as_deref(), opposite)
    {
        let holes: Vec<_> = analysis["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["family"].as_str() == Some(HOLE_FEATURE_FAMILY))
            .collect();
        let hole_faces: std::collections::HashSet<u64> = holes
            .iter()
            .flat_map(|f| {
                f["faces"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_u64)
            })
            .collect();
        let frame = &frames[opposite];
        let hole_bottoms: Vec<_> = holes
            .iter()
            .filter_map(|hole| flat_hole_bottom(&hole["record"], frame))
            .collect();
        let face_top = part_in(frame).1[2];
        let mut lowest: Option<f64> = None;
        for (fi, range) in m["faces"].as_array().into_iter().flatten().enumerate() {
            if hole_faces.contains(&(fi as u64)) {
                continue;
            }
            let (Some(start), Some(count)) = (range[0].as_u64(), range[1].as_u64()) else {
                continue;
            };
            let face = all.iter().skip(start as usize).take(count as usize);
            if hole_bottoms.iter().any(|&(bottom, radius)| {
                face.clone().flatten().all(|&point| {
                    let [x, y, z] = frame.point(point);
                    (z - bottom[2]).abs() <= LEVEL_EPS
                        && (x - bottom[0]).hypot(y - bottom[1]) <= radius + LEVEL_EPS
                })
            }) {
                continue;
            }
            for t in face {
                let [a, b, c] = t.map(|p| frame.point(p));
                let (u, v) = (
                    [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                    [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
                );
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let len = dot(n, n).sqrt();
                if len < 1e-12 || n[2] / len < 0.99 || a[2] > face_top - 0.01 {
                    continue;
                }
                lowest = Some(lowest.map_or(a[2], |l: f64| l.min(a[2])));
            }
        }
        let explicit_second_side = options
            .setups
            .iter()
            .any(|setup| setup.id == opposite && setup.secondary_roughing);
        if lowest.is_some() || explicit_second_side && options.second_side_grip.is_some() {
            let low = lowest.unwrap_or(face_top);
            // Deep enough to take off the web roughing leaves on the first side, too.
            let frame = frames.get_mut(opposite).expect("every setup has a frame");
            frame.stock = bounds(&box_corners(stock.min, stock.max).map(|p| frame.point(p)));
            let floor = low.min(face_top - options.skin - 0.3);
            second_floor = Some(
                options
                    .second_side_grip
                    .map_or(floor, |grip| floor.min(frame.stock.1[2] - grip - 0.2)),
            );
        }
    }
    let preferred: Vec<&str> = setups.iter().map(|setup| setup.id.as_str()).collect();
    let faces: HashMap<u64, &Value> = analysis
        .get("faces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x["id"].as_u64().map(|id| (id, x)))
        .collect();

    let all_features: &[Value] = analysis["features"]
        .as_array()
        .ok_or("features is not a list")?;
    let hole_features: HashMap<_, _> = all_features
        .iter()
        .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
        .filter_map(|feature| Some((feature["id"].as_str()?, feature)))
        .collect();
    let cx = Context {
        frames: &frames,
        preferred: &preferred,
        triangles: triangles.as_deref(),
        deflection: mesh
            .and_then(|m| m["deflection_mm"].as_f64())
            .unwrap_or_default(),
        mesh,
        faces: &faces,
        part_faces: &part_faces,
        all_features,
    };
    let mut by_setup: HashMap<&str, Vec<Hole>> = HashMap::new();
    let mut extra_seats: HashMap<String, Vec<Hole>> = HashMap::new();
    let mut slots: HashMap<&str, Vec<Value>> = HashMap::new();
    let (mut skipped, mut covered, mut warnings) = (vec![], vec![], vec![]);
    let mut roughing_limits = Vec::new();
    let asked = threads(analysis, &mut warnings);
    if mesh.is_none() {
        warnings.push(PlanWarning::job(
            Code::NoMesh,
            "no mesh: hole approaches and what lies beyond through holes were not checked against the part",
        ));
    }
    let skip = |feature: &str, reason: String| json!({"feature": feature, "reason": reason});
    let mut in_slot: Vec<String> = vec![];
    if let Some(triangles) = cx.triangles {
        for feature in capsule_candidates(all_features) {
            for name in cx.preferred {
                if let Some(op) = slot_operation(
                    feature,
                    all_features,
                    &cx.frames[name],
                    triangles,
                    cx.part_faces[name],
                )? {
                    in_slot.extend(
                        op["features"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(String::from),
                    );
                    slots.entry(name).or_default().push(op);
                    break;
                }
            }
        }
    }
    for feature in all_features {
        let family = feature["family"].as_str().unwrap_or("");
        let id = feature["id"].as_str().unwrap_or("");
        if family == HOLE_FEATURE_FAMILY {
            match hole_geometry(feature, &cx, asked.get(id), false)? {
                Ok((name, hole, w)) => {
                    // Suggest the pilot only once. The opposite approach
                    // can independently own reachable counterbore stages.
                    if feature["record"]["reverse_entry"].is_object() {
                        let others: Vec<_> = preferred
                            .iter()
                            .copied()
                            .filter(|other| dot(frames[other].rows[2], frames[name].rows[2]) < 0.)
                            .collect();
                        let opposite = Context {
                            preferred: &others,
                            ..cx
                        };
                        if let Ok((other, seat, _)) =
                            hole_geometry(feature, &opposite, asked.get(id), false)?
                            && !seat.enlargements.is_empty()
                        {
                            extra_seats.entry(other.to_string()).or_default().push(seat);
                        }
                    }
                    by_setup.entry(name).or_default().push(hole);
                    warnings.extend(w);
                }
                Err(reason) => {
                    skipped.push(skip(id, reason));
                    if let Some(thread) = asked.get(id) {
                        skipped.push(skip(
                            id,
                            format!("its {} thread: the hole is not cut", thread.spec),
                        ));
                    }
                }
            }
        } else if in_slot.iter().any(|x| x == id) {
            // Cut by its slot's operation.
        } else if family == "fillets"
            && feature["record"]["side"] == "convex"
            && !upright(feature, &faces, &frames[rough_from].rows)?
        {
            let radius = show(f(&feature["record"], "radius")?);
            roughing_limits.push(skip(
                id,
                format!("Default roughing and upright-wall planning in the primary setup do not provide a dedicated finish for this R{radius} edge round."),
            ));
        } else if ["chamfers", "oriented_chamfers"].contains(&family) {
            skipped.push(skip(
                id,
                "The modeled bevel has no reachable line or circular edge in the configured setups."
                    .into(),
            ));
        } else if family == "hole_patterns" {
            // Its member holes are planned one by one.
        } else if TURNED.contains(&family) {
            skipped.push(skip(id, "turned feature: make it on a lathe".into()));
        } else if triangles.is_none() {
            skipped.push(skip(
                id,
                "no toolpath of its own; give the part mesh to rough it".into(),
            ));
        } else if reachable(feature, &faces, &frames[rough_from].rows)? {
            covered.push(json!(id));
        } else {
            roughing_limits.push(skip(
                id,
                "Default roughing in the primary setup does not classify this feature as reachable."
                    .into(),
            ));
        }
    }

    let mut setups = vec![];
    for name in &preferred {
        let frame = &frames[name];
        let empty = vec![];
        let holes = by_setup.get(name).unwrap_or(&empty);
        let setup_slots = slots.remove(name).unwrap_or_default();
        let mut ops: Vec<Value> = vec![];
        let mut outside_profile = None;
        let second = (Some(*name) == opposite).then_some(second_floor).flatten();
        let mut outside_finish = None;
        if *name == rough_from || second.is_some() {
            let part = part_in(frame);
            let (part_top, part_bottom) = (part.1[2], part.0[2]);
            ops.extend(facing_template(frame, part_top, &faces));
            if let Some(m) = mesh
                && (*name == rough_from || second.is_some())
            {
                let floor = second.unwrap_or((part_bottom + options.skin).min(part_top));
                if missing {
                    let list: Vec<String> = m["missing"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(Value::to_string)
                        .collect();
                    ops.push(json!({"kind": strategy_targets::ROUGHING, "refusal": format!(
                        "faces [{}] did not triangulate: roughing requires a complete part mesh",
                        list.join(", ")
                    )}));
                } else {
                    let d = [
                        part_hi[0] - part_lo[0],
                        part_hi[1] - part_lo[1],
                        part_hi[2] - part_lo[2],
                    ];
                    let error = surface_error(
                        m,
                        &faces,
                        m["deflection_mm"]
                            .as_f64()
                            .unwrap_or(dot(d, d).sqrt() * 0.001),
                    )?;
                    let positions: Vec<f64> = nums(&m["positions"])?
                        .chunks_exact(3)
                        .flat_map(|p| frame.point([p[0], p[1], p[2]]).map(r))
                        .collect();
                    ops.push(json!({
                        "kind": strategy_targets::ROUGHING,
                        "top_z": r(frame.stock.1[2]),
                        "floor_z": r(floor),
                        "web_mm": r((floor - part_bottom).max(0.)),
                        // Rounded up, so the rounding never understates it.
                        "surface_error_mm": (error * 1e4).ceil() / 1e4,
                        "positions": positions,
                        "indices": m["indices"].clone(),
                        "face_ranges": m["faces"].clone(),
                    }));
                    let roughing = ops.last_mut().expect("roughing target");
                    if *name == rough_from {
                        let hole_faces = all_features
                            .iter()
                            .filter(|feature| feature["family"] == HOLE_FEATURE_FAMILY)
                            .flat_map(|feature| feature["faces"].as_array().into_iter().flatten())
                            .filter_map(Value::as_u64)
                            .collect();
                        if let Some(feature_floor) = rough_feature_floor(
                            m,
                            triangles.as_deref().expect("qualified mesh"),
                            frame,
                            &hole_faces,
                            &faces,
                            error,
                            part_top - error,
                        ) {
                            roughing["feature_floor_z"] = json!(r(feature_floor.max(floor)));
                        }
                    }
                    if *name == rough_from && !covered.is_empty() {
                        roughing["target_features"] = json!(covered);
                    } else {
                        // For unclassified surfaces the roughing target is the
                        // tessellated part, whose faces all bound safe removal.
                        roughing["target_faces"] = json!(
                            m["faces"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .enumerate()
                                .filter(|(_, range)| range[1]
                                    .as_u64()
                                    .is_some_and(|count| count > 0))
                                .map(|(face, _)| face)
                                .collect::<Vec<_>>()
                        );
                    }
                    let (mut solid_ops, outline) = operation_geometry::solids(
                        m,
                        triangles.as_deref().expect("qualified mesh"),
                        frame,
                        &faces,
                        part,
                        floor,
                        roughing,
                        holes,
                        &setup_slots,
                        all_features,
                        *name == rough_from,
                    );
                    outside_profile = outline;
                    if second.is_some()
                        && options.second_side_grip.is_some()
                        && let Some(profile) = operation_geometry::outer_wall_target(
                            m,
                            triangles.as_deref().expect("qualified mesh"),
                            frame,
                            &faces,
                            floor,
                            error,
                        )?
                    {
                        outside_profile = Some(profile.outline);
                        outside_finish = Some(profile.wall);
                    }
                    let mut surface_finishes = Vec::new();
                    if *name == rough_from {
                        if let Some((z, targets)) = triangles.as_deref().and_then(|triangles| {
                            parallel_finish_surface(analysis, m, triangles, frame, part)
                        }) {
                            let mut finish = roughing.clone();
                            finish["kind"] = json!(strategy_targets::PARALLEL_FINISH);
                            finish["floor_z"] = json!(r((z - error).max(floor)));
                            // These suggestions project against the tessellated
                            // surface. Reserve its measured approximation error
                            // so the posted cutter stays outside the design.
                            finish["stock_to_leave_mm"] = finish["surface_error_mm"].clone();
                            finish
                                .as_object_mut()
                                .expect("finish target")
                                .remove("target_features");
                            finish["target_faces"] = json!(targets);
                            // Rows run along X; a cross finish turns them a
                            // quarter turn. Either reads as the plan's angle.
                            finish["pass_angle_deg"] = json!(0.);
                            surface_finishes.push(finish);
                        }
                    }
                    // A surface finish also includes its shoulder risers.
                    // Keep wall passes for shoulders outside that scope.
                    let surfaced: std::collections::BTreeSet<u64> = surface_finishes
                        .iter()
                        .flat_map(|finish| finish["target_faces"].as_array().into_iter().flatten())
                        .filter_map(Value::as_u64)
                        .collect();
                    solid_ops.retain(|op| {
                        let shoulder = op["kind"] == strategy_targets::OUTSIDE_PROFILE
                            && op["target_key"]
                                .as_str()
                                .is_some_and(|key| key.starts_with("shoulder-"));
                        let mut faces = op["target_faces"]
                            .as_array()
                            .or_else(|| op["faces"].as_array())
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_u64)
                            .peekable();
                        !(shoulder
                            && faces.peek().is_some()
                            && faces.all(|face| surfaced.contains(&face)))
                    });
                    // Surface finishes follow the floors' rest roughing, so
                    // they enter over roughed pockets rather than full stock.
                    ops.extend(solid_ops);
                    ops.extend(surface_finishes);
                }
            }
        }
        let extra = extra_seats.remove(*name).unwrap_or_default();
        if ops.is_empty()
            && holes.is_empty()
            && extra.is_empty()
            && setup_slots.is_empty()
            && options.omit_empty_setups
        {
            continue;
        }
        let drill_ops = hole_operations(holes);
        // Clear a seat before spotting the narrower pilot on its floor.
        let mut hole_ops = counterbore_operations(holes.iter().chain(&extra));
        if !drill_ops.is_empty() {
            let openings = spot::Openings::new(mesh, &faces, all_features, |p| frame.point(p));
            hole_ops.extend(openings.spots(&drill_ops));
        }
        hole_ops.extend(drill_ops);
        let mut thread_ops = thread_operations(holes);
        for thread in &mut thread_ops {
            if options.tap_threads
                && matches!(
                    thread_hand(thread),
                    None | Some(crate::thread_recognition::ThreadHand::Right)
                )
            {
                thread["kind"] = json!(strategy_targets::TAP_KIND);
            }
        }
        hole_ops.extend(thread_ops);
        picked_holes::bind_walls(&mut hole_ops, &hole_features, &faces, frame.rows[2]);
        let adjacent_bores = operation_geometry::bores_next_to_finishes(&ops, holes);
        if let Some(first_finish) = ops.iter().position(|op| {
            op["kind"] == strategy_targets::OUTSIDE_PROFILE
                || operation_geometry::is_recessed_floor(op)
        }) && !adjacent_bores.is_empty()
        {
            let (mut adjacent, remaining): (Vec<_>, Vec<_>) =
                hole_ops.into_iter().partition(|op| {
                    op["features"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .any(|feature| adjacent_bores.contains(feature))
                });
            for operation in &mut adjacent {
                operation["prepares_recessed_finish"] = json!(true);
            }
            ops.splice(first_finish..first_finish, adjacent);
            ops.extend(remaining);
        } else {
            ops.extend(hole_ops);
        }
        let has_profile = outside_profile.is_some();
        if let (Some(m), Some(all), true) = (
            mesh,
            triangles.as_deref(),
            *name == rough_from && ops.iter().any(|o| o["kind"] == strategy_targets::ROUGHING),
        ) {
            let part = bounds(&box_corners(part_lo, part_hi).map(|p| frame.point(p)));
            let floor = (part.0[2] + options.skin).min(part.1[2]);
            let (mut edges, chamfered) = edge_operations(
                m,
                all,
                &cx,
                &faces,
                name,
                part.1[2],
                floor,
                holes,
                &setup_slots,
            )?;
            if options.finish_outer
                && !edges
                    .iter()
                    .any(|op| op["kind"] == strategy_targets::OUTSIDE_PROFILE)
                && let Some(error) = ops
                    .iter()
                    .find(|op| op["kind"] == strategy_targets::ROUGHING)
                    .and_then(|op| op["surface_error_mm"].as_f64())
                && let Some(profile) =
                    operation_geometry::outer_wall_target(m, all, frame, &faces, floor, error)?
            {
                edges.insert(0, profile.wall);
            }
            ops.extend(setup_slots);
            ops.extend(
                edges
                    .into_iter()
                    .filter(|op| !has_profile || op["kind"] != strategy_targets::OUTSIDE_PROFILE),
            );
            skipped.retain(|s: &Value| {
                !chamfered
                    .iter()
                    .any(|id| s["feature"].as_str() == Some(id.as_str()))
            });
        } else {
            ops.extend(setup_slots);
        }
        // Chamfers follow the outside contour. On the opposite side,
        // prepare the stock outline before finishing the wall. Only the
        // outline owns the complete exterior edge selection.
        let opposite_profile = outside_finish.is_some();
        let mut exterior_contour = None;
        if opposite_profile && let (Some(mesh), Some(profile)) = (mesh, outside_profile.as_mut()) {
            let (_, [_, _, part_top]) =
                bounds(&box_corners(part_lo, part_hi).map(|p| frame.point(p)));
            let edge_ids =
                operation_geometry::exterior_contour_edges(mesh, frame, &faces, profile, part_top);
            profile["contour_edge_ids"] = json!(edge_ids);
            profile["target_key"] = json!("prepare-outside-wall");
            profile["boundaries"] = json!("outer");
            profile["wall_stock_preparation"] = json!(true);
            exterior_contour = Some(json!({ "edges": edge_ids, "faces": profile["target_faces"] }));
        }
        ops.extend(outside_profile);
        ops.extend(outside_finish);
        if let (Some(mesh), Some(triangles)) = (mesh, triangles.as_deref()) {
            let chamfers =
                operation_geometry::chamfers(mesh, triangles, frame, &faces, all_features, holes);
            skipped.retain(|entry| {
                !chamfers.iter().any(|chamfer| {
                    chamfer["modeled"] == true
                        && chamfer["features"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .any(|id| *id == entry["feature"])
                })
            });
            ops.extend(chamfers);
        }
        for h in holes {
            if h.csink {
                skipped.push(skip(
                    &h.feature,
                    "No dedicated machining operation was generated for the modeled countersink."
                        .into(),
                ));
            }
        }
        let mut setup = Map::new();
        setup.insert("id".into(), json!(name));
        if opposite_profile {
            setup.insert("opposite_profile".into(), json!(true));
        }
        if let Some(contour) = exterior_contour {
            setup.insert("exterior_contour".into(), contour);
        }
        frame.describe(&mut setup);
        let edge_labels = ops
            .iter()
            .filter_map(|op| op["edge_labels"].as_object())
            .flat_map(|labels| labels.iter().map(|(id, label)| (id.clone(), label.clone())))
            .collect::<Map<_, _>>();
        if !edge_labels.is_empty() {
            setup.insert("hole_edge_labels".into(), Value::Object(edge_labels));
        }
        let hole_edge_diameters = ops
            .iter()
            .filter_map(|op| {
                Some((
                    op["edge_labels"].as_object()?,
                    op["hole_diameter"].as_f64()?,
                ))
            })
            .flat_map(|(labels, diameter)| {
                labels.keys().map(move |id| (id.clone(), json!(diameter)))
            })
            .collect::<Map<_, _>>();
        if !hole_edge_diameters.is_empty() {
            setup.insert(
                "hole_edge_diameters".into(),
                Value::Object(hole_edge_diameters),
            );
        }
        let mut seen_edges = std::collections::HashSet::new();
        let exterior_edge_ids: Vec<_> = ops
            .iter()
            .flat_map(|op| {
                let ids = if op["target_filter"] == "allOuterTopEdges" {
                    &op["edge_ids"]
                } else {
                    &op["contour_edge_ids"]
                };
                ids.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
            })
            .filter(|id| seen_edges.insert(*id))
            .collect();
        if !exterior_edge_ids.is_empty() {
            setup.insert("outer_top_edge_ids".into(), json!(exterior_edge_ids));
        }
        setup.insert("operations".into(), json!(ops));
        setups.push(Value::Object(setup));
    }

    // Nothing is covered by roughing that does not run.
    let roughs = setups.iter().any(|s| {
        s["operations"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|o| o["kind"] == strategy_targets::ROUGHING && o.get("refusal").is_none())
    });
    if !roughs {
        covered.clear();
    }

    Ok(plan_document(
        analysis,
        part,
        setups,
        covered,
        skipped,
        roughing_limits,
        warnings,
    ))
}

fn plan_document(
    analysis: &Value,
    part: Bounds,
    setups: Vec<Value>,
    covered: Vec<Value>,
    skipped: Vec<Value>,
    roughing_limits: Vec<Value>,
    warnings: Vec<PlanWarning>,
) -> Value {
    json!({
        "format": PLAN_FORMAT,
        "version": 1,
        "units": "mm",
        "source": analysis.get("binding"),
        "part": {"min": rp(part.min), "max": rp(part.max)},
        "setups": setups,
        "covered_by_roughing": covered,
        "skipped": skipped,
        "default_roughing_limits": roughing_limits,
        "warnings": warnings,
    })
}

#[cfg(test)]
mod rough_depth_tests {
    use super::*;

    #[test]
    fn bound_each_surface_in_the_setup_before_choosing_the_bottom() {
        let frame = setup_frame(&json!({
            "rotation":[[0,1,0],[0,0,1],[1,0,0]],"origin_model":[10,0,0],
            "stock":{"min":[-10,-10,-10],"max":[10,10,10]}
        }))
        .unwrap();
        let plane = json!({"kind":"plane","direction":[1,0,0]});
        let slope = json!({"kind":"plane","direction":[0,0,1]});
        let mesh = json!({"faces":[[0,1],[1,1]]});
        let tri = |x| [[x, 0., 0.], [x, 1., 0.], [x, 0., 1.]];
        let depth = |face, other, below| {
            rough_feature_floor(
                &mesh,
                &[tri(2.), tri(other)],
                &frame,
                &Default::default(),
                &HashMap::from([(0, face)]),
                0.05,
                below,
            )
        };
        assert_eq!(depth(&plane, 4., -0.05), Some(-8. - coordinate_error()));
        assert!((depth(&plane, 2.02, -0.05).unwrap() + 8.03).abs() < 1e-10);
        assert_eq!(depth(&slope, 4., -0.05), Some(-8.05));
        assert_eq!(depth(&plane, 4., -8.), None);
    }
}

#[cfg(test)]
mod warning_tests {
    use super::*;
    use crate::WarningTarget;
    use serde::Deserialize;

    fn feature(id: &str) -> WarningTarget {
        WarningTarget::Feature(id.into())
    }

    #[test]
    fn a_tapped_answer_warns_on_the_feature_it_names() {
        let hole = |id: &str| json!({"id":id, "family":HOLE_FEATURE_FAMILY, "record":{}});
        let analysis = json!({
            "features": [hole("h/1 a"), hole("h:2")],
            "resume": {"answers": {
                "hole.function:gone: 9": "tapped:M6x1",
                "hole.function:h/1 a": "tapped:Q9",
                "hole.function:h:2": "tapped:M6x1@deep",
            }},
        });
        let mut warnings = Vec::new();
        assert!(threads(&analysis, &mut warnings).is_empty());
        let mut found: Vec<_> = warnings
            .iter()
            .map(|w| (w.code, w.target.clone(), w.message.as_str(), w.to_string()))
            .collect();
        found.sort_by_key(|(code, ..)| *code as u8);
        assert_eq!(
            found,
            [
                (
                    Code::TappedSelectionUnmatched,
                    feature("gone: 9"),
                    "tapped hole selection has no matching feature",
                    "gone: 9: tapped hole selection has no matching feature".into(),
                ),
                (
                    Code::ThreadSizeUnrecognized,
                    feature("h/1 a"),
                    "tapped Q9 has no recognized thread size or pitch",
                    "h/1 a: tapped Q9 has no recognized thread size or pitch".into(),
                ),
                (
                    Code::ThreadDepthUnreadable,
                    feature("h:2"),
                    "tapped 'tapped:M6x1@deep' has an unreadable depth; not threaded",
                    "h:2: tapped 'tapped:M6x1@deep' has an unreadable depth; not threaded".into(),
                ),
            ]
        );
    }

    #[test]
    fn a_thread_that_does_not_fit_its_hole_warns_on_the_hole() {
        let thread = |full_depth| Thread {
            spec: "M6x1".into(),
            designation: "M6×1".into(),
            major: 6.,
            pitch: 1.,
            full_depth: Some(full_depth),
            drill: Some(5.),
            basis: crate::thread_recognition::ThreadBasis::AuthoredThread,
            confidence: crate::thread_recognition::Confidence::High,
            hand: None,
            optional: false,
        };
        // A 7 mm bore from Z0 to Z-5: wider than the thread's major.
        let mut hole = Hole {
            feature: "x 7".into(),
            center: json!([0., 0.]),
            top_z: 0.,
            bore_top_z: 0.,
            bottom_z: -5.,
            tip_limit_z: None,
            diameter: 7.,
            bottom: "flat".into(),
            exit_clear: None,
            enlargements: Vec::new(),
            csink: false,
            seat: None,
            thread: None,
        };
        let mut warnings = Vec::new();
        attach_thread(&mut hole, Some(&thread(3.)), &mut warnings);
        attach_thread(&mut hole, Some(&thread(8.)), &mut warnings);
        assert!(hole.thread.is_none());
        assert_eq!(
            warnings,
            [
                PlanWarning::feature(
                    Code::ThreadPilotTooLarge,
                    "x 7",
                    "M6x1 needs a pilot smaller than its major diameter",
                ),
                PlanWarning::feature(
                    Code::ThreadTooDeep,
                    "x 7",
                    "M6x1 thread depth exceeds the available 5.0 mm bore or leaves no usable length",
                ),
            ]
        );
    }

    #[test]
    fn the_plan_document_keeps_each_warning_target() {
        let warnings = vec![
            PlanWarning::job(Code::NoMesh, "no mesh: unchecked"),
            PlanWarning::feature(Code::ThroughHoleShort, "f: 3", "short"),
        ];
        let part = Bounds {
            min: [0.; 3],
            max: [1.; 3],
        };
        let document = plan_document(
            &json!({}),
            part,
            vec![],
            vec![],
            vec![],
            vec![],
            warnings.clone(),
        );
        let read = Vec::<PlanWarning>::deserialize(&document["warnings"]).unwrap();
        assert_eq!(read, warnings);
        assert_eq!(read[0].to_string(), "no mesh: unchecked");
        assert_eq!(read[1].to_string(), "f: 3: short");
    }
}

#[cfg(test)]
mod drill_point_tests {
    use super::*;

    #[test]
    fn a_drill_point_limit_comes_from_its_claimed_cone_on_the_hole_axis() {
        let stock = Bounds {
            min: [0., 0., 0.],
            max: [10., 10., 10.],
        };
        let frame = Frame::new(face_rows("top"), stock, stock, stock, Origin::default());
        let cone = json!({"kind": "cone"});
        let triangles = [
            [[4., 4., 3.], [6., 4., 3.], [5., 5., 0.5]],
            [[4., 4., 3.], [6., 4., 3.], [5., 5., 1.5]],
            [[4., 4., 3.], [6., 4., 3.], [4.8, 5., 1.]],
        ];
        let ranges = [json!([0, 1]), json!([1, 1]), json!([2, 1])];
        let cx = Context {
            frames: &HashMap::new(),
            preferred: &[],
            triangles: Some(&triangles),
            deflection: 0.,
            mesh: Some(&json!({"faces": ranges})),
            faces: &HashMap::from([(0, &cone), (1, &cone), (2, &cone)]),
            part_faces: &HashMap::new(),
            all_features: &[],
        };
        let rim = frame.point([5., 5., 3.]);
        assert_eq!(
            cx.drill_point_z(&json!({"faces": [1, 2]}), &frame, rim),
            Some(-8.5)
        );
        assert_eq!(cx.drill_point_z(&json!({"faces": [2]}), &frame, rim), None);
    }
}

#[cfg(test)]
mod seat_tests {
    use super::*;

    /// The spot target for one hole in a 10 mm plate, zeroed on its top.
    fn spot(hole: Value, countersinks: &[Value]) -> (Value, bool) {
        let stock = Bounds {
            min: [0., 0., 0.],
            max: [10., 10., 10.],
        };
        let frames = HashMap::from([(
            "top",
            Frame::new(face_rows("top"), stock, stock, stock, Origin::default()),
        )]);
        let mut features = vec![json!({"id": "h", "family": "holes", "record": hole})];
        features.extend(
            countersinks
                .iter()
                .map(|record| json!({"id": "c", "family": "countersinks", "record": record})),
        );
        let cx = Context {
            frames: &frames,
            preferred: &["top"],
            triangles: None,
            deflection: 0.,
            mesh: None,
            faces: &HashMap::new(),
            part_faces: &HashMap::from([("top", -10.)]),
            all_features: &features,
        };
        let (_, hole, _) = hole_geometry(&features[0], &cx, None, false)
            .unwrap()
            .unwrap();
        let csink = hole.csink;
        let spots = spot::Openings::default().spots(&hole_operations(&[hole]));
        (spots[0].clone(), csink)
    }

    /// A Ø3.5 through bore whose record starts `start` mm below the top.
    fn bore(start: f64) -> Value {
        json!({"axis": [0., 0., -1.], "location": [5., 5., 10. - start],
            "diameter": 3.5, "depth": 10. - start, "bottom": "through"})
    }

    fn countersink(major: f64, angle: f64, drill: f64) -> Value {
        let depth = (major - drill) / 2. / chipwise_trig::tan((angle / 2f64).to_radians());
        json!({"location": [5., 5., 10.], "axis": [0., 0., -1.], "depth": depth,
            "major_diameter": major, "drill_diameter": drill, "included_angle": angle})
    }

    fn cut(spot: &Value) -> [Value; 4] {
        ["top_z", "diameter", "included_angle", "depth_z"].map(|key| spot[key].clone())
    }

    #[test]
    fn a_countersink_on_the_bore_entry_is_spotted_whole_from_its_rim() {
        // A Ø7.5 90° seat recognized apart from its bore, which starts 2 mm
        // down: the spot runs from the rim to Ø7.5, 3.75 mm deep.
        let seat = countersink(7.5, 90., 3.5);
        assert_eq!(
            cut(&spot(bore(2.), &[seat.clone()]).0),
            [json!(0.), json!(7.5), json!(90.), json!(-3.75)]
        );
        // A 120° Ø6 seat sits 0.722 mm deep: its spot ends 3/tan 60° down.
        let shallow = countersink(6., 120., 3.5);
        let depth = shallow["depth"].as_f64().unwrap();
        assert_eq!(
            cut(&spot(bore(depth), &[shallow]).0),
            [json!(0.), json!(6.), json!(120.), json!(-1.7321)]
        );
        // A countersink of another drill size, or one whose cone ends
        // elsewhere on the axis, is not this bore's seat: a plain spot.
        assert_eq!(
            cut(&spot(bore(2.), &[countersink(7.5, 90., 5.)]).0),
            [json!(-2.), json!(3.5), Value::Null, Value::Null]
        );
        assert_eq!(
            cut(&spot(bore(2.5), &[seat]).0),
            [json!(-2.5), json!(3.5), Value::Null, Value::Null]
        );
    }

    #[test]
    fn a_countersink_mouth_on_the_hole_record_is_its_seat() {
        // The record's own seat, with the bore starting below it.
        let mut hole = bore(2.);
        hole["csink"] = countersink(7.5, 90., 3.5);
        let (target, unmachined) = spot(hole.clone(), &[]);
        assert_eq!(
            cut(&target),
            [json!(0.), json!(7.5), json!(90.), json!(-3.75)]
        );
        assert!(!unmachined);
        // A seat facing the far end, or one without its angle, is not cut
        // from this side: a plain spot, and the seat stays unmachined.
        let mut far = hole.clone();
        far["csink"]["axis"] = json!([0., 0., 1.]);
        let mut missing_angle = hole;
        missing_angle["csink"]["included_angle"] = Value::Null;
        for other in [far, missing_angle] {
            let (target, unmachined) = spot(other, &[]);
            assert_eq!(
                cut(&target),
                [json!(-2.), json!(3.5), Value::Null, Value::Null]
            );
            assert!(unmachined);
        }
    }
}

#[cfg(test)]
mod finish_surface_tests {
    use super::*;

    /// The default Parallel pass covers sculpted faces within one slope band.
    #[test]
    fn parallel_is_suggested_only_within_one_slope_band() {
        let stock = Bounds {
            min: [0., 0., 0.],
            max: [10., 10., 10.],
        };
        // Zeroed on the stock top: model Z10 is Z0.
        let frame = Frame::new(face_rows("top"), stock, stock, stock, Origin::default());
        // A facet that drops `fall` over 1 mm leans atan(fall) from level:
        // 0.5 is about 27 degrees, 2 about 63.
        let facet = |fall: f64, z: f64| [[2., 2., z], [3., 2., z - fall], [2., 3., z]];
        let level = facet(0., 8.);
        let shallow = facet(0.5, 8.);
        let steep = facet(2., 8.);
        let part = (stock.min, stock.max);
        let surface = |kind: &str, family: &str, triangles: &[Tri]| {
            let analysis = json!({
                "faces": [{"id": 0, "kind": kind}],
                "features": [{"family": family, "faces": [0]}],
            });
            let mesh = json!({"faces": [[0, triangles.len()]]});
            parallel_finish_surface(&analysis, &mesh, triangles, &frame, part)
        };
        assert_eq!(
            surface("sphere", "fillets", &[level, shallow]),
            Some((-2.5, vec![0]))
        );
        assert_eq!(surface("sphere", "fillets", &[level, shallow, steep]), None);
        assert_eq!(
            surface("freeform", "fillets", &[steep]),
            Some((-4., vec![0]))
        );
        // A flat face is the flat finish's, and a hole's faces are the
        // hole's: neither is a surface to finish.
        assert_eq!(surface("plane", "fillets", &[level]), None);
        assert_eq!(
            surface("sphere", HOLE_FEATURE_FAMILY, &[level, shallow, steep]),
            None
        );
    }

    /// The surface pass can finish a shallow concave fillet across the tool.
    /// Wall corners and convex rounds have their own passes.
    #[test]
    fn only_a_concave_fillet_across_the_tool_is_a_surface_to_finish() {
        let stock = Bounds {
            min: [0., 0., 0.],
            max: [10., 10., 10.],
        };
        let frame = Frame::new(face_rows("top"), stock, stock, stock, Origin::default());
        let part = (stock.min, stock.max);
        let level = [[2., 2., 8.], [3., 2., 8.], [2., 3., 8.]];
        let shallow = [[2., 2., 8.], [3., 2., 7.5], [2., 3., 8.]];
        let fillet = |axis: [f64; 3], side: &str| {
            let analysis = json!({
                "faces": [{"id": 0, "kind": "cylinder", "direction": axis}],
                "features": [{"family": "fillets", "faces": [0], "record": {"side": side}}],
            });
            let mesh = json!({"faces": [[0, 2]]});
            parallel_finish_surface(&analysis, &mesh, &[level, shallow], &frame, part)
        };
        assert_eq!(fillet([1., 0., 0.], "concave"), Some((-2.5, vec![0])));
        assert_eq!(fillet([0., 0., 1.], "concave"), None);
        assert_eq!(fillet([1., 0., 0.], "convex"), None);
    }
}

#[test]
fn radial_thread_uses_the_pilot_in_the_index_chart() {
    let mut part =
        crate::analyse_step(include_bytes!("../../../cam/fixtures/coupons/holes.step")).unwrap();
    let feature = part.analysis["features"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|f| f["id"] == "holes:7")
        .unwrap();
    feature["record"]["axis"] = json!([-1., 0., 0.]);
    feature["record"]["location"] = json!([10., 0., 0.]);
    let setup = json!({"rotation":[[0.,1.,0.],[0.,0.,1.],[1.,0.,0.]], "origin_model":[11.,0.,0.]});
    let templates = holes_along_axis(&part, &setup).unwrap();
    let target = templates
        .iter()
        .find(|target| target["kind"] == strategy_targets::THREAD)
        .unwrap();
    assert_eq!(target["features"], json!(["holes:7"]));
    assert_eq!(target["major"], 5.);
    assert_eq!(target["start_diameter"], 4.2);
    assert_eq!(target["pitch"], 0.8);
    assert_eq!(target["top_z"], -1.);
    assert_eq!(target["index_chart"], true);
    // A tap drill's diameter alone: pickable, but not a thread the part asks for.
    assert_eq!(target["optional_thread"], true);

    let mut plain = part.analysis["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "holes:7")
        .unwrap()
        .clone();
    plain["id"] = json!("holes:plain");
    plain["record"]["diameter"] = json!(12.);
    plain["record"]["depth"] = json!(25.);
    part.analysis["features"]
        .as_array_mut()
        .unwrap()
        .push(plain);
    let threads = crate::verification::threaded_holes(&part);
    assert!(!threads.iter().any(|t| t.feature == "holes:7"));
    assert!(!threads.iter().any(|t| t.feature == "holes:plain"));
}
