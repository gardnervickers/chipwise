//! An equal-level floor may end inside a previously opened cavity.
//! Cover each part of the footprint by an exact swath or by strict
//! clearance over the *whole* corresponding height of the cutter.

use super::*;

#[derive(Clone, Copy)]
pub(super) struct Column {
    axis: usize,
    bounds: Bounds,
}

impl Floor<'_> {
    /// A level link may depart after an axial lift. An exact earlier
    /// endpoint proposes a lower plane, never a permission to travel.
    /// Prove the entire lateral sweep there and independently clear the
    /// cap above it. With one constant-radius cylinder, the raised
    /// interior is a subset of the lower interior plus this closed cap.
    /// The caller checks every noncutting layer at the actual height.
    pub(super) fn raised(&self, cutter: Band, budget: &mut Budget<'_>) -> Result<bool, Stop> {
        let Plane::Coordinate(i, j, k) = self.plane else {
            return Ok(false);
        };
        let s = self.stroke;
        let axis = s.from.axis;
        if axis[k].abs() != 1. {
            return Ok(false);
        }
        let mut level = None;
        self.stock.search(
            Bounds::point(s.from.tip),
            budget,
            true,
            &mut |prior, budget| {
                if !prior.cutting
                    || prior.from.axis != axis
                    || prior.profile.digest != s.profile.digest
                    || !exact(prior)
                    || prior.from.tip[k] != prior.end[k]
                {
                    return Ok(false);
                }
                budget.charge(prior.profile.bands.len() + 1)?;
                if prior.profile.bands != s.profile.bands {
                    return Ok(false);
                }
                let p = prior.end;
                let h = (s.from.tip[k] - p[k]) * axis[k];
                if h > 0.
                    && h.next_up() < cutter.high
                    && p[i] == s.from.tip[i]
                    && p[j] == s.from.tip[j]
                {
                    level = Some(p[k]);
                    return Ok(true);
                }
                Ok(false)
            },
        )?;
        let Some(z) = level else { return Ok(false) };
        let mut lower = s.clone();
        lower.from.tip[k] = z;
        lower.end[k] = z;
        let Some(mut cap) = self
            .bottom
            .bounds(cutter, 0.)
            .intersection(self.stock.bounds())
        else {
            return Ok(false);
        };
        // Include the seam on both signs of the tool axis.
        if axis[k] > 0. {
            cap.min[k] = cap.min[k].max((z + cutter.high).next_down());
        } else {
            cap.max[k] = cap.max[k].min((z - cutter.high).next_up());
        }
        if cap.min[k] <= cap.max[k] {
            let check = Travel {
                stock: self.stock,
                stroke: s,
                chord: self.bottom,
                band: cutter,
                gap: 0.,
            };
            if check.cover(cap, 0, budget)? != Clearance::Clear {
                return Ok(false);
            }
        }
        let bottom = lower.chord()?;
        let mut layer = Floor {
            stock: self.stock,
            stroke: &lower,
            bottom,
            caps: [false; 2],
            band: self.band,
            gap: 0.,
            plane: self.plane,
        };
        let before = budget.stats().bytes;
        let footprint = bottom.bounds(self.band, 0.);
        let result = layer.evaluate(footprint, cutter, FloorQuery::Lifted, budget);
        budget.release(budget.stats().bytes - before);
        result
    }

    pub(super) fn mixed(
        &self,
        footprint: Bounds,
        cutter: Band,
        swaths: &mut [Swath],
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        // A transverse box lifts by replacing just one coordinate only
        // when the commanded direction is an exact coordinate axis.
        let Plane::Coordinate(_, _, axis) = self.plane else {
            return Ok(false);
        };
        // For descent, bottom covers the final cutter. The caller checks
        // the cap swept above this volume and the entire body separately.
        let Some(bounds) = self
            .bottom
            .bounds(cutter, 0.)
            .intersection(self.stock.bounds())
        else {
            return Ok(true);
        };
        let (work, bytes) = budget.remaining();
        // Preserve room for the ordinary travel check when the combined
        // proof fails. Charge all work and scratch even on a miss.
        let mut probe = Budget::new(work / 2, bytes, budget.canceled);
        let mut trial = Budget::new(work / 3, bytes, budget.canceled);
        let fast = strict::Cover::gather(self.stock, bounds, &mut trial).and_then(|mut cover| {
            cover.column(
                self.bottom,
                cutter,
                0.,
                bounds,
                &mut trial,
                &mut |mut cell, budget| {
                    // The coordinate normal makes this the exact transverse
                    // projection. Preserve the full padded disc thickness.
                    cell.min[axis] = footprint.min[axis];
                    cell.max[axis] = footprint.max[axis];
                    self.one_cell(cell, swaths, budget)
                },
            )
        });
        let spent = trial.stats();
        probe.charge(spent.work)?;
        probe.reserve(spent.peak_bytes)?;
        probe.release(spent.peak_bytes);
        // The compact subset can omit a useful stroke. Leave at least
        // one third of this probe for full-history checks on a miss.
        let result = match fast {
            Ok(true) => Ok(true),
            Ok(false) | Err(Stop::Unknown(_)) => self.cover(
                footprint,
                0,
                swaths,
                Some(Column { axis, bounds }),
                &mut probe,
            ),
            Err(stop) => Err(stop),
        };
        let stats = probe.stats();
        budget.charge(stats.work)?;
        budget.reserve(stats.peak_bytes)?;
        budget.release(stats.peak_bytes);
        match result {
            Err(Stop::Unknown(_)) => Ok(false),
            other => other,
        }
    }
}

