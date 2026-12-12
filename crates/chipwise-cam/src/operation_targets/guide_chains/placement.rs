//! Move an authored contour guide by its chain's signed offset with the
//! native planar offsets. The cutter then keeps its side of the moved guide.
//! A closed loop moves outward or inward whatever its winding and keeps its
//! winding; an open chain moves left or right of its direction and keeps it.
use crate::{ChainSide, GeometryChain};
use chipwise_geom::plane2d::{
    Contour2, OffsetOptions, OffsetSide, ProfileBoundary, ProfileOffsetRequest, ProfileSide,
    ProfileTopology, Region2,
};

const OPTIONS: OffsetOptions = OffsetOptions { tolerance_mm: 1e-5 };
/// How far, in mm, a moved open end may lie from its end's own offset.
const END_MM: f64 = 1e-4;

/// The guide's bulge vertices after its chain's offset, in the same frame.
pub(super) fn offset(
    chain: &GeometryChain,
    profile: Vec<[f64; 3]>,
) -> Result<Vec<[f64; 3]>, String> {
    let distance = chain.offset;
    let Some(side) = chain.side.filter(|_| distance != 0.0) else {
        return Ok(profile);
    };
    let source = Contour2::from_bulges(&profile, chain.closed, 1e-6).map_err(failed)?;
    let moved = if chain.closed {
        // Outward is positive on the chain and outside it; inside is inward.
        let outward = if side == ChainSide::Inside {
            -distance
        } else {
            distance
        };
        closed(&source, outward)?
    } else {
        // Inside is left of the direction; on the chain, positive is left too.
        let left = if side == ChainSide::Outside {
            -distance
        } else {
            distance
        };
        open(&source, left)?
    };
    Ok(moved.to_bulges())
}

fn closed(source: &Contour2, outward: f64) -> Result<Contour2, String> {
    let region =
        Region2::from_contours(vec![source.clone()], OPTIONS.tolerance_mm).map_err(failed)?;
    if region.components().len() != 1 || !region.components()[0].holes.is_empty() {
        return Err("This chain does not enclose one area to offset.".into());
    }
    let request = ProfileOffsetRequest {
        boundary: ProfileBoundary {
            component: 0,
            hole: None,
        },
        side: if outward > 0.0 {
            ProfileSide::Outside
        } else {
            ProfileSide::Inside
        },
        distance_mm: outward.abs(),
    };
    let mut results = region
        .offset_profiles(&[request], OPTIONS)
        .map_err(failed)?;
    let result = results.pop().ok_or("The chain offset returned nothing.")?;
    let ring = match (result.topology, <[Contour2; 1]>::try_from(result.rings)) {
        (ProfileTopology::Single, Ok([ring])) => ring,
        (ProfileTopology::Collapsed, _) => {
            return Err("This chain's offset closes it up entirely.".into());
        }
        _ => return Err("This chain's offset splits it into separate loops.".into()),
    };
    // The region's rings wind counterclockwise; keep the authored direction.
    Ok(if ring.is_ccw() == source.is_ccw() {
        ring
    } else {
        ring.reversed()
    })
}

fn open(source: &Contour2, left: f64) -> Result<Contour2, String> {
    let side = if left > 0.0 {
        OffsetSide::Left
    } else {
        OffsetSide::Right
    };
    let slices = source
        .offset_open_with_options(left.abs(), side, OPTIONS)
        .map_err(failed)?;
    let [slice] = <[Contour2; 1]>::try_from(slices).map_err(|slices| {
        if slices.is_empty() {
            "This chain's offset leaves nothing of it."
        } else {
            "This chain's offset splits it into separate pieces."
        }
    })?;
    // Each end of the moved chain is its own end's offset, or part was lost.
    let nominal = |s: f64| {
        source
            .tangent_at(s)
            .map(|tangent| source.point_at(s) + tangent.perp().get() * left)
    };
    let ends = [
        (nominal(0.0).map_err(failed)?, slice.point_at(0.0)),
        (
            nominal(source.length()).map_err(failed)?,
            slice.point_at(slice.length()),
        ),
    ];
    if ends.iter().any(|(want, got)| want.distance(*got) > END_MM) {
        return Err("This chain's offset cuts off one of its ends.".into());
    }
    Ok(slice)
}

