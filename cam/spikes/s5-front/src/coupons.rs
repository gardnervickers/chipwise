//! Run 16 synthetic sections and similarity transforms.
use std::{
    cell::Cell,
    error::Error,
    f64::consts::TAU,
    fs,
    path::{Path, PathBuf},
};

use clipper2_rust::{EndType, FillRule, JoinType, PathsD, PointD, difference_d, inflate_paths_d};
use serde::{Deserialize, Serialize};

use crate::section::{
    Approximation, Edge, EdgeKind, Level, MoveKind, Orientation, Path as ToolPath, PathPoint,
    Point, Polylines, RegionApproximation, segments,
};
use crate::{eval::coupon_reach, level_files, read_json, read_level, write_json};

const R: f64 = 6.0;
const STEP: f64 = 1.799996356485262;
const AIM: f64 = 0.7953988301841436;
const DEPTH: f64 = -4.2;
const PAD: f64 = 9.0; // Exterior centre travel, as in the sample dumps.
const PRECISION: i32 = 7;
const ARC_TOL: f64 = 0.0002; // Coupon polygon construction, in millimetres.
/// Wall jitter twins move the wall and centre-domain boundary this far either
/// side of exactly R.
const WALL_JITTER: f64 = 0.001;
/// Production dump approximation (section `approximation` fields of the
/// sampled Bracket, Manifold and Mold dumps): part chord error, offset chord
/// error and coordinate quantisation.
const DUMP_CHORD: f64 = 0.00140625;
const DUMP_OFFSET_CHORD: f64 = 0.0009375;
const DUMP_GRID: f64 = 0.00099609375;

/// How a coupon is constructed. `Corpus` is the run 16 construction: walls
/// strictly outside R by a construction margin, fixed tessellation.
#[derive(Clone, Copy, PartialEq)]
enum Build {
    Corpus,
    /// Wall and centre-domain boundary at R + delta.
    Wall(f64),
    /// As production dumps come out: chord tessellation and offsets at the
    /// production tolerances, walls at exactly R, coordinates quantised.
    Dump,
}

thread_local! {
    static BUILD: Cell<Build> = const { Cell::new(Build::Corpus) };
}

fn build() -> Build {
    BUILD.with(Cell::get)
}

/// Segments for a full circle of `radius`: the corpus' fixed count, or the
/// count that keeps the chord error within the production tolerance.
fn circle_segments(radius: f64, corpus: usize) -> usize {
    if build() != Build::Dump || radius <= DUMP_CHORD {
        return corpus;
    }
    let step = 2.0 * (1.0 - DUMP_CHORD / radius).acos();
    ((TAU / step).ceil() as usize).max(corpus)
}

fn quantise(rings: &mut Polylines) {
    for point in rings.iter_mut().flatten() {
        for value in point.iter_mut() {
            *value = (*value / DUMP_GRID).round() * DUMP_GRID;
        }
    }
}

#[derive(Serialize)]
struct Coupon {
    schema_version: u32,
    name: &'static str,
    section_source: &'static str,
    frame: Frame,
    entries: Vec<Entry>,
    reserved_bores: Polylines,
    #[serde(flatten)]
    level: Level,
}

#[derive(Deserialize, Serialize)]
struct Frame {
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    z: [f64; 3],
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Entry {
    Helix {
        centre: Point,
        orbit_radius: f64,
    },
    Slot {
        from: Point,
        to: Point,
        half_width: f64,
    },
}

impl Entry {
    fn helix(centre: Point) -> Self {
        Self::Helix {
            centre,
            orbit_radius: 1.2,
        }
    }

