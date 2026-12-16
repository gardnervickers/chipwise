//! The nine authored commands and the methods that carry each out, over
//! the workbench kinds declared in this directory. `crate::authoring` reads
//! this table; every kind spelling it needs lives here.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{OpKind, Setting, SettingChoice, StrategySpec, settings};
use crate::Operation;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CommandId {
    FaceStock,
    ClearMaterial,
    FinishFaces,
    Profile,
    MillSlot,
    MachineHoles,
    Thread,
    Chamfer,
    Trace,
}

impl CommandId {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FaceStock => "face_stock",
            Self::ClearMaterial => "clear_material",
            Self::FinishFaces => "finish_faces",
            Self::Profile => "profile",
            Self::MillSlot => "mill_slot",
            Self::MachineHoles => "machine_holes",
            Self::Thread => "thread",
            Self::Chamfer => "chamfer",
            Self::Trace => "trace",
        }
    }
}

/// One way of carrying out a command.
pub struct Method {
    pub id: &'static str,
    pub label: &'static str,
    /// The canonical workbench kind. `None` while the method has no planner.
    pub kind: Option<&'static str>,
    pub search: &'static [&'static str],
}

impl Method {
    /// Whether ordinary authoring offers this method.
    pub fn available(&self) -> bool {
        self.strategy()
            .is_some_and(|strategy| !super::picker::withdrawn_kind(strategy.native_kind))
    }

    /// The strategy that plans this method.
    pub fn strategy(&self) -> Option<&'static StrategySpec> {
        super::spec_for_client(self.kind?)
    }

    /// The machine cycles this method offers. Empty when its toolpath has
    /// no cycle choice.
    pub fn cycles(&self) -> &'static [SettingChoice] {
        self.offered(&settings::CYCLE)
    }

    /// The values this method's inspector offers for a choice setting, after
    /// its kind's overrides. Empty when the inspector does not show it.
    pub fn offered(&self, setting: &Setting) -> &'static [SettingChoice] {
        let Some((strategy, client)) = self.kind.and_then(super::client_kind) else {
            return &[];
        };
        let fields = client.inspector_fields.unwrap_or(strategy.inspector_fields);
        if !strategy
            .inspector_common
            .iter()
            .chain(fields)
            .any(|field| field.client == setting.client)
        {
            return &[];
        }
        strategy
            .overrides
            .iter()
            .chain(client.overrides)
            .filter(|(key, _)| *key == setting.client)
            .filter_map(|(_, change)| change.choices)
            .last()
            .unwrap_or(setting.choices)
    }
}

pub struct Command {
    pub id: CommandId,
    pub label: &'static str,
    pub search: &'static [&'static str],
    pub methods: &'static [Method],
}

const fn method(
    id: &'static str,
    label: &'static str,
    kind: &'static str,
    search: &'static [&'static str],
) -> Method {
    Method {
        id,
        label,
        kind: Some(kind),
        search,
    }
}

const CONTOUR_SEARCH: &[&str] = &[
    "profile",
    "contour",
    "outside",
    "cut out",
    "outline",
    "wall finish",
    "finish walls",
    "side",
];

