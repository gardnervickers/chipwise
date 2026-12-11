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

/// The settings one plan read, filled while it runs, with the stamps it
/// wrote and the questions it asked in place of reading some of them.
/// Planners may read from several threads.
#[derive(Default)]
pub(crate) struct SettingReads(Mutex<Read>);

#[derive(Default)]
struct Read {
    everything: bool,
    keys: BTreeMap<Source, BTreeSet<String>>,
    /// Whether the plan may stamp values and ask questions.
    stamping: bool,
    stamped: Stamped,
}

impl SettingReads {
    /// A record for a planner whose reads are not recorded: its plan is
    /// keyed by every setting.
    pub(crate) fn everything() -> Self {
        let reads = Self::default();
        reads.read_everything();
        reads
    }

    /// A record for a plan that may write stamps and ask questions.
    pub(crate) fn stamping() -> Self {
        let reads = Self::default();
        reads.lock().stamping = true;
        reads
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Read> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The stamps and questions the plan used.
    pub(crate) fn stamped(&self) -> Stamped {
        self.lock().stamped.clone()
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

/// What a value a plan writes in place of its settings resolves to, from
/// the operation as it stands when the plan is published.
pub type Resolve = Arc<dyn Fn(PlanOperation<'_>) -> Option<f64> + Send + Sync>;

/// A question about an operation's settings. A plan that asked it stands
/// while it answers as it did.
pub type Question = Arc<dyn Fn(PlanOperation<'_>) -> bool + Send + Sync>;

/// Placeholders a plan carries in place of stamped values: this, then one
/// more for each. They are ordinary feeds, so a planner that checks or
/// times its motion with them still can, and the odd fraction tells them
/// apart from any feed a setting gives.
const PLACEHOLDER: f64 = 1000.0078125;

/// The values a plan wrote in place of settings and the questions it asked
/// in their place. The plan is keyed without those settings. It is
/// published with each placeholder replaced by its value, and it stands
/// while every question answers as before and the values that were equal
/// when it was planned are equal still, and only those.
#[derive(Clone, Default)]
pub(crate) struct Stamped {
    /// Each stamp's resolver and the placeholder it was given.
    stamps: Vec<(Resolve, usize)>,
    questions: Vec<Question>,
    /// Whether the path's feeds were written from placeholders.
    feeds: bool,
    /// The placeholders given for the spindle speed.
    spindle: Vec<usize>,
}

impl Stamped {
    pub(crate) fn is_empty(&self) -> bool {
        self.stamps.is_empty() && self.questions.is_empty()
    }

    fn placeholder(class: usize) -> f64 {
        PLACEHOLDER + class as f64
    }

    /// The value of each placeholder for `operation`, if the plan stands.
    fn values(&self, operation: &Operation) -> Option<Vec<f64>> {
        let view = PlanOperation::unrecorded(operation);
        if !self.questions.iter().all(|question| question(view)) {
            return None;
        }
        let mut values: Vec<Option<f64>> = Vec::new();
        let mut seen: Vec<(f64, usize)> = Vec::new();
        for (resolve, class) in &self.stamps {
            let value = resolve(view)?;
            // Equal values share a placeholder, so the plan may have merged
            // or told apart motion by it; that must still hold.
            match seen.iter().find(|(known, _)| *known == value) {
                Some((_, known)) if known != class => return None,
                None if seen.iter().any(|(_, known)| known == class) => return None,
                _ => {}
            }
            seen.push((value, *class));
            if values.len() <= *class {
                values.resize(class + 1, None);
            }
            values[*class] = Some(value);
        }
        values.into_iter().collect()
    }

    /// Whether a plan with these stamps stands for `operation`.
    pub(crate) fn holds(&self, operation: &Operation) -> bool {
        self.is_empty() || self.values(operation).is_some()
    }

    /// The class a placeholder stands for.
    fn class(&self, value: f64) -> Option<usize> {
        let class = value - PLACEHOLDER;
        let classes = self.stamps.iter().map(|(_, class)| class + 1).max()?;
        (class >= 0.0 && class.fract() == 0.0 && class < classes as f64).then_some(class as usize)
    }

    /// Whether the spindle speed is a placeholder given for it.
    fn spindle_placeholder(&self, rpm: f64) -> bool {
        self.class(rpm)
            .is_some_and(|class| self.spindle.contains(&class))
    }

    /// Write the operation's values in place of the placeholders.
    pub(crate) fn apply(&self, operation: &Operation, planned: &mut super::PlannedOperation) {
        if self.stamps.is_empty() {
            return;
        }
        let values = self
            .values(operation)
            .expect("a published plan's stamps resolve");
        if self.feeds
            && let Some(path) = &mut planned.path
        {
            visit_feeds(path, &mut |feed| {
                *feed = values[self.class(*feed).expect("a placeholder feed")];
            });
        }
        if let Some(rpm) = &mut planned.spindle_rpm
            && self.spindle_placeholder(*rpm)
        {
            *rpm = values[self.class(*rpm).expect("a placeholder speed")];
        }
    }

    /// Whether a plan used its placeholders only by writing them out: with
    /// stamped feeds every feed of its path is one, a placeholder for the
    /// spindle speed is only its spindle speed, and none is anywhere else.
    pub(crate) fn clean(&self, planned: &super::PlannedOperation) -> bool {
        if self.stamps.is_empty() {
            return true;
        }
        let placeholder = |value: f64| self.class(value).is_some();
        let mut clean = true;
        let mut rest = planned.clone();
        if let Some(path) = &mut rest.path {
            visit_feeds(path, &mut |feed| {
                clean &= placeholder(*feed) == self.feeds;
                *feed = 0.0;
            });
        }
        if rest
            .spindle_rpm
            .is_some_and(|rpm| self.spindle_placeholder(rpm))
        {
            rest.spindle_rpm = None;
        }
        clean && serde_json::to_value(&rest).is_ok_and(|value| !leaks(&value, &placeholder))
    }
}

/// Every feed rate a path carries, per minute or per revolution, and the
/// spindle speeds it sets.
fn visit_feeds(path: &mut chipwise_toolpath::Toolpath, visit: &mut dyn FnMut(&mut f64)) {
    use chipwise_toolpath::{Feed, MachineEvent, Span};
    let feed = |feed: &mut Feed, visit: &mut dyn FnMut(&mut f64)| match feed {
        Feed::Rapid => {}
        Feed::PerMinute(rate) | Feed::PerRevolution(rate) => visit(rate),
    };
    for span in &mut path.spans {
        match span {
            Span::ConstantAxis { moves, .. } => {
                for motion in moves {
                    feed(&mut motion.feed, visit);
                }
            }
            Span::Spline { feed: rate, .. } => feed(rate, visit),
            Span::Simultaneous { samples, .. } => {
                for sample in samples {
                    feed(&mut sample.feed, visit);
                }
            }
            Span::Cycle { cycle, .. } => feed(&mut cycle.feed, visit),
            Span::Event(MachineEvent::Spindle { rpm, .. }) => visit(rpm),
            Span::Reposition { .. } | Span::Event(_) => {}
        }
    }
}

/// Whether a placeholder appears in `value`.
fn leaks(value: &Value, placeholder: &dyn Fn(f64) -> bool) -> bool {
    match value {
        Value::Number(number) => number.as_f64().is_some_and(placeholder),
        Value::Array(items) => items.iter().any(|item| leaks(item, placeholder)),
        Value::Object(fields) => fields.values().any(|item| leaks(item, placeholder)),
        _ => false,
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
            stamping: false,
            stamped: Stamped {
                stamps: Vec::new(),
                questions: Vec::new(),
                feeds: false,
                spindle: Vec::new(),
            },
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

    /// A feed rate the plan only writes into its path. When the plan may
    /// stamp, it gets a placeholder and is keyed without what `resolve`
    /// reads; publishing writes the value in. Otherwise it gets the value,
    /// read as any other setting. Equal values get the same placeholder. The
    /// plan must use a placeholder only by writing it into its path, and
    /// must then write every feed of its path from one; a plan that does
    /// anything else with one is planned again with the values. `None` when
    /// `resolve` finds no value.
    pub fn stamp(self, resolve: Resolve) -> Option<f64> {
        self.stamp_as(resolve, false)
    }

    /// The spindle speed, when the plan only writes it out as its spindle
    /// speed: as [Self::stamp], for [super::PlannedOperation::with_spindle_rpm].
    pub fn stamp_spindle_speed(self, resolve: Resolve) -> Option<f64> {
        self.stamp_as(resolve, true)
    }

    fn stamp_as(self, resolve: Resolve, spindle: bool) -> Option<f64> {
        if !self.stamping() {
            return resolve(self);
        }
        let Some(value) = resolve(self.covered()) else {
            self.ask(Arc::new(move |operation| resolve(operation).is_none()));
            return None;
        };
        let mut read = self.reads.lock();
        let stamped = &mut read.stamped;
        let view = self.covered();
        let class = stamped
            .stamps
            .iter()
            .find(|(known, _)| known(view) == Some(value))
            .map(|(_, class)| *class)
            .unwrap_or_else(|| {
                stamped
                    .stamps
                    .iter()
                    .map(|(_, class)| class + 1)
                    .max()
                    .unwrap_or(0)
            });
        stamped.stamps.push((resolve, class));
        if spindle {
            stamped.spindle.push(class);
        } else {
            stamped.feeds = true;
        }
        Some(Stamped::placeholder(class))
    }

    /// Ask a question of the settings in place of reading them. When the
    /// plan may stamp, it stands while `question` answers as it does now;
    /// otherwise what the question reads is recorded.
    pub fn ask(self, question: Question) -> bool {
        if !self.stamping() {
            return question(self);
        }
        let answer = question(self.covered());
        self.reads
            .lock()
            .stamped
            .questions
            .push(Arc::new(move |operation| question(operation) == answer));
        answer
    }

    /// Whether this plan may stamp values and ask questions.
    pub fn stamping(self) -> bool {
        self.reads.lock().stamping
    }

    /// The operation for settings the plan decides with only under a
    /// question it asks: when the plan may stamp, read without a record,
    /// and otherwise as usual. Every decision made with what is read here
    /// must be one an asked question repeats.
    pub fn read_for_questions(self) -> Self {
        if self.stamping() {
            self.covered()
        } else {
            self
        }
    }

    /// The operation read without a record, for a stamp or question.
    fn covered(self) -> Self {
        Self::unrecorded(self.operation)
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
