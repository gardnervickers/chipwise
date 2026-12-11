//! Matched nominal cusp targets. Keep failed combinations in the output.
use super::*;
use chipwise::strategy::curvature::{ball_rows, planar_pitch};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Coupon {
    Saddle,
    Inflection,
    Quadratic(f64, f64, f64),
}

impl Coupon {
    pub(super) fn faces(self) -> &'static [u32] {
        match self {
            Self::Saddle => &[0, 1],
            Self::Inflection | Self::Quadratic(..) => &[0],
        }
    }

    // For the measurement only. Guides get their normals from the actual STEP.
    pub(super) fn design(self, x: f64, y: f64) -> (f64, f64) {
        let (height, zx, zy) = match self {
            Self::Quadratic(k, b, l) => {
                let u = x + b * y;
                let slope = 2. * k * u + l;
                (k * u * u + l * u, slope, b * slope)
            }
            Self::Saddle => (0.04 * x * y, 0.04 * y, 0.04 * x),
            Self::Inflection => (0.009 * y * y * y - 0.135 * y, 0., 0.027 * y * y - 0.135),
        };
        (height, 1. / (1. + zx * zx + zy * zy).sqrt())
    }
}

pub(super) fn project(
    faces: &[FreeformFace<'_>],
    x: f64,
    y: f64,
) -> Result<chipwise::freeform::SurfaceSample, chipwise::freeform::FaceError> {
    // The saddle has two patches meeting at x=0. Use the left one at the seam.
    faces[usize::from(faces.len() == 2 && x > 0.)].project([x, y, 2.], [0., 0., -1.], 4.)
}

#[derive(Clone)]
pub(super) struct Trial {
    pub coupon: Coupon,
    pub raster: Raster,
    pub pitch: f64,
    pub target: Option<f64>,
    pub rows: Vec<f64>,
}

fn uniform_rows(intervals: u32) -> Vec<f64> {
    (0..=intervals)
        .map(|i| -5. + 10. * f64::from(i) / f64::from(intervals))
        .collect()
}

impl Trial {
    pub fn new(
        part: &Part,
        coupon: Coupon,
        raster: Raster,
        radius: f64,
        target: Option<f64>,
    ) -> Result<Self, Box<dyn Error>> {
        let pitch = match target {
            Some(h) => planar_pitch(radius, h).map_err(|e| format!("{e:?}"))?,
            None => PITCH,
        };
        let rows = match raster {
            Adaptive | TightUniform | Directed(..) => {
                let frame = raster.frame();
                let faces = coupon
                    .faces()
                    .iter()
                    .map(|&i| part.freeform_face(FaceId(i)))
                    .collect::<Result<Vec<_>, _>>()?;
                // Uniform 0.1 mm station spacing across rows; the same 21
                // along-row stations as the final contact guides.
                let grid = (0..=100)
                    .map(|j| {
                        (0..=20)
                            .map(|i| {
                                let [x, y] = frame.xy(
                                    -5. + 0.5 * f64::from(i),
                                    frame.parameter(-5. + 0.1 * f64::from(j)),
                                );
                                project(&faces, x, y)
                            })
                            .collect::<Result<Vec<_>, _>>()
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let rows: Vec<f64> = ball_rows(
                    &grid,
                    radius,
                    target.ok_or("missing target")? * raster.allowance(),
                    1000,
                )
                .map_err(|e| format!("{e:?}"))?
                .into_iter()
                .map(|s| frame.parameter(-5. + 0.1 * s))
                .collect();
                if raster == TightUniform {
                    // Keep the tightest adaptive interval all the way across.
                    let tight = rows
                        .windows(2)
                        .map(|w| w[1] - w[0])
                        .fold(f64::INFINITY, f64::min);
                    uniform_rows((10. / tight - 1e-10).ceil() as u32)
                } else {
                    rows
                }
            }
            EdgeRows | NormalOffset => uniform_rows((10. / pitch).ceil() as u32),
            UniformIntervals(n) => uniform_rows(n),
            _ => Vec::new(),
        };
        Ok(Self {
            coupon,
            raster,
            pitch,
            target,
            rows,
        })
    }
}

pub(super) fn compare() -> Result<(), Box<dyn Error>> {
    let mut failed = 0;
    for (coupon, bytes) in [
        (
            Coupon::Inflection,
            include_bytes!("../../../../cam/fixtures/coupons/inflection.step").as_slice(),
        ),
        (Coupon::Saddle, STEP),
    ] {
        for target in [0.010, 0.005] {
            for tool in ["bm6", "bm3"] {
                let mut run_case = |raster| {
                    let record = Part::from_step(bytes)
                        .map_err(Box::<dyn Error>::from)
                        .and_then(|part| run(&part, "pm728vt", tool, raster, coupon, Some(target)))
                        .unwrap_or_else(|e| {
                            failed += 1;
                            json!({
                                "coupon":format!("{coupon:?}"), "raster":format!("{raster:?}"),
                                "target_mm":target, "tool":tool, "error":e.to_string()
                            })
                        });
                    println!("{record}");
                    record["rows_y_mm"].as_array().map(|v| v.len() as u32)
                };
                run_case(Standard);
                let nominal = run_case(NormalOffset);
                run_case(Adaptive);
                let tight = run_case(TightUniform);
                run_case(Scallop);
                // Compare to tuned uniform spacing too. Sweep all the
                // intermediate row counts on the variable-curvature coupon.
                if coupon == Coupon::Inflection
                    && let (Some(first), Some(last)) = (nominal, tight)
                {
                    for rows in first + 1..last {
                        run_case(UniformIntervals(rows - 1));
                    }
                }
            }
        }
    }
    if failed > 0 {
        return Err(format!("{failed} comparisons could not complete").into());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn adaptive_redistributes_contact_rows_across_the_inflection() {
    let part = Part::from_step(include_bytes!(
        "../../../../cam/fixtures/coupons/inflection.step"
    ))
    .unwrap();
    let target = 0.010;
    let finish = |raster| {
        run(
            &part,
            "pm728vt",
            "bm6",
            raster,
            Coupon::Inflection,
            Some(target),
        )
        .unwrap()
    };
    let adaptive = finish(Adaptive);
    let uniform = finish(NormalOffset);
    let tight = finish(TightUniform);
    let rows: Vec<f64> = serde_json::from_value(adaptive["rows_y_mm"].clone()).unwrap();
    let n = rows.len();
    assert_eq!([rows[0], rows[n - 1]], [-5., 5.]);
    assert!(rows[1] - rows[0] < rows[n - 1] - rows[n - 2]);
    assert_eq!(n, uniform["rows_y_mm"].as_array().unwrap().len());
    assert!(n < tight["rows_y_mm"].as_array().unwrap().len());
    for i in 0..3 {
        assert!(uniform["surface"][i]["relief"]["p95_mm"].as_f64().unwrap() > target);
        for result in [&adaptive, &tight] {
            let measurement = &result["surface"][i];
            assert!(measurement["relief"]["max_mm"].as_f64().unwrap() <= target);
            assert_eq!(measurement["relief"]["gap_count"], 0);
            for grid in measurement["grids"].as_array().unwrap() {
                assert_eq!(grid["max_gouge_mm"], 0.);
                assert_eq!(grid["area_over_50um_mm2"], 0.);
            }
        }
    }
}
