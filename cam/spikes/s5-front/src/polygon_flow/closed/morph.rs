//! Guide closed-pocket bands with either a distance blend or level sets.
//! The exact stock polygons and the normal replay still authorize motion.

use super::*;

mod blend;
pub(in crate::polygon_flow) mod field;

const BISECTIONS: usize = 9;

pub(super) fn long_enough(front: &Paths64, radius: f64) -> bool {
    front.iter().any(|ring| {
        area(ring) > 0.0
            && ring
                .iter()
                .zip(ring.iter().cycle().skip(1))
                .map(|(&a, &b)| distance(mm(a), mm(b)))
                .sum::<f64>()
                >= 6.0 * radius
    })
}

pub(super) fn last_bands(flow: &Flow<'_>, cleared: &Paths64, step: f64) -> bool {
    let finishing_reach = offset(
        cleared,
        2.0 * step - flow.level.tool_radius,
        EndType::Polygon,
    );
    !outside(&flow.domain, &finishing_reach)
}

pub(super) fn cut(
    flow: &mut Flow<'_>,
    cleared: &mut Paths64,
    position: &mut Point64,
    step: f64,
    method: PocketMorph,
    budget: usize,
) -> usize {
    let radius = flow.level.tool_radius;
    let rail = offset(&flow.domain, -radius / 4.0, EndType::Polygon);
    if rail.is_empty() {
        return 0;
    }
    let keep_rings = convex_pocket(&flow.domain);
    let mut harmonic = Harmonic::default();
    let mut bands = 0;
    while bands < budget && !last_bands(flow, cleared, step) {
        let (primary, smaller) = {
            let trial = indexed_trial(flow, cleared, *position);
            match method {
                PocketMorph::Harmonic => {
                    let centres = offset(cleared, -radius, EndType::Polygon);
                    let pitch = (step / 4.0).min(radius / 12.0);
                    harmonic.refresh(&flow.domain, &centres, pitch);
                    let Some(field) = &harmonic.field else {
                        break;
                    };
                    let mut high = 1.0;
                    if let Some(pending) = harmonic.pending {
                        if guide_paths(&trial, &rail, field.rings(pending)).is_empty() {
                            harmonic.level = pending;
                            harmonic.pending = None;
                        } else {
                            high = pending;
                        }
                    }
                    offers(&trial, &rail, harmonic.level, high, |level| {
                        field.rings(level)
                    })
                }
                PocketMorph::Blend => offers(&trial, &rail, 0.0, step, |advance| {
                    blend::rings(&flow.domain, cleared, radius, step, advance)
                }),
                PocketMorph::H2 => unreachable!("h2 uses remaining-stock offsets"),
            }
        };
        let Some(primary) = primary else {
            break;
        };
        let advance = |level| {
            if method == PocketMorph::Blend {
                level
            } else {
                step
            }
        };
        let mut accepted = None;
        for offer in std::iter::once(&primary).chain(smaller.as_ref()) {
            let mut committed = 0;
            for ring in offer.paths.iter().take(budget - bands) {
                if cut_ring(flow, cleared, position, ring, advance(offer.level), false) {
                    committed += 1;
                }
            }
            if committed > 0 {
                accepted = Some((offer.level, committed, committed == offer.paths.len()));
                break;
            }
        }
        // A convex front can still use the connected clipped rings. For a
        // divided front, retain a useful stretch and revisit its level.
        if accepted.is_none()
            && !keep_rings
            && primary
                .paths
                .iter()
                .any(|ring| cut_ring(flow, cleared, position, ring, advance(primary.level), true))
        {
            accepted = Some((primary.level, 1, false));
        }
        let Some((level, committed, complete)) = accepted else {
            break;
        };
        if complete {
            harmonic.level = level;
            harmonic.pending = None;
        } else {
            harmonic.pending = Some(level);
        }
        bands += committed;
    }
    bands
}

#[derive(Default)]
struct Harmonic {
    field: Option<field::Field>,
    topology: Option<Vec<usize>>,
    level: f64,
    pending: Option<f64>,
}

impl Harmonic {
    fn refresh(&mut self, wall: &Paths64, centres: &Paths64, pitch: f64) {
        let stock = difference_64(wall, centres, FillRule::NonZero);
        let mut topology: Vec<_> = pocket::components(&stock)
            .iter()
            .filter(|part| area_paths(part) > (SAG * GRID).powi(2))
            .map(|part| {
                part.iter()
                    .skip(1)
                    .filter(|hole| area(hole).abs() > (SAG * GRID).powi(2))
                    .count()
            })
            .collect();
        topology.sort_unstable();
        if self.topology.as_ref() != Some(&topology) {
            self.field = field::Field::new(wall, centres, pitch);
            self.topology = Some(topology);
            self.level = 0.0;
            self.pending = None;
        }
    }
}

