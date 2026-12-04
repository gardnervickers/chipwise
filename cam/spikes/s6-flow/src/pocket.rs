use super::*;
use std::collections::BinaryHeap;

#[derive(Clone, Serialize)]
pub struct Helix {
    pub before_pass: usize,
    pub centre: Point,
    pub inscribed_radius_mm: f64,
    pub orbit_radius_mm: f64,
    /// One counterclockwise turn with the first point repeated at the end.
    pub orbit: Vec<Point>,
}

#[derive(Serialize)]
pub struct Gap {
    pub reason: &'static str,
    pub area_mm2: f64,
    /// Closed XY rings in the level chart. Opposite winding denotes holes.
    pub polylines: Vec<Vec<Point>>,
}

impl Gap {
    pub(super) fn new(reason: &'static str, paths: &Paths64) -> Self {
        Self {
            reason,
            area_mm2: area_paths(paths) / GRID.powi(2),
            polylines: paths
                .iter()
                .map(|p| p.iter().copied().map(mm).collect())
                .collect(),
        }
    }

    pub(super) fn no_helix(component: &Paths64) -> Self {
        Self::new("no_legal_helix_in_centre_domain", component)
    }

    pub(super) fn uncut_pocket(stock: &Paths64) -> Self {
        Self::new("bounded_pocket_front_stalled", stock)
    }
}

pub(super) fn components(paths: &Paths64) -> Vec<Paths64> {
    let mut tree = PolyTree64::new();
    boolean_op_tree_64(
        ClipType::Union,
        FillRule::NonZero,
        paths,
        &Vec::new(),
        &mut tree,
    );
    tree.nodes
        .iter()
        .enumerate()
        .skip(1)
        .filter(|&(index, _)| !tree.is_hole(index))
        .map(|(_, node)| {
            std::iter::once(node.polygon().clone())
                .chain(
                    node.children()
                        .iter()
                        .map(|&child| tree.nodes[child].polygon().clone()),
                )
                .collect()
        })
        .collect()
}

pub(super) fn divide(domain: &Paths64, blank: &Paths64, radius: f64) -> (Paths64, Vec<Paths64>) {
    let blocked = offset(blank, radius + WALL_MARGIN, EndType::Polygon);
    let mut open = Vec::new();
    let mut closed = Vec::new();
    for component in components(domain) {
        let air = difference_64(&component, &blocked, FillRule::NonZero);
        if area_paths(&air) > (SAG * GRID).powi(2) {
            open.extend(component);
        } else {
            closed.push(component);
        }
    }
    // Keep the incoming rings, including their seams, when there is no pocket.
    if closed.is_empty() {
        open.clone_from(domain);
    }
    (open, closed)
}

fn nominal_reach(section: &Section, radius: f64) -> Paths64 {
    offset(
        &rings(&section.centre_domain_polylines),
        radius + SAG,
        EndType::Polygon,
    )
}

/// Report the wall skin between the nominal and inset cutter reach.
pub(super) fn clearance_margin(
    section: &Section,
    remaining: &Paths64,
    inset_reach: &Paths64,
    radius: f64,
) -> Vec<Gap> {
    let nominal = intersect_64(remaining, &nominal_reach(section, radius), FillRule::NonZero);
    let margin = difference_64(&nominal, inset_reach, FillRule::NonZero);
    components(&margin)
        .into_iter()
        .filter(|part| area_paths(part) > (SAG * GRID).powi(2))
        .map(|part| Gap::new("centre_clearance_margin", &part))
        .collect()
}

pub(super) fn unreachable(section: &Section, radius: f64, inset: &Paths64) -> Vec<Gap> {
    let target = rings(&section.removable_polylines);
    let domain = rings(&section.centre_domain_polylines);
    let reach = nominal_reach(section, radius);
    let skipped = difference_64(&target, &reach, FillRule::NonZero);
    let mut gaps: Vec<_> = components(&skipped)
        .into_iter()
        // Ignore polygon-sag scallops within the section approximation.
        .filter(|part| area_paths(part) > (radius * SAG * GRID.powi(2)))
        .map(|part| Gap::new("outside_tool_reach", &part))
        .collect();
    for component in components(&domain) {
        if intersect_64(&component, inset, FillRule::NonZero).is_empty() {
            gaps.push(Gap::no_helix(&component));
        }
    }
    gaps
}