    fn points(self) -> ToolPath {
        let floor_loop = match self {
            Self::Helix {
                centre,
                orbit_radius,
            } => (0..36)
                .map(|i| {
                    let (sin, cos) = (TAU * i as f64 / 36.0).sin_cos();
                    [
                        centre[0] + orbit_radius * cos,
                        centre[1] + orbit_radius * sin,
                    ]
                })
                .collect::<Vec<_>>(),
            Self::Slot {
                from: [x0, y0],
                to: [x1, y1],
                half_width,
            } => vec![
                [x0, y0 + half_width],
                [x1, y1 + half_width],
                [x1, y1 - half_width],
                [x0, y0 - half_width],
            ],
        };
        let lap_length: f64 = segments(std::slice::from_ref(&floor_loop))
            .map(|(a, b)| (a[0] - b[0]).hypot(a[1] - b[1]))
            .sum();
        let turns = (-DEPTH / (lap_length * 3.0_f64.to_radians().tan())).ceil() as usize;
        // Match the native entry contract with a descent followed by a floor lap.
        let mut point = path_point(floor_loop[0], 0.0, MoveKind::Rapid);
        let mut path = vec![point];
        let mut travelled = 0.0;
        for i in 1..=(turns + 1) * floor_loop.len() {
            let xy = floor_loop[i % floor_loop.len()];
            travelled += (xy[0] - point.x).hypot(xy[1] - point.y);
            let depth = if i >= turns * floor_loop.len() {
                DEPTH
            } else {
                DEPTH * (travelled / (lap_length * turns as f64))
            };
            point = path_point(xy, depth, MoveKind::Ramp);
            path.push(point);
        }
        path
    }
}

fn path_point([x, y]: Point, z_chart_depth: f64, kind: MoveKind) -> PathPoint {
    PathPoint {
        x,
        y,
        z_chart_depth,
        kind,
    }
}

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<Point> {
    vec![[x0, y0], [x1, y0], [x1, y1], [x0, y1]]
}

/// Counter-clockwise rectangle with per-corner fillets, in the order
/// bottom-left, bottom-right, top-right, top-left; a zero radius keeps the
/// sharp corner.
fn rounded_rect(x0: f64, y0: f64, x1: f64, y1: f64, radii: [f64; 4]) -> Vec<Point> {
    let corners = [
        ([x0, y0], [1.0, 1.0], 0.5),
        ([x1, y0], [-1.0, 1.0], 0.75),
        ([x1, y1], [-1.0, -1.0], 0.0),
        ([x0, y1], [1.0, -1.0], 0.25),
    ];
    let mut ring = Vec::new();
    for (([x, y], [sx, sy], turn), radius) in corners.into_iter().zip(radii) {
        if radius <= 0.0 {
            ring.push([x, y]);
            continue;
        }
        let centre = [x + sx * radius, y + sy * radius];
        let steps = circle_segments(radius, 128) / 4;
        for i in 0..=steps {
            let (sin, cos) = (TAU * (turn + 0.25 * i as f64 / steps as f64)).sin_cos();
            ring.push([centre[0] + radius * cos, centre[1] + radius * sin]);
        }
    }
    ring
}

fn circle([x, y]: Point, radius: f64) -> Vec<Point> {
    let count = circle_segments(radius, 128);
    (0..count)
        .map(|i| {
            let (sin, cos) = (TAU * i as f64 / count as f64).sin_cos();
            [x + radius * cos, y + radius * sin]
        })
        .collect()
}

fn clipper(loops: &[Vec<Point>]) -> PathsD {
    loops
        .iter()
        .map(|ring| ring.iter().map(|&[x, y]| PointD::new(x, y)).collect())
        .collect()
}

fn polygons(paths: PathsD) -> Polylines {
    paths
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| [p.x, p.y]).collect())
        .collect()
}

fn difference(a: &[Vec<Point>], b: &[Vec<Point>]) -> Polylines {
    polygons(difference_d(
        &clipper(a),
        &clipper(b),
        FillRule::NonZero,
        PRECISION,
    ))
}

fn offset(loops: &[Vec<Point>], distance: f64) -> Polylines {
    let tolerance = if build() == Build::Dump {
        DUMP_OFFSET_CHORD
    } else {
        ARC_TOL
    };
    polygons(inflate_paths_d(
        &clipper(loops),
        distance,
        JoinType::Round,
        EndType::Polygon,
        2.0,
        PRECISION,
        tolerance,
    ))
}

