//! An operation as its planner sees it. The setting maps (overrides,
//! cutting data, resolved parameters and readouts) are reached only through
//! [`PlanOperation`], which records each key read, so a plan is keyed by
//! the settings its planner read and an edit to any other setting reuses
//! it. Reaching a whole map, or the whole operation, records that the plan
//! read every setting.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::{Arc, Mutex, PoisonError},
};

use serde::Serialize;
use serde_json::Value;

use super::operation_cache::{Key, digest};
use crate::{GeometryFrame, Operation, OperationRegion, OperationTargets, spec::OpKind};

/// One of an operation's setting maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub(crate) enum Source {
    Overrides,
    Calculated,
    Params,
    Readouts,
}

impl Source {
    fn get<'a>(self, operation: &'a Operation, key: &str) -> Option<&'a Value> {
        match self {
            Self::Overrides => operation.overrides.get(key),
            Self::Calculated => operation.calculated.as_ref()?.get(key),
            Self::Params => operation.params.get(key),
            Self::Readouts => operation.readouts.get(key),
        }
    }
}

/// The settings one plan read, filled while it runs. Planners may read
/// from several threads.
#[derive(Debug, Default)]
pub(crate) struct SettingReads(Mutex<Read>);

#[derive(Debug, Default)]
struct Read {
    everything: bool,
    keys: BTreeMap<Source, BTreeSet<String>>,
}

impl SettingReads {
    /// A record for a planner whose reads are not recorded: its plan is
    /// keyed by every setting.
    pub(crate) fn everything() -> Self {
        let reads = Self::default();
        reads.read_everything();
        reads
    }

    fn record(&self, source: Source, key: &str) {
        let mut read = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if read.everything {
            return;
        }
        let keys = read.keys.entry(source).or_default();
        if !keys.contains(key) {
            keys.insert(key.to_owned());
        }
    }

    pub(crate) fn read_everything(&self) {
        let mut read = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        read.everything = true;
        read.keys.clear();
    }

    /// What was read so far.
    pub(crate) fn shape(&self) -> Shape {
        let read = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if read.everything {
            return Shape::Everything;
        }
        Shape::Keys(
            read.keys
                .iter()
                .flat_map(|(source, keys)| keys.iter().map(|key| (*source, key.clone())))
                .collect(),
        )
    }
}

/// Which settings a plan read: named keys, or every setting.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Shape {
    Everything,
    /// Sorted by source, then key.
    Keys(Vec<(Source, String)>),
}

impl Shape {
    /// Digest of the values `operation` holds for what this shape names.
    /// An absent setting is part of the digest: reading that a setting is
    /// unset is a read.
    pub(crate) fn key(&self, operation: &Operation) -> Option<Key> {
        match self {
            Self::Everything => digest((
                "every setting",
                &operation.overrides,
                &operation.calculated,
                &operation.params,
                &operation.readouts,
            )),
            Self::Keys(keys) => digest((
                "settings read",
                keys.iter()
                    .map(|(source, key)| (source, key, source.get(operation, key)))
                    .collect::<Vec<_>>(),
            )),
        }
    }
}

/// The settings earlier plans of each operation read, most recent first.
/// A lookup tries each, so this only decides which entries can be found:
/// every entry is keyed by the values of what its own plan read.
#[derive(Default)]
pub(crate) struct Shapes(HashMap<Key, Vec<Arc<Shape>>>);

impl Shapes {
    /// Different settings read by one operation's plans, kept for lookup.
    const PER_OPERATION: usize = 4;
    const OPERATIONS: usize = 4096;

    pub(crate) fn candidates(&self, operation: Key) -> Vec<Arc<Shape>> {
        self.0.get(&operation).cloned().unwrap_or_default()
    }

    pub(crate) fn remember(&mut self, operation: Key, shape: Arc<Shape>) {
        if self.0.len() >= Self::OPERATIONS && !self.0.contains_key(&operation) {
            self.0.clear();
        }
        let shapes = self.0.entry(operation).or_default();
        shapes.retain(|known| *known != shape);
        shapes.insert(0, shape);
        shapes.truncate(Self::PER_OPERATION);
    }
}

/// The operation a planner plans. Its identity, kind, orientation, targets
/// and geometry are keyed whole; its settings are read one key at a time.
#[derive(Clone, Copy)]
pub struct PlanOperation<'a> {
    operation: &'a Operation,
    reads: &'a SettingReads,
}

impl<'a> PlanOperation<'a> {
    pub(crate) fn new(operation: &'a Operation, reads: &'a SettingReads) -> Self {
        Self { operation, reads }
    }

    /// The operation outside a plan, where what is read is not kept.
    pub(crate) fn unrecorded(operation: &'a Operation) -> Self {
        static UNRECORDED: SettingReads = SettingReads(Mutex::new(Read {
            everything: true,
            keys: BTreeMap::new(),
        }));
        Self::new(operation, &UNRECORDED)
    }

