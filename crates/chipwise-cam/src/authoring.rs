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

use crate::engine::spec::{self, Setting, ValueKind, adaptive, settings};
use crate::{Job, Operation, OperationTargets};

/// The job file version this build writes.
pub const SCHEMA_VERSION: u32 = 2;

/// Largest radial stock a reamer takes. A recipe's pilot drill leaves no
/// more, and a reamer without such a pilot is refused at its entry.
pub const MAX_REAM_STOCK_MM: f64 = chipwise_ops_prismatic::holes::MAX_REAM_STOCK_MM;

mod derived;
pub use derived::{
    derived_parameters, inactive_finish_parameter, inactive_pass_parameter, starting_parameters,
};
pub(crate) mod planar;
pub use crate::engine::wrapped_pocket::selection::{WrappedEnds, wrapped_ends};
pub use planar::{PocketFloor, pocket_floor};
mod seats;
pub use seats::{AngularPatch, split_countersinks, split_cylinders};

use crate::engine::spec::commands;
pub use crate::engine::spec::commands::{
    Command, CommandId, Method, Recipe, RecipeStep, command, commands, find_method, kind_for,
    method_for_client, methods_for_kind, recipes, threads_kind,
};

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
    if roughing_method_problem(op).is_some() {
        return None;
    }
    let candidates = methods_for_kind(op.kind.as_str());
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
    let client = commands::chosen_client(op);
    client
        .and_then(method_for_client)
        .and_then(belongs)
        .or_else(|| candidates.first().copied())
}

/// Fill an operation's command and method from its dispatch state, keeping
/// a stored method that still fits its kind.
pub fn stamp(op: &mut Operation, chosen: Option<&str>) {
    if op.kind == spec::OpKind::Holes
        && chosen.is_none_or(|kind| kind == "holes")
        && op.command.is_none()
        && op.method.is_none()
        && op.overrides.get("hole_method").is_none_or(Value::is_null)
    {
        // An untyped hole group chooses a process from its geometry and
        // tool catalog on each plan. The display fallback is only a label.
        return;
    }
    let kept = chosen.is_none()
        && op
            .command
            .zip(op.method.as_deref())
            .is_some_and(|(command, method)| fits(op.kind.as_str(), command, method));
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
    let mut value = value;
    // Only written operations participate in a saved program. Discard the
    // retired auto-populate bit before interpreting the setup itself.
    for (index, setup) in value
        .get_mut("setups")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
        .enumerate()
    {
        if let Some(fields) = setup.as_object_mut() {
            if fields.contains_key("heights") {
                return Err(JobFileError::Malformed(format!(
                    "Setup {} has a heights field. Set clearance and retract in the affected operations' Heights, then remove the setup's heights field.",
                    index + 1
                )));
            }
            fields.remove("suggest");
        }
    }
    derive_kinds(&mut value)?;
    let mut job: Job = serde_json::from_value(value)
        .map_err(|error| JobFileError::Malformed(error.to_string()))?;
    upgrade(&mut job)?;
    Ok(job)
}

/// Fill in each operation kind a job file leaves to its command and method.
fn derive_kinds(value: &mut Value) -> Result<(), JobFileError> {
    let operations = value.get_mut("operations").and_then(Value::as_array_mut);
    for op in operations.into_iter().flatten() {
        if op.get("kind").is_some() {
            continue;
        }
        let (Some(command), Some(method)) = (op.get("command"), op["method"].as_str()) else {
            continue;
        };
        let Ok(command) = CommandId::deserialize(command) else {
            continue;
        };
        let id = op["id"].as_str().unwrap_or("");
        let invalid = |reason: String| JobFileError::Malformed(format!("operation {id}: {reason}"));
        if find_method(command, method).is_none() {
            return Err(invalid(format!(
                "{} has no method {method}",
                command.as_str()
            )));
        }
        let kind = kind_for(command, method)
            .ok_or_else(|| invalid(format!("method {method} cannot be planned yet")))?;
        op["kind"] = serde_json::json!(kind);
    }
    Ok(())
}