fn edge_list(loops: &[Vec<Point>], open: bool) -> impl Iterator<Item = Edge> + '_ {
    segments(loops).map(move |(a, b)| Edge {
        kind: if open {
            EdgeKind::Open
        } else {
            EdgeKind::Closed
        },
        points: vec![a, b],
    })
}

fn external(name: &'static str, stock: Vec<Point>, part: Vec<Point>) -> Coupon {
    coupon(name, vec![stock], vec![part], vec![], vec![], None)
}

/// An exterior coupon whose wall offset sits at exactly the tool radius, as
/// in the sampled production dumps (their walls lie within about 1 um either
/// side of R), instead of the corpus' strictly-outside construction margin.
fn external_dump_wall(name: &'static str, stock: Vec<Point>, part: Vec<Point>) -> Coupon {
    coupon_with_wall(name, vec![stock], vec![part], vec![], vec![], None, R)
}

fn pocket(
    name: &'static str,
    cavity: Vec<Point>,
    bosses: Polylines,
    entries: Vec<Entry>,
    reserved_bores: Polylines,
    exact_centre: Option<Polylines>,
) -> Coupon {
    let stock = vec![rect(0.0, 0.0, 72.0, 48.0)];
    // Retain a solid surround extending beyond the exterior travel pad.
    let surround = vec![rect(-16.0, -16.0, 88.0, 64.0)];
    let mut islands = bosses;
    islands.extend(reserved_bores.iter().cloned());
    let cut = difference(&[cavity], &islands);
    let protected = difference(&surround, &cut);
    coupon(
        name,
        stock,
        protected,
        entries,
        reserved_bores,
        exact_centre,
    )
}

fn coupon(
    name: &'static str,
    stock: Polylines,
    protected: Polylines,
    entries: Vec<Entry>,
    reserved_bores: Polylines,
    exact_centre: Option<Polylines>,
) -> Coupon {
    coupon_with_wall(
        name,
        stock,
        protected,
        entries,
        reserved_bores,
        exact_centre,
        R + 2.0 * ARC_TOL,
    )
}

fn coupon_with_wall(
    name: &'static str,
    stock: Polylines,
    protected: Polylines,
    entries: Vec<Entry>,
    reserved_bores: Polylines,
    exact_centre: Option<Polylines>,
    wall_distance: f64,
) -> Coupon {
    let mut protected = protected;
    let wall_distance = match build() {
        Build::Corpus => wall_distance,
        Build::Wall(delta) => R + delta,
        Build::Dump => R,
    };
    let dump = build() == Build::Dump;
    if dump {
        quantise(&mut protected);
    }
    let mut removable_polylines = difference(&stock, &protected);
    let mut wall = offset(&protected, wall_distance);
    let stock_travel = offset(&stock, PAD);
    let mut centre_domain_polylines =
        exact_centre.unwrap_or_else(|| difference(&stock_travel, &wall));
    if dump {
        quantise(&mut removable_polylines);
        quantise(&mut wall);
        quantise(&mut centre_domain_polylines);
    }
    let mut wall_offset_polylines = wall;
    if !entries.is_empty() {
        // The largest loop is the enclosing keep volume's outside edge.
        let surround = wall_offset_polylines
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| signed_area(a).abs().total_cmp(&signed_area(b).abs()))
            .unwrap()
            .0;
        wall_offset_polylines.remove(surround);
    }
    let edges = edge_list(&stock, true)
        .chain(edge_list(&protected, false))
        .collect();
    let before_path = entries.iter().flat_map(|entry| entry.points()).collect();
    let approximation = |chord_error_mm| {
        dump.then_some(RegionApproximation {
            approximation: Approximation {
                chord_error_mm,
                quantization_grid_mm: DUMP_GRID,
            },
        })
    };
    Coupon {
        schema_version: 1,
        name,
        section_source: "base",
        frame: Frame {
            origin: [0.0, 0.0, 0.0],
            x: [1.0, 0.0, 0.0],
            y: [0.0, 1.0, 0.0],
            z: [0.0, 0.0, 1.0],
        },
        entries,
        reserved_bores,
        level: Level {
            level: 0,
            top: 0.0,
            depth: DEPTH,
            tool_radius: R,
            stepover: STEP,
            max_engagement_rad: AIM,
            toolpath_tolerance_mm: None,
            section: crate::section::Section {
                orientation: Orientation::CcwOuterCwHoles,
                stock_polylines: stock,
                removable_polylines,
                centre_domain_polylines,
                wall_offset_polylines,
                protected_polylines: protected,
                protected_geometry: approximation(DUMP_CHORD),
                wall_geometry: approximation(DUMP_OFFSET_CHORD),
                domain_geometry: approximation(0.0),
                local_refinement: false,
                approach_stock_polylines: None,
                edges,
            },
            before_path,
        },
    }
}