fn failed(error: impl std::fmt::Display) -> String {
    format!("Chain offset: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use chipwise_geom::plane2d::Seg2;
    use std::f64::consts::PI;

    fn chain(closed: bool, side: ChainSide, offset: f64) -> GeometryChain {
        GeometryChain {
            closed,
            side: Some(side),
            offset,
            ..Default::default()
        }
    }

    fn moved(profile: &[[f64; 3]], closed: bool, side: ChainSide, offset: f64) -> Contour2 {
        let vertices = super::offset(&chain(closed, side, offset), profile.to_vec()).unwrap();
        Contour2::from_bulges(&vertices, closed, 1e-6).unwrap()
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-5
    }

    /// A 10 by 6 rectangle, counterclockwise or clockwise.
    fn rectangle(ccw: bool) -> Vec<[f64; 3]> {
        let mut corners = vec![[0., 0., 0.], [10., 0., 0.], [10., 6., 0.], [0., 6., 0.]];
        if !ccw {
            corners.reverse();
        }
        corners
    }

    // A rectangle grown by d has area (10+2d)(6+2d) less the corners'
    // squares plus one disc: 60 + 32d + πd². Shrunk by d it is (10-2d)(6-2d).
    #[test]
    fn closed_offsets_move_outward_or_inward_whatever_the_winding() {
        let grown = |d: f64| 60. + 32. * d + PI * d * d;
        let shrunk = |d: f64| (10. - 2. * d) * (6. - 2. * d);
        for ccw in [true, false] {
            let profile = rectangle(ccw);
            for (side, offset, area, min) in [
                (ChainSide::Outside, 1.5, grown(1.5), -1.5),
                (ChainSide::Outside, -1., shrunk(1.), 1.),
                (ChainSide::Inside, 2., shrunk(2.), 2.),
                (ChainSide::Inside, -0.5, grown(0.5), -0.5),
                (ChainSide::On, 1., grown(1.), -1.),
                (ChainSide::On, -2.5, shrunk(2.5), 2.5),
            ] {
                let ring = moved(&profile, true, side, offset);
                assert!(ring.is_closed());
                assert!(near(ring.signed_area().abs(), area), "{side:?} {offset}");
                assert!(near(ring.bounds().min.x, min) && near(ring.bounds().min.y, min));
                assert_eq!(ring.is_ccw(), ccw, "the authored winding is kept");
            }
        }
    }

    // A circle of radius 5 made of two half arcs stays a circle of radius 5 ± d.
    #[test]
    fn closed_arcs_stay_arcs_at_the_offset_radius() {
        let circle = [[5., 0., 1.], [-5., 0., 1.]];
        for (side, offset, radius) in [
            (ChainSide::Inside, 2., 3.),
            (ChainSide::Outside, 0.75, 5.75),
            (ChainSide::On, -4.5, 0.5),
        ] {
            let ring = moved(&circle, true, side, offset);
            assert!(near(ring.signed_area(), PI * radius * radius), "{side:?}");
            assert!(
                ring.segments()
                    .iter()
                    .all(|seg| matches!(seg, Seg2::Arc { .. }))
            );
        }
    }

    // Leftward is +y along +x. Reversing the chain and swapping its side,
    // or negating an offset on it, keeps the same physical guide.
    #[test]
    fn open_offsets_follow_the_direction_and_reverse_with_swapped_sides() {
        let forward = [[0., 0., 0.], [10., 0., 0.]];
        let backward = [[10., 0., 0.], [0., 0., 0.]];
        for (profile, side, offset, y) in [
            (&forward, ChainSide::Inside, 2., 2.),
            (&forward, ChainSide::Outside, 2., -2.),
            (&forward, ChainSide::Outside, -0.5, 0.5),
            (&forward, ChainSide::On, 2., 2.),
            (&forward, ChainSide::On, -3., -3.),
            (&backward, ChainSide::Outside, 2., 2.),
            (&backward, ChainSide::Inside, 2., -2.),
            (&backward, ChainSide::On, -2., 2.),
        ] {
            let path = moved(profile, false, side, offset);
            let [start, end] = [path.point_at(0.), path.point_at(path.length())];
            assert!(near(start.y, y) && near(end.y, y), "{side:?} {offset}");
            assert!(near(start.x, profile[0][0]) && near(end.x, profile[1][0]));
        }
    }

    // A quarter arc of radius 5 about the origin, counterclockwise: its left
    // is toward the centre.
    #[test]
    fn open_arcs_move_toward_or_away_from_their_centre() {
        // A bulge is tan(sweep / 4): tan(π/8) = √2 - 1 for a quarter turn.
        let bulge = std::f64::consts::SQRT_2 - 1.;
        let quarter = [[5., 0., bulge], [0., 5., 0.]];
        for (side, offset, radius) in [
            (ChainSide::Inside, 1., 4.),
            (ChainSide::Outside, 1., 6.),
            (ChainSide::On, -2., 7.),
        ] {
            let path = moved(&quarter, false, side, offset);
            assert!(near(path.length(), radius * PI / 2.), "{side:?}");
            assert!(near(path.point_at(0.).x, radius) && near(path.point_at(0.).y, 0.));
        }
    }

    #[test]
    fn no_offset_or_the_chain_itself_leaves_the_guide_alone() {
        let profile = rectangle(false);
        let plain = GeometryChain {
            closed: true,
            ..Default::default()
        };
        assert_eq!(super::offset(&plain, profile.clone()).unwrap(), profile);
        let on = chain(true, ChainSide::On, 0.);
        assert_eq!(super::offset(&on, profile.clone()).unwrap(), profile);
    }

    #[test]
    fn offsets_that_lose_or_split_the_guide_are_refused() {
        // A 10 by 6 rectangle closes up when shrunk by 3 or more.
        let collapse = super::offset(&chain(true, ChainSide::Inside, 3.5), rectangle(true));
        assert!(collapse.unwrap_err().contains("closes"));
        // Two 6 mm squares joined by a 1 mm neck part when shrunk by 1.
        let dumbbell = [
            [0., 0., 0.],
            [6., 0., 0.],
            [6., 2.5, 0.],
            [10., 2.5, 0.],
            [10., 0., 0.],
            [16., 0., 0.],
            [16., 6., 0.],
            [10., 6., 0.],
            [10., 3.5, 0.],
            [6., 3.5, 0.],
            [6., 6., 0.],
            [0., 6., 0.],
        ];
        let split = super::offset(&chain(true, ChainSide::On, -1.), dumbbell.to_vec());
        assert!(split.unwrap_err().contains("splits"));
        // A hairpin 1 mm wide has no room for a 2 mm offset between its legs.
        let hairpin = [[0., 0., 0.], [10., 0., 0.], [10., 1., 0.], [0., 1., 0.]];
        assert!(super::offset(&chain(false, ChainSide::Inside, 2.), hairpin.to_vec()).is_err());
        // Its outside has room for the whole chain.
        let around = moved(&hairpin, false, ChainSide::Outside, 2.);
        assert!(near(around.point_at(0.).y, -2.) && near(around.point_at(around.length()).y, 3.));
    }
}
