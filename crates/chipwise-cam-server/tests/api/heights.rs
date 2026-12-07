use base64::{Engine as _, engine::general_purpose::STANDARD};

use crate::common::*;

/// Line segments of one planned operation in its setup's work frame.
async fn segments(job: &Job, setup: &Value, op: &Value) -> Vec<(String, [f64; 6])> {
    let route = format!(
        "/toolpaths?setup={}&ops={}",
        setup["id"].as_str().unwrap(),
        op["n"]
    );
    let paths = get(&job.path(&route)).await;
    let path = &paths["ops"][0];
    assert_eq!(path["id"], op["id"]);
    let bytes = STANDARD.decode(path["segments"].as_str().unwrap()).unwrap();
    let kinds = path["kinds"].as_array().unwrap();
    assert_eq!(bytes.len(), kinds.len() * 24);
    bytes
        .chunks_exact(24)
        .zip(kinds)
        .map(|(segment, kind)| {
            let coordinates = std::array::from_fn(|i| {
                f64::from(f32::from_le_bytes(
                    segment[4 * i..4 * i + 4].try_into().unwrap(),
                ))
            });
            (kind.as_str().unwrap().to_owned(), coordinates)
        })
        .collect()
}

fn level(op: &Value, height: &str) -> f64 {
    op["readouts"]["heights"][height]["z"]
        .as_f64()
        .unwrap_or_else(|| panic!("{height} readout: {}", op["readouts"]))
}

#[tokio::test]
async fn bracket_heights_follow_each_setups_own_axis_through_the_flip() {
    let (job, initial) = bracket().await;
    let setups = initial["setups"].as_array().unwrap();
    assert_eq!(setups.len(), 2, "the bracket sample flips");
    let heights = json!({
        "clearance": {"from": "stockTop", "offset": 20},
        "retract": {"from": "stockTop", "offset": 4},
        "feed": {"from": "stockTop", "offset": 2},
        "retraction": "full",
    });
    let mut revision = rev(&initial);
    let mut edited = Vec::new();
    for setup in setups {
        let candidates = setup["ops"].as_array().unwrap();
        let Some(op) = ["adaptive", "contour", "facing"]
            .into_iter()
            .find_map(|kind| {
                candidates
                    .iter()
                    .find(|op| op["kind"] == kind && op["status"] == "generated")
            })
        else {
            continue;
        };
        let id = op["id"].as_str().unwrap();
        let result = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"heights": heights}}),
                revision,
            )
            .await;
        revision = rev(&result);
        edited.push(id.to_owned());
    }
    assert_eq!(edited.len(), 2, "one milling operation in each setup");
    let planned = job.plan(revision).await;

    let mut world_clearance = Vec::new();
    for (setup, id) in planned["setups"].as_array().unwrap().iter().zip(&edited) {
        let op = op_by_id(&planned, id);
        assert_eq!(op["status"], "generated", "{op}");
        let (clearance, retract, feed) = (
            level(op, "clearance"),
            level(op, "retract"),
            level(op, "feed"),
        );
        assert!((clearance - retract - 16.0).abs() < 1e-6, "{op}");
        assert!((retract - feed - 2.0).abs() < 1e-6, "{op}");

        let path = segments(&job, setup, op).await;
        let deepest = path
            .iter()
            .filter(|(kind, _)| kind == "cut")
            .map(|(_, s)| s[2].min(s[5]))
            .fold(f64::INFINITY, f64::min);
        assert!(feed > deepest, "feed {feed} above the cut floor {deepest}");
        for (kind, s) in &path {
            // Below the feed height the tool only rapids upward.
            if kind == "rapid" && s[5] < feed - 0.01 {
                assert!(s[5] > s[2] + 1e-4, "rapid below feed height: {s:?}");
            }
        }
        // Full retraction carries every transfer up to the retract height.
        assert!(
            path.iter()
                .any(|(kind, s)| kind == "rapid" && s[2].max(s[5]) >= retract - 0.01),
            "no transfer at the retract height {retract}"
        );

        // The plan reports what it used, in the same chart as the heights.
        let report = &op["readouts"]["heights"];
        let used = |height: &str| report["used"][height]["z"].as_f64();
        // Clearance is applied when posting, so the planned path itself only
        // has to rise to the retract plane.
        assert!(used("clearance").unwrap() >= retract - 0.01, "{report}");
        assert!((used("bottom").unwrap() - deepest).abs() < 0.01, "{report}");
        let stock_top = report["levels"]["stockTop"].as_f64().unwrap();
        assert!((clearance - stock_top - 20.0).abs() < 1e-3, "{report}");
        let matrix = |rows: &Value| -> Vec<f64> {
            rows.as_array()
                .unwrap()
                .iter()
                .flat_map(|row| row.as_array().unwrap().iter().map(|v| v.as_f64().unwrap()))
                .collect()
        };
        assert_eq!(
            matrix(&report["chart"]["rotation"]),
            matrix(&setup["frame"]["rotation"]),
            "{report}"
        );

        let origin = setup["frame"]["originModel"][2].as_f64().unwrap();
        let up = setup["frame"]["rotation"][2][2].as_f64().unwrap();
        world_clearance.push((origin + up * clearance, origin + up * deepest, up));
    }
    // Each clearance sits above its own setup's cut along that setup's axis,
    // so in model Z the two clearances lie on opposite sides of the part.
    let [
        (top_clear, top_cut, top_up),
        (flip_clear, flip_cut, flip_up),
    ] = world_clearance.try_into().unwrap();
    assert!(top_up > 0.0 && flip_up < 0.0);
    assert!(top_clear > top_cut && flip_clear < flip_cut);
    assert!(top_clear > flip_clear + 20.0);
}