static COMMANDS: &[Command] = &[
    Command {
        id: CommandId::FaceStock,
        label: "Face stock",
        search: &["face", "facing", "flatten", "stock top"],
        methods: &[method("face", "Face", "facing", &["face", "facing"])],
    },
    Command {
        id: CommandId::ClearMaterial,
        label: "Clear material",
        search: &["rough", "roughing", "clear", "pocket", "adaptive"],
        methods: &[
            method(
                "adaptive",
                super::adaptive::LABEL,
                super::adaptive::KIND,
                &[
                    "adaptive",
                    "wavefront",
                    "roughing",
                    "hsm",
                    "trochoidal",
                    "pocket",
                    "3d",
                ],
            ),
            method(
                super::adaptive::CONTINUOUS_KIND,
                super::adaptive::CONTINUOUS_LABEL,
                super::adaptive::CONTINUOUS_KIND,
                &["continuous", "experimental", "roughing", "pocket", "3d"],
            ),
            method("rest", "Rest roughing", "restRough", &["rest", "leftover"]),
            method(
                "wrapped_pocket",
                "Wrapped pocket",
                super::targets::WRAPPED_POCKET.as_str(),
                &["wrapped", "rotary", "4th axis"],
            ),
            method(
                "rotary_rough",
                "Rotary rough",
                super::targets::ROTARY_ROUGH.as_str(),
                &["rotary", "4th axis", "turn"],
            ),
        ],
    },
    Command {
        id: CommandId::FinishFaces,
        label: "Finish faces",
        search: &["finish", "finishing", "surface", "floor"],
        methods: &[
            method("flat", "Flat finish", "flatFinish", &["flat", "floor"]),
            method(
                "parallel",
                "Parallel finish",
                "parallel",
                &["parallel", "raster", "3d"],
            ),
            method(
                "waterline",
                "Waterline finish",
                "waterline",
                &["waterline", "steep"],
            ),
            method(
                "steep_shallow",
                "Steep and shallow",
                "steepShallow",
                &["steep", "shallow", "combined"],
            ),
            method(
                "scallop",
                "Scallop finish",
                "scallop",
                &["scallop", "constant"],
            ),
            method(
                "pencil",
                "Pencil finishing",
                "pencil",
                &["pencil", "corner"],
            ),
            method("rest", "Rest finishing", "rest", &["rest", "leftover"]),
            method(
                "swarf",
                "Swarf flank finish",
                super::SWARF_CLIENT,
                &["swarf", "flank"],
            ),
            method(
                "rotary_finish",
                "Rotary finish",
                super::targets::ROTARY_FINISH.as_str(),
                &["rotary", "4th axis"],
            ),
        ],
    },
    Command {
        id: CommandId::Profile,
        label: "2D Contour",
        search: CONTOUR_SEARCH,
        methods: &[method("contour", "2D Contour", "contour", CONTOUR_SEARCH)],
    },
    Command {
        id: CommandId::MillSlot,
        label: "Mill slot",
        search: &["slot", "keyway", "groove"],
        methods: &[method("slot", "Slot", "slot", &["slot"])],
    },
    Command {
        id: CommandId::MachineHoles,
        label: "Machine holes",
        search: &["hole", "holes", "drill", "bore"],
        methods: &[
            method("spot", "Spot drill", "spot", &["spot", "center"]),
            method("drill", "Drill", "drill", &["drill"]),
            method("peck", "Peck drill", "peck", &["peck", "deep"]),
            method("bore", "Helical bore", "bore", &["bore", "helical"]),
            method("ream", "Ream", "reaming", &["ream"]),
            method(
                "counterbore",
                "Counterbore",
                "counterbore",
                &["counterbore", "cbore"],
            ),
        ],
    },
    Command {
        id: CommandId::Thread,
        label: "Thread",
        search: &["thread", "tap", "threads"],
        methods: &[
            method("tap", "Tap", "tap", &["tap"]),
            method(
                "thread_mill",
                "Thread mill",
                "threadMill",
                &["thread mill", "helical"],
            ),
        ],
    },
    Command {
        id: CommandId::Chamfer,
        label: "Chamfer",
        search: &["chamfer", "deburr", "edge"],
        methods: &[method(
            "chamfer",
            "Chamfer / deburr",
            "chamfer",
            &["chamfer", "deburr"],
        )],
    },
    Command {
        id: CommandId::Trace,
        label: "Trace",
        search: &["trace", "engrave", "follow"],
        methods: &[
            method(
                "planar",
                "Trace",
                super::targets::TRACE.as_str(),
                &["planar", "engrave", "line"],
            ),
            method(
                "wrapped",
                "Wrapped engraving",
                super::targets::WRAPPED_TRACE.as_str(),
                &["wrapped", "engrave", "rotary"],
            ),
        ],
    },
];

