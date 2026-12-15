//! What the workbench offers and accepts as picks, checked on coupons.
//!
//! A job's outline recognises its setups, operations and their geometry
//! without planning a toolpath, and it is what target edits are validated
//! against. These tests open a coupon the way a session does (outline, draft,
//! snapshot) and edit the draft directly, so none of them plans a path.

use chipwise_cam::{
    Part, Planned, Planner, analyse_step,
    spec::{self, adaptive},
};
use serde_json::{Value, json};

use crate::{
    draft::{Draft, read_draft},
    geometry,
    presentation::{self, MotionSummary},
    sessions::application_registry,
};

const CUBE: &[u8] = include_bytes!("../../../cam/fixtures/step-units/cube-mm.step");
const POCKET: &[u8] = include_bytes!("../../../cam/fixtures/coupons/pocket.step");
const HOLES: &[u8] = include_bytes!("../../../cam/fixtures/coupons/holes.step");
const FLIP: &[u8] = include_bytes!("../../../cam/fixtures/coupons/flip.step");

/// A coupon open on the workbench, before anything is planned.
struct Bench {
    part: Part,
    draft: Draft,
    outline: Planned,
}

impl Bench {
    fn open(name: &str, step: &[u8]) -> Self {
        let part = analyse_step(step).unwrap();
        let mut draft = crate::authored::draft(name, &part, false);
        let outline = Planner::default()
            .outline(
                &part,
                draft.prepare_for_plan(&part).unwrap(),
                application_registry(),
            )
            .unwrap();
        draft.reconcile(&outline);
        Self {
            part,
            draft,
            outline,
        }
    }

    /// Apply a workbench edit and outline the edited job, as a session does
    /// before it plans. A refused edit leaves the bench as it was.
    fn edit(&mut self, action: &str, id: Option<&str>, body: Value) -> Result<Value, String> {
        let mut draft = self.draft.clone();
        let result = draft.edit(action, id, &body, Some(&self.outline), &self.part)?;
        self.draft = draft;
        self.outline_again();
        Ok(result)
    }

    fn outline_again(&mut self) {
        self.outline = Planner::default()
            .outline(
                &self.part,
                self.draft.prepare(&self.part).unwrap(),
                application_registry(),
            )
            .unwrap();
        self.draft.reconcile(&self.outline);
    }

    fn snapshot(&self) -> Value {
        presentation::snapshot(
            "coupon",
            1,
            &self.draft,
            Some(&self.part),
            Some(&self.outline),
            false,
            false,
            &MotionSummary::default(),
            None,
            false,
            None,
            None,
        )
    }

    fn features(&self, setup: &str) -> Vec<Value> {
        let features = geometry::features(&self.part, &self.outline, Some(setup)).unwrap();
        features.as_array().unwrap().clone()
    }
}

fn ops(snapshot: &Value) -> impl Iterator<Item = &Value> {
    snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
}

fn op<'a>(snapshot: &'a Value, id: &str) -> &'a Value {
    ops(snapshot)
        .find(|op| op["id"] == id)
        .unwrap_or_else(|| panic!("{id} is not in the snapshot"))
}

fn has_picks(targets: &Value) -> bool {
    targets.as_object().is_some_and(|picks| !picks.is_empty())
}

/// Ids of the features of one kind carrying a tag, sorted.
fn tagged<'a>(features: &'a [Value], kind: &str, tag: &str) -> Vec<&'a str> {
    let mut ids: Vec<_> = features
        .iter()
        .filter(|feature| {
            feature["kind"] == kind && feature["tags"].as_array().unwrap().contains(&json!(tag))
        })
        .map(|feature| feature["id"].as_str().unwrap())
        .collect();
    ids.sort_unstable();
    ids
}