#[tokio::test]
async fn heights_a_strategy_cannot_honor_are_refused_with_a_reason() {
    let (job, initial) = bracket().await;
    let rough = ops(&initial)
        .find(|op| op["kind"] == "adaptive" && op["status"] == "generated")
        .expect("bracket roughing");
    let drill = ops(&initial)
        .find(|op| op["kind"] == "drill" && op["status"] == "generated")
        .expect("bracket drilling");
    let mut revision = rev(&initial);
    for (op, heights, reason) in [
        (
            rough,
            json!({"top": {"from": "stockTop"}}),
            "Top height is not used by",
        ),
        (
            drill,
            json!({"clearance": {"from": "holeTop", "offset": 5}}),
            "Clearance height must be one plane for all holes",
        ),
    ] {
        let id = op["id"].as_str().unwrap();
        let result = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"heights": heights}}),
                revision,
            )
            .await;
        revision = rev(&result);
        let planned = job.plan(revision).await;
        let refused = op_by_id(&planned, id);
        assert_eq!(refused["status"], "refused", "{refused}");
        assert!(
            refused["reason"].as_str().unwrap().contains(reason),
            "{refused}"
        );
        let reset = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"reset": ["heights"]}),
                revision,
            )
            .await;
        revision = rev(&reset);
    }
    let restored = job.plan(revision).await;
    for op in [rough, drill] {
        assert_eq!(
            op_by_id(&restored, op["id"].as_str().unwrap())["status"],
            "generated"
        );
    }
}

#[tokio::test]
async fn drilling_takes_hole_relative_retract_and_tip_through_bottom() {
    let (job, initial) = bracket().await;
    // The Ø4.2 mm tap drills are blind, where tip-through is refused; the
    // Ø6 mm holes go through the part.
    let drill = ops(&initial)
        .find(|op| {
            op["kind"] == "drill"
                && op["status"] == "generated"
                && op["name"]
                    .as_str()
                    .is_some_and(|name| name.contains("Ø6 mm"))
        })
        .expect("bracket through-hole drilling");
    let id = drill["id"].as_str().unwrap();
    let result = job
        .edit(
            "PATCH",
            &format!("/ops/{id}"),
            json!({"params": {"heights": {
                "retract": {"from": "holeTop", "offset": 3},
                "drillTipThroughBottom": true,
                "breakThroughDepth": 0.5,
            }}}),
            rev(&initial),
        )
        .await;
    let planned = job.plan(rev(&result)).await;
    let op = op_by_id(&planned, id);
    assert_eq!(op["status"], "generated", "{op}");
    assert_eq!(
        op["readouts"]["heights"]["retract"],
        json!({"hole": "top", "offset": 3.0}),
        "{op}"
    );
}