/// A multi-tool hole process. Applying one adds an ordinary, separately
/// editable operation per step, in order, as one edit.
pub struct Recipe {
    pub id: &'static str,
    pub label: &'static str,
    pub steps: &'static [(CommandId, &'static str)],
}

impl Recipe {
    fn methods(&self) -> impl Iterator<Item = &'static Method> {
        self.steps.iter().map(|(command, method)| {
            find_method(*command, method).expect("recipe steps name declared methods")
        })
    }

    /// Whether every step is available to author.
    pub fn available(&self) -> bool {
        self.methods().all(Method::available)
            && self.kinds().all(|kind| {
                super::spec_for_client(kind)
                    .is_some_and(|strategy| !super::picker::withdrawn_kind(strategy.native_kind))
            })
    }

    /// The workbench kind each step adds.
    pub fn kinds(&self) -> impl Iterator<Item = &'static str> {
        // A reamer's pilot pins an undersize diameter. Only the dedicated
        // drill consumes that pin. The general hole method fits the final bore.
        let pilot = self.reamer_pilot().map(|step| step.drill);
        self.methods().enumerate().map(move |(i, method)| {
            if Some(i) == pilot {
                OpKind::Drilling.as_str()
            } else {
                method.kind.expect("recipe steps name available methods")
            }
        })
    }

    /// Whether the process cuts a thread: it fits threaded holes only.
    pub fn threads(&self) -> bool {
        self.steps
            .iter()
            .any(|(command, _)| *command == CommandId::Thread)
    }

    /// A reamer's step and the drill step before it that opens its pilot,
    /// each with the tool type it takes.
    pub fn reamer_pilot(&self) -> Option<RecipeStep> {
        let model = |method: &Method| method.strategy().map(|strategy| strategy.cutting.model);
        let tool = |method: &Method| {
            method
                .strategy()
                .and_then(|strategy| strategy.cutting.tool_preferences.first().copied())
        };
        let methods: Vec<_> = self.methods().collect();
        let ream = methods
            .iter()
            .position(|method| model(method) == Some(super::CutModel::Reaming))?;
        let drill = methods[..ream].iter().rposition(|method| {
            matches!(
                model(method),
                Some(super::CutModel::Drilling | super::CutModel::Holes)
            )
        })?;
        Some(RecipeStep {
            drill,
            drill_tool: tool(methods[drill])?,
            ream,
            ream_tool: tool(methods[ream])?,
        })
    }
}

/// The drill that opens a reamer's pilot within a recipe.
pub struct RecipeStep {
    pub drill: usize,
    pub drill_tool: &'static str,
    pub ream: usize,
    pub ream_tool: &'static str,
}

/// Whether a dispatch kind cuts a thread.
pub fn threads_kind(kind: &str) -> bool {
    methods_for_kind(kind)
        .iter()
        .any(|(command, _)| *command == CommandId::Thread)
        || method_for_client(kind).is_some_and(|(command, _)| command == CommandId::Thread)
}

static RECIPES: &[Recipe] = &[
    Recipe {
        id: "spot_drill",
        label: "Spot, drill",
        steps: &[
            (CommandId::MachineHoles, "spot"),
            (CommandId::MachineHoles, "drill"),
        ],
    },
    Recipe {
        id: "spot_drill_ream",
        label: "Spot, drill, ream",
        steps: &[
            (CommandId::MachineHoles, "spot"),
            (CommandId::MachineHoles, "drill"),
            (CommandId::MachineHoles, "ream"),
        ],
    },
    Recipe {
        id: "spot_drill_tap",
        label: "Spot, drill, tap",
        steps: &[
            (CommandId::MachineHoles, "spot"),
            (CommandId::MachineHoles, "drill"),
            (CommandId::Thread, "tap"),
        ],
    },
];