fn signed_area(ring: &[Point]) -> f64 {
    segments(&[ring.to_vec()])
        .map(|([x0, y0], [x1, y1])| x0 * y1 - y0 * x1)
        .sum::<f64>()
        / 2.0
}

fn rounded_box(low: Point, high: Point, radius: f64) -> Vec<Point> {
    let centres = [
        [high[0] - radius, high[1] - radius],
        [low[0] + radius, high[1] - radius],
        [low[0] + radius, low[1] + radius],
        [high[0] - radius, low[1] + radius],
    ];
    centres
        .into_iter()
        .enumerate()
        .flat_map(|(corner, [x, y])| {
            let steps = circle_segments(radius, 128) / 4;
            (0..=steps).map(move |i| {
                let (sin, cos) = (TAU * (corner as f64 + i as f64 / steps as f64) / 4.0).sin_cos();
                [x + radius * cos, y + radius * sin]
            })
        })
        .collect()
}

fn tool_diameter_coupon() -> Coupon {
    pocket(
        "m-tool-diameter",
        rect(8.0, 18.0, 64.0, 30.0),
        vec![],
        vec![Entry::Slot {
            from: [14.0, 24.0],
            to: [58.0, 24.0],
            half_width: 0.0,
        }],
        vec![],
        Some(vec![vec![[14.0, 24.0], [58.0, 24.0], [36.0, 24.0]]]),
    )
}

fn boss_bridge() -> Coupon {
    // Manifold bridge: the wall gaps pass stock but split the centre domain.
    let [cx, cy] = [6.0 * R, 4.0 * R];
    let [dx, dy] = [9.22 * R / 2.0, 6.55 * R / 2.0];
    pocket(
        "o-boss-bridge",
        rounded_box([cx - dx, cy - dy], [cx + dx, cy + dy], 0.45 * R),
        vec![circle([cx, cy], 1.39 * R)],
        vec![
            Entry::helix([cx - 2.75 * R, cy - 1.25 * R]),
            Entry::helix([cx + 2.75 * R, cy + 1.25 * R]),
        ],
        vec![],
        None,
    )
}

fn island_funnel() -> Coupon {
    // Mold channel: an island against a straight wall leaves a legal neck
    // just wider than the tool. Both ends of the channel are open.
    let [cx, cy] = [4.5 * R, 7.0 * R];
    let island_radius = 2.56 * R;
    let wall = cx + island_radius + 2.05 * R;
    let half_wall = 13.33 * R / 2.0;
    coupon(
        "p-island-funnel",
        vec![rect(
            cx - 4.0 * R,
            cy - 7.2 * R,
            wall + 2.0 * R,
            cy + 7.2 * R,
        )],
        vec![
            circle([cx, cy], island_radius),
            rect(wall, cy - half_wall, wall + 3.0 * R, cy + half_wall),
        ],
        vec![],
        vec![],
        None,
    )
}

