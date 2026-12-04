//! Run the existing S5 motion-time linker over the flow planner's ordered cuts.

use std::{error::Error, fs, path::Path, time::Instant};

use serde::Deserialize;
use serde_json::json;

use crate::{
    clearance::{ClearedColumns, PostedModel},
    eval::{SectionTravelStock, TravelDomain},
    section::{Level, PassFamily, PassTag, Point},
};

use super::{
    BlockedArrival, Connections, CutReplay, LINK_MARGIN, LinkChecks, MoveKind, OmittedChord,
    Router, append, at, distance, lifted_path, recover_open_lead, recover_staged_lead,
};

#[path = "s5_bay_link.rs"]
mod bay_link;

#[derive(Deserialize)]
struct PlanInput {
    passes: Vec<PassInput>,
    #[serde(default)]
    plan_wall_ms: f64,
    #[serde(default)]
    entries: Vec<HelixInput>,
    #[serde(default)]
    gaps: Vec<GapInput>,
}

#[derive(Deserialize)]
struct GapInput {
    reason: String,
    area_mm2: f64,
    polylines: Vec<Vec<Point>>,
}

#[derive(Deserialize)]
struct HelixInput {
    before_pass: usize,
    orbit: Vec<Point>,
}

#[derive(Deserialize)]
struct PassInput {
    points: Vec<Point>,
    wall: bool,
    #[serde(default)]
    cleanup: bool,
}

#[derive(Deserialize)]
struct ModelInput {
    planner_model: PostedModel,
}

pub(crate) fn run(sections: &Path, raw: &Path, out: &Path) -> Result<(), Box<dyn Error>> {
    let files = crate::level_files(sections)?;
    let ModelInput { planner_model } = crate::read_json(&sections.join("posted-model.json"))?;
    fs::create_dir_all(out)?;
    let mut stock = None;
    for (index, path) in files {
        let level = crate::read_level(index, &path)?.level;
        if stock.is_none() {
            stock = ClearedColumns::new(&level, planner_model);
        }
        let stock = stock
            .as_mut()
            .ok_or("Section stock enclosure exceeds S5 linker limits")?;
        let flow: PlanInput = crate::read_json(&raw.join(format!("level-{index}-passes.json")))?;
        let receipt = link_level(&level, stock, flow)?;
        crate::write_json(&crate::after_file(out, index), &receipt)?;
        eprintln!(
            "Linked level {index}, {} omitted cut chords",
            receipt["link_checks"]["omitted_cut_chords"]
        );
    }
    Ok(())
}

fn link_level(
    level: &Level,
    stock: &mut ClearedColumns,
    flow: PlanInput,
) -> Result<serde_json::Value, String> {
    let started = Instant::now();
    let domain = TravelDomain::new(&level.section, level.tool_radius);
    let mut connections = Connections {
        domain: &domain,
        travel_stock: Some(SectionTravelStock::new(level, &[])?),
        travel_stock_cursor: 0,
        require_clear_capsule: false,
        link_choice: None,
        planar_transfer: None,
        radius: level.tool_radius,
        depth: level.depth,
        router: Router::default(),
        lifts: Vec::new(),
        fed: 0,
        rapid: 0,
        seconds: 0.0,
        boundary_fed_chords: Vec::new(),
        link_choices: Vec::new(),
        tangents: Vec::new(),
        lower_shelves: 0,
        routing_ms: 0.0,
        return_lanes: Vec::new(),
        regular_returns: 0,
    };
    let mut entry = CutReplay::new(level, None)?;
    let mut checks = LinkChecks::default();
    let mut output = Vec::new();
    let mut pass_tags = Vec::new();
    let mut lead_tags = Vec::new();
    let mut source_chord = 1;
    let mut entries = flow.entries.into_iter().peekable();
    for index in 0..=flow.passes.len() {
        while entries
            .peek()
            .is_some_and(|helix| helix.before_pass == index)
        {
            append_helix(&mut output, stock, level, &entries.next().unwrap().orbit)?;
        }
        let Some(pass) = flow.passes.get(index) else {
            break;
        };
        if pass.points.iter().flatten().any(|value| !value.is_finite()) {
            return Err("Flow emitted a nonfinite cut point".into());
        }
        let points = &pass.points;
        let [first, next, ..] = points.as_slice() else {
            continue;
        };
        let depth = level.depth;
        let target = at(*first, depth, MoveKind::Link);
        let next = at(*next, depth, MoveKind::Cut);
        let cut_kind = if pass.wall {
            MoveKind::WallContour
        } else {
            MoveKind::Cut
        };
        let start = output.len();
        if output.is_empty() {
            output.push(at(
                *first,
                stock.model.blank_max[2] + LINK_MARGIN,
                MoveKind::Rapid,
            ));
        }
        let before_arrival = output.len();
        checks.input_cut_chords += points.len() - 1;
        if !bay_link::connect(&mut connections, &mut output, target, stock, source_chord) {
            if recover_open_lead(
                &mut output,
                target,
                next,
                stock,
                &domain,
                &mut entry,
                &mut connections,
                source_chord,
            ) {
                checks.open_edge_leads += 1;
            } else if recover_staged_lead(
                &mut output,
                target,
                next,
                stock,
                &mut entry,
                &mut connections,
                source_chord,
            ) {
                checks.staged_edge_leads += 1;
            } else {
                output.truncate(start);
                checks.blocked_arrivals.push(BlockedArrival {
                    source_chord,
                    destination: *first,
                    depth,
                });
                for pair in points.windows(2) {
                    checks.omitted_cut_chords += 1;
                    checks.omitted_cut_mm += distance(pair[0], pair[1]);
                    checks.omitted_chords.push(OmittedChord {
                        source_chord,
                        from: at(pair[0], depth, cut_kind),
                        to: at(pair[1], depth, cut_kind),
                        reason: "no_certified_arrival",
                    });
                    source_chord += 1;
                }
                continue;
            }
        }
        for index in before_arrival..output.len() {
            if output[index].kind.is_cut_pass() {
                lead_tags.push(crate::section::LeadTag {
                    first_chord: index,
                    last_chord: index,
                });
            }
        }
        let first_chord = output.len();
        for &point in &points[1..] {
            let from = *output.last().unwrap();
            let to = at(point, depth, cut_kind);
            stock.stamp(from, to);
            output.push(to);
            source_chord += 1;
        }
        let family = if pass.wall {
            PassFamily::WallOffset
        } else if pass.cleanup {
            PassFamily::CornerPeel
        } else {
            PassFamily::OffsetRing
        };
        pass_tags.push(PassTag {
            first_chord,
            last_chord: output.len() - 1,
            family,
        });
    }
    if entries.next().is_some() {
        return Err("flow helix order does not match its cut passes".into());
    }
    checks.chosen_connection_s = connections.seconds;
    checks.certified_stay_down_fed = connections.fed;
    checks.certified_stay_down_rapid = connections.rapid;
    checks.routing_ms = connections.routing_ms;
    checks.lifts = connections.lifts;
    checks.link_choices = connections.link_choices;
    checks.boundary_fed_chords = connections.boundary_fed_chords;
    checks.wall_ms = started.elapsed().as_secs_f64() * 1e3;
    let link_tags = crate::classify_links(
        &output,
        &lead_tags,
        level.depth,
        true,
        &[],
        &checks.boundary_fed_chords,
        LINK_MARGIN,
    );
    level.validate(&output).map_err(str::to_owned)?;
    let gaps = flow
        .gaps
        .iter()
        .map(|gap| {
            let location = gap
                .polylines
                .iter()
                .flatten()
                .next()
                .ok_or("Flow gap has no location")?;
            Ok(json!({
                "kind": "flow",
                "reason": gap.reason,
                "location": location,
                "area_mm2": gap.area_mm2,
                "polylines": gap.polylines,
            }))
        })
        .collect::<Result<Vec<_>, String>>()?;
    Ok(json!({
        "after_path": output,
        "pass_tags": pass_tags,
        "lead_tags": lead_tags,
        "link_tags": link_tags,
        "link_checks": checks,
        "replay_source_entries": false,
        "swept_link_certificate_required": true,
        "plan_wall_ms": flow.plan_wall_ms,
        "link_wall_ms": checks.wall_ms,
        "depth": level.depth,
        "tool_radius": level.tool_radius,
        "stepover": level.stepover,
        "max_engagement_rad": level.max_engagement_rad,
        "gaps": gaps,
    }))
}

