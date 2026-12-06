//! The authored job: nine commands and their methods over the private
//! dispatch kinds, the versioned job file, and the options a user pins on
//! an operation.
//!
//! An operation's `overrides` are its pinned options. An absent key means
//! automatic or inherited; a present key is pinned, including 0, false and
//! empty lists. Nothing here writes a computed value into that set.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::engine::spec::{self, Setting, StrategySpec, ValueKind, settings};
use crate::{Job, Operation, OperationTargets};

/// The job file version this build writes.
pub const SCHEMA_VERSION: u32 = 2;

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
    pub fn available(&self) -> bool {
        self.kind.is_some()
    }

    /// The strategy that plans this method.
    pub fn strategy(&self) -> Option<&'static StrategySpec> {
        spec::spec_for_client(self.kind?)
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
                "Adaptive pocket",
                "adaptive",
                &["adaptive", "hsm"],
            ),
            method(
                "wavefront",
                spec::adaptive::EXPERIMENTAL_LABEL,
                spec::adaptive::EXPERIMENTAL,
                &["wavefront", "adaptive", "trochoidal"],
            ),
            method(
                "classic_adaptive",
                spec::adaptive::CLASSIC_LABEL,
                spec::adaptive::CLASSIC,
                &["classic", "adaptive", "freecad"],
            ),
            method("rough3d", "3D roughing", "rough3d", &["3d", "rough"]),
            method("pocket", "Pocket", "pocket", &["pocket"]),
            method("rest", "Rest roughing", "restRough", &["rest", "leftover"]),
            method(
                "wrapped_pocket",
                "Wrapped pocket",
                spec::targets::WRAPPED_POCKET,
                &["wrapped", "rotary", "4th axis"],
            ),
            method(
                "rotary_rough",
                "Rotary rough",
                spec::targets::ROTARY_ROUGH,
                &["rotary", "4th axis", "turn"],
            ),
        ],
    },
    Command {
        id: CommandId::FinishFaces,
        label: "Finish faces",
        search: &["finish", "finishing", "surface", "floor", "wall"],
        methods: &[
            method("flat", "Flat finish", "flatFinish", &["flat", "floor"]),
            method("wall", "Finish walls", "wallFinish", &["wall", "side"]),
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
                spec::SWARF_CLIENT,
                &["swarf", "flank"],
            ),
            method(
                "rotary_finish",
                "Rotary finish",
                spec::targets::ROTARY_FINISH,
                &["rotary", "4th axis"],
            ),
        ],
    },
    Command {
        id: CommandId::Profile,
        label: "Profile",
        search: &["profile", "contour", "outside", "cut out"],
        methods: &[method(
            "contour",
            "Contour",
            "contour",
            &["contour", "outline"],
        )],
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
                "wrapped",
                "Wrapped engraving",
                spec::targets::WRAPPED_TRACE,
                &["wrapped", "engrave", "rotary"],
            ),
            // Planar trace has a planner but no workbench kind yet.
            Method {
                id: "planar",
                label: "Trace",
                kind: None,
                search: &["planar", "engrave", "line"],
            },
        ],
    },
];

/// Workbench aliases whose strategy's first kind is not their method.
const CANONICAL: &[(&str, &str)] = &[
    ("pocket_roughing", "pocket"),
    ("holes", "drill"),
    ("drilling", "drill"),
];

/// Dispatch kinds with no workbench kind of their own.
const UNLISTED: &[(&str, CommandId, &str)] = &[
    (spec::targets::TRACE, CommandId::Trace, "planar"),
    ("bore", CommandId::MachineHoles, "bore"),
];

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
    let canonical = spec::spec_for_client(kind)?.client_kinds.first()?.id;
    (canonical != kind).then(|| direct(canonical)).flatten()
}