#[derive(Clone, Copy)]
struct Cell {
    centre: Point,
    half: f64,
    clearance: f64,
}

impl Cell {
    fn ceiling(self) -> f64 {
        self.clearance + self.half * 2.0_f64.sqrt()
    }
}

impl PartialEq for Cell {
    fn eq(&self, other: &Self) -> bool {
        self.ceiling().total_cmp(&other.ceiling()).is_eq()
    }
}

impl Eq for Cell {}

impl PartialOrd for Cell {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Cell {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.ceiling().total_cmp(&other.ceiling())
    }
}

/// The signed boundary distance is 1-Lipschitz. A square's half diagonal
/// bounds its best possible improvement over the centre sample.
fn inscribed_circle(component: &Paths64) -> Cell {
    let region = Region::new(component);
    let [x0, y0, x1, y1] = region.0[0].1.map(|v| v as f64 / GRID);
    let edges: Vec<_> = component
        .iter()
        .flat_map(|path| {
            path.iter()
                .copied()
                .zip(path.iter().copied().cycle().skip(1))
                .filter(|(a, b)| a != b)
                .map(|(a, b)| (mm(a), mm(b)))
        })
        .collect();
    let cell = |centre, half| {
        let distance = edges
            .iter()
            .map(|&(a, b)| near_segment(centre, a, b))
            .fold(f64::INFINITY, f64::min);
        let clearance = if region.contains(centre) {
            distance
        } else {
            -distance
        };
        Cell {
            centre,
            half,
            clearance,
        }
    };
    let mut best = cell(
        [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
        (x1 - x0).max(y1 - y0) / 2.0,
    );
    let mut pending = BinaryHeap::from([best]);
    while let Some(parent) = pending.pop() {
        if parent.ceiling() <= best.clearance + SAG {
            break;
        }
        let half = parent.half / 2.0;
        for dx in [-half, half] {
            for dy in [-half, half] {
                let child = cell([parent.centre[0] + dx, parent.centre[1] + dy], half);
                if child.clearance > best.clearance {
                    best = child;
                }
                if child.ceiling() > best.clearance + SAG {
                    pending.push(child);
                }
            }
        }
    }
    best
}

pub(super) fn helix(component: &Paths64, tool_radius: f64, before_pass: usize) -> Option<Helix> {
    fitted_helix(component, tool_radius, before_pass, SAG, 4.0 * SAG)
}

pub(super) fn slot_helix(component: &Paths64, tool_radius: f64, before_pass: usize) -> Option<Helix> {
    // A narrow chart still has room for a tighter bore if its circular
    // chords resolve at the post's 0.0001 mm increment.
    fitted_helix(component, tool_radius, before_pass, SAG / 16.0, 0.002)
}

fn fitted_helix(
    component: &Paths64,
    tool_radius: f64,
    before_pass: usize,
    sag: f64,
    min_radius: f64,
) -> Option<Helix> {
    let best = inscribed_circle(component);
    let radius = (best.clearance - sag).min(tool_radius / 2.0);
    if radius < min_radius {
        return None;
    }
    let chord_angle = 2.0 * (1.0 - sag / radius).acos();
    let count = (TAU / chord_angle).ceil().max(12.0) as usize;
    let mut orbit: Vec<_> = (0..count)
        .map(|i| {
            let (sin, cos) = (TAU * i as f64 / count as f64).sin_cos();
            mm(scaled([
                best.centre[0] + radius * cos,
                best.centre[1] + radius * sin,
            ]))
        })
        .collect();
    orbit.push(orbit[0]);
    Some(Helix {
        before_pass,
        centre: best.centre,
        inscribed_radius_mm: best.clearance,
        orbit_radius_mm: radius,
        orbit,
    })
}

/// Offset the actual cleared footprint and retain only rail stretches that
/// meet the load target. Advance is bisected when the current front pinches.
pub(super) fn grow_open_wall(
    flow: &mut Flow<'_>,
    mut cleared: Paths64,
    mut position: Point64,
    step: f64,
) -> Result<usize, String> {
    let radius = flow.level.tool_radius;
    let limit = (1.22 * flow.level.max_engagement_rad * flow.directions.len() as f64 / (TAU / 2.0))
        .floor() as usize;
    let domain = Region::new(&flow.domain);
    let min_advance = 4.0 * SAG;
    for band in 0..256 {
        let mut advance = step;
        let mut offers = Vec::new();
        let mut best_score = 0.0;
        let mut selected_advance = 0.0;
        let live = Region::new(&flow.live);
        let free_centres = offset(&cleared, -radius - WALL_MARGIN, EndType::Polygon);
        let available = Region::new(&free_centres);
        while advance >= min_advance {
            let trial = PocketPass {
                flow,
                available: &available,
                domain: &domain,
                live: &live,
                limit,
                position,
            };
            let front = offset(&cleared, advance - radius, EndType::Polygon);
            let envelope = intersect_64(&front, &flow.domain, FillRule::NonZero);
            let mut cuts = Vec::new();
            let mut requested_length = 0.0;
            for path in envelope {
                let mut path = simplify_path(&path, SAG * GRID / 2.0, true);
                if path.len() < 3 {
                    continue;
                }
                path.push(path[0]);
                let mut path = sampled(&path);
                remove_short_chords(&mut path);
                for stretch in active_stretches(&path, &live, &flow.directions, radius) {
                    requested_length += length(&stretch);
                    let stretch = if advance >= step / 4.0 {
                        super::open_bay::trim_close_ends(stretch, flow, step)
                    } else {
                        // A pinched front cannot advance a quarter stepover.
                        // Preserve its lead and bounded remainder together.
                        stretch
                    };
                    for piece in trial.split(stretch) {
                        if let Some(cut) = trial.approach(piece)
                            && open_climb(flow, &live, &cut)
                        {
                            cuts.push(cut);
                        }
                    }
                }
            }
            let offered_length = cuts.iter().map(length).sum::<f64>();
            // Compare complete offsets before preferring short fragments of
            // an overloaded band. Each extra approach has a linking cost.
            let score = advance * offered_length / (1.0 + cuts.len() as f64);
            if score > best_score {
                best_score = score;
                selected_advance = advance;
            }
            if !cuts.is_empty() {
                offers.push((score, cuts));
                if offered_length >= 0.85 * requested_length {
                    break;
                }
            }
            if selected_advance > 2.0 * advance {
                break;
            }
            advance /= 2.0;
        }
        offers.sort_by(|a, b| b.0.total_cmp(&a.0));
        let committed = offers
            .into_iter()
            .any(|(_, cuts)| commit_band(flow, &mut cleared, &mut position, cuts));
        if !committed {
            return Ok(band);
        }
    }
    Err("pocket reached the band limit".into())
}

fn commit_band(
    flow: &mut Flow<'_>,
    cleared: &mut Paths64,
    position: &mut Point64,
    mut cuts: Paths64,
) -> bool {
    let radius = flow.level.tool_radius;
    cuts.sort_by(|a, b| {
        distance(mm(*position), mm(a[0])).total_cmp(&distance(mm(*position), mm(b[0])))
    });
    let mut advanced = false;
    for cut in cuts {
        let live = Region::new(&flow.live);
        if !open_climb(flow, &live, &cut) {
            continue;
        }
        if flow.commit_pass(cut, false, false) {
            let pass = flow.passes.last().unwrap();
            let committed = pass.points.iter().copied().map(scaled).collect::<Path64>();
            *position = *committed.last().unwrap();
            *cleared = union_64(cleared, &sweep(&committed, radius), FillRule::NonZero);
            advanced = true;
        }
    }
    advanced
}

fn open_climb(flow: &Flow<'_>, live: &Region, cut: &Path64) -> bool {
    let radius = flow.level.tool_radius;
    cut.windows(2).all(|edge| {
        let (a, b) = (mm(edge[0]), mm(edge[1]));
        let heading = direction(a, b);
        [0.0, 0.25, 0.50, 0.75, 1.0].into_iter().all(|t| {
            [radius, radius + SAG].into_iter().all(|r| {
                let engagement = contact(live, &flow.directions, mix(a, b, t), heading, r);
                engagement.left == 0 || engagement.right > engagement.left
            })
        })
    })
}

pub(super) fn length(path: &Path64) -> f64 {
    path.windows(2)
        .map(|edge| distance(mm(edge[0]), mm(edge[1])))
        .sum()
}

pub(super) struct PocketPass<'a, 'level> {
    pub(super) flow: &'a Flow<'level>,
    pub(super) available: &'a Region,
    pub(super) domain: &'a Region,
    pub(super) live: &'a Region,
    pub(super) limit: usize,
    pub(super) position: Point64,
}

impl PocketPass<'_, '_> {
    pub(super) fn edge_bounded(&self, edge: &[Point64]) -> bool {
        let radius = self.flow.level.tool_radius;
        let (a, b) = (mm(edge[0]), mm(edge[1]));
        let heading = direction(a, b);
        [0.0, 0.5, 1.0].into_iter().all(|t| {
            let c = contact(
                self.live,
                &self.flow.directions,
                mix(a, b, t),
                heading,
                radius,
            );
            c.total() <= self.limit && c.left <= c.right
        })
    }

    fn bounded(&self, path: &Path64) -> bool {
        path.windows(2).all(|edge| self.edge_bounded(edge))
    }

    pub(super) fn split(&self, mut path: Path64) -> Paths64 {
        if path.len() < 2 {
            return Vec::new();
        }
        let mut bounded: Vec<_> = path
            .windows(2)
            .map(|edge| self.edge_bounded(edge))
            .collect();
        if bounded.iter().all(|&fits| fits) {
            return vec![path];
        }
        if path.first() == path.last()
            && let Some(seam) = bounded.iter().position(|&fits| !fits)
        {
            path.pop();
            path.rotate_left(seam);
            path.push(path[0]);
            bounded.rotate_left(seam);
        }
        let mut start = 0;
        let mut output = Vec::new();
        for (end, fits) in bounded.into_iter().chain([false]).enumerate() {
            if !fits {
                if start < end && distance(mm(path[start]), mm(path[end])) >= MIN_CHORD {
                    output.push(path[start..=end].to_vec());
                }
                start = end + 1;
            }
        }
        output
    }

    pub(super) fn approach(&self, mut path: Path64) -> Option<Path64> {
        let closed = path.first() == path.last();
        let mut indices: Vec<_> = (0..path.len() - 1).collect();
        if closed {
            indices.sort_by(|a, b| {
                distance(mm(path[*a]), mm(self.position))
                    .total_cmp(&distance(mm(path[*b]), mm(self.position)))
            });
        }
        let radius = self.flow.level.tool_radius;
        for index in indices {
            let start = mm(path[index]);
            let heading = direction(start, mm(path[index + 1]));
            let approach = if self.available.contains(start) {
                Some(vec![path[index]])
            } else {
                [0.025, 0.05, 0.10, 0.15, 0.25, 0.4, 0.6, 0.9, 1.2]
                    .into_iter()
                    .flat_map(|scale| {
                        [90.0_f64, 60.0, 30.0].map(move |angle| {
                            short_lead(start, heading, radius * scale, angle.to_radians())
                        })
                    })
                    .find(|arc| {
                        self.available.contains(mm(arc[0]))
                            && arc.iter().all(|&p| self.domain.contains(mm(p)))
                            && self.bounded(arc)
                    })
            };
            if let Some(approach) = approach {
                if closed {
                    path.pop();
                    path.rotate_left(index);
                    path.push(path[0]);
                    path.splice(..1, approach);
                } else {
                    path.splice(..=index, approach);
                }
                return Some(path);
            }
        }
        None
    }
}

fn short_lead(at: Point, heading: Point, radius: f64, angle: f64) -> Path64 {
    let chord_angle = 2.0 * (1.0 - SAG / radius).acos();
    let count = (angle / chord_angle).ceil().max(2.0) as usize;
    (0..=count)
        .rev()
        .map(|i| {
            let (sin, cos) = (angle * i as f64 / count as f64).sin_cos();
            let on_tangent = [
                at[0] - heading[0] * radius * sin,
                at[1] - heading[1] * radius * sin,
            ];
            scaled(shifted(on_tangent, heading, radius * (1.0 - cos)))
        })
        .collect()
}
