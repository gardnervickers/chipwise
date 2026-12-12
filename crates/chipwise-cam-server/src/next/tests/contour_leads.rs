//! Outside profiles enter and leave their finishing pass on the leads of the
//! shared lead block.

use chipwise_gcode::contract::{CutterCompensation, Plane, Segment, SegmentKind};
use chipwise_toolpath::{MoveKind, Span};
use chipwise_trig::{hypot, sin_cos};

use super::*;
use crate::api::router_for;

const PROFILE: &[u8] = include_bytes!("../../../../../cam/fixtures/coupons/profile.step");

/// One outside profile planned alone with its settings changed.
pub(super) struct Profile {
    pub app: Router,
    pub job: String,
    pub id: String,
    pub name: String,
    /// The planned toolpath's move kinds in order.
    pub moves: Vec<MoveKind>,
    /// The operation as the job shows it after the edit.
    pub op: Value,
}

/// The coupon's outside profile, planned alone with `params` set. Its own
/// roughing rings clear the band outside the finishing skin.
async fn profile_with(params: Value) -> Profile {
    let mut profiles = profiles_with(
        PROFILE,
        "profile.step",
        |op| op["name"] == "Mill outside profile",
        params,
    )
    .await;
    assert_eq!(profiles.len(), 1);
    profiles.remove(0)
}

/// Every outside profile of the part's default job that `pick` keeps,
/// planned with only those profiles enabled and `params` set on each.
pub(super) async fn profiles_with(
    step: &'static [u8],
    filename: &str,
    pick: impl Fn(&Value) -> bool,
    params: Value,
) -> Vec<Profile> {
    let recognized =
        router_for(App::open_with_registry(None, Some(NextRegistry::default())).unwrap());
    let (draft_job, _) = create_job(&recognized, filename, step).await;
    let mut draft = call(
        &recognized,
        "GET",
        &format!("{draft_job}/file"),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    draft["settings"]["prefs"]["keepOperationOrder"] = json!(true);
    let mut picked = Vec::new();
    for op in draft["engine"]["operations"].as_array_mut().unwrap() {
        if op["kind"] == "outside_profile" && pick(op) {
            op["enabled"] = json!(true);
            picked.push(op["id"].as_str().unwrap().to_owned());
        } else {
            disable_by_hand(op);
        }
    }
    assert!(!picked.is_empty(), "no outside profile picked");
    let state = App::open_with_registry(None, None).unwrap();
    let app = router_for(state.clone());
    let (job, mut snapshot) =
        upload_with_deadline(&app, filename, step, &draft, Duration::from_secs(600)).await;
    let mut profiles = Vec::new();
    for id in picked {
        let contour = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["ops"].as_array().unwrap())
            .find(|op| op["id"] == id)
            .expect("picked profile")
            .clone();
        // Until a lead-in radius is set, its field shows the cutter-sized arc
        // the profile leads in on.
        let radius = &contour["params"]["leadInRadius"];
        assert_eq!(radius["source"], "calc", "{contour}");
        assert!(
            radius["value"].as_f64().is_some_and(|radius| radius > 0.0),
            "{contour}"
        );
        let edited = call(
            &app,
            "PATCH",
            &format!("{job}/ops/{id}"),
            json!({"rev":snapshot["rev"], "params":params}),
            StatusCode::OK,
        )
        .await;
        assert_eq!(edited["op"]["status"], "generated", "{}", edited["op"]);
        snapshot = call(&app, "GET", &job, Value::Null, StatusCode::OK).await;
        let session = state.find(job.rsplit('/').next().unwrap()).unwrap();
        let planned = session.lock().unwrap().require_plan().unwrap();
        let path = planned
            .programs
            .iter()
            .flat_map(|program| &program.toolpaths)
            .find(|path| path.op.0 == id)
            .unwrap();
        let moves = path
            .spans
            .iter()
            .filter_map(|span| match span {
                Span::ConstantAxis { moves, .. } => Some(moves),
                _ => None,
            })
            .flatten()
            .map(|motion| motion.kind)
            .collect();
        let op = snapshot["setups"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|setup| setup["ops"].as_array().unwrap())
            .find(|op| op["id"] == id)
            .unwrap()
            .clone();
        profiles.push(Profile {
            app: app.clone(),
            job: job.clone(),
            id,
            name: contour["name"].as_str().unwrap().to_owned(),
            moves,
            op,
        });
    }
    profiles
}