/// Every method a stored dispatch kind can carry out.
pub fn methods_for_kind(kind: &str) -> Vec<(CommandId, &'static Method)> {
    if let Some(&(_, command, id)) = UNLISTED.iter().find(|(native, ..)| *native == kind) {
        return find_method(command, id)
            .map(|method| vec![(command, method)])
            .unwrap_or_default();
    }
    let Some(strategy) = spec::spec(kind).or_else(|| spec::spec_for_client(kind)) else {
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
pub fn kind_for(command: CommandId, method: &str) -> Option<&'static str> {
    let method = find_method(command, method)?;
    match method.kind {
        Some(_) => Some(method.strategy()?.native_kind),
        None => UNLISTED
            .iter()
            .find(|(_, owner, id)| *owner == command && *id == method.id)
            .map(|(native, ..)| *native),
    }
}

/// The method an operation carries out, read from its dispatch kind and the
/// authored choice that kind leaves open (strategy or hole cycle).
pub fn derive_method(op: &Operation) -> Option<(CommandId, &'static Method)> {
    derive_method_with(op, None)
}

/// As [`derive_method`], preferring a workbench kind the user chose.
pub fn derive_method_with(
    op: &Operation,
    chosen: Option<&str>,
) -> Option<(CommandId, &'static Method)> {
    let candidates = methods_for_kind(&op.kind);
    let belongs = |found: (CommandId, &'static Method)| {
        candidates
            .iter()
            .any(|(_, method)| std::ptr::eq(*method, found.1))
            .then_some(found)
    };
    if let Some(found) = chosen.and_then(method_for_client).and_then(belongs) {
        return Some(found);
    }
    if candidates.len() <= 1 {
        return candidates.first().copied();
    }
    let strategy = op
        .overrides
        .get(settings::STRATEGY.native)
        .and_then(Value::as_str)
        .or_else(|| spec::params::STRATEGY.decode(spec::params::STRATEGY.get_resolved(&op.params)));
    let client = spec::adaptive::display_kind(op)
        .or(match strategy {
            Some("adaptive") => Some("adaptive"),
            Some("pocket") => Some("pocket"),
            _ => None,
        })
        .or_else(|| {
            (op.overrides.get("hole_method").and_then(Value::as_str) == Some("bore"))
                .then_some("bore")
        })
        .or_else(|| {
            let cycles = spec::native_spec(&op.kind)?.display.hole_cycles?;
            let calculated = op.calculated.as_ref()?;
            Some(cycles.kind(
                calculated["operation_kind"].as_str(),
                calculated["peck_mm"].as_f64(),
            ))
        })
        .or_else(|| {
            let peck = op.overrides.get(settings::PECK.native)?.as_f64()?;
            (peck > 0. && spec::native_spec(&op.kind)?.display.hole_cycles.is_some())
                .then_some("peck")
        });
    client
        .and_then(method_for_client)
        .and_then(belongs)
        .or_else(|| candidates.first().copied())
}

/// Fill an operation's command and method from its dispatch state, keeping
/// a stored method that still fits its kind.
pub fn stamp(op: &mut Operation, chosen: Option<&str>) {
    let kept = chosen.is_none()
        && op
            .command
            .zip(op.method.as_deref())
            .is_some_and(|(command, method)| fits(&op.kind, command, method));
    if kept {
        return;
    }
    if let Some((command, method)) = derive_method_with(op, chosen) {
        op.command = Some(command);
        op.method = Some(method.id.into());
    }
}

fn fits(kind: &str, command: CommandId, method: &str) -> bool {
    methods_for_kind(kind)
        .iter()
        .any(|(owner, known)| *owner == command && known.id == method)
}

/// Fill command and method in every operation of a job about to be written.
pub fn stamp_job(job: &mut Job) {
    for op in &mut job.operations {
        stamp(op, None);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum JobFileError {
    /// Written by a newer build than this one.
    UnsupportedVersion { found: u64, supported: u32 },
    /// Not a job file this build can read.
    Malformed(String),
}

impl fmt::Display for JobFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedVersion { found, supported } => write!(
                f,
                "This job file uses format version {found}, but this Chipwise reads versions up to {supported}. Update Chipwise to open it."
            ),
            Self::Malformed(reason) => write!(f, "The job file could not be read: {reason}"),
        }
    }
}

impl std::error::Error for JobFileError {}

pub fn legacy_schema_version() -> u32 {
    1
}

pub fn serialize_schema_version<S: Serializer>(_: &u32, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_u32(SCHEMA_VERSION)
}

pub fn deserialize_schema_version<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<u32, D::Error> {
    let found = u64::deserialize(deserializer)?;
    supported_version(found).map_err(|error| serde::de::Error::custom(error.to_string()))
}

fn supported_version(found: u64) -> Result<u32, JobFileError> {
    match u32::try_from(found) {
        Ok(version @ 1..=SCHEMA_VERSION) => Ok(version),
        _ => Err(JobFileError::UnsupportedVersion {
            found,
            supported: SCHEMA_VERSION,
        }),
    }
}

/// Check a job object's version before its fields are read.
pub fn check_version(job: &Value) -> Result<u32, JobFileError> {
    match job.get("schema_version") {
        None => Ok(legacy_schema_version()),
        Some(version) => version
            .as_u64()
            .ok_or_else(|| JobFileError::Malformed("schema_version must be a whole number".into()))
            .and_then(supported_version),
    }
}