pub fn recipes() -> &'static [Recipe] {
    RECIPES
}

/// Workbench aliases whose strategy's first kind is not their method.
const CANONICAL: &[(&str, &str)] = &[("holes", "drill"), ("drilling", "drill")];

/// Dispatch kinds with no workbench kind of their own.
const UNLISTED: &[(OpKind, CommandId, &str)] = &[(OpKind::Bore, CommandId::MachineHoles, "bore")];

pub fn commands() -> &'static [Command] {
    COMMANDS
}

pub fn command(id: CommandId) -> &'static Command {
    COMMANDS
        .iter()
        .find(|command| command.id == id)
        .expect("every command is declared")
}

pub fn find_method(command: CommandId, id: &str) -> Option<&'static Method> {
    // The roughing methods of earlier builds are Adaptive Wavefront now.
    let id = match (command, id) {
        (CommandId::ClearMaterial, "wavefront" | "classic_adaptive" | "rough3d" | "pocket") => {
            "adaptive"
        }
        _ => id,
    };
    self::command(command)
        .methods
        .iter()
        .find(|method| method.id == id)
}

/// The command and method of a workbench kind, aliases included.
pub fn method_for_client(kind: &str) -> Option<(CommandId, &'static Method)> {
    let direct = |kind: &str| {
        COMMANDS.iter().find_map(|command| {
            command
                .methods
                .iter()
                .find(|method| method.kind == Some(kind))
                .map(|method| (command.id, method))
        })
    };
    if let Some(found) = direct(kind) {
        return Some(found);
    }
    if let Some((_, canonical)) = CANONICAL.iter().find(|(alias, _)| *alias == kind) {
        return direct(canonical);
    }
    let canonical = super::spec_for_client(kind)?.client_kinds.first()?.id;
    (canonical != kind).then(|| direct(canonical)).flatten()
}

/// Every method a stored dispatch kind can carry out.
pub fn methods_for_kind(kind: &str) -> Vec<(CommandId, &'static Method)> {
    if let Some(&(_, command, id)) = UNLISTED.iter().find(|(native, ..)| native.as_str() == kind) {
        return find_method(command, id)
            .map(|method| vec![(command, method)])
            .unwrap_or_default();
    }
    let Some(strategy) = super::spec(kind).or_else(|| super::spec_for_client(kind)) else {
        return Vec::new();
    };
    let mut methods = Vec::new();
    for client in strategy.client_kinds {
        if let Some(found) = method_for_client(client.id)
            && !methods
                .iter()
                .any(|(_, known): &(CommandId, &Method)| std::ptr::eq(*known, found.1))
        {
            methods.push(found);
        }
    }
    methods
}

/// The dispatch kind for a method with no stored kind.
pub fn kind_for(command: CommandId, method: &str) -> Option<OpKind> {
    let method = find_method(command, method)?;
    match method.kind {
        Some(_) => Some(method.strategy()?.native_kind),
        None => UNLISTED
            .iter()
            .find(|(_, owner, id)| *owner == command && *id == method.id)
            .map(|(native, ..)| *native),
    }
}

/// The workbench kind an operation's authored choice selects among the
/// methods its dispatch kind can carry out: the hole cycle.
pub(crate) fn chosen_client(op: &Operation) -> Option<&'static str> {
    let authored = match op.overrides.get("hole_method").and_then(Value::as_str) {
        Some("bore") => Some("bore"),
        Some("drill") => Some("drill"),
        _ => None,
    };
    authored
        .or_else(|| {
            let cycles = super::native_spec(op.kind.as_str())?.display.hole_cycles?;
            let calculated = op.calculated.as_ref()?;
            Some(cycles.kind(
                calculated["operation_kind"].as_str(),
                calculated["peck_mm"].as_f64(),
            ))
        })
        .or_else(|| {
            let peck = op.overrides.get(settings::PECK.native)?.as_f64()?;
            (peck > 0.
                && super::native_spec(op.kind.as_str())?
                    .display
                    .hole_cycles
                    .is_some())
            .then_some("peck")
        })
}

