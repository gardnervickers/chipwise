use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::model::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolType {
    #[serde(alias = "end_mill")]
    Flat,
    #[serde(alias = "ball_mill")]
    Ball,
    #[serde(alias = "bull_mill")]
    Bull,
    Drill,
    Tap,
    #[serde(alias = "chamfer_mill")]
    Chamfer,
    #[serde(alias = "spot_drill")]
    Spot,
    #[serde(alias = "face_mill")]
    Face,
    ThreadMill,
    Reamer,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tool {
    pub id: String,
    #[serde(rename = "type")]
    pub tool_type: ToolType,
    pub diameter: f64,
    #[serde(default)]
    pub corner_radius: Option<f64>,
    #[serde(default)]
    pub flute_length: Option<f64>,
    #[serde(default)]
    pub reach: Option<f64>,
    #[serde(default)]
    pub stickout: Option<f64>,
    #[serde(default, alias = "thread_size")]
    pub thread: Option<String>,
    #[serde(default)]
    pub shank_diameter: Option<f64>,
    #[serde(default)]
    pub neck_diameter: Option<f64>,
    #[serde(default)]
    pub neck_length: Option<f64>,
    #[serde(default)]
    pub pitch_mm: Option<f64>,
    #[serde(default, alias = "angle_deg", alias = "angle", alias = "point_angle")]
    pub included_angle_deg: Option<f64>,
}

fn default_drill_tolerance() -> f64 {
    0.05
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolLibrary {
    pub tools: Vec<Tool>,
    #[serde(default = "default_drill_tolerance")]
    pub drill_tolerance_mm: f64,
    #[serde(default)]
    pub breakthrough_mm: f64,
}

impl ToolLibrary {
    pub fn from_json(json: &[u8]) -> Result<Self, crate::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            List(Vec<Tool>),
            Library(ToolLibrary),
        }

        let library =
            match serde_json::from_slice(json).map_err(|e| crate::Error::Tools(e.to_string()))? {
                Input::Library(library) => library,
                Input::List(tools) => Self {
                    tools,
                    drill_tolerance_mm: default_drill_tolerance(),
                    breakthrough_mm: 0.0,
                },
            };
        library.validate().map_err(crate::Error::Tools)?;
        Ok(library)
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        let mut ids = BTreeSet::new();
        for tool in &self.tools {
            if tool.id.trim().is_empty() || !ids.insert(tool.id.as_str()) {
                return Err(format!("invalid or duplicate tool id {:?}", tool.id));
            }
            if !tool.diameter.is_finite()
                || tool.diameter <= 0.0
                || [
                    tool.flute_length,
                    tool.reach,
                    tool.stickout,
                    tool.shank_diameter,
                    tool.neck_diameter,
                    tool.neck_length,
                    tool.included_angle_deg,
                    tool.pitch_mm,
                ]
                .into_iter()
                .flatten()
                .any(|n| !n.is_finite() || n <= 0.0)
                || tool
                    .corner_radius
                    .is_some_and(|r| !r.is_finite() || r < 0.0 || r > tool.diameter / 2.0)
            {
                return Err(format!("invalid dimensions for tool {:?}", tool.id));
            }
        }
        if !self.drill_tolerance_mm.is_finite()
            || self.drill_tolerance_mm < 0.0
            || !self.breakthrough_mm.is_finite()
            || self.breakthrough_mm < 0.0
        {
            return Err("invalid drill tolerance or breakthrough allowance".into());
        }
        Ok(())
    }
}