/// Each drilling cycle in a setup's posted program: the Z levels the tool
/// passed through since the previous cycle, its R word, and whether it
/// returns to the plane it started from (G98) rather than to R.
async fn drill_cycles(job: &Job, revision: u64, setup: usize) -> Vec<(Vec<f64>, f64, bool)> {
    job.verify(revision).await;
    let post = json_request("POST", &job.path("/post"), json!({}), None, StatusCode::OK).await;
    let file = &post["files"][setup];
    let response = request("GET", file["url"].as_str().unwrap(), "", "", None).await;
    let nc = String::from_utf8(response_bytes(response, StatusCode::OK).await).unwrap();
    let word = |line: &str, letter: char| {
        line.split_whitespace()
            .find_map(|word| word.strip_prefix(letter)?.parse::<f64>().ok())
    };
    let mut passed = Vec::new();
    let mut cycles = Vec::new();
    for line in nc.lines() {
        if ["G81", "G82", "G83", "G73"]
            .iter()
            .any(|cycle| line.split_whitespace().any(|word| word == *cycle))
        {
            cycles.push((
                std::mem::take(&mut passed),
                word(line, 'R').expect("a cycle states R"),
                line.split_whitespace().any(|word| word == "G98"),
            ));
        } else if let Some(value) = word(line, 'Z') {
            passed.push(value);
        }
    }
    cycles
}

/// As in Fusion, a drill feeds from the feed height, its cycle's R, and
/// moves to and between holes at the retract height. Without a feed height
/// the retract height is the R plane (#90, #106).
#[tokio::test]
async fn drilling_feeds_from_the_feed_height_below_the_retract_height() {
    let (job, initial) = bracket().await;
    let (setup, drill) = initial["setups"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .find_map(|(index, setup)| {
            setup["ops"]
                .as_array()
                .unwrap()
                .iter()
                .find(|op| {
                    op["kind"] == "drill"
                        && op["status"] == "generated"
                        && op["name"]
                            .as_str()
                            .is_some_and(|name| name.contains("Ø6 mm"))
                })
                .map(|op| (index, op.clone()))
        })
        .expect("bracket through-hole drilling");
    let id = drill["id"].as_str().unwrap();
    let mut revision = rev(&initial);
    let mut plan = async |heights: Value| {
        let result = job
            .edit(
                "PATCH",
                &format!("/ops/{id}"),
                json!({"params": {"heights": heights}}),
                revision,
            )
            .await;
        revision = rev(&result);
        let planned = job.plan(revision).await;
        let op = op_by_id(&planned, id);
        assert_eq!(op["status"], "generated", "{op}");
        (level(op, "retract"), drill_cycles(&job, revision, setup).await)
    };
    let (retract, before) = plan(json!({"retract": {"from": "stockTop", "offset": 6}})).await;
    let (_, after) = plan(json!({
        "retract": {"from": "stockTop", "offset": 6},
        "feed": {"from": "stockTop", "offset": 1.5},
    }))
    .await;
    // The retract height was this drill's R plane: R 6 mm above stock.
    let r_retract: Vec<f64> = before.iter().map(|(_, r, _)| *r).collect();
    let r_feed: Vec<f64> = after.iter().map(|(_, r, _)| *r).collect();
    let lowered: Vec<_> = r_retract
        .iter()
        .zip(&r_feed)
        .filter(|(a, b)| (*a - *b).abs() > 1e-6)
        .collect();
    assert!(!lowered.is_empty(), "the feed height moved no R plane");
    // R drops by 6 - 1.5 mm.
    for (was, now) in lowered {
        assert!((was - now - 4.5).abs() < 1e-3, "R {was} -> {now}");
    }
    // Every lowered cycle starts from the retract height, the old R plane,
    // and returns there (G98), so moves to and between holes stay at or
    // above it (#106).
    // A cycle with no Z move before it starts where the last one left off.
    let mut at = f64::NAN;
    for (was, (passed, now, returns_to_start)) in r_retract.iter().zip(&after) {
        at = passed.last().copied().unwrap_or(at);
        if (was - now).abs() > 1e-6 {
            assert!((at - was).abs() < 1e-3, "starts at {at}, not {was}");
            assert!(returns_to_start, "the cycle at R{now} returns to R");
        }
        if !returns_to_start {
            at = *now;
        }
    }
    assert!(retract.is_finite());
}