fn exterior_thin_skin() -> Coupon {
    // Manifold exterior: two perpendicular thin allowances meeting at a corner.
    let skin = 0.276 * R;
    let wall_height = 10.33 * R;
    let wall_length = 16.67 * R;
    let corner = 0.057 * R;
    let far = [
        skin + wall_length + 2.0 * corner,
        skin + wall_height + 2.0 * corner,
    ];
    external(
        "q-exterior-thin-skin",
        rect(0.0, 0.0, far[0], far[1]),
        rounded_box([skin, skin], [far[0] + R, far[1] + R], corner),
    )
}

fn boss_wall_corner() -> Coupon {
    // Isolate one Manifold lobe and the blind return beside the boss cap.
    let wall_y = 2.0 * R;
    let boss_radius = 1.39 * R;
    let [cx, cy] = [6.0 * R, wall_y + 1.887 * R + boss_radius];
    let far_x = cx + 1.5 * R;
    pocket(
        "r-boss-wall-corner",
        rounded_box([cx - 4.61 * R, wall_y], [far_x, cy + 2.0 * R], 0.45 * R),
        vec![
            circle([cx, cy], boss_radius),
            rect(cx, cy - boss_radius, far_x + R, cy + boss_radius),
        ],
        vec![Entry::helix([cx - 2.9 * R, cy - 1.1 * R])],
        vec![],
        None,
    )
}

fn thin_floor_pocket() -> Coupon {
    // A circular enclosed floor with a sub-stepover annulus beyond the entry.
    // It leaves too little centre room for a resolved interior front.
    let centre = [6.0 * R, 4.0 * R];
    pocket(
        "s-thin-floor-pocket",
        circle(centre, 1.198 * R),
        vec![],
        vec![Entry::Helix {
            centre,
            orbit_radius: 0.162 * R,
        }],
        vec![],
        None,
    )
}

fn wall_wedge(name: &'static str, angle_degrees: f64) -> Coupon {
    // Eroding straight faces by the cutter radius moves the apex but
    // preserves the included angle. The wide end opens into exterior air.
    let half_width = 68.0 * (0.5 * angle_degrees).to_radians().tan();
    external(
        name,
        rect(0.0, 0.0, 64.0, 48.0),
        vec![
            [-16.0, -18.0],
            [80.0, -18.0],
            [80.0, 66.0],
            [-16.0, 66.0],
            [-16.0, 24.0 + half_width],
            [52.0, 24.0],
            [-16.0, 24.0 - half_width],
        ],
    )
}

/// The corpus built one way. Single-threaded and deterministic: the build
/// mode only selects construction tolerances.
fn corpus_built(mode: Build, source: &'static str) -> Vec<Coupon> {
    BUILD.with(|cell| cell.set(mode));
    let mut coupons = corpus();
    BUILD.with(|cell| cell.set(Build::Corpus));
    for coupon in &mut coupons {
        coupon.section_source = source;
    }
    coupons
}