async fn upload_with_deadline(
    app: &Router,
    filename: &str,
    step: &[u8],
    saved: &Value,
    deadline: Duration,
) -> (String, Value) {
    let job = submit_step(app, filename, step, Some(saved)).await;
    let snapshot = wait_for_plan_with_deadline(app, &job, deadline).await;
    (job, snapshot)
}

/// A posted loop: the cuts between a horizontal lead arc that comes off a
/// move at another height and one at the same height that leaves to another.
#[derive(Debug)]
pub(super) struct PostedLoop {
    pub lead_in_radius: f64,
    pub lead_out_radius: f64,
    /// Feeds of the loop's cuts, in mm/min, without repeats.
    pub feeds: Vec<f64>,
    /// Loop moves that change height.
    pub climbs: usize,
}

/// What a posted profile does on its finished wall, read back from the
/// decoded program, with its setup sheet row.
#[derive(Debug)]
pub(super) struct PostedProfile {
    pub floor: f64,
    /// The loops that run on the finished wall, at any level. Others are
    /// roughing rings that keep the allowance.
    pub finishing: Vec<PostedLoop>,
    /// Moves that are neither a loop's cuts nor its leads and come within
    /// 0.05 mm of the finished wall below the top cutting level.
    pub on_wall: Vec<String>,
    /// Length in XY and end height of each move that turns cutter
    /// compensation on.
    pub compensation_on: Vec<(f64, f64)>,
    pub sheet: Value,
}