fn append_helix(
    output: &mut Vec<crate::section::PathPoint>,
    stock: &mut ClearedColumns,
    level: &Level,
    orbit: &[Point],
) -> Result<(), String> {
    if orbit.len() < 4
        || orbit.first() != orbit.last()
        || orbit.iter().flatten().any(|x| !x.is_finite())
    {
        return Err("invalid flow helix orbit".into());
    }
    let blank_top = stock.model.blank_max[2];
    let transit = blank_top + LINK_MARGIN;
    let top = orbit
        .windows(2)
        .map(|pair| stock.clear_height(pair[0], pair[1], LINK_MARGIN))
        .fold(level.top, f64::max)
        .min(blank_top);
    let circumference = orbit
        .windows(2)
        .map(|edge| distance(edge[0], edge[1]))
        .sum::<f64>();
    let ramp_angle = 3.0_f64.to_radians();
    let run = (top - level.depth) / ramp_angle.tan();
    let segments = orbit.len() - 1;
    let budget = (segments * 1_000).min(200_000);
    if !(run.is_finite() && run > 0.0 && circumference.is_finite() && circumference > 0.0)
        || run > circumference * (budget / segments) as f64
    {
        return Err("flow helix exceeds the entry motion budget".into());
    }
    // Work backwards from the landing phase. Start at the last full chord
    // that can reach the floor within the ramp angle, including partial turns.
    let mut descent = vec![(orbit[0], 0.0)];
    let mut length = 0.0;
    for edge in orbit.windows(2).rev().cycle().take(budget) {
        length += distance(edge[0], edge[1]);
        descent.push((edge[0], length));
        if length >= run {
            break;
        }
    }
    if length < run {
        return Err("flow helix exceeds the entry motion budget".into());
    }
    let first = descent.last().unwrap().0;
    if let Some(&from) = output.last() {
        let arrival = lifted_path(
            from,
            at(first, transit, MoveKind::Rapid),
            stock,
            transit,
            [first],
        );
        append(output, arrival);
    } else {
        output.push(at(first, transit, MoveKind::Rapid));
    }
    append(output, [at(first, top, MoveKind::Rapid)]);
    for (point, remaining) in descent.into_iter().rev().skip(1) {
        let z = level.depth + (top - level.depth) * remaining / length;
        let point = at(point, z, MoveKind::Ramp);
        stock.stamp(*output.last().unwrap(), point);
        output.push(point);
    }

    // A full lap at the floor clears the footprint used by the polygon front.
    // It is part of opening the entry and uses the existing entry-feed policy.
    for &point in &orbit[1..] {
        // The floor lap is an explicit linear path. S5's Ramp stamp reserves
        // Z uncertainty for flattened native curves.
        let swept = at(point, level.depth, MoveKind::Cut);
        stock.stamp(*output.last().unwrap(), swept);
        output.push(at(point, level.depth, MoveKind::Ramp));
    }
    Ok(())
}