fn corpus() -> Vec<Coupon> {
    let centre = [36.0, 24.0];
    let asymmetric_stock = circle([39.0, 24.0], 20.0);
    vec![
        external(
            "a-straight-band",
            rect(0.0, 0.0, 50.0, 26.0),
            rect(-14.0, 7.0, 64.0, 40.0),
        ),
        external(
            "b-convex-band",
            rect(0.0, 0.0, 52.0, 42.0),
            circle([26.0, 21.0], 17.0),
        ),
        pocket(
            "c-round-pocket",
            circle(centre, 17.0),
            vec![],
            vec![Entry::helix(centre)],
            vec![],
            None,
        ),
        pocket(
            "d-off-centre-rectangle",
            rect(12.0, 10.0, 60.0, 38.0),
            vec![],
            vec![Entry::helix([24.0, 20.0])],
            vec![],
            None,
        ),
        pocket(
            "e-one-boss",
            rect(8.0, 6.0, 64.0, 42.0),
            vec![circle([42.0, 24.0], 6.0)],
            vec![Entry::helix([20.0, 23.0])],
            vec![],
            None,
        ),
        pocket(
            "f-two-bosses",
            rect(6.0, 5.0, 66.0, 43.0),
            vec![circle([36.0, 15.0], 5.5), circle([36.0, 33.0], 5.5)],
            vec![Entry::helix([19.0, 24.0]), Entry::helix([53.0, 24.0])],
            vec![],
            None,
        ),
        pocket(
            "g-narrow-channel",
            rect(8.0, 17.5, 64.0, 30.5),
            vec![],
            vec![Entry::Slot {
                from: [15.0, 24.0],
                to: [57.0, 24.0],
                half_width: 0.22,
            }],
            vec![],
            None,
        ),
        pocket(
            "h-bottleneck",
            vec![
                [7.0, 7.0],
                [26.0, 7.0],
                [26.0, 16.0],
                [46.0, 16.0],
                [46.0, 7.0],
                [65.0, 7.0],
                [65.0, 41.0],
                [46.0, 41.0],
                [46.0, 32.0],
                [26.0, 32.0],
                [26.0, 41.0],
                [7.0, 41.0],
            ],
            vec![],
            vec![Entry::helix([16.5, 24.0])],
            vec![],
            None,
        ),
        pocket(
            "i-funnel",
            vec![
                [7.0, 6.0],
                [22.0, 6.0],
                [48.0, 16.5],
                [64.0, 16.5],
                [64.0, 31.5],
                [48.0, 31.5],
                [22.0, 42.0],
                [7.0, 42.0],
            ],
            vec![],
            vec![Entry::helix([17.0, 24.0])],
            vec![],
            None,
        ),
        pocket(
            "j-reserved-bore",
            vec![
                [7.0, 7.0],
                [64.0, 7.0],
                [64.0, 36.0],
                [46.0, 36.0],
                [46.0, 28.0],
                [7.0, 28.0],
            ],
            vec![],
            vec![Entry::helix([20.0, 17.5])],
            vec![circle([52.0, 25.0], 3.8)],
            None,
        ),
        external(
            "k-one-pass-skin",
            circle(centre, 17.0 + STEP),
            circle(centre, 17.0),
        ),
        external("l-asymmetric-skin", asymmetric_stock, circle(centre, 16.0)),
        tool_diameter_coupon(),
        // Bracket L4 as sampled: a 124 x 84 blank around a part with 8.34 mm
        // fillets on one short side and 0.34 mm fillets on the other, 1.66 mm
        // of stock (under one stepover) on three faces and 11.66 mm on the
        // fourth, and the production wall tolerance. Exercises short fronts
        // at the fillets, one-pass skins and walls at exactly R.
        external_dump_wall(
            "n-short-side-band",
            rect(0.0, 0.0, 124.0, 84.0),
            rounded_rect(1.66, 1.66, 112.34, 82.34, [8.34, 0.34, 0.34, 8.34]),
        ),
        boss_bridge(),
        island_funnel(),
        exterior_thin_skin(),
        boss_wall_corner(),
        thin_floor_pocket(),
        wall_wedge("t-wall-wedge-30", 30.0),
        wall_wedge("u-wall-wedge-60", 60.0),
    ]
}

#[derive(Deserialize, Serialize)]
struct TwinDump {
    #[serde(flatten)]
    level: Level,
    #[serde(skip_serializing_if = "Option::is_none")]
    schema_version: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    section_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame: Option<Frame>,
    #[serde(skip_serializing_if = "Option::is_none")]
    entries: Option<Vec<Entry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reserved_bores: Option<Polylines>,
}

enum Twin {
    Rotate,
    Shift,
    Mirror,
    Double,
}