/// Post the job and read back the profile's section of the program.
pub(super) async fn post_profile(profile: &Profile) -> PostedProfile {
    let Profile {
        app, job, id, name, ..
    } = profile;
    wait_for_current_verification(app, job).await;
    let posted = call(
        app,
        "POST",
        &format!("{job}/post"),
        json!({}),
        StatusCode::OK,
    )
    .await;
    let section = posted["sections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|section| section["op"] == *id)
        .unwrap_or_else(|| panic!("{posted}"));
    let file = posted["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["name"] == section["file"])
        .unwrap_or_else(|| panic!("{posted}"));
    let text = request(
        app,
        "GET",
        file["url"].as_str().unwrap(),
        "",
        Body::empty(),
        StatusCode::OK,
    )
    .await;
    let decoded = linuxcnc::interpret(
        std::str::from_utf8(&text).unwrap(),
        &MachineConfig::default(),
    );
    let lines = section["startLine"].as_u64().unwrap() as usize
        ..=section["endLine"].as_u64().unwrap() as usize;
    let segments: Vec<_> = decoded
        .segments
        .iter()
        .filter(|segment| lines.contains(&segment.line))
        .collect();
    let sheet = call(
        app,
        "GET",
        &format!(
            "{job}/setup-sheet.json?post={}",
            posted["postKey"].as_str().unwrap()
        ),
        Value::Null,
        StatusCode::OK,
    )
    .await;
    let row = sheet["setups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|setup| setup["ops"].as_array().unwrap())
        .find(|row| row["name"] == name.as_str())
        .unwrap_or_else(|| panic!("{sheet}"))
        .clone();
    let mut profile = read_profile(&segments);
    profile.sheet = row;
    profile
}

const SAME_Z: f64 = 1e-3;

fn read_profile(segments: &[&Segment]) -> PostedProfile {
    let fed = |s: &Segment| {
        matches!(
            s.kind,
            SegmentKind::Feed | SegmentKind::ArcCw | SegmentKind::ArcCcw
        )
    };
    let floor = segments
        .iter()
        .filter(|s| fed(s))
        .map(|s| s.end_work[2].min(s.start_work[2]))
        .fold(f64::INFINITY, f64::min);
    let level = |s: &Segment, z: f64| {
        (s.start_work[2] - z).abs() < SAME_Z && (s.end_work[2] - z).abs() < SAME_Z
    };
    let top = segments
        .iter()
        .filter(|s| fed(s) && level(s, s.start_work[2]))
        .map(|s| s.start_work[2])
        .fold(f64::NEG_INFINITY, f64::max);
    let horizontal_arc = |s: &Segment, z: f64| {
        s.arc.as_ref().is_some_and(|arc| arc.plane == Plane::Xy) && level(s, z)
    };
    let radius = |s: &Segment| {
        let center = s.arc.as_ref().unwrap().center_work;
        hypot(s.start_work[0] - center[0], s.start_work[1] - center[1])
    };
    // Loops at every level: a horizontal arc that comes off a move at
    // another height, the moves after it, and a horizontal arc at the same
    // height that leaves to another.
    let mut found = Vec::new();
    let mut taken = vec![false; segments.len()];
    let mut i = 0;
    while i < segments.len() {
        let s = segments[i];
        let z = s.start_work[2];
        if !(horizontal_arc(s, z) && i > 0 && !level(segments[i - 1], z)) {
            i += 1;
            continue;
        }
        let Some(out) = (i + 1..segments.len()).find(|&j| {
            horizontal_arc(segments[j], z) && segments.get(j + 1).is_none_or(|n| !level(n, z))
        }) else {
            break;
        };
        let cuts = &segments[i + 1..out];
        let mut feeds: Vec<f64> = cuts.iter().filter_map(|c| c.feed_mm_min).collect();
        feeds.sort_by(f64::total_cmp);
        feeds.dedup();
        let track: Vec<_> = cuts.iter().flat_map(|c| samples(c, 32)).collect();
        found.push((
            z,
            PostedLoop {
                lead_in_radius: radius(s),
                lead_out_radius: radius(segments[out]),
                feeds,
                climbs: cuts.iter().filter(|c| !level(c, z)).count(),
            },
            track,
        ));
        taken[i..=out].iter_mut().for_each(|t| *t = true);
        i = out + 1;
    }
    // The finished wall is the track of the last loop at the deepest level.
    // The finishing passes are the loops that run on it, at any level; the
    // others are roughing rings that keep the allowance.
    let wall = found
        .iter()
        .rev()
        .find(|(z, ..)| (z - floor).abs() < SAME_Z)
        .map(|(.., track)| track.clone())
        .unwrap_or_default();
    let near_track = |p: [f64; 3]| wall.windows(2).any(|w| xy_distance(p, w[0], w[1]) < 0.05);
    let finishing = found
        .into_iter()
        .filter(|(_, _, track)| !track.is_empty() && track.iter().all(|p| near_track(*p)))
        .map(|(_, posted, _)| posted)
        .collect();
    let on_wall = segments
        .iter()
        .zip(&taken)
        .filter(|(s, taken)| {
            !**taken
                && samples(s, 16)
                    .into_iter()
                    .any(|p| p[2] < top - SAME_Z && near_track(p))
        })
        .map(|(s, _)| {
            format!(
                "line {} {:?} {:?} -> {:?} F{:?}",
                s.line, s.kind, s.start_work, s.end_work, s.feed_mm_min
            )
        })
        .collect();
    let compensation_on = segments
        .iter()
        .filter(|s| {
            matches!(
                s.compensation,
                Some(CutterCompensation::Left { .. } | CutterCompensation::Right { .. })
            )
        })
        .map(|s| {
            let length = hypot(
                s.end_work[0] - s.start_work[0],
                s.end_work[1] - s.start_work[1],
            );
            (length, s.end_work[2])
        })
        .collect();
    PostedProfile {
        floor,
        finishing,
        on_wall,
        compensation_on,
        sheet: Value::Null,
    }
}

/// Points along a decoded move, in the work frame.
fn samples(s: &Segment, count: usize) -> Vec<[f64; 3]> {
    (0..=count)
        .map(|k| {
            let t = k as f64 / count as f64;
            let z = s.start_work[2] + (s.end_work[2] - s.start_work[2]) * t;
            match &s.arc {
                Some(arc) if arc.plane == Plane::Xy => {
                    let c = arc.center_work;
                    let (dx, dy) = (s.start_work[0] - c[0], s.start_work[1] - c[1]);
                    let (sin, cos) = sin_cos(arc.sweep_radians * t);
                    [c[0] + dx * cos - dy * sin, c[1] + dx * sin + dy * cos, z]
                }
                _ => {
                    std::array::from_fn(|i| s.start_work[i] + (s.end_work[i] - s.start_work[i]) * t)
                }
            }
        })
        .collect()
}

fn xy_distance(p: [f64; 3], a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let length = dx * dx + dy * dy;
    let t = if length == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / length).clamp(0.0, 1.0)
    };
    hypot(p[0] - a[0] - t * dx, p[1] - a[1] - t * dy)
}

/// The posted finishing loop of a profile with `radius` mm arc leads: it
/// comes in and leaves on that arc at full depth, nothing else touches the
/// finished wall, and the setup sheet names that lead and the loop's feed.
pub(super) fn assert_posted_arc_leads(label: &str, posted: &PostedProfile, radius: f64) {
    // Roughing rings keep the wall allowance and may ramp on their own track.
    assert!(!posted.finishing.is_empty(), "{label}: {posted:?}");
    for finish in &posted.finishing {
        for lead in [finish.lead_in_radius, finish.lead_out_radius] {
            assert!((lead - radius).abs() < 0.01, "{label}: {finish:?}");
        }
        assert_eq!(finish.climbs, 0, "{label}: {finish:?}");
    }
    assert!(
        posted.on_wall.is_empty(),
        "{label}: {:#?} touch the finished wall; {posted:?}",
        posted.on_wall
    );
    let sheet = &posted.sheet;
    let hint = sheet["hint"].as_str().unwrap();
    assert!(
        hint.contains(&format!("lead-in arc {radius:.1} mm")),
        "{label}: {hint}"
    );
    // The sheet's feed is the posted cutting feed, or names each of them.
    let feed = sheet["feed"]["text"].as_str().unwrap();
    let stated: Vec<f64> = if feed == "Varies" {
        sheet["notes"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|note| {
                note["text"]
                    .as_str()?
                    .strip_prefix("Programmed cutting feeds ")
            })
            .unwrap_or_else(|| panic!("{label}: {sheet}"))
            .trim_end_matches(" mm/min.")
            .split(", ")
            .map(|feed| feed.parse().unwrap())
            .collect()
    } else {
        vec![feed.parse().unwrap()]
    };
    for feed in posted.finishing.iter().flat_map(|finish| &finish.feeds) {
        assert!(
            stated.contains(&feed.round()),
            "{label}: posted {feed}, sheet {sheet}"
        );
    }
}

#[tokio::test]
async fn coupon_outside_profile_enters_and_leaves_on_its_arc_leads() {
    // The default lead is a quarter arc; a larger one with a line, and an
    // overlap past the start of the loop, are the user's to set.
    let Profile { moves, op, .. } =
        profile_with(json!({"leadInRadius":3.0, "leadInLine":1.0, "leadOverlap":1.0})).await;
    // Leads that go in as set leave nothing to say.
    assert!(op["readouts"]["limitNotes"].is_null(), "{op}");

    // Roughing rings may ramp on their own track, which keeps the wall
    // allowance. The finishing loop enters and leaves along its arc leads,
    // so nothing ramps or withdraws on the finished contour.
    let first = moves
        .iter()
        .position(|&kind| kind == MoveKind::Cut)
        .unwrap();
    let last = moves
        .iter()
        .rposition(|&kind| kind == MoveKind::Cut)
        .unwrap();
    let start = moves[first..=last]
        .iter()
        .rposition(|&kind| kind != MoveKind::Cut)
        .map_or(first, |index| first + index + 1);
    // An arc and its line on each end.
    assert_eq!(moves[start - 2..start], [MoveKind::Lead; 2], "{moves:?}");
    assert_eq!(moves[last + 1..=last + 2], [MoveKind::Lead; 2], "{moves:?}");
}

// The posted program, read back, enters and leaves the finished loop on the
// arc that was set, at full depth, with nothing else on the finished wall,
// and the setup sheet states that lead and the loop's programmed feed (#46).
#[tokio::test]
async fn coupon_outside_profile_posts_its_arc_leads_at_full_depth() {
    let profile = profile_with(json!({"leadInRadius":2.5})).await;
    let posted = post_profile(&profile).await;
    assert_posted_arc_leads("profile coupon", &posted, 2.5);
}

// Under wear compensation an unset lead is a 2 mm line square to the cut,
// along which the control turns compensation on and off. The inspector and
// the setup sheet state that line, and the posted program turns compensation
// on along a 2 mm move at full depth.
#[tokio::test]
async fn coupon_wear_profile_states_and_posts_its_straight_lead() {
    let profile = profile_with(json!({"compensation":"wear"})).await;
    let posted = post_profile(&profile).await;
    let params = &profile.op["params"];
    assert_eq!(params["leadInRadius"]["value"], 0.0, "{params} {posted:?}");
    assert_eq!(params["leadInLine"]["value"], 2.0, "{params}");
    assert_eq!(params["leadInPerpendicular"]["value"], true, "{params}");
    let hint = posted.sheet["hint"].as_str().unwrap();
    assert!(hint.contains("lead-in perpendicular line 2.0 mm"), "{hint}");
    let on = posted.compensation_on.as_slice();
    assert!(
        on.iter().all(|(length, _)| (length - 2.0).abs() < 1e-3),
        "{on:?}"
    );
    assert!(
        on.iter().any(|(_, z)| (z - posted.floor).abs() < SAME_Z),
        "{posted:?}"
    );
}

// A lead that cannot go in as set is replaced, and the toolpath says so in
// one plain line for each end, with what was in the way (#178).
#[tokio::test]
async fn coupon_outside_profile_says_when_its_lead_was_replaced() {
    // A square line off a 10 degree arc runs into the part.
    let Profile { op, .. } = profile_with(json!({
        "leadInRadius":5.0, "leadInSweep":10.0, "leadInLine":8.0, "leadInPerpendicular":true,
    }))
    .await;
    let notes: Vec<_> = op["readouts"]["limitNotes"]
        .as_array()
        .expect("lead notes")
        .iter()
        .map(|note| note.as_str().unwrap())
        .collect();
    let [lead_in, lead_out] = notes.as_slice() else {
        panic!("{notes:?}");
    };
    // Each line says where the first such pass is, in the setup frame,
    // and what was in the way of its lead: the outer end of the long lead
    // stands in the stock outside the finishing skin.
    assert!(
        lead_in.starts_with("Lead-in did not fit as set on ")
            && lead_in.contains("near setup X")
            && lead_in.contains("a different lead")
            && lead_in.ends_with("The outer end of the lead would start in stock."),
        "{lead_in}"
    );
    assert!(
        lead_out.starts_with("Lead-out did not fit as set on ")
            && lead_out.contains("near setup X"),
        "{lead_out}"
    );
    let record = &op["readouts"]["planningRecord"]["leads"];
    assert!(
        record.as_array().is_some_and(|leads| !leads.is_empty()),
        "{op}"
    );
    assert_eq!(record[0]["obstacle"], "stock", "{record}");
    assert!(record[0]["at"].is_array(), "{record}");
}
