//! Choose frames from the directional slope energy of sampled STEP normals.
use super::*;
use Frame::*;

fn propose(normals: impl IntoIterator<Item = [f64; 3]>) -> Vec<Frame> {
    let (mut xx, mut xy, mut yy) = (0., 0., 0.);
    for [x, y, z] in normals {
        xx += x * x / (z * z);
        xy += x * y / (z * z);
        yy += y * y / (z * z);
    }
    // Along a unit feed t the squared slope is (grad z dot t)^2.
    // Keep both axial controls. If a diagonal is flatter than both, spend
    // one start on it instead of the steeper axis's alternate start.
    let mut frames = if xx <= yy { vec![X, Y] } else { vec![Y, X] };
    if (xx + yy) * 0.5 - xy.abs() < xx.min(yy) {
        frames.insert(0, if xy > 0. { Falling } else { Rising });
        frames.push(if xx <= yy { XFromRight } else { YFromLeft });
    } else {
        frames.extend([XFromRight, YFromLeft]);
    }
    frames
}

pub(super) fn candidates(part: &Part, coupon: Coupon) -> Result<Vec<Frame>, Box<dyn Error>> {
    let faces = coupon
        .faces()
        .iter()
        .map(|&i| part.freeform_face(FaceId(i)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut normals = Vec::with_capacity(81);
    for x in -4..=4 {
        for y in -4..=4 {
            let n = comparison::project(&faces, x as f64, y as f64)?.normal;
            if n[2].abs() < 1e-8 {
                return Err("vertical surface".into());
            }
            normals.push(n);
        }
    }
    Ok(propose(normals))
}

// The second policy covers both diagonals when one leads on slope.
// Keep four proposals by trading the alternate axial start.
pub(super) fn diversify(frames: &mut [Frame]) {
    match frames[0] {
        Falling => frames[3] = Rising,
        Rising => frames[3] = Falling,
        _ => {}
    }
}

pub(super) fn fixtures() -> [(&'static str, &'static [u8], Coupon); 9] {
    macro_rules! patch {
        ($name:literal,$k:expr,$b:expr,$l:expr) => {
            (
                $name,
                include_bytes!(concat!("../../../../cam/fixtures/coupons/", $name, ".step"))
                    .as_slice(),
                Coupon::Quadratic($k, $b, $l),
            )
        };
    }
    [
        patch!("trough", 0.014, 1., 0.),
        patch!("crown", -0.014, -1., 0.),
        patch!("ramp", 0., 1., 0.16),
        patch!("bank", 0., -1., 0.09),
        patch!("skew", -0.019, 0.5, 0.04),
        patch!("channel", 0.04, 0., 0.05),
        patch!("bevel", 0., -0.7, 0.12),
        patch!("incline", 0., 1., -0.11),
        patch!("flute", 0.006, -1., 0.06),
    ]
}

pub(super) fn compare(policy: search::Policy) -> Result<(), Box<dyn Error>> {
    for (name, bytes, coupon) in fixtures() {
        let part = Part::from_step(bytes)?;
        for h in [0.005, 0.010] {
            for tool in ["bm3", "bm6"] {
                let mut result = search::evaluate(&part, tool, h, policy, coupon);
                result["part"] = json!(name);
                println!("{result}");
            }
        }
    }
    Ok(())
}

#[test]
fn opposing_slopes_propose_opposite_diagonals() {
    assert_eq!(propose([[1., 1., 1.]])[0], Falling);
    assert_eq!(propose([[1., -1., 1.]])[0], Rising);
    assert_eq!(propose([[0., 1., 1.]]), vec![X, Y, XFromRight, YFromLeft]);
}

#[test]
fn generated_patches_agree_with_the_independent_measurement_reference() {
    for (name, bytes, coupon) in fixtures() {
        let part = Part::from_step(bytes).unwrap();
        let face = part.freeform_face(FaceId(0)).unwrap();
        for x in [-4.25, 0., 3.5] {
            for y in [-3., 1., 4.] {
                let sample = face.project([x, y, 2.], [0., 0., -1.], 4.).unwrap();
                let (height, nz) = coupon.design(x, y);
                assert!((sample.point[2] - height).abs() < 1e-7, "{name}");
                assert!((sample.normal[2] - nz).abs() < 1e-7, "{name}");
            }
        }
    }
}

#[test]
fn geometry_policies_preserve_the_four_plan_budget() {
    for n in [[1., 1., 1.], [1., -1., 1.], [1., 0., 1.], [0., 0., 1.]] {
        let mut frames = propose([n]);
        assert_eq!(frames.len(), 4);
        let initial = frames.clone();
        diversify(&mut frames);
        for (i, f) in frames.iter().enumerate() {
            assert!(!frames[..i].contains(f));
        }
        if matches!(initial[0], Rising | Falling) {
            assert!(frames.contains(&Rising) && frames.contains(&Falling));
        } else {
            assert_eq!(frames, initial);
        }
    }
}
