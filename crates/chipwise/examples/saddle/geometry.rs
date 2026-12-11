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
    let mut normals = Vec::new();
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

pub(super) fn compare(policy: search::Policy) -> Result<(), Box<dyn Error>> {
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
    for (name, bytes, coupon) in [
        patch!("trough", 0.014, 1., 0.),
        patch!("crown", -0.014, -1., 0.),
        patch!("ramp", 0., 1., 0.16),
        patch!("bank", 0., -1., 0.09),
        patch!("skew", -0.019, 0.5, 0.04),
        patch!("channel", 0.04, 0., 0.05),
        patch!("bevel", 0., -0.7, 0.12),
        patch!("incline", 0., 1., -0.11),
        patch!("flute", 0.006, -1., 0.06),
    ] {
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
