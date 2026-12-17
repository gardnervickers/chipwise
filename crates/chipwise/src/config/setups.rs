//! Setup edits: how a setup holds the part, and what it looks like resolved,
//! without planning toolpaths.

use chipwise_cam::{Part, SetupAxes, SetupAxis, tool_axis};
use serde_json::{Map, Value, json};

use super::{Draft, compat, native_origin, object, string};

/// Edit keys that turn the part or set its heights. The rest are the
/// setup's settings.
const SETUP_KEYS: [&str; 12] = [
    "faceUp",
    "axes",
    "x",
    "y",
    "z",
    "flip",
    "turn",
    "heights",
    "threeAxis",
    "chuck",
    "rotaryReversed",
    "stock",
];

/// The setup's heights after an edit: each of clearance and retract is
/// replaced when sent, and cleared by null.
fn edited_heights(
    heights: &chipwise_cam::SetupHeights,
    body: &Map<String, Value>,
) -> Result<chipwise_cam::SetupHeights, String> {
    let Some(value) = body.get("heights") else {
        return Ok(heights.clone());
    };
    let mut merged = serde_json::to_value(heights).map_err(|error| error.to_string())?;
    for (key, height) in object(value, "heights")? {
        merged[key.as_str()] = height.clone();
    }
    let merged: chipwise_cam::SetupHeights =
        serde_json::from_value(merged).map_err(|error| format!("heights: {error}"))?;
    merged.validate()?;
    Ok(merged)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| a[i] * b[i]).sum()
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// A direction for one axis: given outright, or from a picked face or edge
/// pointed the way the axis already runs.
fn axis_from(
    part: &Part,
    value: &Value,
    toward: [f64; 3],
    name: &str,
) -> Result<SetupAxis, String> {
    let fields = object(value, name)?;
    if let Some(pick) = fields.get("pick") {
        let pick = tool_axis::parse_pick(string(pick, "pick")?)?;
        return Ok(SetupAxis {
            direction: tool_axis::direction(part, pick, toward)?,
            from: Some(pick),
        });
    }
    if let Some(points) = fields.get("points") {
        // From the first picked point toward the second.
        let [from, to]: [[f64; 3]; 2] = serde_json::from_value(points.clone())
            .map_err(|_| format!("{name} points must be two XYZ points"))?;
        return Ok(SetupAxis::along(std::array::from_fn(|i| to[i] - from[i])));
    }
    let direction: [f64; 3] =
        serde_json::from_value(fields.get("direction").cloned().unwrap_or_default())
            .map_err(|_| format!("{name} needs a pick, two points or an XYZ direction"))?;
    Ok(SetupAxis::along(direction))
}

/// The setup's axes after an edit. Keys apply in a fixed order: a face or
/// whole axes, then picked or typed axes (Z first), then flips and turns.
pub(super) fn edited_axes(
    part: &Part,
    axes: SetupAxes,
    body: &Map<String, Value>,
) -> Result<SetupAxes, String> {
    let mut axes = axes;
    if let Some(face) = body.get("faceUp") {
        let face = string(face, "faceUp")?;
        axes = SetupAxes::facing(face).ok_or_else(|| format!("unknown part face {face}"))?;
    }
    if let Some(value) = body.get("axes") {
        axes = serde_json::from_value(value.clone()).map_err(|error| format!("axes: {error}"))?;
    }
    if let Some(value) = body.get("z") {
        let [x, y, z] = axes.rows()?;
        axes.z = axis_from(part, value, z, "z")?;
        // Keep X, or another of the old axes, square to the new Z.
        if body.get("x").is_none() && body.get("y").is_none() {
            let new_z = axes.z.direction;
            if let Some(&x) = [x, y, z, [1., 0., 0.], [0., 1., 0.]]
                .iter()
                .find(|axis| dot(**axis, new_z).abs() < 1e-6)
            {
                axes.x = SetupAxis::along(x);
            }
        }
    }
    if let (Some(x_value), Some(y_value), None) = (body.get("x"), body.get("y"), body.get("z")) {
        // X and Y picked: Z is X × Y.
        let [x, y, _] = axes.rows()?;
        let x = axis_from(part, x_value, x, "x")?;
        let y = axis_from(part, y_value, y, "y")?;
        axes = SetupAxes {
            z: SetupAxis::along(cross(x.direction, y.direction)),
            x,
        };
    } else if let Some(value) = body.get("x") {
        let [x, _, z] = axes.rows()?;
        axes.x = axis_from(part, value, x, "x")?;
        // An X along the setup's Z lays the part down: Z takes X's old
        // place, unless a new Z was asked for too.
        let picked = axes.x.direction;
        let length = dot(picked, picked).sqrt();
        if body.get("z").is_none() && length > 0. && (dot(picked, z) / length).abs() > 1. - 1e-6 {
            axes.z = SetupAxis::along(x);
        }
    } else if let Some(value) = body.get("y") {
        // Y runs where it is picked; X is then Y × Z.
        let [_, y, z] = axes.rows()?;
        let picked = axis_from(part, value, y, "y")?;
        axes.x = SetupAxis {
            direction: cross(picked.direction, z),
            from: picked.from,
        };
    }
    if let Some(flip) = body.get("flip") {
        let axis = match string(flip, "flip")? {
            "x" => 0,
            "y" => 1,
            "z" => 2,
            _ => return Err("flip must be x, y or z".into()),
        };
        axes = axes.flipped(axis);
    }
    if let Some(turn) = body.get("turn") {
        let quarters = turn
            .as_i64()
            .ok_or("turn must be a whole number of quarter turns")?;
        for _ in 0..quarters.rem_euclid(4) {
            axes = axes.turned()?;
        }
    }
    axes.rows()?;
    Ok(axes)
}

