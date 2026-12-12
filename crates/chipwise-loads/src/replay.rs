//! Replay the nominal part-frame path on a single evolving stock snapshot.
//! StockView owns the lowering, sampling clock and material removal.
use crate::{Analysis, Calculator, Policy, Report};
use chipwise_cutter::{
    Assembly, AssemblyGeometry, AxialCylinder, ComponentKind, Cutter, CutterShape, SegmentRole,
};
use chipwise_feeds::{ProfileSnapshot, physics::MillingEdge};
use chipwise_geom::{Aabb3, Curve3, Point3};
use chipwise_stockview::{
    CommitOptions, EngagementDensity, StockSnapshot, ToolTable, box_snapshot,
};
use chipwise_toolpath::{
    CompensationSide, CycleKind, Feed, MachineEvent, Span, SpindleDirection, Toolpath,
    ToolpathDocument,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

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

// Use the edge already resolved by the feed model for the stock sweep.
// No holder envelope is inferred from scalar cutting data.
fn assembly(calc: &Calculator) -> Result<Assembly, String> {
    let tool = &calc.tool;
    let flute = tool
        .flute_length_mm
        .ok_or("stock replay requires flute_length_mm")?
        .min(tool.stickout_mm);
    let shoulder = tool
        .shoulder_length_mm
        .unwrap_or(flute)
        .min(tool.stickout_mm);
    let diameter = tool.diameter_mm;
    let shape = match calc.model.edge() {
        MillingEdge::Profile => return Err("profile replay requires a tool table".into()),
        MillingEdge::Drill {
            point_angle_rad,
            tip_diameter_mm,
        } if tip_diameter_mm == 0.0 => CutterShape::Drill {
            diameter,
            point_angle: point_angle_rad,
        },
        MillingEdge::Drill {
            point_angle_rad,
            tip_diameter_mm,
        } => CutterShape::Chamfer {
            diameter,
            tip_diameter: tip_diameter_mm,
            half_angle: point_angle_rad / 2.0,
        },
        MillingEdge::Cylinder => CutterShape::Flat { diameter },
        MillingEdge::Round { corner_mm } if corner_mm == diameter / 2.0 => {
            CutterShape::Ball { diameter }
        }
        MillingEdge::Round { corner_mm } => CutterShape::Bull {
            diameter,
            corner_radius: corner_mm,
        },
        MillingEdge::Cone {
            tip_diameter_mm,
            half_angle_rad,
        } => CutterShape::Chamfer {
            diameter,
            tip_diameter: tip_diameter_mm,
            half_angle: half_angle_rad,
        },
    };
    let cutter = Cutter::new(shape, flute).map_err(|e| e.to_string())?;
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

fn agrees(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b
}

// Check even an air pass. There may be no engaged rings to reveal a
// different cutter or an incorrect radius at the nose.
fn matches_edge(tool: &Assembly, expected_diameter: f64, edge: MillingEdge) -> bool {
    // An externally supplied profile can have a larger non-cutting tail.
    if edge == MillingEdge::Profile {
        let cutting_radius = tool
            .bounding_cylinders()
            .iter()
            .filter(|band| band.role == SegmentRole::Cutting)
            .map(|band| band.r_max)
            .fold(0.0, f64::max);
        return agrees(2.0 * cutting_radius, expected_diameter);
    }
    let (diameter, corner) = match *tool.cutter().shape() {
        CutterShape::Flat { diameter } => (diameter, 0.0),
        CutterShape::Ball { diameter } => (diameter, diameter / 2.0),
        CutterShape::Bull {
            diameter,
            corner_radius,
        } => (diameter, corner_radius),
        CutterShape::Drill {
            diameter,
            point_angle,
        } => {
            return matches!(edge, MillingEdge::Drill { point_angle_rad, tip_diameter_mm }
                if tip_diameter_mm == 0.0 && agrees(diameter, expected_diameter)
                    && agrees(point_angle, point_angle_rad));
        }
        CutterShape::Chamfer {
            diameter,
            tip_diameter,
            half_angle,
        } => {
            let (tip, angle) = match edge {
                MillingEdge::Cone {
                    tip_diameter_mm,
                    half_angle_rad,
                } => (tip_diameter_mm, half_angle_rad),
                MillingEdge::Drill {
                    tip_diameter_mm,
                    point_angle_rad,
                } => (tip_diameter_mm, point_angle_rad / 2.0),
                _ => return false,
            };
            return agrees(diameter, expected_diameter)
                && agrees(tip_diameter, tip)
                && agrees(half_angle, angle);
        }
        _ => return false,
    };
    agrees(diameter, expected_diameter)
        && match edge {
            MillingEdge::Cylinder => corner == 0.0,
            MillingEdge::Round { corner_mm } => agrees(corner, corner_mm),
            _ => false,
        }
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
            } else if !m.kind.is_cutting() {
                Some("non-cutting move")
            } else {
                None
            };
            (m.feed, reason)
        }
        Span::Simultaneous { samples, .. } => (samples[item].feed, Some("simultaneous motion")),
        Span::Spline { feed, .. } => (*feed, Some("spline motion")),
        Span::Cycle { cycle, .. } => {
            // These two cycles lower to exactly one cutting stroke per hole.
            let supported = matches!(cycle.kind, CycleKind::Drill | CycleKind::Dwell);
            (cycle.feed, (!supported).then_some("unsupported hole cycle"))
        }
        Span::Reposition { .. } | Span::Event(_) => {
            return Err("unexpected sample on non-cutting span".into());
        }
    })
}