impl Column {
    pub(super) fn clear(
        self,
        stock: &Prefix,
        mut region: Bounds,
        depth: u8,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        // Interleave column checks with transverse subdivision. Try the
        // first after two splits in each transverse direction on a disc.
        if depth < 4 || depth % 3 != 1 {
            return Ok(false);
        }
        region.min[self.axis] = self.bounds.min[self.axis];
        region.max[self.axis] = self.bounds.max[self.axis];
        self.empty(stock, region, 0, budget)
    }

    fn empty(
        self,
        stock: &Prefix,
        region: Bounds,
        depth: u8,
        budget: &mut Budget<'_>,
    ) -> Result<bool, Stop> {
        if stock.classify(region, budget)? == Class::Air {
            return Ok(true);
        }
        let k = self.axis;
        let mid = region.min[k].midpoint(region.max[k]);
        if depth >= 10 || mid <= region.min[k] || mid >= region.max[k] {
            return Ok(false);
        }
        // Both closed subcolumns include the split plane. An unresolved
        // seam cannot be hidden between adjacent cuts.
        let mut lower = region;
        let mut upper = region;
        lower.max[k] = mid;
        upper.min[k] = mid;
        Ok(self.empty(stock, lower, depth + 1, budget)?
            && self.empty(stock, upper, depth + 1, budget)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock::{
        StockShape,
        planning::{ProfileSlab, SlabRadius},
        seed,
    };

    fn cylinder(radius: f64, length: f64) -> Profile {
        Profile::from_slabs(
            &[ProfileSlab {
                z: [0., length],
                radius: SlabRadius::Linear {
                    low: radius,
                    high: radius,
                },
                component: Component::Cutter,
            }],
            0.,
        )
        .unwrap()
    }

    fn work() -> Budget<'static> {
        Budget::new(2_000_000, 8 << 20, &|| false)
    }

    const POLICY: Policy = Policy {
        cutter_gap: 0.,
        body_gap: 0.05,
        allow_retrace: false,
    };

    fn across() -> Stroke {
        Stroke {
            from: Pose {
                tip: [-0.75, 0., 0.],
                axis: [0., 1., 0.],
            },
            end: [0.75, 0., 0.],
            cutting: false,
            profile: cylinder(1.5, 3.).with_domain([8; 32]),
            error: 0.,
        }
    }

    // The Y floor cutter covers Z in (−0.1, 2.9) but only above
    // Y = 0. A transverse X cutter clears all material below that
    // strip, across the full height of the stock if the pass reaches it.
    fn pocket(radius: f64, reach: f64) -> Prefix {
        let mut stock = seed::shape(StockShape::Box {
            min: [-4.; 3],
            max: [4., 2., 4.],
        })
        .unwrap();
        let side = Stroke {
            from: Pose {
                tip: [-3., 0., -1.],
                axis: [1., 0., 0.],
            },
            end: [-3., reach, -1.],
            profile: cylinder(radius, 6.),
            error: 0.,
            cutting: true,
        };
        stock.push(side, &mut work()).unwrap();
        let mut floor = across();
        floor.cutting = true;
        floor.from.tip = [-3., 0., 1.4];
        floor.end = [3., 0., 1.4];
        stock.push(floor, &mut work()).unwrap();
        stock
    }

    #[test]
    fn a_floor_can_end_in_a_transverse_slot() {
        let stock = pocket(1.1, 2.);
        let feed = across();
        let mut landing = feed.clone();
        landing.from.tip = [0.75, 3., 0.];
        assert!(stock.level_feed(&feed, POLICY, &mut work()).unwrap());
        assert!(stock.landing(&landing, POLICY, &mut work()).unwrap());
        let gap = Policy {
            cutter_gap: 1e-6,
            ..POLICY
        };
        assert!(!stock.level_feed(&feed, gap, &mut work()).unwrap());
        assert!(!stock.landing(&landing, gap, &mut work()).unwrap());
        assert_ne!(
            stock.check(&feed, gap, &mut work()).unwrap(),
            Clearance::Clear
        );
    }

    #[test]
    fn hypothetical_lower_strip_cannot_borrow_a_transverse_slot() {
        let mut stock = pocket(1.1, 2.);
        let mut feed = across();
        let mut approach = feed.clone();
        approach.cutting = true;
        approach.from.tip[0] = -1.;
        approach.end = feed.from.tip;
        stock.push(approach, &mut work()).unwrap();
        // At the commanded plane the independent volume check can use
        // the slot. At a lift the lower disk needs its own swath cover.
        assert!(stock.level_feed(&feed, POLICY, &mut work()).unwrap());
        feed.from.tip[1] += 0.25;
        feed.end[1] += 0.25;
        assert!(!stock.level_feed(&feed, POLICY, &mut work()).unwrap());
    }

    #[test]
    fn omission_from_the_compact_subset_preserves_the_full_history_check() {
        // Four swaths fit, but the remaining scratch cannot fit two
        // candidate layers. A miss must retain an independent fallback.
        let mut small = Budget::new(2_000_000, 384, &|| false);
        assert!(
            pocket(1.1, 2.)
                .level_feed(&across(), POLICY, &mut small)
                .unwrap()
        );
        assert_eq!(small.stats().bytes, 0);
        assert!(
            !pocket(0.899, 2.)
                .level_feed(&across(), POLICY, &mut small)
                .unwrap()
        );
        assert_eq!(small.stats().bytes, 0);
        assert!(small.stats().peak_bytes <= 384);
    }

    #[test]
    fn neither_a_thin_web_nor_a_roof_is_a_mixed_clearance() {
        let feed = across();
        let mut landing = feed.clone();
        landing.from.tip = [0.75, 3., 0.];
        for (stock, witness) in [
            (pocket(0.899, 2.), [0., 1., -0.1005]),
            (pocket(1.1, 0.8), [0., 1.95, -1.]),
        ] {
            assert_eq!(
                stock.classify(Bounds::point(witness), &mut work()).unwrap(),
                Class::Solid
            );
            assert!(!stock.level_feed(&feed, POLICY, &mut work()).unwrap());
            assert!(!stock.landing(&landing, POLICY, &mut work()).unwrap());
        }
    }

    // Sweep two rails and end a third short cut at the departure pose.
    // The free side of the departure disk is exactly tangent to the wall.
    // Only its lower mate accounts for this disk. The rails, not the
    // departure pose, must account for the middle of the feed.
    fn rails(reverse: bool, offset: f64, roof: f64) -> (Prefix, Stroke) {
        let map = |[x, y, z]: Point| if reverse { [-z, x, y] } else { [x, y, z] };
        let axis = map([0., 0., 1.]);
        let z = if reverse { -0.25 } else { 0. };
        let mut stock = seed::shape(StockShape::Box {
            min: if reverse {
                [-roof, -4., -4.]
            } else {
                [-4., -4., -1.]
            },
            max: if reverse {
                [1., 4., 4.]
            } else {
                [4., 4., roof]
            },
        })
        .unwrap();
        let feed = Stroke {
            from: Pose {
                tip: map([0., -1.8, 0.5]),
                axis,
            },
            end: map([0., 1.8, 0.5]),
            profile: cylinder(1., 3.).with_domain([9; 32]),
            error: 0.,
            cutting: false,
        };
        for (x, a, b) in [(-offset, -1.8, 2.4), (offset, -1.8, 2.4), (0., -1.4, -1.8)] {
            let cut = Stroke {
                from: Pose {
                    tip: map([x, a, z]),
                    axis,
                },
                end: map([x, b, z]),
                cutting: true,
                ..feed.clone()
            };
            stock.push(cut, &mut work()).unwrap();
        }
        (stock, feed)
    }

    #[test]
    fn lifted_feed_needs_the_complete_lower_strip_and_exact_assembly() {
        for reverse in [false, true] {
            let (stock, feed) = rails(reverse, 0.65, 2.);
            let mut budget = Budget::new(32_768, 64 << 10, &|| false);
            assert!(stock.level_feed(&feed, POLICY, &mut budget).unwrap());
            assert_eq!(budget.stats().bytes, 0);
            assert!(
                !stock
                    .level_feed(
                        &feed,
                        Policy {
                            cutter_gap: 1e-9,
                            ..POLICY
                        },
                        &mut work()
                    )
                    .unwrap()
            );
            // The zero-gap relation must not turn into a rapid approval.
            assert!(!matches!(
                stock.check(&feed, POLICY, &mut work()),
                Ok(Clearance::Clear | Clearance::Retrace)
            ));
            let (web, _) = rails(reverse, 1.01, 2.);
            let point = if reverse { [-1., 0., 0.] } else { [0., 0., 1.] };
            assert_eq!(
                web.classify(Bounds::point(point), &mut work()).unwrap(),
                Class::Solid
            );
            assert!(!web.level_feed(&feed, POLICY, &mut work()).unwrap());
            assert!(matches!(
                web.check(&feed, POLICY, &mut work()),
                Ok(Clearance::Contact {
                    component: Component::Cutter,
                    ..
                })
            ));
        }
        let (stock, feed) = rails(false, 0.65, 2.);
        let mut wall = feed.clone();
        wall.from.tip[1] -= 1e-5;
        assert_eq!(
            stock
                .classify(Bounds::point([0., -2.800005, 1.]), &mut work())
                .unwrap(),
            Class::Solid
        );
        let mut axial = feed.clone();
        axial.end[2] = axial.end[2].next_up();
        for bad in [
            wall,
            axial,
            Stroke {
                error: 1e-10,
                ..feed.clone()
            },
            Stroke {
                profile: feed.profile.clone().with_domain([1; 32]),
                ..feed.clone()
            },
            Stroke {
                profile: feed.profile.clone().with_gauge(110.).unwrap(),
                ..feed.clone()
            },
            Stroke {
                profile: feed.profile.clone().with_angle(1e-8).unwrap(),
                ..feed.clone()
            },
        ] {
            assert!(!stock.level_feed(&bad, POLICY, &mut work()).unwrap());
        }
        assert!(matches!(
            stock.level_feed(&feed, POLICY, &mut Budget::new(8, 32 << 10, &|| false)),
            Err(Stop::Unknown(Reason::Work))
        ));
        assert!(stock.level_feed(&feed, POLICY, &mut work()).unwrap());
    }

    #[test]
    fn lifted_feed_checks_the_top_seam_in_the_actual_stock() {
        let (mut stock, feed) = rails(false, 0.65, 3.1);
        assert_eq!(
            stock
                .classify(Bounds::point([0., 0., 3.05]), &mut work())
                .unwrap(),
            Class::Solid
        );
        assert!(!stock.level_feed(&feed, POLICY, &mut work()).unwrap());
        // A wider previous cutter must strictly overlap the entire cap.
        let face = |z| Stroke {
            from: Pose {
                tip: [0., -3., z],
                axis: [0., 0., 1.],
            },
            end: [0., 3., z],
            profile: cylinder(2., 2.),
            cutting: true,
            error: 0.,
        };
        let mut seam = stock.clone();
        seam.push(face(3.0001), &mut work()).unwrap();
        assert_eq!(
            seam.classify(Bounds::point([0., 0., 3.00005]), &mut work())
                .unwrap(),
            Class::Solid
        );
        assert!(!seam.level_feed(&feed, POLICY, &mut work()).unwrap());
        stock.push(face(2.9), &mut work()).unwrap();
        assert!(stock.level_feed(&feed, POLICY, &mut work()).unwrap());
    }

    #[test]
    fn a_broad_early_opening_can_clear_the_shank_among_many_narrow_cuts() {
        let mut stroke = across();
        stroke.cutting = true;
        stroke.from.tip = [-0.1, 0., 0.];
        stroke.end = [0.1, 0., 0.];
        let layer = |z, component| ProfileSlab {
            z,
            component,
            radius: SlabRadius::Linear { low: 1., high: 1. },
        };
        stroke.profile = Profile::from_slabs(
            &[
                layer([0., 0.3], Component::Cutter),
                layer([0.3, 3.], Component::Shank),
            ],
            0.,
        )
        .unwrap();
        let crowded = |radius| {
            let mut stock = seed::shape(StockShape::Box {
                min: [-4.; 3],
                max: [4., 2., 4.],
            })
            .unwrap();
            let mut cut = stroke.clone();
            cut.profile = cylinder(radius, 3.);
            stock.push(cut.clone(), &mut work()).unwrap();
            cut.profile = cylinder(0.1, 3.);
            for _ in 0..1024 {
                stock.push(cut.clone(), &mut work()).unwrap();
            }
            stock
        };
        let tight = || Budget::new(512, 64 << 10, &|| false);
        assert_eq!(
            crowded(2.).check(&stroke, POLICY, &mut tight()).unwrap(),
            Clearance::Clear
        );
        let narrow = crowded(0.3);
        assert!(matches!(
            narrow.check(&stroke, POLICY, &mut tight()),
            Err(Stop::Unknown(Reason::Work))
        ));
        assert!(matches!(
            narrow.check(&stroke, POLICY, &mut work()),
            Ok(Clearance::Contact {
                component: Component::Shank,
                ..
            })
        ));
    }
}