impl Tool {
    fn reach(&self) -> Option<f64> {
        match (self.reach, self.stickout) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn reaches(&self, depth: f64, clearance: Option<f64>) -> bool {
        const EPS: f64 = 0.001;
        if depth <= EPS {
            return true;
        }
        if !self
            .reach()
            .or(self.flute_length)
            .is_some_and(|r| r + EPS >= depth)
        {
            return false;
        }
        let Some(flute_length) = self.flute_length else {
            return true;
        };
        if flute_length + EPS >= depth {
            return true;
        }
        let shank_fits = |d: Option<f64>| d.zip(clearance).is_some_and(|(d, c)| d <= c + EPS);
        shank_fits(self.shank_diameter)
            || (shank_fits(self.neck_diameter)
                && self
                    .neck_length
                    .is_some_and(|l| l + flute_length + EPS >= depth))
    }
}

pub(crate) fn max_cutter(f: &Feature) -> Option<f64> {
    let d = &f.dimensions;
    if f.kind == FeatureKind::Region3d && f.subtype != "spherical" && f.subtype != "drafted_pocket"
    {
        return None;
    }
    d.width_mm
        .into_iter()
        .chain(d.radius_mm.filter(|&r| r > 0.0).map(|r| 2.0 * r))
        .min_by(f64::total_cmp)
}

fn format_length(mm: f64) -> String {
    rounded(mm).to_string()
}

fn description(f: &Feature, limit: Option<f64>, depth: f64) -> String {
    let reach = format_length(depth);
    let diameter =
        |limit: Option<f64>| limit.map_or("a".into(), |d| format!("a ≤{} mm", format_length(d)));
    match f.kind {
        FeatureKind::Hole => format!(
            "Needs a {} mm drill with ≥{reach} mm usable reach from the entry.",
            format_length(f.dimensions.diameter_mm.unwrap_or(0.0))
        ),
        FeatureKind::FloorFillet | FeatureKind::Region3d => format!(
            "Needs {} ball or bull endmill with ≥{reach} mm usable reach.",
            diameter(limit)
        ),
        FeatureKind::Chamfer => format!(
            "Needs a chamfer cutter for the {}° edge with ≥{reach} mm usable reach.",
            f.dimensions.angle_deg.unwrap_or(45.0)
        ),
        _ => format!(
            "Needs {} endmill with ≥{reach} mm usable reach.",
            diameter(limit)
        ),
    }
}

fn hole_tool_fit(
    f: &Feature,
    library: &ToolLibrary,
    tool: &Tool,
    thread: Option<&ThreadGuess>,
    depth: f64,
) -> bool {
    let d = &f.dimensions;
    let diameter = d.diameter_mm.unwrap_or(0.0);
    match tool.tool_type {
        ToolType::Drill => {
            (tool.diameter - diameter).abs() <= library.drill_tolerance_mm + 1e-9
                && tool.reaches(depth, Some(diameter))
        }
        ToolType::Tap => {
            let pitch = tool.pitch_mm.or_else(|| {
                tool.thread
                    .as_deref()
                    .and_then(crate::thread_size)
                    .map(|(_, pitch)| pitch)
            });
            thread.is_some_and(|t| {
                t.basis != ThreadBasis::NominalMajorDiameter
                    && pitch.zip(t.major_diameter_mm.zip(t.pitch_mm)).is_some_and(
                        |(pitch, (major, thread_pitch))| {
                            (tool.diameter - major).abs() <= 1e-6
                                && (pitch - thread_pitch).abs() <= 1e-6
                        },
                    )
            }) && tool.reaches(depth, Some(diameter))
        }
        _ => false,
    }
}

fn rank(a: &Tool, b: &Tool) -> std::cmp::Ordering {
    let priority = |t: &Tool| usize::from(matches!(t.tool_type, ToolType::Tap | ToolType::Bull));
    priority(a)
        .cmp(&priority(b))
        .then(b.diameter.total_cmp(&a.diameter))
        .then(
            a.reach()
                .unwrap_or(f64::INFINITY)
                .total_cmp(&b.reach().unwrap_or(f64::INFINITY)),
        )
        .then(a.id.cmp(&b.id))
}

fn mouth_fits(mouths: &[HoleMouth], library: &ToolLibrary) -> Vec<MouthToolFit> {
    let mut depth = 0.0;
    mouths
        .iter()
        .map(|mouth| {
            depth += mouth.depth_mm;
            let mut tools: Vec<_> = library
                .tools
                .iter()
                .filter(|t| match mouth.kind {
                    MouthKind::Counterbore | MouthKind::Spotface => {
                        t.tool_type == ToolType::Flat
                            && t.diameter <= mouth.diameter_mm + 0.001
                            && t.reaches(depth, Some(mouth.diameter_mm))
                    }
                    MouthKind::Countersink | MouthKind::Chamfer => {
                        matches!(t.tool_type, ToolType::Chamfer | ToolType::Spot)
                            && t.diameter + 0.001 >= mouth.diameter_mm
                            && t.reaches(depth, None)
                            && t.included_angle_deg
                                .zip(mouth.included_angle_deg)
                                .is_some_and(|(a, b)| (a - b).abs() <= 1.0)
                    }
                })
                .collect();
            tools.sort_by(|a, b| rank(a, b));
            MouthToolFit {
                mouth: mouth.clone(),
                best_tool_id: tools.first().map(|t| t.id.clone()),
                fitting_tool_ids: tools.into_iter().map(|t| t.id.clone()).collect(),
            }
        })
        .collect()
}

pub(crate) fn check(
    f: &Feature,
    library: Option<&ToolLibrary>,
    thread: Option<&ThreadGuess>,
    sharp_corners: bool,
) -> ToolFit {
    let mouth_fits = library.map_or_else(Vec::new, |library| {
        mouth_fits(&f.dimensions.hole_mouth, library)
    });
    let missing_mouth = mouth_fits
        .iter()
        .find(|fit| fit.best_tool_id.is_none())
        .map(|f| f.mouth.clone());
    let details = |status, fitting_tool_ids, best_tool_id, note: String| ToolFit {
        feature_id: f.id.clone(),
        status,
        fitting_tool_ids,
        best_tool_id,
        mouth_fits,
        note,
        evidence: Evidence {
            confidence: Confidence::Medium,
            method: "Cutter envelope and published tool dimensions.".into(),
            location: f.evidence.location.clone(),
        },
    };
    let Some(library) = library else {
        return details(
            FitStatus::NotChecked,
            vec![],
            None,
            "No tool library supplied.".into(),
        );
    };
    let d = &f.dimensions;
    let mut depth = d.depth_mm.unwrap_or(0.0);
    if f.kind == FeatureKind::Hole {
        depth += d.hole_mouth.iter().map(|m| m.depth_mm).sum::<f64>();
        if d.hole_end == Some(HoleEnd::Through) {
            depth += library.breakthrough_mm;
        }
    }
    let limit = max_cutter(f);
    let mut fitting: Vec<_> = library
        .tools
        .iter()
        .filter(|t| {
            let diameter_fits = limit.is_none_or(|limit| t.diameter <= limit + 0.001);
            let corner_radius = t.corner_radius.unwrap_or_else(|| {
                if t.tool_type == ToolType::Ball {
                    t.diameter / 2.0
                } else {
                    0.0
                }
            });
            let clearance = d.width_mm.or(limit);
            match f.kind {
                FeatureKind::Hole => hole_tool_fit(f, library, t, thread, depth),
                FeatureKind::Region3d | FeatureKind::FloorFillet => {
                    matches!(t.tool_type, ToolType::Ball | ToolType::Bull)
                        && corner_radius > 0.0
                        && (f.kind != FeatureKind::FloorFillet
                            || d.radius_mm.is_some_and(|r| corner_radius <= r + 0.001))
                        && diameter_fits
                        && t.reaches(depth, clearance)
                }
                FeatureKind::Chamfer => {
                    matches!(t.tool_type, ToolType::Chamfer | ToolType::Spot)
                        && t.reaches(depth, None)
                        && t.included_angle_deg
                            .zip(d.angle_deg)
                            .is_some_and(|(tool, edge)| (tool - 2.0 * edge).abs() <= 1.0)
                        && d.width_mm.is_none_or(|leg| t.diameter >= 2.0 * leg)
                }
                _ => {
                    matches!(t.tool_type, ToolType::Flat | ToolType::Bull)
                        && diameter_fits
                        // The finishing pass can bring the cutter against a full-height wall.
                        && t.reaches(depth, Some(t.diameter))
                }
            }
        })
        .collect();
    fitting.sort_by(|a, b| rank(a, b));
    let ids = fitting.iter().map(|t| t.id.clone()).collect();
    if !fitting
        .iter()
        .any(|t| f.kind != FeatureKind::Hole || t.tool_type == ToolType::Drill)
    {
        return details(FitStatus::NoTool, ids, None, description(f, limit, depth));
    }
    let best = fitting.first().map(|t| t.id.clone());
    if let Some(mouth) = missing_mouth {
        let needs = match mouth.included_angle_deg {
            Some(angle) => format!("a {angle}° cutter for the Ø{} mm seat", mouth.diameter_mm),
            None => format!(
                "an endmill for the Ø{} × {} mm mouth",
                mouth.diameter_mm, mouth.depth_mm
            ),
        };
        return details(
            FitStatus::NoTool,
            ids,
            best,
            format!("Drill fits the bore. Add {needs}."),
        );
    }
    if sharp_corners {
        let selected = fitting[0];
        let mut note = format!(
            "{} leaves R{} mm at the sharp inside corners.",
            selected.id,
            format_length(selected.diameter / 2.0),
        );
        if let Some(smallest) = fitting
            .iter()
            .filter(|tool| tool.tool_type == ToolType::Flat)
            .min_by(|a, b| a.diameter.total_cmp(&b.diameter).then_with(|| rank(a, b)))
            && smallest.id != selected.id
        {
            note += &format!(
                " The smallest flat that fits, {}, leaves R{} mm.",
                smallest.id,
                format_length(smallest.diameter / 2.0),
            );
        }
        if f.approach_directions.is_empty() {
            note += " Verify the approach on the machine.";
        }
        return details(FitStatus::NeedsReview, ids, best, note);
    }
    let uncertain = (matches!(f.kind, FeatureKind::Pocket | FeatureKind::Slot)
        && d.radius_mm.is_none())
        || matches!(
            f.kind,
            FeatureKind::Corner | FeatureKind::FloorFillet | FeatureKind::Region3d
        ) && d.depth_mm.is_none()
        || f.approach_directions.is_empty();
    if uncertain {
        return details(
            FitStatus::NeedsReview,
            ids,
            best,
            if f.approach_directions.is_empty() {
                "Tool envelope fits; check the approach and usable reach on the machine.".into()
            } else {
                "Tool fits the measured envelope. Check residual stock in square or unmeasured corners and verify reach.".into()
            },
        );
    }
    details(
        FitStatus::Fits,
        ids,
        best,
        if f.kind == FeatureKind::Hole
            && thread.is_some_and(|t| t.basis == ThreadBasis::TapDrillDiameter)
        {
            "Drill fits. Tap candidates apply if the drawing confirms the inferred thread.".into()
        } else {
            "Tool fits the measured diameter or width and axial reach.".into()
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feature(kind: FeatureKind, dimensions: Dimensions) -> Feature {
        Feature {
            id: String::new(),
            kind,
            subtype: String::new(),
            geometry_fingerprint: String::new(),
            positioned_fingerprint: String::new(),
            dimensions,
            approach_directions: vec![Direction::Top],
            evidence: Evidence::new([0.0; 3], vec![], Confidence::High, "test"),
        }
    }

    #[test]
    fn corner_limit_and_usable_reach() {
        let library = ToolLibrary::from_json(br#"[
          {"id":"large","type":"flat","diameter":8,"flute_length":25,"stickout":30},
          {"id":"short","type":"flat","diameter":6,"flute_length":12,"stickout":30,"shank_diameter":8},
          {"id":"long","type":"end_mill","diameter":6,"flute_length":22,"stickout":24},
          {"id":"small","type":"flat","diameter":4,"flute_length":22,"stickout":23}
        ]"#).unwrap();
        let pocket = feature(
            FeatureKind::Pocket,
            Dimensions {
                width_mm: Some(40.0),
                radius_mm: Some(3.0),
                depth_mm: Some(22.0),
                ..Dimensions::default()
            },
        );
        let fits = check(&pocket, Some(&library), None, false);
        assert_eq!(fits.status, FitStatus::Fits);
        assert_eq!(fits.fitting_tool_ids, ["long", "small"]);
        // A sharp corner elsewhere in the pocket still leaves the R3 cap in force.
        let mixed = check(&pocket, Some(&library), None, true);
        assert_eq!(mixed.status, FitStatus::NeedsReview);
        assert_eq!(mixed.fitting_tool_ids, ["long", "small"]);
        assert!(mixed.note.contains("long leaves R3 mm"));
        assert!(mixed.note.contains("small, leaves R2 mm"));
    }

    #[test]
    fn bore_checks_match_and_through_allowance() {
        let library = ToolLibrary::from_json(
            br#"{"breakthrough_mm":1,"tools":[
          {"id":"correct","type":"drill","diameter":4.2,"flute_length":16,"stickout":17},
          {"id":"short","type":"drill","diameter":4.2,"reach":12},
          {"id":"wrong","type":"drill","diameter":4.3,"reach":30}
        ]}"#,
        )
        .unwrap();
        let hole = feature(
            FeatureKind::Hole,
            Dimensions {
                diameter_mm: Some(4.2),
                depth_mm: Some(12.0),
                hole_end: Some(HoleEnd::Through),
                ..Dimensions::default()
            },
        );
        assert_eq!(
            check(&hole, Some(&library), None, false).fitting_tool_ids,
            ["correct"]
        );
    }

    #[test]
    fn ball_fits_curved_finish_but_flat_does_not() {
        let library = ToolLibrary::from_json(
            br#"[
          {"id":"flat","type":"flat","diameter":3,"reach":20},
          {"id":"ball","type":"ball_mill","diameter":3,"reach":20}
        ]"#,
        )
        .unwrap();
        let f = feature(
            FeatureKind::Region3d,
            Dimensions {
                depth_mm: Some(10.0),
                ..Dimensions::default()
            },
        );
        assert_eq!(
            check(&f, Some(&library), None, false).fitting_tool_ids,
            ["ball"]
        );
    }
}
