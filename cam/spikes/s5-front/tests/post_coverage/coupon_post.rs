//! Verify coupon chord coverage through the pinned production post and decoder.
//!
//! The rectangular model supplies a tool and blank for the replay. This is an
//! NC coverage test. The coupon's own section determines cutting safety.

use std::{
    collections::{BTreeMap, BTreeSet},
    error::Error,
    fs,
    path::Path,
};

use chipwise_camcheck::{Case, Fixture, L4Options, Operation, ToolDefinition, posted::post_case};
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_sim::stock::StockShape;
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, OpId, Span, ToolId, Toolpath};
use chipwise_tools::{Geometry, Tool, ToolKind};
use serde::{Deserialize, Serialize};

const POST_COORDINATE_TOLERANCE_MM: f64 = 0.00025;

#[derive(Deserialize)]
struct Artifact {
    after_path: Vec<PathPoint>,
    #[serde(default)]
    link_checks: LinkChecks,
}

#[derive(Default, Deserialize)]
struct LinkChecks {
    #[serde(default)]
    posted_noncuts_map: Vec<PostedNoncut>,
}

#[derive(Deserialize)]
struct PostedNoncut {
    posted_chord: usize,
}

#[derive(Deserialize)]
struct ModelFile {
    planner_model: Model,
}

#[derive(Deserialize)]
struct Model {
    blank_min: [f64; 3],
    blank_max: [f64; 3],
    cut_feed_mm_min: f64,
    entry_feed_mm_min: f64,
    flute_length_mm: f64,
    cutter_radius_mm: f64,
}

#[derive(Deserialize)]
struct PathPoint {
    x: f64,
    y: f64,
    z_chart_depth: f64,
    kind: String,
}

impl PathPoint {
    fn point(&self) -> Point3 {
        Point3::new(self.x, self.y, self.z_chart_depth)
    }

    fn move_kind(&self) -> Result<MoveKind, String> {
        match self.kind.as_str() {
            "Rapid" => Ok(MoveKind::Rapid),
            "Lead" => Ok(MoveKind::Lead),
            "Plunge" => Ok(MoveKind::Plunge),
            "Ramp" => Ok(MoveKind::Ramp),
            "Cut" | "WallContour" => Ok(MoveKind::Cut),
            "Link" => Ok(MoveKind::Link),
            "Retract" => Ok(MoveKind::Retract),
            kind => Err(format!("unrecognised path kind {kind}")),
        }
    }
}

#[derive(Serialize)]
struct DecodedChord {
    posted_chord: usize,
    kind: &'static str,
    commanded_rapid: bool,
    first_nc_line: usize,
    last_nc_line: usize,
    endpoint_error_mm: f64,
}