/// The commit supplies clock parameters and an optional initial RPM override.
/// Spindle events on the path take precedence. RPM defaults to snapshot state.
#[derive(Clone, Copy, Debug)]
pub struct ReplayOptions {
    pub commit: CommitOptions,
    pub spindle_direction: SpindleDirection,
    pub density: EngagementDensity,
    pub adaptive_step_mm: Option<f64>,
    pub suggest_feeds: bool,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        Self {
            commit: CommitOptions::default(),
            spindle_direction: SpindleDirection::Cw,
            density: EngagementDensity::default(),
            adaptive_step_mm: None,
            suggest_feeds: false,
        }
    }
}

/// Convenience adapter for a box blank and a single profile-derived assembly.
pub fn analyze(
    profiles: &ProfileSnapshot,
    range: Option<&str>,
    policy: Policy,
    doc: &ToolpathDocument,
    config: ReplayConfig,
) -> Result<Analysis, String> {
    analyze_box(profiles, range, policy, doc, config, None)
}

/// Replay a box blank with real assemblies. StockView supplies all cutting
/// surfaces, including discs, tapered flanks and arbitrary revolved profiles.
pub fn analyze_with_tools(
    profiles: &ProfileSnapshot,
    range: Option<&str>,
    policy: Policy,
    doc: &ToolpathDocument,
    config: ReplayConfig,
    tools: &ToolTable,
) -> Result<Analysis, String> {
    analyze_box(profiles, range, policy, doc, config, Some(tools))
}

fn analyze_box(
    profiles: &ProfileSnapshot,
    range: Option<&str>,
    policy: Policy,
    doc: &ToolpathDocument,
    config: ReplayConfig,
    tools: Option<&ToolTable>,
) -> Result<Analysis, String> {
    let id = &doc.toolpaths.first().ok_or("empty toolpath document")?.tool;
    if profiles
        .tool
        .tool_id
        .as_ref()
        .is_some_and(|name| name != &id.0)
    {
        return Err("expected tool ID matching the supplied profile".into());
    }
    let mut inferred = ToolTable::new();
    let (calc, tools) = if let Some(tools) = tools {
        (
            Calculator::from_profile(profiles, range, policy).map_err(|e| e.message)?,
            tools,
        )
    } else {
        let calc = Calculator::new(profiles, range, policy).map_err(|e| e.message)?;
        inferred.insert(id.clone(), assembly(&calc)?);
        (calc, &inferred)
    };
    let stock = box_snapshot(
        Aabb3 {
            min: Point3::from_array(config.min_mm),
            max: Point3::from_array(config.max_mm),
        },
        config.pitch_mm,
    )
    .map_err(|e| e.to_string())?;
    let options = ReplayOptions {
        commit: CommitOptions {
            spindle_rpm: config.rpm,
            ..Default::default()
        },
        density: EngagementDensity {
            angular_samples: config.angular_samples,
            axial_step_mm: config.axial_step_mm,
            path_step_mm: Some(config.path_step_mm),
        },
        adaptive_step_mm: config.adaptive_step_mm,
        suggest_feeds: true,
        ..Default::default()
    };
    let mut analysis = calc.analyze_paths(&doc.toolpaths, tools, stock, options)?;
    analysis.report.min_mm = Some(config.min_mm);
    analysis.report.max_mm = Some(config.max_mm);
    analysis.report.pitch_mm = Some(config.pitch_mm);
    Ok(analysis)
}

impl Calculator {
    /// Replay the caller's actual assembly against the supplied pre-operation stock.
    /// The caller binds the feed profile to its own tool ID and holder calibration.
    pub fn analyze_path(
        &self,
        path: &Toolpath,
        tools: &ToolTable,
        stock: Arc<dyn StockSnapshot>,
        options: ReplayOptions,
    ) -> Result<Analysis, String> {
        self.analyze_paths(std::slice::from_ref(path), tools, stock, options)
    }