// A generated outline never supplies authored picks. Deliberately select
// the reported STEP members, without copying derived chains, scope summaries,
// or machining sites into the request. Roughing coverage is not a selector.
fn offered_targets_are_accepted_back(name: &str, step: &[u8]) {
    let mut bench = Bench::open(name, step);
    let initial = bench.snapshot();
    let offered: Vec<_> = ops(&initial)
        .filter(|op| op["enabled"] == true && op["kind"] != adaptive::KIND)
        .filter_map(|op| {
            let mut picks = json!({});
            for key in ["faces", "edges", "features"] {
                if let Some(members) = op["resolvedTargets"].get(key) {
                    picks[key] = members.clone();
                }
            }
            has_picks(&picks).then_some((op, picks))
        })
        .collect();
    assert!(!offered.is_empty(), "{name} offers no picks");
    // Each set is checked against the job as it was offered; the job is
    // outlined once more with all of them taken back.
    let mut draft = bench.draft.clone();
    for (op, picks) in &offered {
        assert_eq!(op["targets"], json!({}));
        let id = op["id"].as_str().unwrap();
        draft
            .edit(
                "edit",
                Some(id),
                &json!({"targets":picks}),
                Some(&bench.outline),
                &bench.part,
            )
            .unwrap_or_else(|reason| panic!("{name} {}: {}: {reason}", op["name"], picks));
    }
    bench.draft = draft;
    bench.outline_again();
    let taken = bench.snapshot();
    for (before, picks) in offered {
        let id = before["id"].as_str().unwrap();
        let after = op(&taken, id);
        assert_eq!(after["targets"], picks, "{name} {id}");
        assert_eq!(after["targetsAuthored"], true, "{name} {id}");
        assert_eq!(before["targetsAuthored"], false, "{name} {id}");
    }
}

#[test]
fn cube_offered_targets_are_accepted_back() {
    offered_targets_are_accepted_back("cube.step", CUBE);
}

#[test]
fn pocket_offered_targets_are_accepted_back() {
    offered_targets_are_accepted_back("pocket.step", POCKET);
}

#[test]
fn holes_offered_targets_are_accepted_back() {
    offered_targets_are_accepted_back("holes.step", HOLES);
}

#[test]
fn flip_offered_targets_are_accepted_back() {
    offered_targets_are_accepted_back("flip.step", FLIP);
}

// Whole-part roughing covers fillets, steps and risers, but only pockets,
// bores and floors aim it, so it offers no picks of its own (#35).
#[test]
fn whole_part_roughing_can_be_aimed_at_a_pocket_and_released() {
    let mut bench = Bench::open("pocket.step", POCKET);
    let initial = bench.snapshot();
    let rough = ops(&initial)
        .find(|op| op["kind"] == adaptive::KIND && op["name"] == "Rough stock")
        .expect("whole-part roughing")
        .clone();
    let id = rough["id"].as_str().unwrap();
    assert_eq!(rough["targets"], json!({}), "{rough}");
    assert_eq!(rough["targetsAuthored"], false, "{rough}");

    let pockets: Vec<_> = bench
        .features("top")
        .into_iter()
        .filter(|feature| {
            Some(feature["kind"].as_str().unwrap()) == geometry::feature_kind("pockets")
        })
        .collect();
    assert_eq!(pockets.len(), 1, "{pockets:?}");
    let pocket = pockets[0]["id"].clone();
    bench
        .edit("edit", Some(id), json!({"targets":{"features":[pocket]}}))
        .unwrap();
    let aimed = bench.snapshot();
    let aimed = op(&aimed, id);
    assert_eq!(aimed["targets"], json!({"features":[pocket]}), "{aimed}");
    assert_eq!(aimed["targetsAuthored"], true, "{aimed}");

    bench
        .edit("edit", Some(id), json!({"targets":{"whole":true}}))
        .unwrap();
    let whole = bench.snapshot();
    let whole = op(&whole, id);
    assert_eq!(whole["targets"], json!({"whole":true}), "{whole}");
    assert_eq!(whole["targetsAuthored"], true, "{whole}");

    // A face the part does not have is refused, and the job keeps its picks.
    let refused = bench
        .edit("edit", Some(id), json!({"targets":{"faces":["face-9999"]}}))
        .unwrap_err();
    assert!(
        refused.starts_with("Geometry selection was not applied."),
        "{refused}"
    );
    assert_eq!(op(&bench.snapshot(), id)["targets"], json!({"whole":true}));
}