impl Twin {
    fn point(&self, [x, y]: Point) -> Point {
        match self {
            Self::Rotate => {
                let (sin, cos) = 37.0_f64.to_radians().sin_cos();
                [cos * x - sin * y, sin * x + cos * y]
            }
            Self::Shift => [x + 0.37, y - 1.13],
            Self::Mirror => [-x, y],
            Self::Double => [2.0 * x, 2.0 * y],
        }
    }

    fn apply(&self, dump: &mut TwinDump) {
        let scale = if matches!(self, Self::Double) {
            2.0
        } else {
            1.0
        };
        for ring in dump.reserved_bores.iter_mut().flatten() {
            self.ring(ring);
        }
        for entry in dump.entries.iter_mut().flatten() {
            match entry {
                Entry::Helix {
                    centre,
                    orbit_radius,
                } => {
                    *centre = self.point(*centre);
                    *orbit_radius *= scale;
                }
                Entry::Slot {
                    from,
                    to,
                    half_width,
                } => {
                    *from = self.point(*from);
                    *to = self.point(*to);
                    *half_width *= scale;
                }
            }
        }
        let level = &mut dump.level;
        let section = &mut level.section;
        for rings in [
            &mut section.stock_polylines,
            &mut section.removable_polylines,
            &mut section.centre_domain_polylines,
            &mut section.wall_offset_polylines,
            &mut section.protected_polylines,
        ]
        .into_iter()
        .chain(section.approach_stock_polylines.iter_mut())
        {
            for ring in rings {
                self.ring(ring);
            }
        }
        for edge in &mut section.edges {
            for point in &mut edge.points {
                *point = self.point(*point);
            }
            if matches!(self, Self::Mirror) {
                edge.points.reverse();
            }
        }
        for point in &mut level.before_path {
            [point.x, point.y] = self.point(point.xy());
        }
        if matches!(self, Self::Mirror) {
            preserve_ramp_winding(&mut level.before_path);
        }
        if matches!(self, Self::Double) {
            level.top *= 2.0;
            level.depth *= 2.0;
            level.tool_radius *= 2.0;
            level.stepover *= 2.0;
            level.section.scale_approximation(2.0);
            for point in &mut level.before_path {
                point.z_chart_depth *= 2.0;
            }
        }
    }

    fn ring(&self, points: &mut [Point]) {
        for point in points.iter_mut() {
            *point = self.point(*point);
        }
        if matches!(self, Self::Mirror)
            && let Some(rest) = points.get_mut(1..)
        {
            // Restore winding while retaining the corresponding ring seam.
            rest.reverse();
        }
    }
}

/// Preserve the winding of supplied closed ramp laps after reflection,
/// while keeping the height drop on its corresponding geometric chord.
fn preserve_ramp_winding(path: &mut [PathPoint]) {
    let mut cursor = 1;
    while cursor < path.len() {
        if path[cursor].kind != MoveKind::Ramp {
            cursor += 1;
            continue;
        }
        let mut seam = cursor - 1;
        while cursor < path.len() && path[cursor].kind == MoveKind::Ramp {
            let dx = path[cursor].x - path[seam].x;
            let dy = path[cursor].y - path[seam].y;
            if dx.hypot(dy) <= 1e-9 && cursor - seam >= 2 {
                let (start_z, end_z) = (path[seam].z_chart_depth, path[cursor].z_chart_depth);
                path[seam + 1..cursor].reverse();
                for point in &mut path[seam + 1..cursor] {
                    point.z_chart_depth = start_z - (point.z_chart_depth - end_z);
                }
                seam = cursor;
            }
            cursor += 1;
        }
    }
}

