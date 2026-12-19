//! Face-anchored STEP thread intent and standard cut-tap drill recognition.

use std::collections::{BTreeMap, BTreeSet};

use haecceity::pmi::{
    Anchor, AttributeSet, AttributeValue, Feature, FeatureId, Hand, NoteOwner, PartPmi, Quantity,
    ThreadSide,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specify_core::part::LoadedPart;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThreadBasis {
    TapDrillDiameter,
    NominalMajorDiameter,
    AuthoredThread,
}

/// Hand stated by the model independently of the thread's size provenance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ThreadHand {
    Right,
    Left,
    Conflicting,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct ThreadGuess {
    pub designation: String,
    pub basis: ThreadBasis,
    pub confidence: Confidence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub major_diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tap_drill_diameter_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_depth_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<ThreadHand>,
    pub note: String,
}

#[derive(Deserialize)]
struct Recognized {
    id: String,
    family: String,
    faces: Vec<usize>,
    record: Value,
}

fn rounded(value: f64) -> f64 {
    let value = (value * 1000.0).round() / 1000.0;
    if value == 0.0 { 0.0 } else { value }
}

fn numeric(value: &Value, key: &str) -> Option<f64> {
    value
        .get(key)?
        .as_f64()
        .filter(|n| n.is_finite())
        .map(rounded)
}

const DIAMETER_TOLERANCE_MM: f64 = 0.035;
const MM_PER_INCH: f64 = 25.4;

// Standard cut-tap drill examples. Coarse sizes precede fine sizes so a
// major-diameter-only match resolves to coarse. A nearer pilot always wins.
// https://www.icscuttingtools.com/tap-drill-chart.htm
const METRIC_COARSE: &[(f64, f64, f64, &str)] = &[
    (1.6, 0.35, 1.25, "M1.6×0.35"),
    (2.0, 0.4, 1.6, "M2×0.4"),
    (2.5, 0.45, 2.05, "M2.5×0.45"),
    (3.0, 0.5, 2.5, "M3×0.5"),
    (4.0, 0.7, 3.3, "M4×0.7"),
    (5.0, 0.8, 4.2, "M5×0.8"),
    (6.0, 1.0, 5.0, "M6×1"),
    (8.0, 1.25, 6.8, "M8×1.25"),
    (10.0, 1.5, 8.5, "M10×1.5"),
    (12.0, 1.75, 10.2, "M12×1.75"),
    (14.0, 2.0, 12.0, "M14×2"),
    (16.0, 2.0, 14.0, "M16×2"),
    (18.0, 2.5, 15.5, "M18×2.5"),
    (20.0, 2.5, 17.5, "M20×2.5"),
    (22.0, 2.5, 19.5, "M22×2.5"),
    (24.0, 3.0, 21.0, "M24×3"),
];

const METRIC_FINE: &[(f64, f64, f64, &str)] = &[
    (3.0, 0.35, 2.65, "M3×0.35"),
    (4.0, 0.5, 3.5, "M4×0.5"),
    (5.0, 0.5, 4.5, "M5×0.5"),
    (6.0, 0.75, 5.25, "M6×0.75"),
    (8.0, 1.0, 7.0, "M8×1"),
    (8.0, 0.75, 7.25, "M8×0.75"),
    (10.0, 1.25, 8.8, "M10×1.25"),
    (10.0, 1.0, 9.0, "M10×1"),
    (12.0, 1.5, 10.5, "M12×1.5"),
    (12.0, 1.25, 10.8, "M12×1.25"),
    (12.0, 1.0, 11.0, "M12×1"),
    (14.0, 1.5, 12.5, "M14×1.5"),
    (16.0, 1.5, 14.5, "M16×1.5"),
    (18.0, 1.5, 16.5, "M18×1.5"),
    (20.0, 1.5, 18.5, "M20×1.5"),
    (22.0, 1.5, 20.5, "M22×1.5"),
    (24.0, 2.0, 22.0, "M24×2"),
];

// Nominal diameter and common cutting drill are in inches. Pitch is in TPI.
// https://www.icscuttingtools.com/tap-drill-sizes.htm
const UNIFIED: &[(f64, f64, f64, &str)] = &[
    (0.060, 80., 0.0465, "#0-80 UNF"),
    (0.073, 64., 0.0595, "#1-64 UNC"),
    (0.073, 72., 0.0595, "#1-72 UNF"),
    (0.086, 56., 0.0700, "#2-56 UNC"),
    (0.086, 64., 0.0700, "#2-64 UNF"),
    (0.099, 48., 0.0785, "#3-48 UNC"),
    (0.099, 56., 0.0820, "#3-56 UNF"),
    (0.112, 40., 0.0890, "#4-40 UNC"),
    (0.112, 48., 0.0935, "#4-48 UNF"),
    (0.125, 40., 0.1015, "#5-40 UNC"),
    (0.125, 44., 0.1040, "#5-44 UNF"),
    (0.138, 32., 0.1065, "#6-32 UNC"),
    (0.138, 40., 0.1130, "#6-40 UNF"),
    (0.164, 32., 0.1360, "#8-32 UNC"),
    (0.164, 36., 0.1360, "#8-36 UNF"),
    (0.190, 24., 0.1495, "#10-24 UNC"),
    (0.190, 32., 0.1590, "#10-32 UNF"),
    (0.216, 24., 0.1770, "#12-24 UNC"),
    (0.216, 28., 0.1820, "#12-28 UNF"),
    (0.250, 20., 0.2010, "1/4-20 UNC"),
    (0.250, 28., 0.2130, "1/4-28 UNF"),
    (0.3125, 18., 0.2570, "5/16-18 UNC"),
    (0.3125, 24., 0.2720, "5/16-24 UNF"),
    (0.375, 16., 0.3125, "3/8-16 UNC"),
    (0.375, 24., 0.3320, "3/8-24 UNF"),
    (0.4375, 14., 0.3680, "7/16-14 UNC"),
    (0.4375, 20., 0.3860, "7/16-20 UNF"),
    (0.500, 13., 0.421875, "1/2-13 UNC"),
    (0.500, 20., 0.453125, "1/2-20 UNF"),
    (0.5625, 12., 0.484375, "9/16-12 UNC"),
    (0.5625, 18., 0.5000, "9/16-18 UNF"),
    (0.625, 11., 0.53125, "5/8-11 UNC"),
    (0.625, 18., 0.5625, "5/8-18 UNF"),
    (0.750, 10., 0.65625, "3/4-10 UNC"),
    (0.750, 16., 0.6875, "3/4-16 UNF"),
    (0.875, 9., 0.765625, "7/8-9 UNC"),
    (0.875, 14., 0.796875, "7/8-14 UNF"),
    (1.000, 8., 0.8750, "1-8 UNC"),
    (1.000, 12., 0.921875, "1-12 UNF"),
];

#[derive(Clone, Copy)]
struct Standard {
    major: f64,
    pitch: f64,
    drill: f64,
    designation: &'static str,
}

fn standards() -> impl Iterator<Item = Standard> {
    METRIC_COARSE
        .iter()
        .chain(METRIC_FINE)
        .map(|&(major, pitch, drill, designation)| Standard {
            major,
            pitch,
            drill,
            designation,
        })
        .chain(
            UNIFIED
                .iter()
                .map(|&(major, tpi, drill, designation)| Standard {
                    major: major * MM_PER_INCH,
                    pitch: MM_PER_INCH / tpi,
                    drill: drill * MM_PER_INCH,
                    designation,
                }),
        )
}

fn match_diameter(
    values: impl Iterator<Item = Standard>,
    diameter: f64,
    gauge: impl Fn(Standard) -> f64,
) -> Option<Standard> {
    let delta = |thread| (gauge(thread) - diameter).abs();
    values
        .filter(|&thread| delta(thread) <= DIAMETER_TOLERANCE_MM)
        .min_by(|&a, &b| delta(a).total_cmp(&delta(b)))
}

/// Whether a bore diameter also matches a nominal metric major diameter.
pub(crate) fn near_nominal_metric(diameter: f64) -> bool {
    match_diameter(
        standards().filter(|thread| thread.designation.starts_with('M')),
        diameter,
        |thread| thread.major,
    )
    .is_some()
}

fn named_standard(designation: &str) -> Option<Standard> {
    let designation = designation.trim().replace(['x', 'X'], "×");
    standards().find(|thread| {
        designation.eq_ignore_ascii_case(thread.designation)
            || thread
                .designation
                .split_once(if thread.designation.starts_with('M') {
                    '×'
                } else {
                    ' '
                })
                .is_some_and(|(size, _)| designation.eq_ignore_ascii_case(size))
    })
}

/// Parse an explicit metric or Unified thread callout into major diameter and pitch in mm.
pub(crate) fn thread_size(designation: &str) -> Option<(f64, f64)> {
    if let Some((major, pitch)) = designation
        .trim()
        .strip_prefix('M')
        .and_then(|metric| metric.split_once(['x', 'X', '×']))
        .and_then(|(major, pitch)| {
            Some((
                positive(major.trim().parse().ok()?)?,
                positive(pitch.trim().parse().ok()?)?,
            ))
        })
    {
        return (pitch < major).then_some((major, pitch));
    }
    named_standard(designation).map(|thread| (thread.major, thread.pitch))
}

/// Standard cut-tap pilot for a matching major diameter and pitch, in mm.
pub(crate) fn standard_tap_drill(major: f64, pitch: f64) -> Option<f64> {
    standards()
        .find(|thread| (thread.major - major).abs() < 1e-6 && (thread.pitch - pitch).abs() < 1e-6)
        .map(|thread| thread.drill)
}

fn positive(value: f64) -> Option<f64> {
    (value.is_finite() && value > 0.).then_some(value)
}

/// Estimate full thread from plain bore geometry. Blind holes reserve three
/// pitches for lead, drill point and bottom clearance, then round down to 0.5 mm.
/// If this leaves less than one turn, no usable length can be inferred.
pub(crate) fn inferred_thread_depth(depth: f64, pitch: f64, through: bool) -> Option<f64> {
    positive(pitch)?;
    if through {
        return positive(depth);
    }
    let full = ((depth - 3.0 * pitch) * 2.).floor() / 2.;
    (full >= pitch).then_some(full)
}

/// Infer a candidate from a recognized internal bore when authored intent is absent.
pub(crate) fn recognize_thread_diameter(
    diameter: f64,
    depth: f64,
    through: bool,
) -> Option<ThreadGuess> {
    let (standard, basis, confidence, note) = if let Some(thread) =
        match_diameter(standards(), diameter, |thread| thread.drill)
    {
        (
            thread,
            ThreadBasis::TapDrillDiameter,
            Confidence::Medium,
            if METRIC_COARSE
                .iter()
                .any(|entry| entry.3 == thread.designation)
            {
                "Matches a common metric coarse tap drill. Check the drawing for thread and usable depth."
            } else {
                "Matches a standard metric fine or Unified tap drill. Check the drawing for thread and usable depth."
            },
        )
    } else {
        (
            match_diameter(standards(), diameter, |thread| thread.major)?,
            ThreadBasis::NominalMajorDiameter,
            Confidence::Low,
            "Matches a nominal major diameter. It may be a plain bore or represent a modelled or cosmetic thread.",
        )
    };
    Some(ThreadGuess {
        designation: standard.designation.into(),
        basis,
        confidence,
        pitch_mm: Some(standard.pitch),
        major_diameter_mm: Some(standard.major),
        tap_drill_diameter_mm: Some(if basis == ThreadBasis::TapDrillDiameter {
            diameter
        } else {
            standard.drill
        }),
        thread_depth_mm: inferred_thread_depth(depth, standard.pitch, through),
        hand: None,
        note: note.into(),
    })
}

#[derive(Default)]
struct Authored {
    designation: Option<String>,
    major: Option<f64>,
    pitch: Option<f64>,
    drill: Option<f64>,
    depth: Option<f64>,
    hand: Option<ThreadHand>,
}

fn parse_hand(hand: &str) -> Option<ThreadHand> {
    match hand.trim().to_ascii_lowercase().as_str() {
        "rh" | "right" | "right-hand" | "right hand" => Some(ThreadHand::Right),
        "lh" | "left" | "left-hand" | "left hand" => Some(ThreadHand::Left),
        _ => None,
    }
}

fn merge_hand(a: Option<ThreadHand>, b: Option<ThreadHand>) -> Option<ThreadHand> {
    match (a, b) {
        (Some(a), Some(b)) if a != b => Some(ThreadHand::Conflicting),
        (a, b) => a.or(b),
    }
}

fn pmi_faces(pmi: &PartPmi, root: FeatureId) -> BTreeSet<usize> {
    let mut faces = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(id) = pending.pop() {
        if !seen.insert(id.0) {
            continue;
        }
        match pmi.features.get(id.0) {
            Some(Feature::Items(items)) => {
                faces.extend(items.iter().filter_map(|item| match item {
                    Anchor::Face(face) => Some(face.0),
                    _ => None,
                }));
            }
            Some(Feature::Group { members, .. }) => pending.extend(members),
            Some(Feature::Derived { from, .. }) => pending.extend(from),
            None => {}
        }
    }
    faces
}

fn thread_attributes(set: &AttributeSet) -> bool {
    matches!(
        set.name.to_ascii_lowercase().as_str(),
        "thread manufacturing" | "internal thread" | "cosmetic thread"
    )
}

impl Authored {
    fn apply(&mut self, attributes: &AttributeSet) {
        for (name, value) in &attributes.items {
            let length = match value {
                AttributeValue::Measure(value) => match &value.quantity {
                    Quantity::Length(length) => positive(length.mm()),
                    _ => None,
                },
                _ => None,
            };
            match name.to_ascii_lowercase().as_str() {
                "designation" | "thread designation" => {
                    if self.designation.is_none()
                        && let AttributeValue::Text(words) = value
                    {
                        self.designation = Some(words.clone());
                    }
                }
                "major diameter" | "thread major diameter" => self.major = self.major.or(length),
                "pitch" | "thread pitch" => self.pitch = self.pitch.or(length),
                "tapping drill diameter" | "tap drill diameter" => {
                    self.drill = self.drill.or(length)
                }
                "minimum full thread" | "thread depth" | "thread length" => {
                    self.depth = self.depth.or(length);
                }
                "hand" | "thread hand" => {
                    if let AttributeValue::Text(hand) = value {
                        self.hand = merge_hand(self.hand, parse_hand(hand));
                    }
                }
                _ => {}
            }
        }
    }

    fn resolve(&self, diameter: f64, depth: f64, through: bool) -> ThreadGuess {
        let named = self.designation.as_deref().and_then(thread_size);
        let major = self.major.or(named.map(|size| size.0));
        let stated_pitch = self.pitch.or(named.map(|size| size.1));
        let eligible = || {
            standards().filter(|thread| {
                major.is_none_or(|m| (thread.major - m).abs() <= DIAMETER_TOLERANCE_MM)
                    && stated_pitch.is_none_or(|p| (thread.pitch - p).abs() < 1e-6)
            })
        };
        let compatible = match_diameter(eligible(), self.drill.unwrap_or(diameter), |t| t.drill)
            .or_else(|| match_diameter(eligible(), major.unwrap_or(diameter), |t| t.major));
        let pitch = stated_pitch.or(compatible.map(|t| t.pitch));
        let major = major.or(compatible.map(|t| t.major));
        let designation = self
            .designation
            .as_deref()
            .map(|name| name.replace(['x', 'X'], "×"))
            .or_else(|| compatible.map(|t| t.designation.to_owned()))
            .unwrap_or_else(|| "Unspecified internal thread".into());
        let confident = self.depth.is_some() && stated_pitch.is_some() && self.major.is_some();
        ThreadGuess {
            designation,
            basis: ThreadBasis::AuthoredThread,
            confidence: if confident { Confidence::High } else { Confidence::Medium },
            pitch_mm: pitch,
            major_diameter_mm: major,
            tap_drill_diameter_mm: self.drill.or(compatible.map(|t| t.drill)),
            thread_depth_mm: self
                .depth
                .or_else(|| inferred_thread_depth(depth, pitch?, through)),
            hand: self.hand,
            note: if confident {
                "STEP PMI states an internal thread, pitch and thread depth."
            } else {
                "STEP identifies an internal thread. Missing dimensions are estimated from the callout or bore."
            }
            .into(),
        }
    }
}

fn authored_pmi(loaded: &LoadedPart, notes: &[Value]) -> Vec<(BTreeSet<usize>, Authored)> {
    let might_carry_pmi = notes.iter().any(|note| note["type"] == "internal thread")
        || loaded
            .bytes
            .windows(b"PROPERTY_DEFINITION".len())
            .any(|word| word.eq_ignore_ascii_case(b"PROPERTY_DEFINITION"))
        || loaded
            .bytes
            .windows(b"THREAD(".len())
            .any(|word| word.eq_ignore_ascii_case(b"THREAD("));
    let mut result = Vec::new();
    if might_carry_pmi && let Ok(reading) = specify_core::existing::read(loaded) {
        let pmi = reading.model();
        for thread in pmi
            .threads
            .iter()
            .filter(|thread| thread.side == ThreadSide::Internal)
        {
            let faces = pmi_faces(pmi, thread.feature);
            let mut authored = Authored {
                designation: thread.qualifier.clone(),
                major: positive(thread.major_diameter.mm()),
                hand: Some(match thread.hand {
                    Hand::Right => ThreadHand::Right,
                    Hand::Left => ThreadHand::Left,
                }),
                ..Default::default()
            };
            for set in pmi.attributes.iter().filter(|set| {
                thread_attributes(set)
                    && matches!(set.on, Some(NoteOwner::Feature(id))
                        if id == thread.feature || Some(id) == thread.partial_area)
            }) {
                authored.apply(set);
            }
            result.push((faces, authored));
        }
        for set in pmi.attributes.iter().filter(|set| thread_attributes(set)) {
            if let Some(NoteOwner::Feature(feature)) = set.on
                && !pmi
                    .threads
                    .iter()
                    .any(|thread| thread.feature == feature || Some(feature) == thread.partial_area)
            {
                let mut authored = Authored::default();
                authored.apply(set);
                result.push((pmi_faces(pmi, feature), authored));
            }
        }
    }
    result
}

fn face_callout(name: &str) -> Option<Authored> {
    let normalized = name.trim().to_ascii_uppercase();
    let text = ["INTERNAL THREAD", "COSMETIC THREAD", "THREAD"]
        .into_iter()
        .find_map(|prefix| normalized.strip_prefix(prefix))
        .map_or(normalized.as_str(), |text| {
            text.trim_start_matches([':', ' '])
        });
    let (designation, depth) = text.split_once('@').map_or((text, None), |(size, length)| {
        (size, length.trim().parse().ok().and_then(positive))
    });
    let designation = designation.trim();
    let (designation, hand) = designation
        .rsplit_once(char::is_whitespace)
        .and_then(|(size, suffix)| parse_hand(suffix).map(|hand| (size.trim(), Some(hand))))
        .unwrap_or((designation, None));
    let (major, pitch) = thread_size(designation)?;
    Some(Authored {
        designation: Some(designation.into()),
        major: Some(major),
        pitch: Some(pitch),
        depth,
        hand,
        ..Default::default()
    })
}

fn recognize(
    loaded: &LoadedPart,
    features: &[Recognized],
    notes: &[Value],
) -> BTreeMap<String, ThreadGuess> {
    let authored = authored_pmi(loaded, notes);
    let noted: BTreeSet<_> = notes
        .iter()
        .filter(|note| note["type"] == "internal thread")
        .flat_map(|note| note["faces"].as_array().into_iter().flatten())
        .filter_map(|face| usize::try_from(face.as_u64()?).ok())
        .collect();
    features
        .iter()
        .filter(|feature| feature.family == "holes")
        .filter_map(|feature| {
            let raw = &feature.record;
            let diameter = numeric(raw, "diameter")?;
            let depth = numeric(raw, "depth")?;
            let through = raw["bottom"] == "through";
            let mut matched = authored
                .iter()
                .filter(|(faces, _)| feature.faces.iter().any(|id| faces.contains(id)));
            let mut face_names = feature
                .faces
                .iter()
                .filter_map(|&id| loaded.face_names.get(id)?.as_deref())
                .filter_map(face_callout);
            let first_callout = face_names.next();
            let mut thread = matched
                .next()
                .map(|(_, thread)| thread.resolve(diameter, depth, through))
                .or_else(|| {
                    first_callout
                        .as_ref()
                        .map(|thread| thread.resolve(diameter, depth, through))
                })
                .or_else(|| {
                    feature
                        .faces
                        .iter()
                        .any(|id| noted.contains(id))
                        .then(|| Authored::default().resolve(diameter, depth, through))
                })
                .or_else(|| recognize_thread_diameter(diameter, depth, through))?;
            thread.hand = matched
                .map(|(_, thread)| thread.hand)
                .chain(
                    first_callout
                        .into_iter()
                        .chain(face_names)
                        .map(|thread| thread.hand),
                )
                .fold(thread.hand, merge_hand);
            Some((feature.id.clone(), thread))
        })
        .collect()
}

/// Recognize threads in Specify's existing analysis, preserving its feature IDs.
pub(crate) fn recognized_threads(
    loaded: &LoadedPart,
    analysis: &Value,
) -> BTreeMap<String, ThreadGuess> {
    let features: Vec<Recognized> = analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|feature| feature["family"] == "holes")
        .filter_map(|feature| serde_json::from_value(feature.clone()).ok())
        .collect();
    let notes = analysis["existing"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    recognize(loaded, &features, notes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pilot_diameters_precede_nominal_majors() {
        for (diameter, designation, pitch, major) in [
            (4.2, "M5×0.8", 0.8, 5.0),
            (5.0, "M6×1", 1.0, 6.0),
            (6.8, "M8×1.25", 1.25, 8.0),
            (7.0, "M8×1", 1.0, 8.0),
            (0.2010 * 25.4, "1/4-20 UNC", 25.4 / 20., 6.35),
            (0.2130 * 25.4, "1/4-28 UNF", 25.4 / 28., 6.35),
        ] {
            let guess = recognize_thread_diameter(diameter, 12., false).unwrap();
            assert_eq!(guess.basis, ThreadBasis::TapDrillDiameter);
            assert_eq!(guess.designation, designation);
            assert_eq!(guess.pitch_mm, Some(pitch));
            assert_eq!(guess.major_diameter_mm, Some(major));
            assert_eq!(guess.tap_drill_diameter_mm, Some(diameter));
        }
        let major = recognize_thread_diameter(6., 8., true).unwrap();
        assert_eq!(major.designation, "M6×1");
        assert_eq!(major.confidence, Confidence::Low);
        assert_eq!(major.thread_depth_mm, Some(8.));
        assert!(recognize_thread_diameter(7.1, 12., false).is_none());
    }

    #[test]
    fn face_callout_overrides_matching_pilot() {
        let guess = face_callout("Cosmetic thread: M5 x 0.8 @ 5.5")
            .unwrap()
            .resolve(5., 12., false);
        assert_eq!(guess.basis, ThreadBasis::AuthoredThread);
        assert_eq!(guess.pitch_mm, Some(0.8));
        assert_eq!(guess.major_diameter_mm, Some(5.));
        assert_eq!(guess.thread_depth_mm, Some(5.5));
        assert_eq!(guess.hand, None);
        let left = face_callout("Cosmetic thread: M5 x 0.8 LH @ 5.5").unwrap();
        assert_eq!(left.resolve(5., 12., false).hand, Some(ThreadHand::Left));
    }

    #[test]
    fn authored_step_pmi_overrides_pilot_diameter_on_its_own_faces() {
        use haecceity::{
            p21::Document,
            pmi::{self, Decimal, FaceIndex, Length, LengthUnit, PartId, Ratio, Thread},
        };
        use specify_core::{api, part};

        let stock = include_bytes!("../../../cam/samples/bracket.step");
        let original = part::load_bytes("bracket", stock.to_vec()).unwrap();
        let analysis = api::analyse(&original).unwrap();
        let first = analysis["features"]
            .as_array()
            .unwrap()
            .iter()
            .find(|feature| feature["family"] == "holes" && feature["record"]["diameter"] == 4.2)
            .unwrap();
        let face = first["faces"][0].as_u64().unwrap() as usize;
        let feature = FeatureId(0);
        let mm = |value: &str| {
            pmi::Value::length(Decimal::parse(value).unwrap(), LengthUnit::Millimetre)
        };
        let model = PartPmi {
            features: vec![Feature::Items(vec![Anchor::Face(FaceIndex(face))])],
            threads: vec![Thread {
                feature,
                partial_area: Some(feature),
                side: ThreadSide::Internal,
                major_diameter: Length {
                    value: Decimal::parse("5.").unwrap(),
                    unit: LengthUnit::Millimetre,
                },
                minor_diameter: Some(Length {
                    value: Decimal::parse("4.2").unwrap(),
                    unit: LengthUnit::Millimetre,
                }),
                pitch_diameter: None,
                number_of_threads: Ratio(Decimal::parse("1.").unwrap()),
                form: "M".into(),
                fit_class: "6H".into(),
                fit_class_2: None,
                hand: Hand::Right,
                crest: None,
                qualifier: Some("M5x0.75".into()),
                nominal_size: None,
                runout: None,
            }],
            attributes: vec![AttributeSet {
                name: "thread manufacturing".into(),
                on: Some(NoteOwner::Feature(feature)),
                items: vec![
                    ("pitch".into(), AttributeValue::Measure(mm("0.75"))),
                    (
                        "minimum full thread".into(),
                        AttributeValue::Measure(mm("5.5")),
                    ),
                ],
                description: None,
                general_property: None,
            }],
            ..Default::default()
        };
        let doc = Document::parse(stock.to_vec()).unwrap();
        let (edit, _) = pmi::write(
            &doc,
            &[original.definition],
            &[(PartId(0), model)],
            pmi::Mode::Replace,
            pmi::write::PresentationPolicy::RemovePresentation,
        )
        .unwrap();
        let revised =
            part::load_bytes("bracket with PMI", doc.apply(&edit).unwrap().bytes).unwrap();
        let analysis = api::analyse(&revised).unwrap();
        let guesses = recognized_threads(&revised, &analysis);
        let authored: Vec<_> = guesses
            .values()
            .filter(|guess| guess.basis == ThreadBasis::AuthoredThread)
            .collect();
        assert_eq!(authored.len(), 1, "{guesses:?}");
        assert_eq!(authored[0].pitch_mm, Some(0.75));
        assert_eq!(authored[0].major_diameter_mm, Some(5.));
        assert_eq!(authored[0].thread_depth_mm, Some(5.5));
        assert_eq!(authored[0].confidence, Confidence::High);
        assert_eq!(authored[0].hand, Some(ThreadHand::Right));
        assert_eq!(
            guesses
                .values()
                .filter(|guess| {
                    guess.basis == ThreadBasis::TapDrillDiameter && guess.pitch_mm == Some(0.8)
                })
                .count(),
            2
        );
    }
}