// A contour on an added bottom setup offers the outer edges of the face that
// is then on top, and takes them back as edges or as the walls below them.
#[test]
fn flipped_contour_picker_resolves_outer_edges_and_walls() {
    let mut bench = Bench::open("cube.step", CUBE);
    bench
        .edit("setup", None, json!({"side":"bottom","fixture":"vise"}))
        .unwrap();
    let snapshot = bench.snapshot();
    let flip = snapshot["setups"]
        .as_array()
        .unwrap()
        .iter()
        .find(|setup| setup["side"] == "bottom")
        .expect("added bottom setup");
    assert_eq!(flip["wcs"], "G55", "{flip}");
    let setup = flip["id"].as_str().unwrap().to_owned();

    let features = bench.features(&setup);
    // A cube has four edges around each end face and four walls between them.
    let outer = tagged(&features, geometry::EDGE, "outer");
    assert_eq!(outer.len(), 4, "{outer:?}");
    assert_eq!(tagged(&features, geometry::EDGE, "contour-edge"), outer);
    let top = tagged(&features, geometry::EDGE, "top");
    assert_eq!(top, outer);
    let walls = tagged(&features, geometry::FACE, "outer-wall");
    assert_eq!(walls.len(), 4, "{walls:?}");
    // The flipped setup's top edges are not the first setup's.
    let first = bench.features("top");
    let first_outer = tagged(&first, geometry::EDGE, "outer");
    assert_eq!(first_outer.len(), 4);
    assert!(outer.iter().all(|edge| !first_outer.contains(edge)));
    // Each outer edge runs along the top of exactly one wall.
    for edge in &outer {
        let edge = features.iter().find(|row| row["id"] == *edge).unwrap();
        let beside = walls
            .iter()
            .filter(|wall| edge["faces"].as_array().unwrap().contains(&json!(wall)))
            .count();
        assert_eq!(beside, 1, "{edge}");
    }

    let contour = spec::native_spec(spec::targets::OUTSIDE_PROFILE.as_str())
        .unwrap()
        .client_kinds[0]
        .id;
    let added = bench
        .edit(
            "add",
            None,
            json!({"kind":contour,"setup":setup,"targets":{"filter":"allOuterTopEdges"}}),
        )
        .unwrap();
    let id = added["opId"].as_str().unwrap().to_owned();
    let contour = bench.snapshot();
    let contour = op(&contour, &id);
    assert_eq!(contour["targets"], json!({"filter":"allOuterTopEdges"}));
    assert_eq!(
        contour["resolvedTargets"]["edges"],
        json!(outer),
        "{contour}"
    );
    for (key, picks) in [("edges", &outer), ("faces", &walls)] {
        bench
            .edit("edit", Some(&id), json!({"targets":{(key):picks}}))
            .unwrap();
        assert_eq!(op(&bench.snapshot(), &id)["targets"][key], json!(picks));
    }
}

// A wall with no band rim at one height is refused by what is missing and how
// to pick it instead, never by its native face number, for one wall and for
// several (#534). The only number outside the operation name is the wall count.
#[test]
fn unresolved_wall_refusal_counts_walls_without_native_numbers() {
    let mut bench = Bench::open("holes.step", HOLES);
    let features = bench.features("top");
    let walls: Vec<_> = features
        .iter()
        .filter(|row| {
            row["kind"] == "hole" && row["holeKinds"].as_array().is_some_and(Vec::is_empty)
        })
        .map(|hole| {
            features
                .iter()
                .find(|row| {
                    row["shape"] == "cylinder"
                        && hole["faces"].as_array().unwrap().contains(&row["id"])
                })
                .expect("plain bore wall")["id"]
                .clone()
        })
        .collect();
    assert_eq!(walls.len(), 3, "{walls:?}");
    let contour = spec::native_spec(spec::targets::OUTSIDE_PROFILE.as_str())
        .unwrap()
        .client_kinds[0]
        .id;
    let id = bench
        .edit(
            "add",
            None,
            json!({"kind":contour,"setup":"top","targets":{}}),
        )
        .unwrap()["opId"]
        .as_str()
        .unwrap()
        .to_owned();
    let before = op(&bench.snapshot(), &id)["targets"].clone();
    let labels = presentation::DiagnosticLabels::new(Some(&bench.draft), Some(&bench.outline));
    for (picked, walls_have, digits) in [
        (1, "The picked wall has", ""),
        (3, "3 picked walls have", "3"),
    ] {
        let refused = bench
            .edit(
                "edit",
                Some(&id),
                json!({"targets":{"faces":&walls[..picked]}}),
            )
            .unwrap_err();
        let shown = labels.edit_text(&refused);
        assert!(
            shown.starts_with(&format!(
                "Geometry selection was not applied. {walls_have} no wall band"
            )),
            "{shown}"
        );
        assert!(shown.contains("Pick "), "{shown}");
        let numbers: String = shown
            .replace("2D Contour", "")
            .chars()
            .filter(char::is_ascii_digit)
            .collect();
        assert_eq!(numbers, digits, "{shown}");
        assert!(!refused.contains("face-"), "{refused}");
        assert_eq!(op(&bench.snapshot(), &id)["targets"], before);
    }
}