    pub fn id(self) -> &'a str {
        &self.operation.id
    }

    pub fn kind(self) -> OpKind {
        self.operation.kind
    }

    pub fn setup(self) -> &'a str {
        &self.operation.setup
    }

    pub fn orientation(self) -> Option<&'a crate::Orientation> {
        self.operation.orientation.as_ref()
    }

    pub fn targets(self) -> Option<&'a OperationTargets> {
        self.operation.targets.as_ref()
    }

    pub fn regions(self) -> &'a [OperationRegion] {
        &self.operation.regions
    }

    pub fn geometry(self) -> Option<&'a Value> {
        self.operation.geometry.as_ref()
    }

    pub fn geometry_frame(self) -> Option<&'a GeometryFrame> {
        self.operation.geometry_frame.as_ref()
    }

    /// The settings authored on the operation.
    pub fn overrides(self) -> SettingMap<'a> {
        self.map(Source::Overrides)
    }

    /// The cutting data calculated for the operation.
    pub fn calculated(self) -> SettingMap<'a> {
        self.map(Source::Calculated)
    }

    /// The resolved parameters, each a record with its `value`.
    pub fn params(self) -> SettingMap<'a> {
        self.map(Source::Params)
    }

    pub fn readouts(self) -> SettingMap<'a> {
        self.map(Source::Readouts)
    }

    /// A native setting as most planners resolve it: the override, else
    /// the resolved parameter's value, else the cutting data.
    pub fn resolved(self, key: &str) -> Option<&'a Value> {
        self.overrides()
            .get(key)
            .or_else(|| self.params().get(key)?.get("value"))
            .or_else(|| self.calculated().get(key))
    }

    /// The whole operation. The plan is then keyed by every setting.
    pub fn raw(self) -> &'a Operation {
        self.reads.read_everything();
        self.operation
    }

    fn map(self, source: Source) -> SettingMap<'a> {
        SettingMap {
            operation: self.operation,
            source,
            reads: self.reads,
        }
    }
}

/// One of an operation's setting maps, read one key at a time.
#[derive(Clone, Copy)]
pub struct SettingMap<'a> {
    operation: &'a Operation,
    source: Source,
    reads: &'a SettingReads,
}

impl<'a> SettingMap<'a> {
    pub fn get(self, key: &str) -> Option<&'a Value> {
        self.reads.record(self.source, key);
        self.source.get(self.operation, key)
    }

    pub fn contains_key(self, key: &str) -> bool {
        self.get(key).is_some()
    }

    /// The whole map as a value. The plan is then keyed by every setting.
    pub fn to_value(self) -> Value {
        self.reads.read_everything();
        match self.source {
            Source::Overrides => Value::Object(self.operation.overrides.clone()),
            Source::Calculated => self.operation.calculated.clone().unwrap_or(Value::Null),
            Source::Params => self.operation.params.clone(),
            Source::Readouts => self.operation.readouts.clone(),
        }
    }
}

impl std::ops::Index<&str> for SettingMap<'_> {
    type Output = Value;

    fn index(&self, key: &str) -> &Value {
        static NULL: Value = Value::Null;
        self.get(key).unwrap_or(&NULL)
    }
}

/// An operation an error names.
pub(crate) trait Named {
    fn operation_id(&self) -> &str;
}

impl Named for &Operation {
    fn operation_id(&self) -> &str {
        &self.id
    }
}

impl Named for &mut Operation {
    fn operation_id(&self) -> &str {
        &self.id
    }
}

impl Named for PlanOperation<'_> {
    fn operation_id(&self) -> &str {
        self.id()
    }
}

impl Named for &PlanOperation<'_> {
    fn operation_id(&self) -> &str {
        self.id()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_plan_is_keyed_by_the_settings_it_read_and_a_whole_map_by_all() {
        let mut operation = Operation::new(OpKind::Facing);
        operation.overrides.insert("feed_mm_min".into(), json!(900));
        operation.overrides.insert("coolant".into(), json!("flood"));
        let reads = SettingReads::default();
        let plan = PlanOperation::new(&operation, &reads);
        assert_eq!(plan.overrides()["feed_mm_min"], json!(900));
        assert!(plan.calculated().get("stickout_mm").is_none());
        let shape = reads.shape();
        assert_eq!(
            shape,
            Shape::Keys(vec![
                (Source::Overrides, "feed_mm_min".into()),
                (Source::Calculated, "stickout_mm".into()),
            ])
        );
        let before = shape.key(&operation);
        // A setting the plan did not read leaves its key.
        operation.overrides.insert("coolant".into(), json!("mist"));
        assert_eq!(shape.key(&operation), before);
        // Setting what it read as absent changes it.
        operation.calculated = Some(json!({"stickout_mm": 30.0}));
        assert_ne!(shape.key(&operation), before);
        // Reading a whole map keys every setting.
        let _ = PlanOperation::new(&operation, &reads)
            .overrides()
            .to_value();
        assert_eq!(reads.shape(), Shape::Everything);
        let all = Shape::Everything.key(&operation);
        operation.overrides.insert("coolant".into(), json!("air"));
        assert_ne!(Shape::Everything.key(&operation), all);
    }
}