/// Read a job file of any supported version.
pub fn read_job(bytes: &[u8]) -> Result<Job, JobFileError> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|error| JobFileError::Malformed(error.to_string()))?;
    read_job_value(value)
}

/// Read a parsed job object of any supported version.
pub fn read_job_value(value: Value) -> Result<Job, JobFileError> {
    if !value.is_object() {
        return Err(JobFileError::Malformed(
            "a job must be a JSON object".into(),
        ));
    }
    check_version(&value)?;
    let mut job: Job = serde_json::from_value(value)
        .map_err(|error| JobFileError::Malformed(error.to_string()))?;
    upgrade(&mut job)?;
    Ok(job)
}

/// Bring a job read from any supported version to the current one: derive
/// the missing half of each operation's kind or method and refuse a
/// mismatch. Invalid pinned options are kept as saved; the planner refuses
/// only their operation (see [`option_problem`]).
pub fn upgrade(job: &mut Job) -> Result<(), JobFileError> {
    for op in &mut job.operations {
        resolve_kind(op)?;
    }
    job.schema_version = SCHEMA_VERSION;
    Ok(())
}

/// One plain line naming the first pinned option the operation's method
/// refuses, or `None` when its options are valid.
pub fn option_problem(op: &Operation) -> Option<String> {
    let (command, method) = match (op.command, op.method.as_deref()) {
        (Some(command), Some(method)) if fits(&op.kind, command, method) => (command, method),
        _ => derive_method(op).map(|(command, method)| (command, method.id))?,
    };
    let error = value_problems(command, method, &op.overrides)
        .err()?
        .into_iter()
        .next()?;
    Some(format!("{}: {}", field_label(&error.field), error.reason))
}

fn field_label(key: &str) -> &str {
    settings::by_client(key)
        .or_else(|| settings::mapped().find(|setting| setting.native == key))
        .map_or(key, |setting| setting.label)
}

fn resolve_kind(op: &mut Operation) -> Result<(), JobFileError> {
    let id = op.id.clone();
    let invalid = |reason: String| JobFileError::Malformed(format!("operation {id}: {reason}"));
    match (op.command, op.method.as_deref()) {
        (None, None) => {
            stamp(op, None);
            Ok(())
        }
        (Some(command), Some(method)) => {
            if find_method(command, method).is_none() {
                return Err(invalid(format!(
                    "{} has no method {method}",
                    command.as_str()
                )));
            }
            if op.kind.is_empty() {
                let kind = kind_for(command, method)
                    .ok_or_else(|| invalid(format!("method {method} cannot be planned yet")))?;
                op.kind = kind.into();
                return Ok(());
            }
            if fits(&op.kind, command, method) {
                Ok(())
            } else {
                Err(invalid(format!(
                    "kind {} does not carry out {} by {method}",
                    op.kind,
                    command.as_str()
                )))
            }
        }
        _ => Err(invalid("command and method must be given together".into())),
    }
}

/// One rejected option.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct OptionError {
    pub field: String,
    pub reason: String,
}

/// Engine keys a method keeps beside its declared settings.
const INTERNAL_KEYS: &[&str] = &["hole_method", "__workbench_targets"];

/// The settings a method's inspector and planner declare.
pub fn owned_settings(command: CommandId, method: &str) -> Vec<&'static Setting> {
    let Some(found) = find_method(command, method) else {
        return Vec::new();
    };
    let strategy = found
        .strategy()
        .or_else(|| kind_for(command, method).and_then(spec::spec));
    let Some(strategy) = strategy else {
        return Vec::new();
    };
    let client = found.kind.and_then(|kind| {
        strategy
            .client_kinds
            .iter()
            .find(|client| client.id == kind)
    });
    let mut owned: Vec<&'static Setting> = Vec::new();
    let lists = [
        strategy.settings,
        strategy.inspector_common,
        strategy.inspector_fields,
        client
            .and_then(|client| client.inspector_fields)
            .unwrap_or(&[]),
    ];
    for setting in lists.into_iter().flatten() {
        if !owned.iter().any(|known| std::ptr::eq(*known, *setting)) {
            owned.push(setting);
        }
    }
    if owned
        .iter()
        .any(|setting| std::ptr::eq(*setting, &settings::TABS))
    {
        for setting in settings::HOLDING_TABS {
            if !owned.iter().any(|known| std::ptr::eq(*known, *setting)) {
                owned.push(setting);
            }
        }
    }
    owned
}