    /// Replay one tool in order, preserving stock, spindle events and the clock.
    /// To change tools, pass the returned stock and direction to the next calculator.
    pub fn analyze_paths(
        &self,
        paths: &[Toolpath],
        tools: &ToolTable,
        mut stock: Arc<dyn StockSnapshot>,
        options: ReplayOptions,
    ) -> Result<Analysis, String> {
        let id = &paths.first().ok_or("empty toolpath sequence")?.tool;
        if paths.iter().any(|p| &p.tool != id) {
            return Err("one calculator requires one tool ID".into());
        }
        let tool = tools
            .get(id)
            .ok_or_else(|| format!("missing assembly for {}", id.0))?;
        let cutter = tool.cutter();
        let exposed_shank = tool
            .components()
            .iter()
            .filter(|component| component.kind == ComponentKind::Shank)
            .flat_map(|component| &component.segments)
            .find(|segment| segment.start().z < segment.end().z)
            .map(|segment| 2.0 * segment.start().r);
        if !matches_edge(tool, self.tool.diameter_mm, self.model.edge())
            || !agrees(tool.stickout(), self.tool.stickout_mm)
            || exposed_shank
                .zip(self.tool.shank_diameter_mm)
                .is_some_and(|(actual, expected)| !agrees(actual, expected))
            || self.tool.flute_length_mm.is_some_and(|flute| {
                !agrees(
                    cutter.flute_length().min(tool.stickout()),
                    flute.min(tool.stickout()),
                )
            })
        {
            return Err("assembly dimensions or cutter shape differ from the load profile".into());
        }
        let initial_rpm = options.commit.spindle_rpm.or_else(|| stock.spindle_rpm());
        let mut rpm = initial_rpm;
        let mut direction = options.spindle_direction;
        let mut rows = Vec::new();
        let mut removed = Some(0.0);
        let mut distance_offset = 0.0;
        for (path_index, path) in paths.iter().enumerate() {
            let op = &path.op.0;
            let commit = CommitOptions {
                spindle_rpm: rpm,
                ..options.commit
            };
            let (next, samples) = stock
                .commit_with_engagement(
                    path,
                    tools,
                    commit,
                    options.density,
                    options.adaptive_step_mm,
                )
                .map_err(|e| format!("{op}: {e}"))?;
            removed = removed
                .zip(next.last_commit())
                .map(|(v, c)| v + c.removed_mm3);
            // Walk all spans, including trailing events and operations that have
            // no cutting samples. Only the original commands advance spindle state.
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
                        Span::Cycle { holes, .. } if unsupported.is_none() => {
                            Some(holes[sample.item].depth)
                        }
                        _ => None,
                    };
                    for s in group {
                        let reading = crate::measure(
                            self,
                            &s.engagement,
                            rpm,
                            rate,
                            unsupported,
                            if options.suggest_feeds {
                                crate::Mode::Suggest
                            } else {
                                crate::Mode::Strict
                            },
                        )
                        .map_err(|e| {
                            format!("{op} span {} item {} at {}s: {e}", s.span, s.item, s.time_s)
                        })?;
                        rows.push(crate::Sample {
                            op: op.clone(),
                            path_index,
                            interval_time_s: s.interval_time_s,
                            interval_distance_mm: s
                                .interval_distance_mm
                                .map(|d| d + distance_offset),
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
            if path_index + 1 < paths.len() {
                distance_offset += next
                    .last_tip_distance_mm()
                    .ok_or("multi-path replay requires tip travel from the stock model")?;
            }
            stock = next;
        }
        // Unsampled travel can remove material. Compare volumes only on fully
        // covered cutting sequences, including the zero loads from known air.
        let covered = paths.iter().flat_map(|p| &p.spans).all(|span| match span {
            Span::Event(_) => true,
            Span::ConstantAxis { moves, .. } => moves.iter().all(|m| m.kind.is_cutting()),
            _ => false,
        });
        let predicted_removed_mm3 = if covered && !rows.is_empty() {
            rows.iter()
                .map(|s| Some(s.distance_mm? * s.reading.loads?.area_mm2))
                .sum()
        } else {
            None
        };
        let report = Report {
            stock_removed_mm3: removed,
            predicted_removed_mm3,
            actual_spacing_mm: stock.spacing_mm(),
            tool: self.tool.name.clone(),
            machine: self.machine.clone(),
            material: self.material.clone(),
            spindle_range: self.spindle_range.clone(),
            policy: self.policy(),
            density: options.density,
            adaptive_step_mm: options.adaptive_step_mm,
            rpm: initial_rpm,
            min_mm: None,
            max_mm: None,
            pitch_mm: None,
            samples: rows,
        };
        Ok(Analysis {
            report,
            stock,
            spindle_direction: direction,
        })
    }
}
