//! Square-coupon feed frames. Cross-feed v uses the same [-5,5] parameter
//! for every frame. In diagonal frames shrink each chord to the square.
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(super) enum Frame {
    X,
    Y,
    XFromRight,
    YFromLeft,
    Rising,
    Falling,
}
impl Frame {
    pub fn xy(self, u: f64, v: f64) -> [f64; 2] {
        let a = u * (1. - v.abs() / 5.);
        match self {
            Self::X => [u, v],
            Self::Y => [-v, u],
            Self::XFromRight => [-u, v],
            Self::YFromLeft => [v, u],
            Self::Rising => [a - v, a + v],
            Self::Falling => [a + v, v - a],
        }
        .map(|s| s.clamp(-5., 5.))
    }
    // A corner has no feed tangent. Stop 10 µm short of the singularity.
    pub fn parameter(self, v: f64) -> f64 {
        match self {
            Self::X | Self::Y | Self::XFromRight | Self::YFromLeft => v,
            _ => v * 0.998,
        }
    }
}

impl Raster {
    pub(super) fn frame(self) -> Frame {
        if let Directed(f, _) = self {
            f
        } else {
            Frame::X
        }
    }
    pub(super) fn allowance(self) -> f64 {
        if matches!(self, Directed(_, true)) {
            0.88
        } else {
            1.
        }
    }
}

// Rank only released programs meeting the same sampled screen. Keep
// unmeasured or rejected combinations in the output for diagnosis.
fn qualifies(case: &Value) -> bool {
    let Some(target) = case["target_mm"].as_f64() else {
        return false;
    };
    meets_target(&case["surface"][2], target)
}

pub(super) fn meets_target(fine: &Value, target: f64) -> bool {
    let r = &fine["relief"];
    let grids_ok = fine["grids"].as_array().is_some_and(|g| {
        g.len() == 2
            && g.iter()
                .all(|p| p["max_gouge_mm"] == 0.0 && p["area_over_50um_mm2"] == 0.0)
    });
    passes(
        r["max_mm"].as_f64(),
        r["coverage"].as_f64(),
        r["sweep_coverage"].as_f64(),
        grids_ok,
        target,
    )
}

pub(super) fn passes(
    peak: Option<f64>,
    coverage: Option<f64>,
    sweep: Option<f64>,
    grids_ok: bool,
    target: f64,
) -> bool {
    peak.is_some_and(|v| v <= target)
        && coverage.is_some_and(|v| v >= 0.5)
        && sweep == Some(1.)
        && grids_ok
}
fn fastest(cases: &[Value], fixed: bool) -> Option<usize> {
    cases
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            (!fixed || c["frame"] == "X" || c["frame"] == "XFromRight") && qualifies(c)
        })
        .filter_map(|(i, c)| Some((i, c["machine_s"].as_f64()?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|p| p.0)
}
pub(super) fn compare() -> Result<(), Box<dyn Error>> {
    let mut failed = false;
    for (tool, h) in [
        ("bm6", 0.005),
        ("bm3", 0.010),
        ("bm6", 0.010),
        ("bm3", 0.005),
    ] {
        let mut cases = Vec::new();
        for reserve in [false, true] {
            for frame in [
                Frame::X,
                Frame::Y,
                Frame::XFromRight,
                Frame::YFromLeft,
                Frame::Rising,
                Frame::Falling,
            ] {
                let part = Part::from_step(STEP)?;
                let raster = Directed(frame, reserve);
                let mut result = run(&part, "pm728vt", tool, raster, Coupon::Saddle, Some(h))
                    .unwrap_or_else(|e| json!({"tool":tool,"target_mm":h,"error":e.to_string()}));
                result["frame"] = json!(format!("{frame:?}"));
                result["spacing_target_mm"] = json!(h * raster.allowance());
                if let Some(rows) = result.as_object_mut().unwrap().remove("rows_y_mm") {
                    result["cross_parameters"] = rows;
                }
                cases.push(result);
            }
        }
        let winner = fastest(&cases, false);
        let control = fastest(&cases, true);
        failed |= winner.is_none();
        for (i, mut case) in cases.into_iter().enumerate() {
            case["selected"] = json!(winner == Some(i));
            case["fixed_control"] = json!(control == Some(i));
            case["qualifies"] = json!(qualifies(&case));
            println!("{case}");
        }
    }
    if failed {
        return Err("no qualifying direction for at least one target".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_rows_in_the_square_and_end_on_the_trim() {
        for frame in [
            Frame::X,
            Frame::Y,
            Frame::XFromRight,
            Frame::YFromLeft,
            Frame::Rising,
            Frame::Falling,
        ] {
            for v in [-5., -2., 0., 3., 5.].map(|v| frame.parameter(v)) {
                let [a, b] = [-5., 5.].map(|u| frame.xy(u, v));
                assert_ne!(a, b);
                for [x, y] in [a, b] {
                    assert!((x.abs().max(y.abs()) - 5.).abs() < 1e-10);
                }
                let [x, y] = frame.xy(0., v);
                assert!(
                    (x - (a[0] + b[0]) / 2.).abs() < 1e-10
                        && (y - (a[1] + b[1]) / 2.).abs() < 1e-10
                );
            }
        }
    }

    #[test]
    fn direction_keeps_the_target_and_can_decline_all_candidates() {
        let grid = json!({"max_gouge_mm":0.,"area_over_50um_mm2":0.});
        let x = json!({"frame":"X","machine_s":130.,"target_mm":0.01,"surface":[null,null,
 {"relief":{"max_mm":0.009,"sweep_coverage":1.0,"coverage":0.56},"grids":[grid,grid]}]});
        let mut y = x.clone();
        y["frame"] = json!("Y");
        y["machine_s"] = json!(90.);
        let mut cases = [x, y, json!({"error":"no release"})];
        assert_eq!(fastest(&cases, true), Some(0));
        assert_eq!(fastest(&cases, false), Some(1));
        cases[1]["surface"][2]["relief"]["max_mm"] = json!(0.0101);
        assert_eq!(fastest(&cases, false), Some(0));
        cases[0]["surface"][2]["grids"][1]["max_gouge_mm"] = json!(0.001);
        assert_eq!(fastest(&cases, false), None);
    }
}