/// Check a method's pinned options against its declared settings, in either
/// the workbench or the engine spelling.
pub fn validate_options(
    command: CommandId,
    method: &str,
    overrides: &Map<String, Value>,
) -> Result<(), Vec<OptionError>> {
    check_options(command, method, overrides, true)
}

/// Check only the values of declared settings. Saved engine jobs pin keys
/// a planner reads beyond its declared settings, so ownership is enforced
/// where options are edited, not where a saved job is planned.
pub fn value_problems(
    command: CommandId,
    method: &str,
    overrides: &Map<String, Value>,
) -> Result<(), Vec<OptionError>> {
    check_options(command, method, overrides, false)
}

fn check_options(
    command: CommandId,
    method: &str,
    overrides: &Map<String, Value>,
    ownership: bool,
) -> Result<(), Vec<OptionError>> {
    let owned = owned_settings(command, method);
    let mut errors = Vec::new();
    for (key, value) in overrides {
        // Finishing selection limits are checked, and refused only for
        // their operation, by `finish_selection`, including inverted slopes
        // and containment bounds.
        if is_selection_limit(key) {
            continue;
        }
        let reason = match owned.iter().find(|setting| names(setting, key)) {
            Some(setting) => value_error(setting, key, value),
            None if !ownership => {
                declared_setting(key).and_then(|setting| value_error(setting, key, value))
            }
            None if declared(key) => Some(format!(
                "not an option of {}",
                method_label(command, method)
            )),
            // A key no setting declares is a saved display value that does
            // not reach the planner.
            None => None,
        };
        if let Some(reason) = reason {
            errors.push(OptionError {
                field: key.clone(),
                reason,
            });
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

fn is_selection_limit(key: &str) -> bool {
    let native = crate::finish_selection::native_key(key);
    settings::FINISH_LIMITS
        .iter()
        .any(|setting| setting.client == key || setting.native == native)
}

/// Whether any declared setting spells this key.
fn declared(key: &str) -> bool {
    declared_setting(key).is_some()
}

fn declared_setting(key: &str) -> Option<&'static Setting> {
    settings::by_client(key).or_else(|| {
        settings::mapped()
            .chain(settings::HOLDING_TABS.iter().copied())
            .find(|setting| names(setting, key))
    })
}

/// Whether a pinned key spells this setting. Holding tab members are
/// engine keys inside the tabs object, never pinned on their own.
fn names(setting: &Setting, key: &str) -> bool {
    let member = settings::HOLDING_TABS[1..]
        .iter()
        .any(|member| std::ptr::eq(*member, setting));
    setting.client == key || !member && !setting.native.is_empty() && setting.native == key
}

fn method_label(command: CommandId, method: &str) -> String {
    find_method(command, method).map_or_else(|| method.to_owned(), |method| method.label.into())
}

/// Engine spellings that a choice setting stores in place of its workbench value.
const NATIVE_CHOICES: &[&str] = &["raster", "one-way"];

fn value_error(setting: &Setting, key: &str, value: &Value) -> Option<String> {
    // Null pins the setting off where the setting allows it; compound
    // settings carry their own structure.
    if value.is_null() || setting.compound || !setting.server_validates {
        return None;
    }
    // The engine keeps holding tabs as one object.
    if std::ptr::eq(setting, &settings::TABS) && key == setting.native {
        return (!value.is_object()).then(|| "Holding tabs must be an object or null.".into());
    }
    let number = || match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse::<f64>().ok(),
        _ => None,
    };
    match setting.kind {
        ValueKind::Text => None,
        ValueKind::Bool(message) => (!value.is_boolean()).then(|| message.into()),
        ValueKind::Choice(choices) => (!value
            .as_str()
            .is_some_and(|text| choices.contains(&text) || NATIVE_CHOICES.contains(&text)))
        .then(|| {
            setting.choice_error.map_or_else(
                || format!("Choose one of {}.", choices.join(", ")),
                String::from,
            )
        }),
        ValueKind::Heights => spec::heights::Heights::parse(value).err(),
        ValueKind::TabPositions => (!value.as_array().is_some_and(|items| {
            items.iter().all(|item| {
                item.as_array().is_some_and(|xy| {
                    xy.len() == 2 && xy.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
                })
            })
        }))
        .then(|| "Each tab position must contain X and Y.".into()),
        ValueKind::Slope => (!number().is_some_and(|angle| (0.0..=90.0).contains(&angle)))
            .then(|| "Finishing slope must be between 0 and 90 degrees.".into()),
        ValueKind::Containment => {
            let bounds = ["minX", "maxX", "minY", "maxY"].map(|field| value[field].as_f64());
            (!matches!(bounds, [Some(a), Some(b), Some(c), Some(d)] if a < b && c < d))
                .then(|| "Containment needs ordered X and Y bounds.".into())
        }
        ValueKind::ProfileStart => {
            let point = |items: &Vec<Value>| {
                items.len() == 2 && items.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
            };
            match value {
                Value::String(_) => None,
                Value::Array(items) if point(items) => None,
                _ => Some("Enter auto or an X,Y start point in setup coordinates.".into()),
            }
        }
        kind @ (ValueKind::Positive
        | ValueKind::NonNegative
        | ValueKind::Signed
        | ValueKind::Whole { .. }
        | ValueKind::Percent
        | ValueKind::TabCount { .. }) => {
            let Some(number) = number().filter(|number| number.is_finite()) else {
                return Some("Enter a finite number.".into());
            };
            number_error(kind, number)
        }
    }
}

fn number_error(kind: ValueKind, value: f64) -> Option<String> {
    let allows_zero = matches!(
        kind,
        ValueKind::NonNegative | ValueKind::Whole { allows_zero: true }
    );
    if kind != ValueKind::Signed {
        if allows_zero && value < 0. {
            return Some("Enter zero or a positive number.".into());
        }
        if !allows_zero && value <= 0. {
            return Some("Enter a positive number.".into());
        }
    }
    if matches!(kind, ValueKind::Whole { .. } | ValueKind::TabCount { .. }) && value.fract() != 0. {
        return Some("Enter a whole number.".into());
    }
    if kind == ValueKind::Percent && value > 100. {
        return Some("Enter a percentage up to 100.".into());
    }
    if let ValueKind::TabCount { max } = kind
        && value > f64::from(max)
    {
        return Some(format!("Enter a tab count up to {max}."));
    }
    None
}

/// Switch an operation to another method. Pins the new method also owns are
/// kept; the rest are dropped and returned. Picks the new method cannot use
/// are moved aside as unresolved rather than widened.
pub fn change_method(op: &mut Operation, command: CommandId, new_method: &str) -> Vec<String> {
    let Some(method) = find_method(command, new_method) else {
        return Vec::new();
    };
    let owned = owned_settings(command, new_method);
    let mut removed = Vec::new();
    op.overrides.retain(|key, _| {
        let keep = INTERNAL_KEYS.contains(&key.as_str())
            || owned.iter().any(|setting| names(setting, key))
            || !declared(key);
        if !keep {
            removed.push(key.clone());
        }
        keep
    });
    if let Some(kind) = kind_for(command, new_method) {
        op.kind = kind.into();
    }
    op.command = Some(command);
    op.method = Some(method.id.into());
    let accepts = method
        .strategy()
        .or_else(|| spec::spec(&op.kind))
        .map(|strategy| &strategy.targets);
    if let Some(targets) = op.targets.take() {
        let (kept, unresolved) = split_targets(targets, accepts);
        op.targets = Some(kept);
        if let Some(unresolved) = unresolved {
            let entry = op
                .unresolved_targets
                .get_or_insert_with(OperationTargets::default);
            entry.faces.extend(unresolved.faces);
            entry.edges.extend(unresolved.edges);
            entry.features.extend(unresolved.features);
            if entry.filter.is_none() {
                entry.filter = unresolved.filter;
            }
        }
    }
    removed
}

fn split_targets(
    targets: OperationTargets,
    accepts: Option<&spec::TargetSpec>,
) -> (OperationTargets, Option<OperationTargets>) {
    let faces = accepts.is_some_and(|spec| !spec.faces.is_empty());
    let edges = accepts.is_some_and(|spec| !spec.edges.is_empty());
    let features =
        accepts.is_some_and(|spec| !spec.feature_kinds.is_empty() || !spec.hole_kinds.is_empty());
    let filters = accepts.is_some_and(|spec| !spec.filters.is_empty());
    let mut kept = OperationTargets::default();
    let mut moved = OperationTargets::default();
    (if faces { &mut kept } else { &mut moved }).faces = targets.faces;
    (if edges { &mut kept } else { &mut moved }).edges = targets.edges;
    (if features { &mut kept } else { &mut moved }).features = targets.features;
    (if filters { &mut kept } else { &mut moved }).filter = targets.filter;
    let empty = moved.faces.is_empty()
        && moved.edges.is_empty()
        && moved.features.is_empty()
        && moved.filter.is_none();
    (kept, (!empty).then_some(moved))
}

#[cfg(test)]
mod tests;