// A trace can take its chains from another operation. It follows that
// operation's picks through edits and through a saved job, cannot form a
// cycle or name a missing source. Deletion leaves a repairable reference.
#[test]
fn linked_chains_follow_their_source_and_survive_save_and_restore() {
    use chipwise_cam::authoring::{CommandId, kind_for};
    let trace = kind_for(CommandId::Trace, "planar").unwrap();
    let mut bench = Bench::open("cube.step", CUBE);
    let features = bench.features("top");
    let edges: Vec<&str> = tagged(&features, geometry::EDGE, "top");
    assert_eq!(edges.len(), 4, "{edges:?}");
    let chain = |i: usize| json!([{"edges":[edges[i]],"closed":false,"reversed":false}]);
    let source = bench
        .edit(
            "add",
            None,
            json!({"kind":trace,"setup":"top","targets":{"chains":chain(0)}}),
        )
        .unwrap()["opId"]
        .as_str()
        .unwrap()
        .to_owned();
    let receiver = bench
        .edit(
            "add",
            None,
            json!({"kind":trace,"setup":"top","targets":{"chainSource":source}}),
        )
        .unwrap()["opId"]
        .as_str()
        .unwrap()
        .to_owned();
    let selected = |bench: &Bench, i: usize| {
        let snapshot = bench.snapshot();
        let linked = op(&snapshot, &receiver);
        assert_eq!(
            linked["targets"]["chainSource"],
            source.as_str(),
            "{linked}"
        );
        assert_eq!(
            linked["resolvedTargets"]["chains"][0]["edges"],
            chain(i)[0]["edges"],
            "{linked}"
        );
    };
    selected(&bench, 0);
    bench
        .edit(
            "edit",
            Some(&source),
            json!({"targets":{"chains":chain(1)}}),
        )
        .unwrap();
    selected(&bench, 1);

    // Local machining choices survive a round trip without changing the donor.
    let local = json!({"edges":[edges[1]],"reversed":true});
    bench
        .edit(
            "edit",
            Some(&receiver),
            json!({"targets":{
                "chainSource":source, "chainUses":[local]
            }}),
        )
        .unwrap();
    let saved = serde_json::to_value(&bench.draft).unwrap();
    bench.draft = read_draft(saved).unwrap();
    bench.outline_again();
    selected(&bench, 1);

    let snapshot = bench.snapshot();
    let linked = op(&snapshot, &receiver);
    assert_eq!(linked["targets"]["chainUses"][0]["edges"], local["edges"]);
    assert_eq!(linked["resolvedTargets"]["chains"][0]["reversed"], true);
    assert_eq!(
        op(&snapshot, &source)["targets"]["chains"][0]["reversed"],
        false
    );

    // A replacement in the same list position is a different curve.
    bench
        .edit(
            "edit",
            Some(&source),
            json!({"targets":{"chains":chain(2)}}),
        )
        .unwrap();
    let snapshot = bench.snapshot();
    let stale = op(&snapshot, &receiver);
    assert!(stale["resolvedTargets"]["chains"].is_null(), "{stale}");
    assert_eq!(stale["targets"]["chainUses"][0]["edges"], local["edges"]);
    bench
        .edit(
            "edit",
            Some(&receiver),
            json!({"targets":{"chainSource":source}}),
        )
        .unwrap();
    selected(&bench, 2);

    let cycle = bench
        .edit(
            "edit",
            Some(&source),
            json!({"targets":{"chainSource":receiver}}),
        )
        .unwrap_err();
    assert!(cycle.contains("cycle"), "{cycle}");
    let missing = bench
        .edit(
            "edit",
            Some(&receiver),
            json!({"targets":{"chainSource":"missing-op"}}),
        )
        .unwrap_err();
    assert!(missing.contains("missing-op"), "{missing}");
    bench.edit("delete", Some(&source), json!({})).unwrap();
    let missing = bench.snapshot();
    let broken = op(&missing, &receiver);
    assert_eq!(broken["targets"]["chainSource"], source.as_str());
    assert!(broken["resolvedTargets"]["chains"].is_null(), "{broken}");

    bench
        .edit(
            "edit",
            Some(&receiver),
            json!({"targets":{"chains":chain(1)}}),
        )
        .unwrap();
    let snapshot = bench.snapshot();
    assert!(ops(&snapshot).all(|op| op["id"] != source.as_str()));
    assert_eq!(op(&snapshot, &receiver)["targets"]["chains"], chain(1));
}