pub(super) fn run(args: &[PathBuf]) -> Result<(), Box<dyn Error>> {
    match args {
        [op, output] if op == Path::new("generate") => {
            for coupon in corpus() {
                let dir = output.join(coupon.name);
                fs::create_dir_all(&dir)?;
                coupon.level.validate(&coupon.level.before_path)?;
                write_json(&dir.join("level-0.json"), &coupon)?;
            }
        }
        [op, input, output] if op == Path::new("twins") => {
            let levels = level_files(input)?;
            for (name, twin) in [
                ("rotate", Twin::Rotate),
                ("shift", Twin::Shift),
                ("mirror", Twin::Mirror),
                ("double", Twin::Double),
            ] {
                let dir = output.join(name);
                fs::create_dir_all(&dir)?;
                for (index, file) in &levels {
                    let mut dump: TwinDump = read_json(file)?;
                    dump.level.validate(&dump.level.before_path)?;
                    twin.apply(&mut dump);
                    write_json(&dir.join(format!("level-{index}.json")), &dump)?;
                }
            }
            // Construction twins: the same named coupon rebuilt with its wall
            // and centre-domain boundary 1 um outside and inside exactly R,
            // and as production dumps come out. Real sections already carry
            // production tolerances and get none.
            for (name, mode) in [
                ("wall-plus", Build::Wall(WALL_JITTER)),
                ("wall-minus", Build::Wall(-WALL_JITTER)),
                ("dump", Build::Dump),
            ] {
                for (index, file) in &levels {
                    let dump: TwinDump = read_json(file)?;
                    let Some(coupon_name) = dump.name else {
                        continue;
                    };
                    let Some(coupon) = corpus_built(mode, name)
                        .into_iter()
                        .find(|coupon| coupon.name == coupon_name)
                    else {
                        return Err(format!("{coupon_name}: not in the coupon corpus").into());
                    };
                    coupon.level.validate(&coupon.level.before_path)?;
                    let dir = output.join(name);
                    fs::create_dir_all(&dir)?;
                    write_json(&dir.join(format!("level-{index}.json")), &coupon)?;
                }
            }
        }
        [op, input, output] if op == Path::new("render-input") => {
            fs::create_dir_all(output)?;
            for (index, file) in level_files(input)? {
                let level = read_level(index, &file)?.level;
                let empty = crate::eval::evaluate(&level, &[])?;
                crate::render::render_machinist(&level, &[], &empty, output)?;
            }
        }
        [op, input, output] if op == Path::new("reach") => {
            #[derive(serde::Deserialize)]
            struct After {
                after_path: ToolPath,
            }
            for (index, file) in level_files(input)? {
                let dump = read_level(index, &file)?.level;
                let after: After = read_json(&crate::after_file(output, index))?;
                let receipt = output.join(format!("reach-{index}.json"));
                match coupon_reach::measure(&dump, &after.after_path) {
                    Ok(result) => write_json(&receipt, &result)?,
                    Err(reason) => write_json(
                        &receipt,
                        &serde_json::json!({
                            "evaluation_gap": crate::eval::EvaluationGap::new(&dump, reason),
                        }),
                    )?,
                }
            }
        }
        _ => {
            return Err(
                "Usage: s5 coupons generate <out> | twins <input> <out> | reach <input> <plan-out> | render-input <input> <out>"
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn exact_width_fixture() -> Level {
    tool_diameter_coupon().level
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reflection_preserves_closed_ramp_winding_and_leg_drops() {
        let mut ramp = [
            path_point([0.0, 0.0], 0.0, MoveKind::Rapid),
            path_point([-4.0, 0.0], -0.8, MoveKind::Ramp),
            path_point([-4.0, 1.0], -1.0, MoveKind::Ramp),
            path_point([0.0, 1.0], -1.8, MoveKind::Ramp),
            path_point([0.0, 0.0], -2.0, MoveKind::Ramp),
        ];
        let reflected_area = signed_area(&ramp.map(PathPoint::xy));
        preserve_ramp_winding(&mut ramp);
        assert_eq!(-reflected_area, signed_area(&ramp.map(PathPoint::xy)));
        assert_eq!(ramp[1].xy(), [0.0, 1.0]);
        assert!((ramp[1].z_chart_depth + 0.2).abs() < 1e-12);
        assert_eq!(ramp[4].z_chart_depth, -2.0);
    }
}