impl Draft {
    /// Add a setup from a partial setup: a face (default the top) or axes,
    /// and any of the setup's settings. Returns its ID.
    pub(super) fn create_setup(&mut self, body: &Value, part: &Part) -> Result<Value, String> {
        let fields = object(body, "setup")?;
        let face = match fields.get("faceUp").or_else(|| fields.get("side")) {
            Some(face) => string(face, "faceUp")?,
            None => "top",
        };
        let fixture = fields
            .get("fixture")
            .map(|value| string(value, "fixture"))
            .transpose()?;
        let id = self.add_setup(face, fixture)?;
        let rest: Map<String, Value> = fields
            .iter()
            .filter(|(key, _)| !matches!(key.as_str(), "side" | "faceUp" | "fixture"))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let applied = if rest.is_empty() {
            self.prepare(part).map(drop)
        } else {
            self.edit_setup(&id, &Value::Object(rest), part).map(drop)
        };
        if let Err(reason) = applied {
            self.engine.setups.retain(|setup| setup.id != id);
            return Err(reason);
        }
        Ok(json!({"setupId":id}))
    }

    /// Change how a setup holds the part and any of its settings.
    pub(super) fn edit_setup(
        &mut self,
        id: &str,
        body: &Value,
        part: &Part,
    ) -> Result<Value, String> {
        let fields = object(body, "setup")?;
        let index = self.setup_index(id)?;
        // The setup as edited, read whole before anything changes.
        let before = self.engine.setups[index].clone();
        let mut setup = before.clone();
        setup.axes = edited_axes(part, before.axes, fields)?;
        setup.heights = edited_heights(&before.heights, fields)?;
        if let Some(value) = fields.get("threeAxis") {
            setup.three_axis = value.as_bool().ok_or("threeAxis must be true or false")?;
        }
        if let Some(value) = fields.get("rotaryReversed") {
            setup.rotary_reversed = value
                .as_bool()
                .ok_or("rotaryReversed must be true or false")?;
        }
        if let Some(value) = fields.get("chuck") {
            let chuck: Option<chipwise_cam::fixtures::Chuck> =
                serde_json::from_value(value.clone()).map_err(|error| format!("chuck: {error}"))?;
            if let Some(chuck) = &chuck {
                chuck.validate()?;
            }
            setup.chuck = chuck;
        }
        let mut settings: Map<String, Value> = fields
            .iter()
            .filter(|(key, _)| !SETUP_KEYS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        // A setup that holds the part still turns it about no line.
        if setup.three_axis && !before.three_axis {
            settings.insert("rotaryAxis".into(), Value::Null);
        }
        // A round blank can move with its setup axis. Validate the replacement
        // stock and setup as one state so a failed edit leaves both intact.
        let old_stock = if let Some(stock) = fields.get("stock") {
            if index != 0 {
                return Err("Edit the starting stock from the first setup.".into());
            }
            object(stock, "stock")?;
            Some(std::mem::replace(
                &mut self.settings["stock"],
                stock.clone(),
            ))
        } else {
            None
        };
        self.engine.setups[index] = setup;
        let applied = if settings.is_empty() {
            self.prepare(part).map(drop)
        } else {
            self.edit(
                "setupSettings",
                Some(id),
                &Value::Object(settings),
                None,
                part,
            )
            .map(drop)
        };
        if let Err(reason) = applied {
            self.engine.setups[index] = before;
            if let Some(stock) = old_stock {
                self.settings["stock"] = stock;
            }
            return Err(reason);
        }
        Ok(json!({"setupId":id}))
    }

    /// This draft moved onto a changed model: every pick renumbered to the
    /// new part's faces and edges, and what could not be matched reported.
    /// A dropped body role is cleared. An unresolved geometry pick has no
    /// safe default, so only the preview report is available in that case.
    pub fn reimport(&self, old: &Part, new: &Part) -> (Option<Draft>, Value) {
        use chipwise_cam::reimport;
        let matches = reimport::matches(old, new);
        let mut draft = self.clone();
        let mut detached = reimport::renumber(&mut draft.engine, &matches);
        // Body picks name bodies of the file; those the new model has no
        // more, such as the product it now machines, are dropped.
        let bodies = chipwise_cam::bodies::bodies(new);
        let selection = &mut draft.engine.bodies;
        for slot in [
            &mut selection.part,
            &mut selection.stock,
            &mut selection.fixture,
        ] {
            if slot
                .as_ref()
                .is_some_and(|id| !bodies.iter().any(|body| body.id == *id))
            {
                *slot = None;
            }
        }
        if selection.validate(&bodies).is_err() {
            *selection = Default::default();
        }
        let before = &self.engine.bodies;
        for (role, previous, retained) in [
            ("part", &before.part, &selection.part),
            ("stock", &before.stock, &selection.stock),
            ("fixture", &before.fixture, &selection.fixture),
        ] {
            if let (Some(id), None) = (previous, retained) {
                detached.push(reimport::Detached {
                    kind: "body",
                    id: role.into(),
                    picks: vec![id.clone()],
                });
            }
        }
        for (id, values) in &mut draft.setup_settings {
            let picks = reimport::renumber_value(values, &matches);
            if !picks.is_empty() {
                detached.push(reimport::Detached {
                    kind: "setup",
                    id: id.clone(),
                    picks,
                });
            }
        }
        for (id, edit) in &mut draft.ops {
            let picks = reimport::renumber_settings(&mut edit.params, &matches);
            if !picks.is_empty() {
                detached.push(reimport::Detached {
                    kind: "operation",
                    id: id.clone(),
                    picks,
                });
            }
        }
        // The engine job and the client's values name the same picks: one
        // entry for each setup and operation, each pick once.
        let mut merged: Vec<reimport::Detached> = Vec::new();
        for entry in detached {
            match merged
                .iter_mut()
                .find(|seen| seen.kind == entry.kind && seen.id == entry.id)
            {
                Some(seen) => {
                    for pick in entry.picks {
                        if !seen.picks.contains(&pick) {
                            seen.picks.push(pick);
                        }
                    }
                }
                None => merged.push(entry),
            }
        }
        let report = reimport::report(old, new, &matches, merged);
        let applicable = report.detached.iter().all(|entry| entry.kind == "body");
        (applicable.then_some(draft), json!(report))
    }

    /// Remove a setup. Its operations go with it only when asked.
    pub(super) fn delete_setup(&mut self, id: &str, body: &Value) -> Result<Value, String> {
        self.setup_index(id)?;
        let with_ops = body
            .get("withOps")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let used = self
            .engine
            .operations
            .iter()
            .any(|op| op.setup == id && op.enabled && !self.is_deleted(&op.id));
        if used && !with_ops {
            return Err(format!(
                "Setup {id} has operations; delete them with it, or move them first"
            ));
        }
        self.engine.operations.retain(|op| op.setup != id);
        self.engine.setups.retain(|setup| setup.id != id);
        self.setup_settings.remove(id);
        self.setup_fixtures.remove(id);
        Ok(json!({"setupId":id}))
    }

    fn setup_index(&self, id: &str) -> Result<usize, String> {
        self.engine
            .setups
            .iter()
            .position(|setup| setup.id == id)
            .ok_or_else(|| format!("unknown setup {id:?}"))
    }

    /// The setup as an edit would leave it, resolved for the viewport: its
    /// frame, stock and part boxes in the setup frame, and the snap points
    /// of both boxes in the model. Nothing is applied or planned.
    pub fn setup_preview(&self, id: &str, body: &Value, part: &Part) -> Result<Value, String> {
        let fields = object(body, "setup")?;
        let index = self.setup_index(id)?;
        let mut job = self.prepare(part)?;
        let mut setup = job.setups[index].clone();
        setup.axes = edited_axes(part, setup.axes, fields)?;
        let origin = match fields.get("origin").filter(|value| !value.is_null()) {
            Some(value) => Some(value),
            None => self
                .setup_settings
                .get(id)
                .and_then(|values| values.get("origin")),
        };
        if let Some(value) = origin {
            setup.origin = compat::configure_origin(native_origin(value)?, value)?;
        }
        if let Some(pick) = setup.origin.pick {
            setup.origin.picked = Some(tool_axis::pick_point(part, pick)?);
        }
        // The stock as the plan will hold it: measured round the part, and
        // sticking out of the chuck.
        job.setups[index] = setup;
        job.stock = chipwise_cam::rotary_plan::held_stock(&job, part)?;
        chipwise_cam::rotary_plan::seat_on_rotary(&mut job, part)?;
        let setup = &job.setups[index];
        let frame = chipwise_cam::plan::setup_coordinates(part.bbox, &job.stock, setup)?;
        let rows = frame.rotation;
        let o = frame.origin_model;
        let to_setup = |p: [f64; 3]| {
            std::array::from_fn(|i| dot(rows[i], std::array::from_fn(|j| p[j] - o[j])))
        };
        let to_model = |p: [f64; 3]| -> [f64; 3] {
            std::array::from_fn(|j| o[j] + (0..3).map(|i| rows[i][j] * p[i]).sum::<f64>())
        };
        let part_box = {
            let corners: Vec<[f64; 3]> = (0..8)
                .map(|c| {
                    to_setup(std::array::from_fn(|i| {
                        if c >> i & 1 == 0 {
                            part.bbox.min[i]
                        } else {
                            part.bbox.max[i]
                        }
                    }))
                })
                .collect();
            let min =
                std::array::from_fn(|i| corners.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min));
            let max = std::array::from_fn(|i| {
                corners
                    .iter()
                    .map(|p| p[i])
                    .fold(f64::NEG_INFINITY, f64::max)
            });
            chipwise_cam::Bounds { min, max }
        };
        // Corners, edge middles, face centres and the centre of a box.
        let snaps = |b: chipwise_cam::Bounds| -> Vec<Value> {
            let mut points = Vec::with_capacity(27);
            for z in 0..3 {
                for y in 0..3 {
                    for x in 0..3 {
                        let at =
                            |i: usize, k: usize| b.min[i] + (b.max[i] - b.min[i]) * k as f64 / 2.;
                        let pick = ["min", "center", "max"];
                        points.push(json!({"x":pick[x], "y":pick[y], "z":pick[z],
                            "point":to_model([at(0, x), at(1, y), at(2, z)])}));
                    }
                }
            }
            points
        };
        Ok(json!({
            "id": id,
            "faceUp": setup.axes.face(),
            "axes": setup.axes,
            "frame": {"rotation": rows, "origin": o},
            // The setup's X, Y and Z in the model, for the compass.
            "compass": {"x": rows[0], "y": rows[1], "z": rows[2]},
            "stock": frame.stock,
            "part": part_box,
            "snaps": {"stock": snaps(frame.stock), "model": snaps(part_box)},
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLIND_HOLE: &[u8] = include_bytes!("../../../../cam/fixtures/coupons/blind-hole.step");

    /// Z from a hole's cylinder axis, a face's normal, two points, or X and
    /// Y together.
    #[test]
    fn axes_come_from_round_faces_planes_points_and_x_with_y() {
        let part = chipwise_cam::analyse_step(BLIND_HOLE).unwrap();
        let faces = part.analysis["faces"].as_array().unwrap();
        let id = |kind: &str, direction: [f64; 3]| {
            faces
                .iter()
                .find(|face| {
                    face["kind"] == kind
                        && (kind != "plane"
                            || serde_json::from_value::<[f64; 3]>(face["direction"].clone())
                                .is_ok_and(|d| d == direction))
                })
                .and_then(|face| face["id"].as_u64())
                .unwrap_or_else(|| panic!("no {kind} face"))
        };
        let edit = |body: Value| {
            edited_axes(&part, SetupAxes::default(), body.as_object().unwrap())
                .map(|axes| axes.rows().unwrap())
        };
        // The hole's wall is a cylinder about the model's Z; its axis keeps
        // pointing up, the way Z already ran.
        let hole = id("cylinder", [0.; 3]);
        assert_eq!(
            edit(json!({"z":{"pick":format!("face-{hole}")}})).unwrap()[2],
            [0., 0., 1.]
        );
        let side = id("plane", [1., 0., 0.]);
        let rows = edit(json!({"z":{"pick":format!("face-{side}")}})).unwrap();
        assert_eq!(rows[2], [1., 0., 0.]);
        assert_eq!(
            edit(json!({"z":{"points":[[0, 0, 0], [0, -5, 0]]}})).unwrap()[2],
            [0., -1., 0.]
        );
        let rows = edit(json!({"x":{"direction":[0, 1, 0]},"y":{"direction":[0, 0, 1]}})).unwrap();
        assert_eq!(rows, [[0., 1., 0.], [0., 0., 1.], [1., 0., 0.]]);
        assert!(edit(json!({"z":{"pick":"vertex-1"}})).is_err());
        // An X picked along Z lays the part down: Z takes the old X.
        let rows = edit(json!({"x":{"pick":format!("face-{hole}")}})).unwrap();
        assert_eq!(rows[2], [1., 0., 0.]);
        assert_eq!(rows[0][2].abs(), 1.);
    }

    #[test]
    fn a_rotary_zero_follows_the_exposed_end_after_reconcile() {
        let part = chipwise_cam::analyse_step(BLIND_HOLE).unwrap();
        let mut draft = Draft::new("blind-hole.step", &part.sha256);
        draft.add_setup("top", Some("none")).unwrap();
        draft.settings["machine"]["profileId"] = json!("xyza-table");
        draft.settings["stock"] = json!({"mode":"cylinder","axis":"x","grow":1.,"ends":1.});
        let planned = chipwise_cam::Planner::default()
            .outline(
                &part,
                draft.prepare(&part).unwrap(),
                &chipwise_cam::engine::NextRegistry::default(),
            )
            .unwrap();
        draft.reconcile(&planned);
        let setup = draft.setup_preview("top", &json!({}), &part).unwrap();
        assert_eq!(setup["stock"]["max"][0], 0.);
        draft.engine.setups[0].rotary_reversed = true;
        let reversed = draft.setup_preview("top", &json!({}), &part).unwrap();
        assert_eq!(reversed["stock"]["min"][0], 0.);
        for i in 1..3 {
            assert_eq!(setup["frame"]["origin"][i], reversed["frame"]["origin"][i]);
        }
        let shifted = draft.setup_preview(
            "top",
            &json!({"origin":{"x":"center","offset":[0.,0.,1.]}}),
            &part,
        );
        assert!(shifted.unwrap_err().contains("only shift along X"));
    }

    /// A zero picked on a hole's wall sits on the hole's centre line in X
    /// and Y, with Z0 still on the stock top.
    #[test]
    fn a_zero_picked_on_a_hole_sits_on_its_centre() {
        let part = chipwise_cam::analyse_step(BLIND_HOLE).unwrap();
        let hole = part.analysis["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|face| face["kind"] == "cylinder")
            .and_then(|face| face["id"].as_u64())
            .unwrap();
        let mut draft = Draft::new("blind-hole.step", "");
        draft.add_setup("top", None).unwrap();
        let preview = draft
            .setup_preview(
                "top",
                &json!({"origin":{"pick":format!("face-{hole}"),"z":"stockTop"}}),
                &part,
            )
            .unwrap();
        let origin: [f64; 3] = serde_json::from_value(preview["frame"]["origin"].clone()).unwrap();
        let centre = tool_axis::pick_point(
            &part,
            tool_axis::parse_pick(&format!("face-{hole}")).unwrap(),
        )
        .unwrap();
        assert!((origin[0] - centre[0]).abs() < 1e-9 && (origin[1] - centre[1]).abs() < 1e-9);
        let stock_top = part.bbox.max[2] + 1.;
        assert!((origin[2] - stock_top).abs() < 1e-9, "{origin:?}");
    }
}