// Picked faces and authored options of a flat finish and of a parallel
// finish added over the same face: the picks and pins are kept and shown as
// overrides, an explicit pick of a face another finish owns is accepted as
// an intended refinish, and resetting a pin returns the calculated value.
#[test]
fn parallel_finish_keeps_picked_faces_and_authored_options() {
    let client = |native: &str| spec::native_spec(native).unwrap().client_kinds[0].id;
    let (flat_kind, parallel_kind) = (
        client(spec::targets::FLAT_FINISH.as_str()),
        client(spec::targets::PARALLEL_FINISH.as_str()),
    );
    let catalog = chipwise::config::catalog::operation_kinds();
    let parallel = catalog
        .iter()
        .find(|kind| kind["id"] == parallel_kind)
        .unwrap();
    for key in ["floorZ", "containment"] {
        assert!(
            parallel["editableParams"]
                .as_array()
                .unwrap()
                .contains(&json!(key)),
            "{key}"
        );
    }

    let mut bench = Bench::open("cube.step", CUBE);
    let initial = bench.snapshot();
    let flat = ops(&initial)
        .find(|op| op["kind"] == flat_kind)
        .expect("suggested flat finish");
    let id = flat["id"].as_str().unwrap();
    let targets = json!({"faces":[flat["resolvedTargets"]["faces"][0]]});
    bench
        .edit(
            "edit",
            Some(id),
            json!({
                "enabled":true, "targets":targets,
                "params":{"pattern":"parallel","cutDirection":"conventional"}
            }),
        )
        .unwrap();
    let selected = bench.snapshot();
    let flat = op(&selected, id);
    assert_eq!(flat["targets"], targets);
    assert_eq!(flat["targetsAuthored"], true);
    for (key, value) in [("pattern", "parallel"), ("cutDirection", "conventional")] {
        assert_eq!(flat["params"][key]["value"], value, "{flat}");
        assert_eq!(flat["params"][key]["source"], "override", "{flat}");
    }

    let containment = json!({"minX": 0.0, "maxX": 10.0, "minY": 0.0, "maxY": 20.0});
    let added = bench
        .edit(
            "add",
            None,
            json!({
                "kind":parallel_kind, "setup":"top", "targets":targets, "after":id,
                "toolId":"em6",
                "params":{"floorZ":-1.07,"stickout":25,"containment":containment}
            }),
        )
        .unwrap();
    let finish_id = added["opId"].as_str().unwrap().to_owned();
    assert!(uuid::Uuid::parse_str(&finish_id).is_ok());
    // An explicit face selection is an intended refinish, even when an
    // enabled flat finish also owns that face.
    let refusal = |bench: &Bench| {
        bench.outline.plan["setups"][0]["operations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|op| op["id"] == finish_id.as_str())
            .expect("parallel finish geometry")["refusal"]
            .clone()
    };
    assert!(refusal(&bench).is_null(), "{}", refusal(&bench));
    bench
        .edit("edit", Some(id), json!({"enabled":false}))
        .unwrap();
    assert!(refusal(&bench).is_null(), "{}", refusal(&bench));
    let planned = bench.snapshot();
    let finish = op(&planned, &finish_id).clone();
    assert_eq!(finish["targets"], targets);
    assert_eq!(finish["targetsAuthored"], true);
    assert_eq!(finish["planFaces"], targets["faces"]);
    assert_eq!(finish["toolId"], "em6");
    assert_eq!(finish["params"]["containment"]["value"], containment);
    assert_eq!(finish["params"]["containment"]["source"], "override");
    assert_eq!(finish["params"]["floorZ"]["value"], -1.07);
    assert_eq!(finish["params"]["floorZ"]["source"], "override");
    assert_eq!(finish["params"]["stickout"]["value"], 25.0);

    bench
        .edit(
            "edit",
            Some(&finish_id),
            json!({"reset":["floorZ","stickout"]}),
        )
        .unwrap();
    let restored = bench.snapshot();
    let restored = op(&restored, &finish_id);
    for key in ["floorZ", "stickout"] {
        assert!(restored["params"][key]["value"].is_number(), "{restored}");
        assert_ne!(
            finish["params"][key]["value"],
            restored["params"][key]["value"]
        );
        assert_eq!(
            finish["params"][key]["calc"],
            restored["params"][key]["value"]
        );
    }
}
