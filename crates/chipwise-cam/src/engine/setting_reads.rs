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

use chipwise_toolpath::MoveKind;
use serde::Serialize;
use serde_json::Value;

use super::operation_cache::{Key, digest};
use crate::{GeometryFrame, Operation, OperationRegion, OperationTargets, spec::OpKind};

/// One of an operation's setting maps.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub(crate) enum Source {
    Overrides,
    Calculated,
    /// The resolved parameters within the cutting data.
    CalculatedParams,
    Params,
    Readouts,
}

impl Source {
    fn get<'a>(self, operation: &'a Operation, key: &str) -> Option<&'a Value> {
        match self {
            Self::Overrides => operation.overrides.get(key),
            Self::Calculated => operation.calculated.as_ref()?.get(key),
            Self::CalculatedParams => operation.calculated.as_ref()?.get("params")?.get(key),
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

    /// Keep ordinary dependencies when an operation cannot safely rewrite
    /// stamped outputs. Both records came from the same planning attempt.
    /// The private record can be consumed once all planning workers return.
    pub(crate) fn pin(&self, covered: Self) {
        let covered = covered
            .0
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let mut read = self.lock();
        read.stamped = Stamped::default();
        read.everything |= covered.everything;
        if read.everything {
            read.keys.clear();
        } else {
            for (source, keys) in covered.keys {
                read.keys.entry(source).or_default().extend(keys);
            }
        }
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

/// A stamp names the output it replaces. The planner always sees the
/// actual value, so even an exact match with a literal cannot redirect it.
#[derive(Clone, Copy)]
enum Output {
    Feed(&'static [MoveKind]),
    Spindle,
}

impl Output {
    fn may_merge(self, other: Self) -> bool {
        let (Self::Feed(a), Self::Feed(b)) = (self, other) else {
            return false;
        };
        // A dedicated travel rate can only share a published Link. In
        // particular, raising a cut to the machine's travel rate does
        // not turn that cut into a Link. Keep the conservative grouping
        // for cutting rates, including transitions onto a ramp.
        match (a, b) {
            ([MoveKind::Link], other) | (other, [MoveKind::Link]) => {
                other.contains(&MoveKind::Link)
            }
            _ => true,
        }
    }
}

#[derive(Clone)]
struct Stamp {
    output: Output,
    initial: f64,
    resolve: Resolve,
}

#[derive(Clone, Default)]
pub(crate) struct Stamped {
    stamps: Vec<Stamp>,
    questions: Vec<Question>,
}

impl Stamped {
    pub(crate) fn is_empty(&self) -> bool {
        self.stamps.is_empty() && self.questions.is_empty()
    }

    fn values(&self, operation: &Operation) -> Option<Vec<f64>> {
        let view = PlanOperation::unrecorded(operation);
        if !self.questions.iter().all(|question| question(view)) {
            return None;
        }
        let mut values = Vec::with_capacity(self.stamps.len());
        for stamp in &self.stamps {
            let value = (stamp.resolve)(view)?;
            // A planner may merge adjacent moves with equal feeds.
            for (previous, &now) in self.stamps.iter().zip(&values) {
                if previous.output.may_merge(stamp.output)
                    && (previous.initial == stamp.initial) != (now == value)
                {
                    return None;
                }
            }
            values.push(value);
        }
        Some(values)
    }

    pub(crate) fn holds(&self, operation: &Operation) -> bool {
        self.is_empty() || self.values(operation).is_some()
    }

    /// Visit only the declared outputs, never a coincident number. A
    /// planner with a per-pass override must register a more specific
    /// policy or use ordinary setting reads.
    fn visit(
        &self,
        planned: &mut super::PlannedOperation,
        mut visit: impl FnMut(usize, &mut f64),
    ) -> bool {
        use chipwise_toolpath::{Feed, Span};
        if let Some(rpm) = &mut planned.spindle_rpm
            && let Some(index) = self
                .stamps
                .iter()
                .position(|s| matches!(s.output, Output::Spindle))
        {
            visit(index, rpm);
        }
        if !self
            .stamps
            .iter()
            .any(|s| matches!(s.output, Output::Feed(_)))
        {
            return true;
        }
        let Some(path) = &mut planned.path else {
            return true;
        };
        let mut feed = |kind: MoveKind, rate: &mut Feed| {
            let Feed::PerMinute(rate) = rate else {
                return matches!(rate, Feed::Rapid);
            };
            let Some(index) = self
                .stamps
                .iter()
                // Adaptive labels both travel and cleared plunges as Link.
                // If their rates coincide, values() requires them to
                // remain equal. Only declared feed roles are candidates.
                .position(|s| {
                    matches!(s.output, Output::Feed(kinds) if kinds.contains(&kind))
                        && s.initial == *rate
                })
            else {
                return false;
            };
            visit(index, rate);
            true
        };
        path.spans.iter_mut().all(|span| match span {
            Span::ConstantAxis { moves, .. } => moves.iter_mut().all(|m| feed(m.kind, &mut m.feed)),
            Span::Spline {
                kind, feed: rate, ..
            } => feed(*kind, rate),
            Span::Simultaneous { samples, .. } => {
                samples.iter_mut().all(|s| feed(s.kind, &mut s.feed))
            }
            Span::Cycle { .. } => false,
            Span::Reposition { .. } | Span::Event(_) => true,
        })
    }

    pub(crate) fn apply(&self, operation: &Operation, planned: &mut super::PlannedOperation) {
        if self.stamps.is_empty() {
            return;
        }
        let values = self
            .values(operation)
            .expect("a published plan's stamps resolve");
        assert!(self.visit(planned, |index, rate| *rate = values[index]));
    }

    /// If a planner did anything beyond the declared writes (including
    /// reporting a rate elsewhere), run with ordinary setting tracking.
    pub(crate) fn clean(&self, planned: &super::PlannedOperation) -> bool {
        if self.stamps.is_empty() {
            return true;
        }
        let mut rest = planned.clone();
        let mut clean = true;
        let bound = self.visit(&mut rest, |index, value| {
            clean &= *value == self.stamps[index].initial;
            *value = 0.0;
        });
        let stamped = |v: f64| self.stamps.iter().any(|s| s.initial == v);
        bound && clean && serde_json::to_value(&rest).is_ok_and(|value| !leaks(&value, &stamped))
    }
}

fn leaks(value: &Value, stamped: &dyn Fn(f64) -> bool) -> bool {
    match value {
        Value::Number(number) => number.as_f64().is_some_and(stamped),
        Value::Array(items) => items.iter().any(|item| leaks(item, stamped)),
        Value::Object(fields) => fields.values().any(|item| leaks(item, stamped)),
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
    resolved_targets: Option<&'a OperationTargets>,
    // Reads eligible for feed substitution or guarded by a predicate.
    covered: Option<&'a SettingReads>,
}

impl<'a> PlanOperation<'a> {
    pub(crate) fn new(operation: &'a Operation, reads: &'a SettingReads) -> Self {
        Self {
            operation,
            reads,
            resolved_targets: None,
            covered: None,
        }
    }

    pub(crate) fn with_stamps(mut self, covered: &'a SettingReads) -> Self {
        self.covered = Some(covered);
        self
    }

    /// The operation outside a plan, where what is read is not kept.
    pub(crate) fn unrecorded(operation: &'a Operation) -> Self {
        static UNRECORDED: SettingReads = SettingReads(Mutex::new(Read {
            everything: true,
            keys: BTreeMap::new(),
            stamped: Stamped {
                stamps: Vec::new(),
                questions: Vec::new(),
            },
        }));
        Self::new(operation, &UNRECORDED)
    }

    /// Group overrides are keyed as part of the operation's local inputs.
    pub fn group_overrides(self) -> &'a [crate::feature_groups::GroupOverride] {
        &self.operation.group_overrides
    }

    pub fn id(self) -> &'a str {
        &self.operation.id
    }

    pub fn kind(self) -> OpKind {
        self.operation.kind
    }

    /// The operation key includes this normalized dispatch choice even
    /// when a provider reads no cutting settings.
    pub fn roughing_planner(self) -> Result<super::spec::adaptive::RoughingPlanner, String> {
        super::spec::adaptive::RoughingPlanner::for_operation(self.operation)
    }

    pub(crate) fn method(self) -> Option<&'a str> {
        self.operation.method.as_deref()
    }

    pub fn setup(self) -> &'a str {
        &self.operation.setup
    }

    pub fn orientation(self) -> Option<&'a crate::Orientation> {
        self.operation.orientation.as_ref()
    }

    pub(crate) fn with_resolved_targets(mut self, targets: Option<&'a OperationTargets>) -> Self {
        self.resolved_targets = targets;
        self
    }

    pub fn targets(self) -> Option<&'a OperationTargets> {
        self.resolved_targets.or(self.operation.targets.as_ref())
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

    /// The parameters the cutting data resolved, each a record with its
    /// `value`, read one at a time. The cutting data resolves them again
    /// on every edit, so reading the whole record keys a plan by all of
    /// them, feeds included.
    pub fn calculated_params(self) -> SettingMap<'a> {
        self.map(Source::CalculatedParams)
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

    /// Register the feed of every move of these kinds. A planner that
    /// chooses geometry with it must also record the decision with [Self::ask].
    pub fn stamp(self, kinds: &'static [MoveKind], resolve: Resolve) -> Option<f64> {
        self.stamp_as(resolve, Output::Feed(kinds))
    }

    /// Register the planned spindle speed, independently of all feeds.
    pub fn stamp_spindle_speed(self, resolve: Resolve) -> Option<f64> {
        self.stamp_as(resolve, Output::Spindle)
    }

    fn stamp_as(self, resolve: Resolve, output: Output) -> Option<f64> {
        if !self.stamping() {
            return resolve(self);
        }
        let Some(initial) = resolve(self.covered()) else {
            self.ask(Arc::new(move |operation| resolve(operation).is_none()));
            return None;
        };
        self.reads.lock().stamped.stamps.push(Stamp {
            output,
            initial,
            resolve,
        });
        Some(initial)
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
        self.covered.is_some()
    }

    /// The operation for settings the plan decides with only under a
    /// question it asks. The read is provisional while stamping is possible.
    /// Every decision made with what is read here
    /// must be one an asked question repeats.
    pub fn read_for_questions(self) -> Self {
        if self.stamping() {
            self.covered()
        } else {
            self
        }
    }

    /// Record these reads separately so ordinary lookup can take over
    /// without planning again. Resolvers themselves never stamp.
    fn covered(self) -> Self {
        Self::new(self.operation, self.covered.expect("stamping enabled"))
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
            Source::CalculatedParams => self
                .operation
                .calculated
                .as_ref()
                .map_or(Value::Null, |cut| cut["params"].clone()),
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

    /// A resolved parameter read from the cutting data keys a plan by that
    /// parameter's record, not by the others the cutting data resolved.
    #[test]
    fn a_resolved_parameter_is_read_alone() {
        let mut operation = Operation::new(OpKind::Facing);
        let record = |value: f64| json!({"value": value, "source": "calc"});
        operation.calculated = Some(json!({"params": {
            "floor_z_mm": record(-2.0), "feed_mm_min": record(900.0),
        }}));
        let reads = SettingReads::default();
        let plan = PlanOperation::new(&operation, &reads);
        assert_eq!(plan.calculated_params()["floor_z_mm"]["value"], json!(-2.0));
        let shape = reads.shape();
        assert_eq!(
            shape,
            Shape::Keys(vec![(Source::CalculatedParams, "floor_z_mm".into())])
        );
        let before = shape.key(&operation);
        let mut set = |key: &str, value: f64| {
            operation.calculated.as_mut().unwrap()["params"][key] = record(value);
            shape.key(&operation)
        };
        assert_eq!(set("feed_mm_min", 810.0), before);
        assert_ne!(set("floor_z_mm", -1.0), before);
    }

    #[test]
    fn pinning_keeps_reads_from_resolvers_and_questions_alongside_direct_reads() {
        let mut operation = Operation::new(OpKind::Facing);
        operation.overrides.insert("rpm".into(), json!(1800));
        let reads = SettingReads::default();
        let provisional = SettingReads::default();
        let op = PlanOperation::new(&operation, &reads).with_stamps(&provisional);
        assert!(!op.overrides().contains_key("depth"));
        assert!(op.ask(Arc::new(|op| op.overrides().get("turn").is_none())));
        assert_eq!(
            op.stamp_spindle_speed(Arc::new(|op| op.overrides()["rpm"].as_f64())),
            Some(1800.)
        );
        assert!(
            op.stamp(
                &[MoveKind::Cut],
                Arc::new(|op| op.overrides().get("cut")?.as_f64())
            )
            .is_none()
        );
        let key = |shape: &Shape, field: &str| {
            let mut changed = operation.clone();
            changed.overrides.insert(field.into(), json!(2000));
            shape.key(&changed).unwrap()
        };
        let before = reads.shape();
        assert_eq!(before.key(&operation).unwrap(), key(&before, "rpm"));
        assert!(!reads.stamped().is_empty());
        reads.pin(provisional);
        assert!(reads.stamped().is_empty());
        let pinned = reads.shape();
        for field in ["rpm", "turn", "depth", "cut"] {
            assert_ne!(
                pinned.key(&operation).unwrap(),
                key(&pinned, field),
                "{field}"
            );
        }
        assert_eq!(pinned.key(&operation).unwrap(), key(&pinned, "unrelated"));
    }

    #[test]
    fn a_whole_map_used_by_a_question_pins_every_setting_on_refusal() {
        let operation = Operation::new(OpKind::Roughing);
        let reads = SettingReads::default();
        let provisional = SettingReads::default();
        let op = PlanOperation::new(&operation, &reads).with_stamps(&provisional);
        assert!(op.ask(Arc::new(|op| op.overrides().to_value().is_object())));
        assert_eq!(reads.shape(), Shape::Keys(Vec::new()));
        reads.pin(provisional);
        assert_eq!(reads.shape(), Shape::Everything);
    }
}