/// Bring a job read from any supported version to the current one: derive
/// the missing half of each operation's kind or method and refuse a
/// mismatch. Invalid pinned options are kept as saved; the planner refuses
/// only their operation (see [`option_problem`]).
pub fn upgrade(job: &mut Job) -> Result<(), JobFileError> {
    crate::model::StepReference::validate_mesh_limit(job.step.mesh_limit_mm)
        .map_err(JobFileError::Malformed)?;
    for op in &mut job.operations {
        resolve_kind(op)?;
    }
    job.schema_version = SCHEMA_VERSION;
    Ok(())
}

/// One plain line naming the first pinned option the operation's method
/// refuses, or `None` when its options are valid.
pub fn option_problem(op: &Operation) -> Option<String> {
    if spec::picker::withdrawn_kind(op.kind) {
        return Some(format!("{}: {}", op.kind, spec::picker::WITHDRAWN_REASON));
    }
    pinned_problem(op)
}

/// In-memory operations can bypass the file reader. Refuse a mismatched
/// method before stamping or dispatch, including on a possible cache hit.
pub(crate) fn roughing_method_problem(op: &Operation) -> Option<&'static str> {
    match (op.kind, op.command, op.method.as_deref()) {
        (spec::OpKind::Roughing, None, None)
        | (spec::OpKind::Roughing, Some(CommandId::ClearMaterial), Some(adaptive::KIND)) => None,
        (spec::OpKind::Roughing, ..) => {
            Some("Roughing requires Adaptive Roughing under Clear material.")
        }
        (_, _, Some(adaptive::KIND)) => Some("This operation cannot use Adaptive Roughing."),
        _ => None,
    }
}

pub(crate) fn pinned_problem(op: &Operation) -> Option<String> {
    if let Some(reason) = roughing_method_problem(op) {
        return Some(reason.into());
    }
    if let Err(error) = crate::operation_targets::requested_hole_process(
        op.kind,
        op.method.as_deref(),
        op.overrides.get("hole_method"),
    ) {
        return Some(error);
    }
    let (command, method) = match (op.command, op.method.as_deref()) {
        (Some(command), Some(method)) if fits(op.kind.as_str(), command, method) => {
            (command, method)
        }
        _ => derive_method(op).map(|(command, method)| (command, method.id))?,
    };
    let error = check_options(command, method, Some(op.kind), &op.overrides, false)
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
            if fits(op.kind.as_str(), command, method) {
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
const INTERNAL_KEYS: &[&str] = &["hole_method"];

/// The settings on the default strategy for a method with no stored kind.
pub fn owned_settings(command: CommandId, method: &str) -> Vec<&'static Setting> {
    kind_for(command, method)
        .map(|kind| owned_settings_for_kind(kind, command, method))
        .unwrap_or_default()
}

/// One method can name several planners. Use the actual operation's
/// declaration, never the union of pins from all the other planners.
pub fn owned_settings_for_kind(
    kind: spec::OpKind,
    command: CommandId,
    method: &str,
) -> Vec<&'static Setting> {
    let Some(found) = find_method(command, method).filter(|_| fits(kind.as_str(), command, method))
    else {
        return Vec::new();
    };
    let strategy = kind.spec();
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
    check_options(command, method, kind_for(command, method), overrides, true)
}

/// Validate edits for an explicitly selected or restored dispatch kind.
pub fn validate_options_for_kind(
    kind: spec::OpKind,
    command: CommandId,
    method: &str,
    overrides: &Map<String, Value>,
) -> Result<(), Vec<OptionError>> {
    check_options(command, method, Some(kind), overrides, true)
}

/// Check only the values of declared settings. Saved engine jobs pin keys
/// a planner reads beyond its declared settings, so ownership is enforced
/// where options are edited, not where a saved job is planned.
pub fn value_problems(
    command: CommandId,
    method: &str,
    overrides: &Map<String, Value>,
) -> Result<(), Vec<OptionError>> {
    check_options(command, method, kind_for(command, method), overrides, false)
}

