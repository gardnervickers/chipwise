//! Material comparison target for intentional, unmodeled edge breaks. The
//! height envelopes here come from the selected part edges and bevel dimensions.

use super::ChamferPath;
use serde::Serialize;
use serde_json::Value;
use std::f64::consts::{FRAC_PI_2, TAU};

type Point = [f64; 2];
const GUARD: f64 = 1e-6;

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Allowance {
    paths: Vec<ChamferPath>,
    top: f64,
    width: f64,
    tangent: f64,
}

pub(crate) fn allowance(geometry: &Value, settings: &Value) -> Result<Option<Allowance>, String> {
    // Both a picked edge and a preset author an intentional edge break.
    // Modeled bevels are already present in the part's comparison surface.
    if geometry["modeled"] == true || geometry.get("chamfer_paths").is_none() {
        return Ok(None);
    }
    let number = |value: &Value, key: &str| {
        value[key]
            .as_f64()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("authorized chamfer requires a finite {key}"))
    };
    let angle = number(settings, "angle_deg")?.to_radians();
    let width = number(settings, "width_mm")?;
    if !(0. ..FRAC_PI_2).contains(&angle) || width <= 0. {
        return Err("invalid authorized bevel dimensions".into());
    }
    Ok(Some(Allowance {
        paths: super::selected_paths(geometry)?,
        top: number(geometry, "top_z")?,
        width,
        tangent: angle.tan(),
    }))
}

impl Allowance {
    pub(crate) fn ceiling(&self, xy: [f64; 4], original: [f64; 2]) -> Option<[f64; 2]> {
        // An edge break on a lower shoulder confers no allowance on a higher
        // surface that still covers this cell.
        if original[1] > self.top + 0.0001 {
            return None;
        }
        let corners = [
            [xy[0], xy[1]],
            [xy[2], xy[1]],
            [xy[2], xy[3]],
            [xy[0], xy[3]],
        ];
        self.paths
            .iter()
            .filter_map(|path| {
                let band = if let Some((center, sweep)) = path.arc {
                    arc_band(&corners, path.start, center, sweep, self.width)?
                } else {
                    line_band(&corners, path.start, path.end, self.width)?
                };
                let at = |d: f64| self.top - (self.width - d.clamp(0., self.width)) / self.tangent;
                Some([
                    at(band.0 - GUARD),
                    band.1.map_or(f64::INFINITY, |d| at(d + GUARD)),
                ])
            })
            .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1])])
    }
}

fn sub(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn dot(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn interval(values: impl Iterator<Item = f64>) -> [f64; 2] {
    values.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| {
        [lo.min(x), hi.max(x)]
    })
}

/// Intersect a convex XY polygon with dot(point - origin, normal) >= 0.
fn clip(points: &[Point], origin: Point, normal: Point) -> Vec<Point> {
    let mut clipped = Vec::new();
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let distance = |p| dot(sub(p, origin), normal) + GUARD;
        let da = distance(*a);
        let db = distance(*b);
        if da >= 0. {
            clipped.push(*a);
        }
        if (da >= 0.) != (db >= 0.) {
            let fraction = da / (da - db);
            clipped.push(std::array::from_fn(|axis| {
                a[axis] + (b[axis] - a[axis]) * fraction
            }));
        }
    }
    clipped
}

/// Signed inward distance interval. The upper endpoint is available only
/// when the entire stock cell lies in the authorized strip.
fn line_band(
    points: &[Point; 4],
    start: Point,
    end: Point,
    width: f64,
) -> Option<(f64, Option<f64>)> {
    let [x, y] = sub(end, start);
    let length = x.hypot(y);
    let tangent = [x / length, y / length];
    let inward = [-tangent[1], tangent[0]];
    let [t0, t1] = interval(points.iter().map(|p| dot(sub(*p, start), tangent)));
    let [d0, d1] = interval(points.iter().map(|p| dot(sub(*p, start), inward)));
    if t1 < -GUARD || t0 > length + GUARD || d1 < -GUARD || d0 > width + GUARD {
        return None;
    }
    let complete = t0 >= GUARD && t1 <= length - GUARD;
    if complete {
        return Some((d0, (d0 >= GUARD && d1 <= width - GUARD).then_some(d1)));
    }
    let clipped = clip(&clip(points, start, tangent), end, tangent.map(|v| -v));
    let [lo, hi] = interval(clipped.iter().map(|p| dot(sub(*p, start), inward)));
    (!clipped.is_empty() && hi >= -GUARD && lo <= width + GUARD).then_some((lo, None))
}