fn indexed_trial<'a>(flow: &'a Flow<'a>, cleared: &Paths64, position: Point64) -> Trial<'a> {
    let free = offset(
        cleared,
        -flow.level.tool_radius - WALL_MARGIN,
        EndType::Polygon,
    );
    Trial {
        flow,
        available: Region::indexed(&free),
        domain: Region::indexed(&flow.domain),
        live: Region::indexed(&flow.live),
        position,
    }
}

struct Offer {
    level: f64,
    paths: Paths64,
}

fn offers(
    trial: &Trial<'_>,
    rail: &Paths64,
    low: f64,
    high: f64,
    guide: impl Fn(f64) -> Paths64,
) -> (Option<Offer>, Option<Offer>) {
    let primary = bisect(trial, rail, low, high, &guide, false);
    let smaller = primary.as_ref().and_then(|offer| {
        if offer.paths.iter().all(|path| trial.fits(path)) {
            return None;
        }
        bisect(trial, rail, low, offer.level, &guide, true)
    });
    (primary, smaller)
}

fn guide_paths(trial: &Trial<'_>, rail: &Paths64, guide: Paths64) -> Paths64 {
    let envelope = intersect_64(&guide, rail, FillRule::NonZero);
    rounded_ring_paths(&envelope, 0.0)
        .filter(|path| trial.active(path))
        .collect()
}

fn bisect(
    trial: &Trial<'_>,
    rail: &Paths64,
    mut low: f64,
    mut high: f64,
    guide: impl Fn(f64) -> Paths64,
    whole: bool,
) -> Option<Offer> {
    let mut best = None;
    for i in 0..=BISECTIONS {
        let level = if i == 0 { high } else { (low + high) / 2.0 };
        let mut paths = guide_paths(trial, rail, guide(level));
        if paths.is_empty() {
            // The lower contours may already be inside the swept footprint.
            // The upper endpoint of a harmonic field can also be untraceable.
            if i == 0 {
                continue;
            }
            low = level;
        } else if paths
            .iter()
            .all(|path| meets_aim(trial, path) && (!whole || trial.fits(path)))
        {
            paths.sort_by(|a, b| {
                distance(mm(a[0]), mm(trial.position))
                    .total_cmp(&distance(mm(b[0]), mm(trial.position)))
            });
            if i == 0 {
                return Some(Offer { level, paths });
            }
            low = level;
            best = Some(Offer { level, paths });
        } else {
            high = level;
        }
    }
    best
}

/// Length-weight the engagement of removing chords. Air around a wall
/// cannot hide an overloaded lobe in the percentile used to space bands.
fn meets_aim(trial: &Trial<'_>, path: &Path64) -> bool {
    let flow = trial.flow;
    let aim = (flow.level.max_engagement_rad * flow.directions.len() as f64 / (TAU / 2.0)).floor()
        as usize;
    let mut total = 0.0;
    let mut over_aim = 0.0;
    for edge in path.windows(2) {
        let load =
            edge_contact(&trial.live, &flow.directions, edge, flow.level.tool_radius).total();
        if load > 0 {
            let length = distance(mm(edge[0]), mm(edge[1]));
            total += length;
            if load > aim {
                over_aim += length;
            }
        }
    }
    total > 0.0 && over_aim <= 0.05 * total
}

fn cut_ring(
    flow: &mut Flow<'_>,
    cleared: &mut Paths64,
    position: &mut Point64,
    ring: &Path64,
    advance: f64,
    split: bool,
) -> bool {
    let radius = flow.level.tool_radius;
    let path = {
        let trial = indexed_trial(flow, cleared, *position);
        if split {
            remainder::choose(
                &trial,
                &flow.live,
                std::slice::from_ref(ring),
                advance,
                None,
                radius,
                false,
            )
        } else {
            trial
                .trim_air(ring, advance)
                .or_else(|| trial.enter(ring.clone(), advance))
                .and_then(|path| {
                    let compact = ramer_douglas_peucker(&path, MIN_CHORD * GRID / 20.0);
                    [compact, path]
                        .into_iter()
                        .find(|path| remainder::certified(&trial, path))
                })
        }
    };
    let Some(path) = path else {
        return false;
    };
    if !flow.commit_polyline(path, &[], false, false, 0, 0) {
        return false;
    }
    let pass = flow.passes.last_mut().unwrap();
    pass.pocket_shortcut = true;
    let committed = pass.points.iter().copied().map(scaled).collect();
    *cleared = union_64(cleared, &sweep(&committed, radius), FillRule::NonZero);
    *position = scaled(*pass.points.last().unwrap());
    true
}