// A saved pin survives removal from the inspector. Reject it at both edit
// and plan time, even if no active method now declares its spelling. Other
// operations may still own the same setting, including a zero-valued pin.
fn withdrawn_options(kind: spec::OpKind) -> &'static [&'static Setting] {
    use settings::*;
    use spec::OpKind::*;
    match kind {
        EdgeChamfer => const { &[&CHAMFER_ANGLE, &CUT_DIRECTION] },
        Trace => const { &[&LEAD_OVERLAP, &CUT_DIRECTION] },
        WaterlineFinish => const { &[&CUT_DIRECTION, &LEAD_OVERLAP] },
        SwarfFinish => const { &[&CLEARANCE] },
        Spot => const { &[&PECK, &CHIP_BREAK] },
        Slot | Bore | Holes | Drilling | Counterbore => const { &[&STEPOVER] },
        _ => const { &[] },
    }
}

/// Unknown saved display values normally survive. A parameter naming
/// a planner cannot safely be treated as a display value.
pub(crate) fn obsolete_planner_option(key: &str) -> bool {
    matches!(key, "roughing_planner" | "strategy")
}

fn check_options(
    command: CommandId,
    method: &str,
    kind: Option<spec::OpKind>,
    overrides: &Map<String, Value>,
    ownership: bool,
) -> Result<(), Vec<OptionError>> {
    let owned = kind
        .map(|kind| owned_settings_for_kind(kind, command, method))
        .unwrap_or_default();
    let withdrawn = kind.map(withdrawn_options).unwrap_or_default();
    let mut errors = Vec::new();
    for (key, value) in overrides {
        if obsolete_planner_option(key) {
            errors.push(OptionError {
                field: key.clone(),
                reason: "Unknown option. Clear the override.".into(),
            });
            continue;
        }
        if names(&settings::SCALLOP_HEIGHT, key)
            && !matches!(
                kind,
                Some(
                    spec::OpKind::ParallelFinish
                        | spec::OpKind::GuidedFinish
                        | spec::OpKind::WaterlineFinish
                )
            )
        {
            errors.push(OptionError {
                field: key.clone(),
                reason:
                    "supported only by Parallel finish, Guided finish and Waterline finish. Clear the override."
                        .into(),
            });
            continue;
        }
        // A withdrawn height may also be stored as a named reference
        // and offset, nested under the heights setting.
        if let Some(field) = withdrawn.iter().find_map(|setting| {
            if names(setting, key) {
                Some(key.as_str())
            } else if setting.family == spec::SettingFamily::Heights
                && names(&settings::HEIGHTS, key)
                && !value[setting.client].is_null()
            {
                Some(setting.client)
            } else {
                None
            }
        }) {
            errors.push(OptionError {
                field: field.into(),
                reason: format!(
                    "not supported by {}. Clear the override",
                    method_label(command, method)
                ),
            });
            continue;
        }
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

fn value_error(setting: &Setting, key: &str, value: &Value) -> Option<String> {
    if std::ptr::eq(setting, &settings::ADAPTIVE_TRAVERSAL) {
        return spec::adaptive::Traversal::parse(Some(value)).err();
    }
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
        ValueKind::Choice(choices) => (!value.as_str().is_some_and(|text| {
            choices.contains(&text)
                || (std::ptr::eq(setting, &settings::PATTERN) && text == "one-way")
        }))
        .then(|| {
            setting.choice_error.map_or_else(
                || format!("Choose one of {}.", choices.join(", ")),
                String::from,
            )
        }),
        ValueKind::Heights => spec::heights::Heights::parse(value).err(),
        // The draft retains the original reference. The native planner
        // still requires a resolved point in the part frame.
        ValueKind::PartPoint if key == setting.client => (!spec::is_part_pick(value))
            .then(|| "Pick a face, an edge or a point on the part.".into()),
        ValueKind::PartPoint => spec::part_point(value)
            .is_none()
            .then(|| "A picked point needs finite X, Y and Z.".into()),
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
        ValueKind::Containment => crate::finish_selection::validate_containment(value).err(),
        ValueKind::ProfileStart => {
            let point = |items: &Vec<Value>| {
                items.len() == 2 && items.iter().all(|n| n.as_f64().is_some_and(f64::is_finite))
            };
            match value {
                Value::String(_) => None,
                Value::Array(items) if point(items) => None,
                // A point picked on a part edge: the edge and how far along it.
                Value::Object(pick)
                    if pick
                        .get("edge")
                        .is_some_and(|e| e.is_string() || e.is_u64())
                        && pick
                            .get("at")
                            .and_then(Value::as_f64)
                            .is_some_and(|at| (0.0..=1.0).contains(&at)) =>
                {
                    None
                }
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
    let previous_kind = op.kind;
    let owned = owned_settings(command, new_method);
    let mut removed = Vec::new();
    op.overrides.retain(|key, _| {
        let keep = keeps_pin(&owned, key);
        if !keep {
            removed.push(key.clone());
        }
        keep
    });
    if let Some(kind) = kind_for(command, new_method) {
        if kind != previous_kind {
            op.roughing_depth = spec::heights::RoughingDepth::for_kind(kind);
        }
        op.kind = kind;
    }
    // A name that only said the old method follows the new one.
    let named_for_method = op
        .command
        .zip(op.method.as_deref())
        .and_then(|(old, id)| find_method(old, id));
    if named_for_method.is_some_and(|old| op.name == old.label) {
        op.name = method.label.into();
    }
    op.command = Some(command);
    op.method = Some(method.id.into());
    // A deliberate method change replaces the previous process pin.
    op.overrides.remove("hole_method");
    let accepts = method
        .strategy()
        .or_else(|| spec::spec(op.kind.as_str()))
        .map(|strategy| &strategy.targets);
    if let Some(targets) = op.targets.take() {
        let (mut kept, mut unresolved) = split_targets(targets, accepts, op.kind.as_str());
        // A scope is a query over a particular population. Never reinterpret
        // “all floors” as “the entire setup” when changing strategies.
        if previous_kind != op.kind {
            if kept.whole
                && (!spec::targets::accepts_whole(op.kind)
                    || spec::targets::geometry_declaration(previous_kind).scope
                        != spec::targets::geometry_declaration(op.kind).scope)
            {
                kept.whole = false;
                unresolved.get_or_insert_with(Default::default).whole = true;
            }
            if let Some(id) = kept.generated_scope.take() {
                unresolved
                    .get_or_insert_with(Default::default)
                    .generated_scope = Some(id);
            }
        }
        op.targets = Some(kept);
        if let Some(unresolved) = unresolved {
            let entry = op
                .unresolved_targets
                .get_or_insert_with(OperationTargets::default);
            entry.whole |= unresolved.whole;
            if unresolved.generated_scope.is_some() {
                entry.generated_scope = unresolved.generated_scope;
            }
            if !unresolved.faces.is_empty() {
                if !entry.face_set_sizes.is_empty() || !unresolved.face_set_sizes.is_empty() {
                    if entry.face_set_sizes.is_empty() && !entry.faces.is_empty() {
                        entry.face_set_sizes.push(entry.faces.len());
                    }
                    if unresolved.face_set_sizes.is_empty() {
                        entry.face_set_sizes.push(unresolved.faces.len());
                    } else {
                        entry.face_set_sizes.extend(unresolved.face_set_sizes);
                    }
                }
                entry.faces.extend(unresolved.faces);
            }
            entry.edges.extend(unresolved.edges);
            entry.face_references.extend(unresolved.face_references);
            entry.edge_references.extend(unresolved.edge_references);
            entry.chains.extend(unresolved.chains);
            entry.stock_chains.extend(unresolved.stock_chains);
            if unresolved.chain_source.is_some() {
                entry.chain_source = unresolved.chain_source;
                entry.chain_uses = unresolved.chain_uses;
            }
            if unresolved.open_closure.is_some() {
                entry.open_closure = unresolved.open_closure;
            }
            if unresolved.face_contours.is_some() {
                entry.face_contours = unresolved.face_contours;
            }
            if !unresolved.trace_guide.is_empty() {
                entry.trace_guide = unresolved.trace_guide;
            }
            if !unresolved.slot_guides.is_empty() {
                entry.slot_guides = unresolved.slot_guides;
            }
            if unresolved.swarf.is_some() {
                entry.swarf = unresolved.swarf;
            }
            if unresolved.axial.is_some() {
                entry.axial = unresolved.axial;
            }
            entry.features.extend(unresolved.features);
            if entry.filter.is_none() {
                entry.filter = unresolved.filter;
            }
        }
    }
    removed
}

/// Whether a pin, in either spelling, survives a change to the method that
/// owns these settings: the method owns it, or no declared setting spells it.
pub fn keeps_pin(owned: &[&Setting], key: &str) -> bool {
    INTERNAL_KEYS.contains(&key)
        || owned.iter().any(|setting| names(setting, key))
        || !declared(key)
}

fn split_targets(
    targets: OperationTargets,
    accepts: Option<&spec::TargetSpec>,
    kind: &str,
) -> (OperationTargets, Option<OperationTargets>) {
    let faces = accepts.is_some_and(|spec| !spec.faces.is_empty());
    let edges = accepts.is_some_and(|spec| !spec.edges.is_empty());
    let features =
        accepts.is_some_and(|spec| !spec.feature_kinds.is_empty() || !spec.hole_kinds.is_empty());
    let filters = accepts.is_some_and(|spec| !spec.filters.is_empty());
    let mut kept = OperationTargets::default();
    let mut moved = OperationTargets::default();
    kept.generated_scope = targets.generated_scope;
    kept.empty = targets.empty;
    kept.whole = targets.whole;
    (if faces { &mut kept } else { &mut moved }).face_set_sizes = targets.face_set_sizes;
    (if faces { &mut kept } else { &mut moved }).faces = targets.faces;
    (if edges { &mut kept } else { &mut moved }).edges = targets.edges;
    (if faces { &mut kept } else { &mut moved }).face_references = targets.face_references;
    (if edges { &mut kept } else { &mut moved }).edge_references = targets.edge_references;
    (if features { &mut kept } else { &mut moved }).features = targets.features;
    (if filters { &mut kept } else { &mut moved }).filter = targets.filter;
    let kind = kind.parse::<spec::OpKind>().ok();
    if kind.is_some_and(spec::targets::axial_selection) {
        kept.axial = targets.axial;
    } else {
        moved.axial = targets.axial;
    }
    let contour_target = if kind.is_some_and(spec::targets::face_contours) {
        &mut kept
    } else {
        &mut moved
    };
    contour_target.face_contours = targets.face_contours;
    if kind == Some(spec::OpKind::Trace) {
        kept.trace_guide = targets.trace_guide;
    } else {
        moved.trace_guide = targets.trace_guide;
    }
    if kind == Some(spec::OpKind::Slot) {
        kept.slot_guides = targets.slot_guides;
    } else {
        moved.slot_guides = targets.slot_guides;
    }
    if kind == Some(spec::OpKind::SwarfFinish) {
        kept.swarf = targets.swarf;
    } else {
        moved.swarf = targets.swarf;
    }
    let shapes = kind.map_or(&[][..], spec::targets::chain_kinds);
    let closure_supported =
        kind.is_some_and(|kind| !spec::targets::chain_closures(kind).is_empty());
    let placement = kind.is_some_and(spec::targets::chain_placement);
    for chain in targets.chains {
        let shape = if chain.closed { "closed" } else { "open" };
        // A chain with its own cutter side or offset needs a kind that takes one.
        if shapes.contains(&shape)
            && (chain.closed || targets.open_closure.is_none() || closure_supported)
            && (placement || !chain.has_placement())
        {
            kept.chains.push(chain);
        } else {
            moved.chains.push(chain);
        }
    }
    if kept.chains.iter().any(|chain| !chain.closed) {
        kept.open_closure = targets.open_closure;
    }
    if moved.chains.iter().any(|chain| !chain.closed) {
        moved.open_closure = targets.open_closure;
    }
    // Stock contours go with the kinds that close areas against the stock.
    if closure_supported {
        kept.stock_chains = targets.stock_chains;
    } else {
        moved.stock_chains = targets.stock_chains;
    }
    if let Some(source) = targets.chain_source {
        let receiver = if shapes.is_empty() {
            &mut moved
        } else {
            &mut kept
        };
        receiver.chain_source = Some(source);
        receiver.chain_uses = targets.chain_uses;
        receiver.open_closure = targets.open_closure;
    }
    let empty = moved.is_empty();
    (kept, (!empty).then_some(moved))
}

#[cfg(test)]
mod tests;