fn box_radius(points: &[Point; 4], center: Point) -> [f64; 2] {
    let [dx, dy] = sub(
        center,
        [
            center[0].clamp(points[0][0], points[2][0]),
            center[1].clamp(points[0][1], points[2][1]),
        ],
    );
    [
        dx.hypot(dy),
        points
            .iter()
            .map(|p| (p[0] - center[0]).hypot(p[1] - center[1]))
            .fold(0., f64::max),
    ]
}

fn clipped_radius(points: &[Point], center: Point, center_in_box: bool) -> [f64; 2] {
    let mut minimum = if center_in_box { 0. } else { f64::INFINITY };
    let mut maximum = 0_f64;
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        let offset = sub(center, *a);
        let edge = sub(*b, *a);
        let fraction = if edge == [0.; 2] {
            0.
        } else {
            (dot(offset, edge) / dot(edge, edge)).clamp(0., 1.)
        };
        minimum =
            minimum.min((offset[0] - fraction * edge[0]).hypot(offset[1] - fraction * edge[1]));
        maximum = maximum.max(offset[0].hypot(offset[1]));
    }
    [minimum, maximum]
}

fn arc_band(
    points: &[Point; 4],
    start: Point,
    center: Point,
    sweep: f64,
    width: f64,
) -> Option<(f64, Option<f64>)> {
    let [x, y] = sub(start, center);
    let radius = x.hypot(y);
    let distances = |[lo, hi]: [f64; 2]| {
        if sweep > 0. {
            [radius - hi, radius - lo]
        } else {
            [lo - radius, hi - radius]
        }
    };
    let radial = box_radius(points, center);
    let [lo, hi] = distances(radial);
    if hi < -GUARD || lo > width + GUARD {
        return None;
    }
    if sweep.abs() >= TAU - GUARD {
        return Some((lo, (lo >= GUARD && hi <= width - GUARD).then_some(hi)));
    }

    // A sector no wider than 90 degrees is an intersection of two half
    // planes. Clipping before the distance calculation constrains the
    // allowance to the nominated run even at an arc's endpoints.
    let sectors = (sweep.abs() / FRAC_PI_2).ceil() as usize;
    let start_angle = y.atan2(x) + sweep.min(0.);
    let pitch = sweep.abs() / sectors as f64;
    (0..sectors)
        .filter_map(|i| {
            let a = start_angle + i as f64 * pitch;
            let b = a + pitch;
            let normals = [[-a.sin(), a.cos()], [b.sin(), -b.cos()]];
            let complete = normals
                .iter()
                .all(|n| points.iter().all(|p| dot(sub(*p, center), *n) >= GUARD));
            let polygon = clip(&clip(points, center, normals[0]), center, normals[1]);
            if polygon.is_empty() {
                return None;
            }
            let [d0, d1] = distances(clipped_radius(&polygon, center, radial[0] == 0.));
            (d1 >= -GUARD && d0 <= width + GUARD).then_some((
                d0,
                (complete && d0 >= GUARD && d1 <= width - GUARD).then_some(d1),
            ))
        })
        .reduce(|(lo1, hi1), (lo2, hi2)| {
            let tight_upper = hi1.into_iter().chain(hi2).reduce(f64::min);
            (lo1.min(lo2), tight_upper)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_edge_authorizes_its_bevel_without_the_automatic_preference() {
        let mut geometry = serde_json::json!({
            "selected_edge_ids":["1"], "top_z":1.,
            "chamfer_paths":[
                {"edge_id":"1", "start":[0.,0.], "end":[10.,0.], "arc":null},
                {"edge_id":"2", "start":[0.,2.], "end":[10.,2.], "arc":null},
            ],
        });
        let settings = serde_json::json!({"angle_deg":45., "width_mm":0.5});
        let authorized = allowance(&geometry, &settings).unwrap().unwrap();
        assert_eq!(authorized.paths.len(), 1);
        assert_eq!(authorized.paths[0].edge_id, "1");
        geometry["modeled"] = serde_json::json!(true);
        assert!(allowance(&geometry, &settings).unwrap().is_none());
    }

    #[test]
    fn straight_bevel_caps_only_the_selected_edge_and_its_depth() {
        let allowance = Allowance {
            paths: vec![ChamferPath {
                edge_id: "1".into(),
                start: [0., 0.],
                end: [10., 0.],
                arc: None,
            }],
            top: 1.,
            width: 0.5,
            tangent: 1.,
        };
        let [lo, hi] = allowance.ceiling([1., 0.1, 2., 0.2], [1.; 2]).unwrap();
        assert!((lo - 0.6).abs() <= 2. * GUARD && (hi - 0.7).abs() <= 2. * GUARD);
        assert!(allowance.ceiling([1., 0.6, 2., 0.7], [1.; 2]).is_none());
        assert!(allowance.ceiling([-1., 0.1, -0.5, 0.2], [1.; 2]).is_none());
        assert!(allowance.ceiling([1., 0.1, 2., 0.2], [2.; 2]).is_none());
    }

    #[test]
    fn circular_bevel_respects_the_selected_arc_extent() {
        let allowance = Allowance {
            paths: vec![ChamferPath {
                edge_id: "1".into(),
                start: [2., 0.],
                end: [0., 2.],
                arc: Some(([0., 0.], FRAC_PI_2)),
            }],
            top: 1.,
            width: 0.5,
            tangent: 1.,
        };
        let [lo, hi] = allowance.ceiling([1.3, 1.2, 1.4, 1.3], [1.; 2]).unwrap();
        assert!(lo > 0.58 && hi < 0.74, "{}", format_args!("{lo}..{hi}"));
        assert!(allowance.ceiling([-1.4, 1.2, -1.3, 1.3], [1.; 2]).is_none());
        assert!(allowance.ceiling([0.6, 0.6, 0.7, 0.7], [1.; 2]).is_none());
    }

    #[test]
    fn material_check_keeps_deeper_and_unrelated_gouges() {
        use camlib::{
            material::{Assessment, Options, SurfaceEnclosure, SurfaceTarget},
            stock::{HeightBounds, Stock, StockSpec},
            surface::SurfaceMesh,
        };
        use std::sync::atomic::AtomicBool;

        let allowance = Allowance {
            paths: vec![ChamferPath {
                edge_id: "edge".into(),
                start: [0., 0.],
                end: [10., 0.],
                arc: None,
            }],
            top: 1.,
            width: 0.5,
            tangent: 1.,
        };
        let spec = StockSpec {
            version: 1,
            units: "mm".into(),
            min_mm: [0., 0., 0.],
            max_mm: [10., 3., 1.],
            cell_size_mm: 0.25,
            max_cells: 480,
        };
        let mut snapshot = Stock::new(spec).unwrap().snapshot();
        let index = |x: usize, y: usize| y * 40 + x;
        let intentional = index(4, 1);
        let too_deep = index(8, 1);
        let unrelated = index(8, 6);
        for (index, height) in [(intentional, 0.75), (too_deep, 0.45), (unrelated, 0.45)] {
            snapshot.cells[index] = HeightBounds {
                lower_mm: height,
                upper_mm: height,
            };
        }
        let stock = Stock::from_snapshot(snapshot).unwrap();
        let [a, b, c, d] = [[-1., -1., 1.], [11., -1., 1.], [11., 4., 1.], [-1., 4., 1.]];
        let target = SurfaceTarget {
            version: 1,
            units: "mm".into(),
            id: "sharp".into(),
            revision: "1".into(),
            base_z_mm: 0.,
            surface: SurfaceMesh {
                version: 1,
                units: "mm".into(),
                triangles: vec![[a, b, c], [a, c, d]].into(),
                surface_error_mm: 0.,
                source: Value::Null,
            },
            source_enclosure: SurfaceEnclosure::Bounded,
            contact_witnesses: None,
            inner_patches: Vec::new(),
            finishing: None,
        }
        .prepare(Options::default())
        .unwrap();
        let cancel = AtomicBool::new(false);
        assert_eq!(
            target
                .check_stock(&stock, &cancel)
                .unwrap()
                .gouge
                .definite_cells,
            3
        );
        let report = target
            .check_stock_with_ceiling(
                &stock,
                &"0".repeat(64),
                &|xy, heights| allowance.ceiling(xy, heights),
                &cancel,
            )
            .unwrap();
        assert_eq!(report.gouge.definite_cells, 2);
        for index in [too_deep, unrelated] {
            assert!(
                report
                    .findings
                    .iter()
                    .any(|finding| finding.cell_index as usize == index
                        && finding.gouge == Assessment::DefiniteExcess)
            );
        }
    }
}