// Inline so the kind spellings stay in this directory.
#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::OperationTargets;
    use crate::authoring::*;
    use crate::engine::spec;

    fn listed_client_kinds() -> impl Iterator<Item = &'static str> {
        spec::specs()
            .iter()
            .filter(|strategy| strategy.listed)
            .flat_map(|strategy| strategy.client_kinds)
            .map(|client| client.id)
    }

    #[test]
    fn every_listed_kind_maps_to_one_method_and_back() {
        for kind in listed_client_kinds() {
            let (command, method) = method_for_client(kind)
                .unwrap_or_else(|| panic!("{kind} has no command and method"));
            // The method's own kind plans with the same native strategy.
            let canonical = method.kind.expect("a mapped method has a kind");
            // Drilling keeps its own planner; it is offered as the drill method.
            if kind == "drilling" {
                continue;
            }
            assert_eq!(
                spec::spec_for_client(canonical).map(|strategy| strategy.native_kind),
                spec::spec_for_client(kind).map(|strategy| strategy.native_kind),
                "{kind} resolves to {}:{} through {canonical}",
                command.as_str(),
                method.id,
            );
            let owners = commands()
                .iter()
                .flat_map(|command| command.methods)
                .filter(|candidate| candidate.kind == Some(kind))
                .count();
            assert!(owners <= 1, "{kind} is the kind of {owners} methods");
        }
        for command in commands() {
            for method in command.methods {
                let Some(kind) = method.kind else {
                    assert!(!method.available());
                    continue;
                };
                assert!(
                    listed_client_kinds().any(|listed| listed == kind),
                    "{}:{} names unlisted kind {kind}",
                    command.id.as_str(),
                    method.id
                );
                let (owner, found) = method_for_client(kind).unwrap();
                assert_eq!(owner, command.id);
                assert!(std::ptr::eq(found, method));
            }
        }
    }

    #[test]
    fn one_contour_method_owns_profiles_and_wall_finishing() {
        let (owner, method) = method_for_client("contour").unwrap();
        let strategy = method.strategy().unwrap();
        assert_eq!(owner, CommandId::Profile);
        assert_eq!(strategy.native_kind, OpKind::OutsideProfile);
        assert_eq!(strategy.client_kinds.len(), 1);
        assert!(find_method(CommandId::FinishFaces, "wall").is_none());
        for term in ["wall finish", "profile", "contour"] {
            assert!(method.search.contains(&term));
        }

        let mut visible = std::collections::BTreeSet::new();
        for field in strategy
            .inspector_common
            .iter()
            .chain(strategy.inspector_fields)
        {
            assert!(
                visible.insert(field.client),
                "duplicate field {}",
                field.client
            );
        }
        for field in [
            &settings::STARTING_STOCK,
            &settings::LEAVE_WALLS,
            &settings::LEAVE_FLOORS,
            &settings::FINISH_PASSES,
            &settings::FINISH_STEPOVER,
            &settings::SPRING_PASSES,
            &settings::ROUGHING_STEPOVER,
            &settings::START_POINT,
        ] {
            assert!(visible.contains(field.client), "missing {}", field.client);
            assert!(field.maps && strategy.settings.iter().any(|s| std::ptr::eq(*s, field)));
        }
        let check = |pins: Value| validate_options(owner, method.id, pins.as_object().unwrap());
        assert!(check(json!({"finishPasses": 0, "leaveWalls": 0.2})).is_ok());
        assert!(
            check(json!({"starting_stock_mm": 0.3, "finish_passes": 2, "finish_stepover_mm": 0.1}))
                .is_ok()
        );
        assert!(check(json!({"startingStock": -0.1})).is_err());
        assert!(check(json!({"finishPasses": 0.5})).is_err());
    }

    #[test]
    fn aliases_resolve_through_their_canonical_kind() {
        let resolved = |kind| method_for_client(kind).map(|(command, method)| (command, method.id));
        assert_eq!(resolved("holes"), Some((CommandId::MachineHoles, "drill")));
        assert_eq!(
            resolved("spot_drill"),
            Some((CommandId::MachineHoles, "spot"))
        );
        assert_eq!(resolved("tapping"), Some((CommandId::Thread, "tap")));
        assert_eq!(
            resolved("thread_mill"),
            Some((CommandId::Thread, "thread_mill"))
        );
    }

    #[test]
    fn recipes_add_available_hole_methods_in_order() {
        for recipe in recipes() {
            assert_eq!(recipe.kinds().count(), recipe.steps.len());
        }
        let ream = recipes()
            .iter()
            .find(|recipe| recipe.id == "spot_drill_ream")
            .unwrap();
        assert_eq!(
            ream.kinds().collect::<Vec<_>>(),
            ["spot", "drilling", "reaming"]
        );
        let pilot = ream.reamer_pilot().unwrap();
        assert_eq!((pilot.drill, pilot.ream), (1, 2));
        assert_eq!((pilot.drill_tool, pilot.ream_tool), ("drill", "reamer"));
        let tap = recipes().iter().find(|recipe| recipe.threads()).unwrap();
        assert!(tap.reamer_pilot().is_none());
        assert!(threads_kind("tap") && threads_kind("thread") && !threads_kind("holes"));
    }

    #[test]
    fn hole_methods_offer_only_their_own_cycles() {
        let cycles = |command, method| {
            find_method(command, method)
                .unwrap()
                .cycles()
                .iter()
                .map(|choice| choice.value)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            cycles(CommandId::MachineHoles, "drill"),
            ["G81", "G83", "G73", "G82"]
        );
        assert_eq!(cycles(CommandId::MachineHoles, "spot"), ["G81", "G82"]);
        assert_eq!(cycles(CommandId::MachineHoles, "ream"), ["G85", "G89"]);
        assert!(cycles(CommandId::MachineHoles, "bore").is_empty());
        // Tap only taps: thread milling is its own entry in the picker.
        assert!(
            find_method(CommandId::Thread, "tap")
                .unwrap()
                .offered(&settings::TAP_MODE)
                .is_empty()
        );
    }

    #[test]
    fn planar_trace_is_the_default_trace_method() {
        let planar = find_method(CommandId::Trace, "planar").unwrap();
        assert!(planar.available());
        assert!(std::ptr::eq(&command(CommandId::Trace).methods[0], planar));
        assert_eq!(kind_for(CommandId::Trace, "planar"), Some(OpKind::Trace));
        let op = Operation::new(OpKind::Trace);
        assert_eq!(
            derive_method(&op).map(|(_, method)| method.id),
            Some("planar")
        );
    }

    #[test]
    fn stored_kinds_derive_the_authored_choice() {
        let derive = |kind: &str, overrides: Value| {
            let op = Operation {
                overrides: overrides.as_object().cloned().unwrap_or_default(),
                ..Operation::new(kind.parse().unwrap())
            };
            derive_method(&op).map(|(command, method)| (command.as_str(), method.id))
        };
        for overrides in [
            json!({}),
            json!({"strategy": "adaptive"}),
            json!({"strategy": "pocket"}),
            json!({"strategy": "adaptive_experimental"}),
        ] {
            assert_eq!(
                derive("roughing", overrides),
                Some(("clear_material", "adaptive"))
            );
        }
        assert_eq!(derive("holes", json!({})), Some(("machine_holes", "drill")));
        assert_eq!(
            derive("holes", json!({"peck_mm": 2})),
            Some(("machine_holes", "peck"))
        );
        assert_eq!(
            derive("holes", json!({"hole_method": "bore"})),
            Some(("machine_holes", "bore"))
        );
        let drill = Operation {
            calculated: Some(json!({"operation_kind": "bore"})),
            overrides: json!({"hole_method": "drill"}).as_object().unwrap().clone(),
            ..Operation::new(OpKind::Holes)
        };
        assert_eq!(derive_method(&drill).unwrap().1.id, "drill");
        assert_eq!(
            derive("drilling", json!({})),
            Some(("machine_holes", "drill"))
        );
        assert_eq!(derive("tap", json!({})), Some(("thread", "tap")));
        assert_eq!(
            derive("rest_rough", json!({})),
            Some(("clear_material", "rest"))
        );
        assert_eq!(derive("rest", json!({})), Some(("finish_faces", "rest")));
        assert_eq!(
            derive("edge_chamfer", json!({})),
            Some(("chamfer", "chamfer"))
        );
    }

    fn job_file(operation: Value) -> Vec<u8> {
        serde_json::to_vec(&json!({
            "setups": [{"id": "s1", "work_offset": "G54"}],
            "operations": [operation],
        }))
        .unwrap()
    }

    #[test]
    fn a_missing_version_reads_as_version_one_and_writes_the_current_one() {
        let job = read_job(&job_file(
            json!({"id": "a", "setup": "s1", "kind": "holes"}),
        ))
        .unwrap();
        assert_eq!(job.schema_version, SCHEMA_VERSION);
        let op = &job.operations[0];
        assert_eq!(op.command, None);
        assert_eq!(op.method, None);
        let written = serde_json::to_value(&job).unwrap();
        assert_eq!(written["schema_version"], SCHEMA_VERSION);
        assert!(written["operations"][0]["command"].is_null());
        assert!(written["operations"][0]["method"].is_null());
    }

    #[test]
    fn kind_is_derived_from_command_and_method_and_a_mismatch_is_refused() {
        let job = read_job(&job_file(json!({
            "id": "a", "setup": "s1", "command": "machine_holes", "method": "peck",
        })))
        .unwrap();
        assert_eq!(job.operations[0].kind, OpKind::Holes);

        let error = read_job(&job_file(json!({
            "id": "b", "setup": "s1", "kind": "facing", "command": "machine_holes", "method": "drill",
        })))
        .unwrap_err();
        assert!(
            matches!(error, JobFileError::Malformed(ref reason) if reason.contains("operation b"))
        );

        let error = read_job(&job_file(json!({
            "id": "c", "setup": "s1", "kind": "holes", "command": "machine_holes",
        })))
        .unwrap_err();
        assert!(matches!(error, JobFileError::Malformed(_)));
    }

    #[test]
    fn an_explicit_hole_method_refuses_a_conflicting_pin_and_switches_cleanly() {
        let job = read_job(&job_file(json!({
            "id": "a", "setup": "s1", "command": "machine_holes", "method": "drill",
            "overrides": {"hole_method": "bore"},
        })))
        .unwrap();
        let mut op = job.operations[0].clone();
        assert!(option_problem(&op).unwrap().contains("conflicts"));
        change_method(&mut op, CommandId::MachineHoles, "bore");
        assert_eq!(option_problem(&op), None);
        assert!(!op.overrides.contains_key("hole_method"));

        let mut job = job;
        for (alias, pin) in [("drill", "bore"), ("bore", "drill")] {
            let reason = job
                .add_operation(
                    alias,
                    "s1",
                    OperationTargets::default(),
                    None,
                    json!({"hole_method": pin}).as_object().unwrap().clone(),
                )
                .unwrap_err();
            assert!(reason.contains("conflicts"), "{reason}");
        }
    }

    #[test]
    fn pinned_options_round_trip_exactly_including_zero_and_false() {
        let file = job_file(json!({
            "id": "a", "setup": "s1", "kind": "holes",
            "overrides": {"peck_mm": 0, "dwell_s": 0.0, "stepover_mm": 1.5},
        }));
        let job = read_job(&file).unwrap();
        let written = serde_json::to_vec(&job).unwrap();
        let again = read_job(&written).unwrap();
        assert_eq!(serde_json::to_vec(&again).unwrap(), written);
        assert_eq!(
            Value::Object(again.operations[0].overrides.clone()),
            json!({"peck_mm": 0, "dwell_s": 0.0, "stepover_mm": 1.5})
        );
    }

    #[test]
    fn invalid_options_are_kept_and_named_on_their_operation() {
        // The file still reads; the saved value is kept for the planner to
        // refuse that operation alone.
        let job = read_job(&job_file(json!({
            "id": "rough", "setup": "s1", "kind": "roughing",
            "overrides": {"stepover_mm": 0},
        })))
        .unwrap();
        let op = &job.operations[0];
        assert_eq!(op.overrides["stepover_mm"], 0);
        assert_eq!(
            option_problem(op).as_deref(),
            Some("Stepover: Enter a positive number.")
        );
        let options = |value: Value| value.as_object().cloned().unwrap();
        let check =
            |method, value| validate_options(CommandId::ClearMaterial, method, &options(value));
        assert!(check("adaptive", json!({"stepover": 1, "stepdown": "2"})).is_ok());
        let errors = check(
            "adaptive",
            json!({"stepover": "NaN", "peck": 1, "displayOnly": 2}),
        )
        .unwrap_err();
        let mut fields: Vec<_> = errors.iter().map(|error| error.field.as_str()).collect();
        fields.sort();
        assert_eq!(fields, ["peck", "stepover"]);
        assert!(check("adaptive", json!({"strategy": 3})).is_err());
        // Selection limits are left to finish_selection's local refusals.
        assert!(
            validate_options(
                CommandId::FinishFaces,
                "parallel",
                &options(json!({"slopeMin": 60, "slopeMax": 30})),
            )
            .is_ok()
        );
    }

    #[test]
    fn changing_method_keeps_shared_pins_and_sets_aside_unusable_picks() {
        let mut op = Operation {
            id: "a".into(),
            command: Some(CommandId::MachineHoles),
            method: Some("drill".into()),
            overrides: json!({"peck_mm": 1.0, "spindle_rpm": 3000, "tool": "T1"})
                .as_object()
                .cloned()
                .unwrap(),
            targets: Some(OperationTargets {
                faces: vec![4],
                features: vec!["hole-1".into()],
                ..OperationTargets::default()
            }),
            ..Operation::new(OpKind::Holes)
        };
        let removed = change_method(&mut op, CommandId::FaceStock, "face");
        assert_eq!(removed, ["peck_mm"]);
        assert_eq!(op.kind, OpKind::Facing);
        assert_eq!(op.method.as_deref(), Some("face"));
        assert!(op.overrides.contains_key("spindle_rpm"));
        assert!(op.overrides.contains_key("tool"));
        let unresolved = op.unresolved_targets.as_ref().unwrap();
        assert_eq!(unresolved.features, ["hole-1"]);
        // Nothing is widened: the kept selection holds only what was picked.
        let kept = op.targets.as_ref().unwrap();
        assert_eq!(kept.faces, [4]);
        assert!(kept.features.is_empty() && kept.filter.is_none());
    }

    #[test]
    fn changing_method_renames_only_a_name_that_said_the_old_method() {
        let op = |name: &str| Operation {
            id: "a".into(),
            name: name.into(),
            command: Some(CommandId::FinishFaces),
            method: Some("scallop".into()),
            ..Operation::new(OpKind::ScallopFinish)
        };
        let mut named = op("Scallop finish");
        change_method(&mut named, CommandId::FinishFaces, "parallel");
        assert_eq!(
            named.name,
            find_method(CommandId::FinishFaces, "parallel")
                .unwrap()
                .label
        );
        let mut own = op("Dome");
        change_method(&mut own, CommandId::FinishFaces, "parallel");
        assert_eq!(own.name, "Dome");
    }
}
