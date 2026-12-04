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
    Router, at, distance, recover_open_lead, recover_staged_lead,
};

#[derive(Deserialize)]
struct PlanInput {
    passes: Vec<PassInput>,
    #[serde(default)]
    plan_wall_ms: f64,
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
    for pass in flow.passes {
        if pass.points.iter().flatten().any(|value| !value.is_finite()) {
            return Err("Flow emitted a nonfinite cut point".into());
        }
        let points = pass.points;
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
        if !connections.connect(&mut output, target, stock, source_chord) {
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
    }))
}
