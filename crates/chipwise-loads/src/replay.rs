//! Replay the nominal part-frame path on a single evolving stock snapshot.
//! StockView owns the lowering, sampling clock and material removal.
use chipwise_cutter::{Assembly, AssemblyGeometry, AxialCylinder, Cutter, CutterShape};
use chipwise_feeds::{ProfileSnapshot, ToolProfile};
use chipwise_geom::{Aabb3, Curve3, Point3};
use chipwise_stockview::{
    CommitOptions, DexelSettings, DexelStock, EngagementDensity, StockBlank, ToolTable,
};
use chipwise_toolpath::{
    CompensationSide, Feed, MachineEvent, MoveKind, Span, SpindleDirection, ToolpathDocument,
};
use serde::{Deserialize, Serialize};

/// Part-frame blank bounds and requested sampling resolution in millimetres.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReplayConfig {
    pub min_mm: [f64; 3],
    pub max_mm: [f64; 3],
    pub pitch_mm: f64,
    pub axial_step_mm: f64,
    pub path_step_mm: f64,
    /// Optional finer travel spacing at observed contact changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adaptive_step_mm: Option<f64>,
    pub angular_samples: usize,
    /// Initial clockwise speed only. Toolpath spindle events take precedence.
    pub rpm: Option<f64>,
}