fn verify(artifact: &Artifact, model: Model) -> Result<Vec<DecodedChord>, Box<dyn Error>> {
    let mut moves = Vec::new();
    let mut chords = Vec::new();
    for (index, pair) in artifact.after_path.windows(2).enumerate() {
        let [from, to] = [pair[0].point(), pair[1].point()];
        if from == to {
            continue;
        }
        let kind = pair[1].move_kind()?;
        let feed = match kind {
            MoveKind::Rapid | MoveKind::Retract => Feed::Rapid,
            MoveKind::Plunge | MoveKind::Ramp => Feed::PerMinute(model.entry_feed_mm_min),
            _ => Feed::PerMinute(model.cut_feed_mm_min),
        };
        let curve = Curve3::line(from, to).map_err(|error| {
            format!(
                "invalid nonzero canonical move at chord {}: {error}",
                index + 1
            )
        })?;
        moves.push(Move {
            curve,
            kind,
            feed,
            tag: MoveTag::default(),
        });
        chords.push((index + 1, kind, from, to));
    }
    if moves.is_empty() {
        return Ok(Vec::new());
    }
    let min = Point3::from_array(model.blank_min);
    let max = Point3::from_array(model.blank_max);
    let part = Fixture::box_from_bounds("coupon coverage blank", min, max)?.mesh;
    let mut case = Case::from_mesh(
        "s5/coupon-cut-coverage",
        "S5 coupon cut coverage",
        part,
        StockShape::Box {
            min: model.blank_min,
            max: model.blank_max,
        },
    );
    let tool_id = "coupon-cutter".to_owned();
    let diameter = 2.0 * model.cutter_radius_mm;
    case.tools.push(ToolDefinition {
        definition: Tool {
            id: tool_id.clone(),
            number: Some(1),
            name: tool_id.clone(),
            kind: ToolKind::FlatEndmill,
            geometry: Geometry {
                diameter: Some(diameter),
                shank_diameter: Some(diameter),
                flute_length: Some(model.flute_length_mm),
                ..Geometry::default()
            },
            stickout: Some(model.flute_length_mm),
            ..Tool::default()
        },
        holder: None,
        tool_number: 1,
    });
    case.operations.push(Operation {
        path: Toolpath {
            op: OpId("coupon".to_owned()),
            tool: ToolId(tool_id),
            spans: vec![Span::ConstantAxis {
                axis: Unit3::Z,
                moves,
            }],
            tolerance: Default::default(),
        },
        allowance_mm: 0.0,
        target_faces: Vec::new(),
    });
    let posted = post_case(
        &case,
        L4Options {
            machine: "xyz",
            dialect: "linuxcnc-tcp",
            setup: None,
            native_splines: false,
        },
    )?;
    let replay = posted.replay(&case, model.cutter_radius_mm / 16.0)?;
    let mut coverage = BTreeMap::new();
    let motion = replay.sweep.motion;
    for ((origin, rapid), line) in motion
        .origins
        .iter()
        .zip(replay.commanded_rapid)
        .zip(replay.physical_lines)
    {
        if matches!(
            origin.kind,
            MoveKind::Cut | MoveKind::Link | MoveKind::Rapid
        ) {
            let piece = (origin.from.tip, origin.to.tip, line, rapid, origin.kind);
            coverage
                .entry(origin.item)
                .or_insert_with(Vec::new)
                .push(piece);
        }
    }
    let mut decoded = Vec::new();
    let demoted: BTreeSet<_> = artifact
        .link_checks
        .posted_noncuts_map
        .iter()
        .map(|row| row.posted_chord)
        .collect();
    for (item, (posted_chord, kind, from, to)) in chords.into_iter().enumerate() {
        let name = match kind {
            MoveKind::Cut => "Cut",
            MoveKind::Link if demoted.contains(&posted_chord) => "Link",
            _ => continue,
        };
        let Some(pieces) = coverage.get(&item) else {
            return Err(format!("{name} chord {posted_chord} missing from decoded NC").into());
        };
        let mut prev = from;
        let chord = to - from;
        let chord_length = chord.length();
        let direction = chord / chord_length;
        let mut max_error: f64 = 0.0;
        for &(first, last, _, rapid, actual_kind) in pieces {
            let toward = (last - prev).dot(direction);
            let proj = (last - from).dot(direction);
            max_error = max_error.max(prev.distance(first));
            max_error =
                max_error.max(last.distance(from + direction * proj.clamp(0.0, chord_length)));
            if actual_kind != kind || rapid || toward < -POST_COORDINATE_TOLERANCE_MM {
                return Err(format!(
                    "chord {posted_chord} changed mode or direction in decoded NC"
                )
                .into());
            }
            prev = last;
        }
        max_error = max_error.max(prev.distance(to));
        if max_error > POST_COORDINATE_TOLERANCE_MM {
            return Err(
                format!("chord {posted_chord} differs by {max_error} mm in decoded NC").into(),
            );
        }
        decoded.push(DecodedChord {
            posted_chord,
            kind: name,
            commanded_rapid: pieces[0].3,
            first_nc_line: pieces[0].2,
            last_nc_line: pieces[pieces.len() - 1].2,
            endpoint_error_mm: max_error,
        });
    }
    Ok(decoded)
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, Box<dyn Error>> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [after, model, output] = args.as_slice() else {
        return Err("usage: coupon_post LEVEL-AFTER.json MODEL.json NC-COVERAGE.json".into());
    };
    let artifact: Artifact = read(Path::new(after))?;
    let model: ModelFile = read(Path::new(model))?;
    let coverage = verify(&artifact, model.planner_model)?;
    fs::write(output, serde_json::to_vec_pretty(&coverage)?)?;
    Ok(())
}