// PreparedCut validates flat geometry. Match its exposed length, shoulder
// and shank. No holder envelope is inferred from scalar cutting data.
fn assembly(tool: &ToolProfile) -> Result<Assembly, String> {
    let flute = tool
        .flute_length_mm
        .ok_or("stock replay requires flute_length_mm")?
        .min(tool.stickout_mm);
    let shoulder = tool
        .shoulder_length_mm
        .unwrap_or(flute)
        .min(tool.stickout_mm);
    let diameter = tool.diameter_mm;
    let cutter = Cutter::new(CutterShape::Flat { diameter }, flute).map_err(|e| e.to_string())?;
    Assembly::new(
        cutter,
        AssemblyGeometry {
            stickout: tool.stickout_mm,
            shank_diameter: tool.shank_diameter_mm.unwrap_or(diameter),
            neck: (shoulder > flute).then_some(AxialCylinder {
                diameter,
                length: shoulder - flute,
            }),
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .map_err(|e| e.to_string())
}

/// Use the source command rather than dividing a lowered chord by its time.
/// StockView addresses simultaneous segments by their arriving sample.
fn source(span: &Span, item: usize) -> Result<(Feed, Option<&'static str>), String> {
    Ok(match span {
        Span::ConstantAxis { moves, .. } => {
            let m = &moves[item];
            let reason = if m.tag.compensation != CompensationSide::Off || m.tag.wear.is_some() {
                Some("controller compensation")
            } else if !matches!(m.curve, Curve3::Line { .. }) {
                Some("curved motion")
            } else if !matches!(m.kind, MoveKind::Cut | MoveKind::Lead) {
                Some("non-lateral move kind")
            } else {
                None
            };
            (m.feed, reason)
        }
        Span::Simultaneous { samples, .. } => (samples[item].feed, Some("simultaneous motion")),
        Span::Spline { feed, .. } => (*feed, Some("spline motion")),
        Span::Cycle { cycle, .. } => (cycle.feed, Some("hole cycle")),
        Span::Reposition { .. } | Span::Event(_) => {
            return Err("unexpected sample on non-cutting span".into());
        }
    })
}

pub(crate) fn replay(
    profiles: &ProfileSnapshot,
    doc: &ToolpathDocument,
    config: &ReplayConfig,
    calc: &crate::Calculator,
) -> Result<(DexelStock, Vec<crate::Sample>, f64), String> {
    let mut rows = Vec::new();
    let mut removed = 0.0;
    let id = &doc.toolpaths.first().ok_or("empty toolpath document")?.tool;
    if doc.toolpaths.iter().any(|p| &p.tool != id)
        || profiles
            .tool
            .tool_id
            .as_ref()
            .is_some_and(|name| name != &id.0)
    {
        return Err("expected one tool ID matching the supplied profile".into());
    }
    let mut tools = ToolTable::new();
    tools.insert(id.clone(), assembly(&profiles.tool)?);
    let blank = StockBlank::Box(Aabb3 {
        min: Point3::from_array(config.min_mm),
        max: Point3::from_array(config.max_mm),
    });
    let mut stock = DexelStock::new(
        blank,
        DexelSettings {
            spacing: Some(config.pitch_mm),
            ..Default::default()
        },
    )
    .map_err(|e| e.to_string())?;
    let density = EngagementDensity {
        angular_samples: config.angular_samples,
        axial_step_mm: config.axial_step_mm,
        path_step_mm: Some(config.path_step_mm),
    };
    let mut rpm = config.rpm;
    let mut direction = SpindleDirection::Cw;
    for path in &doc.toolpaths {
        let op = &path.op.0;
        let options = CommitOptions {
            spindle_rpm: rpm,
            ..Default::default()
        };
        let (next, samples) = match config.adaptive_step_mm {
            Some(step) => {
                stock.commit_with_adaptive_engagement(path, &tools, options, density, step)
            }
            None => stock.commit_with_engagement(path, &tools, options, density),
        }
        .map_err(|e| format!("{op}: {e}"))?;
        // Walk all spans, including trailing events and operations that have
        // no cutting samples. Only the original commands advance spindle state.
        removed += next
            .last_commit()
            .ok_or("missing stock commit")?
            .removed_mm3;
        let mut groups = samples
            .chunk_by(|a, b| (a.span, a.item) == (b.span, b.item))
            .peekable();
        for (index, span) in path.spans.iter().enumerate() {
            match span {
                Span::Event(MachineEvent::Spindle {
                    rpm: speed,
                    direction: dir,
                }) => {
                    rpm = Some(*speed);
                    direction = *dir;
                }
                Span::Event(MachineEvent::SpindleStop) => rpm = None,
                _ => {}
            }
            while let Some(group) = groups.next_if(|g| g[0].span == index) {
                let sample = &group[0];
                let (feed, reason) = source(span, sample.item)?;
                let rate = match feed {
                    Feed::PerMinute(rate) => Some(rate),
                    Feed::PerRevolution(rate) => rpm.map(|speed| speed * rate),
                    Feed::Rapid => None,
                };
                let unsupported = if rpm.is_none() {
                    Some("missing or stopped spindle")
                } else if direction != SpindleDirection::Cw {
                    Some("counterclockwise spindle")
                } else if rate.is_none() {
                    Some("missing cutting feed")
                } else {
                    reason
                };
                // Supported lines each lower to one move. Use its actual sample weights.
                let distance = match span {
                    Span::ConstantAxis { moves, .. } if unsupported.is_none() => {
                        Some(moves[sample.item].curve.length())
                    }
                    _ => None,
                };
                for s in group {
                    let reading = crate::measure(
                        calc,
                        profiles.tool.diameter_mm / 2.0,
                        &s.engagement,
                        rpm,
                        rate,
                        unsupported,
                    )
                    .map_err(|e| {
                        format!("{op} span {} item {} at {}s: {e}", s.span, s.item, s.time_s)
                    })?;
                    rows.push(crate::Sample {
                        op: op.clone(),
                        span: s.span,
                        item: s.item,
                        lowered_move: s.lowered_move,
                        time_s: s.time_s,
                        tip_mm: s.pose.tip.to_array(),
                        rpm,
                        feed_mm_min: rate,
                        reading,
                        distance_mm: distance.map(|length| length * s.interval_fraction),
                    });
                }
            }
        }
        if groups.next().is_some() {
            return Err(format!("{op}: engagement samples out of order"));
        }
        stock = next;
    }
    Ok((stock, rows, removed))
}
