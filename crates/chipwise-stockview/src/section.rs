//! Planar and periodically connected material charts.
pub(crate) mod samples;
pub(crate) mod tiles;
use samples::Key as SampleKey;

use crate::{
    Bitmap, Grid2, MAX_CELLS, PlaneFrame, Result, StockBlank, StockError, StockModel, StockView,
    bits, positive,
    views::{frame_key, geometry, lift, rect_key},
};
use chipwise_geom::{
    Aabb2, Aabb3, ChartGeometry, Contour2, Point2, Point3, PointIn, Region2, Rigid, StandardChart,
    Unit3, Vec2, Vec3, glam::DQuat,
};
use rayon::prelude::*;
use serde::Serialize;
use std::{collections::BTreeMap, f64::consts::TAU, sync::Arc};

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CylinderChart {
    origin: Point3,
    axis: Unit3,
    reference: Unit3,
    radius: f64,
}

impl CylinderChart {
    pub fn new(origin: Point3, axis: Unit3, reference: Vec3, radius: f64) -> Result<Self> {
        positive(radius, "Cylinder chart radius must be positive and finite")?;
        let reference = Unit3::new(reference)
            .filter(|r| r.get().cross(axis.get()).length() > 1e-12)
            .and_then(|r| Unit3::new(axis.get().cross(r.get()).cross(axis.get())))
            .ok_or(StockError::InvalidInput("Invalid cylinder chart reference"))?;
        if !origin.is_finite()
            || !(TAU * radius).is_finite()
            || !(origin.abs() + Vec3::splat(radius)).is_finite()
        {
            return Err(StockError::InvalidInput("Unrepresentable cylinder chart"));
        }
        Ok(Self {
            origin,
            axis,
            reference,
            radius,
        })
    }

    pub fn origin(self) -> Point3 {
        self.origin
    }
    pub fn axis(self) -> Unit3 {
        self.axis
    }
    pub fn reference(self) -> Unit3 {
        self.reference
    }
    pub fn radius(self) -> f64 {
        self.radius
    }
    pub fn period(self) -> f64 {
        TAU * self.radius
    }

    /// Lift either a canonical or an unwrapped chart point, (axial, arc length).
    pub fn lift(self, point: Point2) -> Result<Point3> {
        let lifted = self.lift_point(point);
        if !lifted.is_finite() {
            return Err(StockError::InvalidInput(
                "Unrepresentable cylinder chart coordinate",
            ));
        }
        Ok(lifted)
    }

    fn lift_point(self, point: Point2) -> Point3 {
        self.lift_at_radius(point, self.radius)
    }

    #[inline]
    fn lift_at_radius(self, point: Point2, level_radius: f64) -> Point3 {
        let (sin, cos) = (point.y.rem_euclid(self.period()) / self.radius).sin_cos();
        self.origin
            + self.axis.get() * point.x
            + level_radius
                * (self.reference.get() * cos + self.axis.get().cross(self.reference.get()) * sin)
    }

    fn key(self) -> impl Iterator<Item = u64> {
        bits(
            self.origin
                .to_array()
                .into_iter()
                .chain(self.axis.get().to_array())
                .chain(self.reference.get().to_array())
                .chain([self.radius]),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PlaneSection {
    /// Each outer loop is CCW and owns its immediate CW holes.
    pub region: Region2,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CylinderSection {
    pub chart: CylinderChart,
    pub components: Vec<PeriodicComponent>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeriodicComponent {
    /// A material seed in the canonical strip, or on its seam.
    pub representative: Point2,
    /// All oriented boundaries with material to their left.
    pub boundaries: Vec<PeriodicLoop>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeriodicLoop {
    /// Includes the lifted end. It equals the start plus (0, winding * period).
    pub points: Vec<Point2>,
    pub winding: i32,
}

pub(crate) fn plane(
    model: &impl StockModel,
    frame: &PlaneFrame,
    clip: Option<Aabb2>,
    pitch: f64,
) -> Result<Arc<PlaneSection>> {
    positive(pitch, "Section pitch must be positive and finite")?;
    if let Some(rect) = clip {
        Grid2::new(rect, [1, 1])?;
    }
    let mut key = frame_key(frame);
    key.push(pitch.to_bits());
    key.extend(clip.into_iter().flat_map(rect_key));
    crate::cached(model.cache().map(|cache| &cache.planes), key, || {
        let inverse = frame.inverse();
        let projected =
            corners(model.bounds()).map(|p| inverse.apply_point(PointIn::new(p)).into_inner());
        if projected.iter().any(|point| !point.is_finite()) {
            return Err(StockError::InvalidInput(
                "Unrepresentable plane chart coordinates",
            ));
        }
        let extent = Aabb3::from_points(projected);
        let domain = intersect(
            Aabb2 {
                min: extent.min.truncate(),
                max: extent.max.truncate(),
            },
            clip,
        );
        let Some(domain) = domain.filter(|_| extent.min.z <= 0.0 && extent.max.z >= 0.0) else {
            return Ok(PlaneSection {
                region: Region2::default(),
            });
        };
        let tolerance = model.analytic().map_or(pitch, |a| pitch.min(a.tolerance())) * 1e-7;
        let contours = if let Some(analytic) = model.analytic() {
            let polygon = analytic_polygon(
                analytic.blank(),
                frame,
                domain,
                pitch.min(analytic.tolerance()),
            )?;
            contour(polygon, tolerance)?.into_iter().collect()
        } else {
            let mut lattice =
                Lattice::layout(domain, pitch, false, |p| model.contains(lift(frame, p)))?;
            if let Some((store, material)) = model.cache().and_then(|cache| cache.section_source(0))
            {
                let key = SampleKey {
                    material,
                    frame: *frame,
                    grid: lattice.grid,
                    kind: samples::Kind::Slice(tolerance),
                };
                store.slice(key, || {
                    lattice.sample_plane(model, frame, tiles::Query::Plane, || true);
                    lattice
                        .loops()
                        .into_iter()
                        .filter_map(|(_, boundary)| {
                            clean_vertices(boundary.points, tolerance).map(Vec::into_boxed_slice)
                        })
                        .collect()
                })?
            } else {
                lattice.sample_plane(model, frame, tiles::Query::Plane, || true);
                lattice
                    .loops()
                    .into_iter()
                    .filter_map(|(_, boundary)| contour(boundary.points, tolerance).transpose())
                    .collect::<Result<Vec<_>>>()?
            }
        };
        let region = Region2::from_contours(contours, tolerance).map_err(geometry)?;
        Ok(PlaneSection { region })
    })
}

pub(crate) fn plane_bitmap(
    model: &impl StockModel,
    frame: &PlaneFrame,
    domain: Aabb2,
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    let grid = Grid2::from_pitch(domain, pitch)?;
    if rect_corners(domain)
        .into_iter()
        .any(|point| !lift(frame, point).is_finite())
    {
        return Err(StockError::InvalidInput(
            "Unrepresentable plane chart coordinates",
        ));
    }
    let key = [0]
        .into_iter()
        .chain(frame_key(frame))
        .chain(grid.key())
        .collect();
    crate::cached(model.cache().map(|cache| &cache.bitmaps), key, || {
        let inside = |p| model.contains(lift(frame, p));
        if let Some(material) = model
            .cache()
            .and_then(|cache| cache.plane_tiles.as_ref())
            .and_then(|charts| {
                charts.sample(
                    tiles::Query::Bitmap,
                    frame,
                    grid,
                    |x, y| grid.center(x, y).expect("inside chart"),
                    inside,
                    || true,
                )
            })
        {
            return Ok(Bitmap {
                grid,
                periodic_rows: false,
                material,
            });
        }
        Ok(bitmap(grid, false, inside))
    })
}

pub(crate) fn above(
    model: &impl StockModel,
    frame: &PlaneFrame,
    clip: Option<Aabb2>,
    pitch: f64,
) -> Result<Arc<PlaneSection>> {
    positive(pitch, "Section pitch must be positive and finite")?;
    if let Some(rect) = clip {
        Grid2::new(rect, [1, 1])?;
    }
    let mut key = frame_key(frame);
    key.extend([pitch.to_bits(), 0]);
    key.extend(clip.into_iter().flat_map(rect_key));
    crate::cached(model.cache().map(|cache| &cache.planes), key, || {
        let inverse = frame.inverse();
        let points =
            corners(model.bounds()).map(|p| inverse.apply_point(PointIn::new(p)).into_inner());
        if points.iter().any(|p| !p.is_finite()) {
            return Err(StockError::InvalidInput(
                "Unrepresentable plane chart coordinates",
            ));
        }
        let extent = Aabb3::from_points(points);
        if extent.max.z <= 0.0 || model.is_empty() {
            return Ok(PlaneSection {
                region: Region2::default(),
            });
        }
        let Some(domain) = intersect(
            Aabb2 {
                min: extent.min.truncate(),
                max: extent.max.truncate(),
            },
            clip,
        ) else {
            return Ok(PlaneSection {
                region: Region2::default(),
            });
        };
        let tolerance = pitch * 1e-7;
        if let Some(analytic) = model.analytic() {
            let matrix = frame.to_matrix();
            let axis = matrix.z_axis.truncate();
            let polygon = match analytic.blank() {
                StockBlank::Box(bounds) => Some(box_projection(bounds, frame, domain)),
                StockBlank::Cylinder { start, end, radius }
                    if clip.is_none() && (end - start).normalize().cross(axis).length() < 1e-12 =>
                {
                    let center = inverse
                        .apply_point(PointIn::new(start))
                        .into_inner()
                        .truncate();
                    return Ok(PlaneSection {
                        region: Region2::circle(center, radius).map_err(geometry)?,
                    });
                }
                _ => None,
            };
            if let Some(polygon) = polygon {
                let contours = contour(polygon, tolerance)?.into_iter().collect();
                return Ok(PlaneSection {
                    region: Region2::from_contours(contours, tolerance).map_err(geometry)?,
                });
            }
        }
        let up = frame
            .apply_unit(chipwise_geom::UnitIn::new(Unit3::Z))
            .into_inner();
        let failed = std::sync::OnceLock::new();
        let mut lattice = Lattice::layout(domain, pitch, false, |p| {
            match model.has_material_above(lift(frame, p), up) {
                Ok(inside) => inside,
                Err(error) => {
                    let _ = failed.set(error);
                    true
                }
            }
        })?;
        if model.empty_section_above(frame, domain, lattice.grid.len()) {
            return Ok(PlaneSection {
                region: Region2::default(),
            });
        }
        let source = model.cache().and_then(|cache| cache.section_source(0));
        let memo = source.as_ref().map(|(store, material)| {
            (
                store,
                SampleKey {
                    material: *material,
                    frame: *frame,
                    grid: lattice.grid,
                    kind: samples::Kind::Above,
                },
            )
        });
        // Save the sampled boundaries, before pitch-dependent cleanup.
        // Never share Region2's mutable lazy caches across snapshots.
        let loops = if let Some(points) = memo.and_then(|(store, key)| store.above(&key)) {
            points
        } else {
            lattice.sample_plane(model, frame, tiles::Query::Above, || failed.get().is_none());
            let points: Vec<_> = lattice
                .loops()
                .into_iter()
                .map(|(_, boundary)| boundary.points)
                .collect();
            if let Some((store, key)) = memo.filter(|_| failed.get().is_none()) {
                store.insert_above(key, &points);
            }
            points
        };
        let contours = loops
            .into_iter()
            .filter_map(|points| contour(points, tolerance).transpose())
            .collect::<Result<Vec<_>>>()?;
        if let Some(error) = failed.into_inner() {
            return Err(error);
        }
        Ok(PlaneSection {
            region: Region2::from_contours(contours, tolerance).map_err(geometry)?,
        })
    })
}

/// How far above the plane a proof starts, in millimetres: the
/// replay's own contact resolution. Posting moves a cut's end face by half
/// an output step, a twentieth of this at 0.0001 mm.
const FLOOR_PROOF_OFFSET_MM: f64 = 1e-3;

/// See [crate::StockView::section_near].
pub(crate) fn near(
    model: &impl StockModel,
    frame: &PlaneFrame,
    clip: Option<Aabb2>,
    pitch: f64,
    band: f64,
) -> Result<Arc<PlaneSection>> {
    positive(pitch, "Section pitch must be positive and finite")?;
    positive(band, "Section band must be positive and finite")?;
    if let Some(rect) = clip {
        Grid2::new(rect, [1, 1])?;
    }
    let mut key = frame_key(frame);
    key.extend([pitch.to_bits(), band.to_bits(), 2]);
    key.extend(clip.into_iter().flat_map(rect_key));
    crate::cached(model.cache().map(|cache| &cache.planes), key, || {
        let inverse = frame.inverse();
        let points =
            corners(model.bounds()).map(|p| inverse.apply_point(PointIn::new(p)).into_inner());
        if points.iter().any(|p| !p.is_finite()) {
            return Err(StockError::InvalidInput(
                "Unrepresentable plane chart coordinates",
            ));
        }
        let extent = Aabb3::from_points(points);
        let domain = intersect(
            Aabb2 {
                min: extent.min.truncate(),
                max: extent.max.truncate(),
            },
            clip,
        );
        // Only stock reaching into the band can have its top there.
        let Some(domain) =
            domain.filter(|_| !model.is_empty() && extent.max.z >= -band && extent.min.z <= band)
        else {
            return Ok(PlaneSection {
                region: Region2::default(),
            });
        };
        let up = frame
            .apply_unit(chipwise_geom::UnitIn::new(Unit3::Z))
            .into_inner();
        let proof = band - FLOOR_PROOF_OFFSET_MM;
        // A cell this read adds holds stock the samples put within the band
        // of the plane. A cut on another axis withdraws it only where it
        // swept the cell from the plane up through the band and a further
        // sampling error, a margin for a surface the samples miss. That is
        // all the proof claims: it takes back this read's own cells, never
        // stock read elsewhere. Stock the samples show higher in the column,
        // an overhang included, is not this read's and stays stock wherever
        // the stock above the band is read.
        let (low, high) = (FLOOR_PROOF_OFFSET_MM, band + model.sampling_error());
        // A read that fails counts as stock, and is reported.
        let failed = std::sync::OnceLock::new();
        let above = |point: Point3| {
            model.has_material_above(point, up).unwrap_or_else(|error| {
                let _ = failed.set(error);
                true
            })
        };
        // The corners of the prism over the lattice cell around `p`, through
        // that height. The lattice's own pitch is no coarser than `pitch`,
        // so the prisms cover the whole domain, between the samples too.
        let half = 0.5 * pitch;
        let swept = |p: Point2| {
            let corners = std::array::from_fn(|corner| {
                let side = |bit: usize| if corner & bit == 0 { -half } else { half };
                let height = if corner & 4 == 0 { low } else { high };
                lift(frame, p + Vec2::new(side(1), side(2))) + up.get() * height
            });
            high > low && model.hull_cleared(&corners)
        };
        let in_band = |p| {
            let on = lift(frame, p);
            above(on - up.get() * band) && !above(on + up.get() * band)
        };
        let keep = |p| {
            !(proof > 0.0
                && model.floor_cleared(
                    lift(frame, p) + up.get() * FLOOR_PROOF_OFFSET_MM,
                    up,
                    proof,
                ))
                && !swept(p)
        };
        let mut lattice = Lattice::layout(domain, pitch, false, |p| in_band(p) && keep(p))?;
        // The candidate centres depend only on material. The current history
        // may remove some of them. Edge refinement always asks both live.
        if let Some((store, material)) = model
            .cache()
            .and_then(|cache| cache.section_source(lattice.nx * lattice.ny))
        {
            let key = SampleKey {
                material,
                frame: *frame,
                grid: lattice.grid,
                kind: samples::Kind::Near(band),
            };
            let mut candidates = if let Some(values) = store.get(&key) {
                values
            } else {
                let samples = Lattice::layout(domain, pitch, false, in_band)?.sample_material();
                if failed.get().is_none() {
                    store.insert(key, &samples);
                }
                samples
            };
            if !candidates.contains(&true) && failed.get().is_none() {
                return Ok(PlaneSection {
                    region: Region2::default(),
                });
            }
            candidates
                .par_iter_mut()
                .enumerate()
                .for_each(|(i, inside)| {
                    if *inside {
                        *inside = keep(lattice.point(i % lattice.nx, i / lattice.nx));
                    }
                });
            lattice.material = candidates;
        } else if !lattice.sample_uncut_box(model, frame) {
            lattice.material = lattice.sample_material();
        }
        let tolerance = pitch * 1e-7;
        let contours = lattice
            .loops()
            .into_iter()
            .filter_map(|(_, boundary)| contour(boundary.points, tolerance).transpose())
            .collect::<Result<Vec<_>>>()?;
        if let Some(error) = failed.into_inner() {
            return Err(error);
        }
        Ok(PlaneSection {
            region: Region2::from_contours(contours, tolerance).map_err(geometry)?,
        })
    })
}

fn box_projection(bounds: Aabb3, frame: &PlaneFrame, domain: Aabb2) -> Vec<Point2> {
    // Eliminate the axial coordinate from the box half-spaces and z >= 0.
    // In the projection every lower bound on z must be below every upper bound.
    let matrix = frame.to_matrix();
    let origin = lift(frame, Point2::ZERO);
    let mut polygon = rect_corners(domain).to_vec();
    let mut lower = vec![(Vec2::ZERO, 0.0)];
    let mut upper = Vec::new();
    for i in 0..3 {
        for (sign, end) in [(1.0, bounds.max[i]), (-1.0, bounds.min[i])] {
            let offset = sign * (end - origin[i]);
            let xy = sign * Vec2::new(matrix.x_axis[i], matrix.y_axis[i]);
            let z = sign * matrix.z_axis[i];
            if z > 0.0 {
                upper.push((xy / z, offset / z));
            } else if z < 0.0 {
                lower.push((xy / z, offset / z));
            } else {
                clip_polygon(&mut polygon, |p| xy.dot(p) - offset);
            }
        }
    }
    for (a, b) in lower {
        for &(c, d) in &upper {
            clip_polygon(&mut polygon, |p| (c - a).dot(p) + b - d);
        }
    }
    polygon
}

pub(crate) fn cylinder(
    model: &impl StockModel,
    chart: &CylinderChart,
    clip: Option<[f64; 2]>,
    pitch: f64,
) -> Result<Arc<CylinderSection>> {
    positive(pitch, "Section pitch must be positive and finite")?;
    if let Some(axial) = clip {
        cylinder_domain(chart, axial)?;
    }
    let key = chart
        .key()
        .chain(bits([pitch]))
        .chain(clip.into_iter().flatten().map(f64::to_bits))
        .collect();
    crate::cached(model.cache().map(|cache| &cache.cylinders), key, || {
        let mut axial = corners(model.bounds()).map(|p| (p - chart.origin).dot(chart.axis.get()));
        axial.sort_unstable_by(f64::total_cmp);
        let mut limits = [axial[0], axial[7]];
        if let Some([lo, hi]) = clip {
            limits = [lo.max(limits[0]), hi.min(limits[1])];
        }
        let make = |components| {
            Ok(CylinderSection {
                chart: *chart,
                components,
            })
        };
        if !limits.into_iter().all(f64::is_finite) {
            return Err(StockError::InvalidInput(
                "Unrepresentable cylinder chart coordinates",
            ));
        }
        if limits[0] >= limits[1] {
            return make(Vec::new());
        }
        if let Some(analytic) = model.analytic() {
            return make(crate::analytic_shell::components(
                analytic,
                *chart,
                limits,
                pitch.min(analytic.tolerance()),
            )?);
        }
        let domain = cylinder_domain(chart, limits)?;
        let lattice =
            Lattice::sample(domain, pitch, true, |p| model.contains(chart.lift_point(p)))?;
        let mut labels = vec![usize::MAX; lattice.material.len()];
        let mut components = Vec::new();
        let mut queue = Vec::new();
        for seed in 0..labels.len() {
            if !lattice.material[seed] || labels[seed] != usize::MAX {
                continue;
            }
            let label = components.len();
            labels[seed] = label;
            components.push(PeriodicComponent {
                representative: lattice.point(seed % lattice.nx, seed / lattice.nx),
                boundaries: Vec::new(),
            });
            queue.clear();
            queue.push(seed);
            let mut cursor = 0;
            while let Some(&index) = queue.get(cursor) {
                cursor += 1;
                let [x, y] = [index % lattice.nx, index / lattice.nx];
                let next_row = (y + 1) % lattice.ny;
                let prev_row = (y + lattice.ny - 1) % lattice.ny;
                for neighbor in [
                    x.checked_sub(1).map(|_| index - 1),
                    (x + 1 < lattice.nx).then_some(index + 1),
                    Some(x + next_row * lattice.nx),
                    Some(x + prev_row * lattice.nx),
                ]
                .into_iter()
                .flatten()
                {
                    if lattice.material[neighbor] && labels[neighbor] == usize::MAX {
                        labels[neighbor] = label;
                        queue.push(neighbor);
                    }
                }
            }
        }
        for (seed, boundary) in lattice.loops() {
            components[labels[seed]].boundaries.push(boundary);
        }
        make(components)
    })
}

pub(crate) fn cylinder_bitmap(
    model: &impl StockModel,
    chart: &CylinderChart,
    axial: [f64; 2],
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    let grid = Grid2::from_pitch(cylinder_domain(chart, axial)?, pitch)?;
    let key = [1]
        .into_iter()
        .chain(chart.key())
        .chain(grid.key())
        .collect();
    crate::cached(model.cache().map(|cache| &cache.bitmaps), key, || {
        Ok(bitmap(grid, true, |p| model.contains(chart.lift_point(p))))
    })
}

pub(crate) fn chart_bitmap(
    stock: &impl StockModel,
    chart: &dyn ChartGeometry,
    depth: f64,
    domain: Aabb2,
    pitch: f64,
) -> Result<Arc<Bitmap>> {
    if !depth.is_finite() {
        return Err(StockError::InvalidInput("Chart depth must be finite"));
    }
    match chart.standard() {
        Some(StandardChart::Plane(frame)) => {
            let frame = if depth == 0.0 {
                frame
            } else {
                Rigid::from_rotation_translation(DQuat::IDENTITY, Vec3::Z * depth)
                    .map_err(geometry)?
                    .then(frame)
            };
            plane_bitmap(stock, &frame, domain, pitch)
        }
        Some(StandardChart::Cylinder {
            origin,
            axis,
            radius,
            radial,
            ..
        }) => {
            let shell = CylinderChart {
                origin,
                axis,
                reference: radial,
                radius,
            };
            let period = shell.period();
            if depth == 0.0 && domain.min.y == 0.0 && domain.max.y == period {
                return cylinder_bitmap(stock, &shell, [domain.min.x, domain.max.x], pitch);
            }

            // The native method's complete strip uses its physical radius for
            // coordinates. Retain the reference-radius grid for offset and
            // clipped queries, and use the same analytic cylinder lift.
            let level_radius = radius + depth;
            positive(
                level_radius,
                "Cylinder chart level radius must be positive and finite",
            )?;
            sample_chart_bitmap(domain, pitch, period, |p| {
                Ok(stock
                    .occupied(shell.lift_at_radius(p, level_radius))?
                    .inside)
            })
        }
        _ => sample_chart_bitmap(domain, pitch, chart.period().map_or(0.0, |p| p.y), |p| {
            chart_occupied(stock, chart, depth, p)
        }),
    }
}

fn sample_chart_bitmap(
    domain: Aabb2,
    pitch: f64,
    period: f64,
    occupied: impl Fn(Point2) -> Result<bool> + Sync,
) -> Result<Arc<Bitmap>> {
    let grid = Grid2::from_pitch(domain, pitch)?;
    let material = (0..grid.len())
        .into_par_iter()
        .map(|i| occupied(grid.at(i)))
        .collect::<Result<_>>()?;
    Ok(Arc::new(Bitmap {
        grid,
        periodic_rows: period > 0.0 && domain.min.y + period == domain.max.y,
        material,
    }))
}

fn chart_occupied(
    stock: &(impl StockView + ?Sized),
    chart: &dyn ChartGeometry,
    depth: f64,
    point: Point2,
) -> Result<bool> {
    let lifted = chart.lift(point, depth).map_err(geometry)?;
    Ok(stock.occupied(lifted.point)?.inside)
}

pub(crate) fn material_intervals(
    stock: &(impl StockView + ?Sized),
    chart: &dyn ChartGeometry,
    depth: f64,
    fixed: f64,
    [low, high]: [f64; 2],
    pitch: f64,
) -> Result<Vec<[f64; 2]>> {
    positive(pitch, "Fibre pitch must be positive and finite")?;
    let length = high - low;
    if !depth.is_finite() || !fixed.is_finite() || !length.is_finite() || length <= 0.0 {
        return Err(StockError::InvalidInput("Invalid chart fibre"));
    }
    let cells = (length / pitch).ceil().max(1.0) as usize;
    if cells > MAX_CELLS {
        return Err(StockError::LimitExceeded(
            "Stock fibre exceeds the cell budget",
        ));
    }
    let step = length / cells as f64;
    if low + 0.5 * step <= low || high - 0.5 * step >= high {
        return Err(StockError::InvalidInput(
            "Fibre has unrepresentable cell coordinates",
        ));
    }
    let mut intervals = Vec::new();
    let mut start = None;
    for cell in 0..cells {
        let mid = low + step * (cell as f64 + 0.5);
        let occupied = chart_occupied(stock, chart, depth, Point2::new(fixed, mid))?;
        match (occupied, start) {
            (true, None) => start = Some(low + step * cell as f64),
            (false, Some(from)) => {
                intervals.push([from, low + step * cell as f64]);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(from) = start {
        intervals.push([from, high]);
    }
    Ok(intervals)
}

fn cylinder_domain(chart: &CylinderChart, axial: [f64; 2]) -> Result<Aabb2> {
    if axial.into_iter().any(|x| {
        !(chart.origin.abs() + chart.axis.get().abs() * x.abs() + Vec3::splat(chart.radius))
            .is_finite()
    }) {
        return Err(StockError::InvalidInput(
            "Unrepresentable cylinder chart coordinates",
        ));
    }
    let domain = Aabb2 {
        min: Point2::new(axial[0], 0.0),
        max: Point2::new(axial[1], chart.period()),
    };
    Grid2::new(domain, [1, 1])?;
    Ok(domain)
}

fn bitmap(grid: Grid2, periodic_rows: bool, inside: impl Fn(Point2) -> bool + Sync) -> Bitmap {
    let material = (0..grid.len())
        .into_par_iter()
        .map(|i| inside(grid.at(i)))
        .collect();
    Bitmap {
        grid,
        periodic_rows,
        material,
    }
}

pub(crate) fn corners(bounds: Aabb3) -> [Point3; 8] {
    std::array::from_fn(|i| {
        Point3::from_array(std::array::from_fn(|axis| {
            if i & (1 << axis) == 0 {
                bounds.min[axis]
            } else {
                bounds.max[axis]
            }
        }))
    })
}

fn rect_corners(r: Aabb2) -> [Point2; 4] {
    [
        r.min,
        Point2::new(r.max.x, r.min.y),
        r.max,
        Point2::new(r.min.x, r.max.y),
    ]
}

fn intersect(bounds: Aabb2, clip: Option<Aabb2>) -> Option<Aabb2> {
    let result = clip.map_or(bounds, |clip| Aabb2 {
        min: bounds.min.max(clip.min),
        max: bounds.max.min(clip.max),
    });
    result.min.cmplt(result.max).all().then_some(result)
}

fn analytic_polygon(
    blank: StockBlank,
    frame: &PlaneFrame,
    domain: Aabb2,
    tolerance: f64,
) -> Result<Vec<Point2>> {
    let mut polygon = rect_corners(domain).to_vec();
    let origin = lift(frame, Point2::ZERO);
    let matrix = frame.to_matrix();
    let x = matrix.x_axis.truncate();
    let y = matrix.y_axis.truncate();
    let mut clip = |n: Vec3, offset: f64| {
        let a = Vec2::new(n.dot(x), n.dot(y));
        clip_polygon(&mut polygon, |p| a.dot(p) - offset);
    };
    match blank {
        StockBlank::Box(b) => {
            for i in 0..3 {
                let n = Vec3::AXES[i];
                clip(n, b.max[i] - origin[i]);
                clip(-n, origin[i] - b.min[i]);
            }
        }
        StockBlank::Cylinder { start, end, radius } => {
            let axis =
                Unit3::new(end - start).ok_or(StockError::InvalidInput("Invalid cylinder"))?;
            let normal = x.cross(y);
            let [d0, d1] = [(start - origin).dot(normal), (end - origin).dot(normal)];
            let spread = radius * normal.cross(axis.get()).length();
            if d0.min(d1) > spread || d0.max(d1) < -spread {
                return Ok(Vec::new());
            }
            clip(axis.get(), (end - origin).dot(axis.get()));
            clip(-axis.get(), (origin - start).dot(axis.get()));
            let (u, v) = axis.any_orthonormal_pair();
            let normal_alignment = axis.get().dot(x.cross(y)).abs();
            if normal_alignment <= 8.0 * f64::EPSILON {
                let n = axis.get().cross(x.cross(y));
                let d = (origin - start).dot(x.cross(y)).abs();
                if d >= radius {
                    return Ok(Vec::new());
                }
                let half = ((radius - d) * (radius + d)).sqrt();
                clip(n, half + (start - origin).dot(n));
                clip(-n, half + (origin - start).dot(n));
            } else {
                // Circumscribed section. Radial error grows by at most
                // 1 / |plane_normal·cylinder_axis| in the plane.
                let count = circle_segments(radius, tolerance * normal_alignment, true)?;
                for i in 0..count {
                    let (sin, cos) = (TAU * i as f64 / count as f64).sin_cos();
                    let n = u.get() * cos + v.get() * sin;
                    clip(n, radius + (start - origin).dot(n));
                }
            }
        }
    }
    Ok(polygon)
}

pub(crate) fn circle_segments(radius: f64, tolerance: f64, outer: bool) -> Result<usize> {
    let sagitta = if outer {
        tolerance / (1.0 + tolerance / radius)
    } else {
        tolerance
    };
    let half_angle = 2.0 * chipwise_trig::asin((sagitta / (2.0 * radius)).sqrt().min(1.0));
    let count = (std::f64::consts::PI / half_angle).ceil().max(8.0) as usize;
    if count > 32_768 {
        return Err(StockError::LimitExceeded(
            "Circle tessellation exceeds the segment budget",
        ));
    }
    Ok(count)
}

fn clip_polygon(polygon: &mut Vec<Point2>, distance: impl Fn(Point2) -> f64) {
    let mut old = std::mem::take(polygon);
    let Some(mut from) = old.last().copied() else {
        return;
    };
    let mut a = distance(from);
    polygon.reserve(old.len());
    for to in old.drain(..) {
        let b = distance(to);
        if (a > 0.0) != (b > 0.0) {
            polygon.push(from.lerp(to, a / (a - b)));
        }
        if b <= 0.0 {
            polygon.push(to);
        }
        from = to;
        a = b;
    }
}

fn contour(points: Vec<Point2>, tolerance: f64) -> Result<Option<Contour2>> {
    clean_vertices(points, tolerance)
        .map(|cleaned| Contour2::from_bulges(&cleaned, true, tolerance).map_err(geometry))
        .transpose()
}

fn clean_vertices(mut points: Vec<Point2>, tolerance: f64) -> Option<Vec<[f64; 3]>> {
    points.dedup_by(|a, b| a.distance(*b) <= tolerance);
    if points.len() > 1 && points[0].distance(points[points.len() - 1]) <= tolerance {
        points.pop();
    }
    if points.len() < 3 {
        return None;
    }
    let mut cleaned = Vec::new();
    for i in 0..points.len() {
        let a = points[(i + points.len() - 1) % points.len()];
        let b = points[i];
        let c = points[(i + 1) % points.len()];
        if (b - a).perp_dot(c - b).abs() > tolerance * (c - a).length() || (b - a).dot(c - b) <= 0.0
        {
            cleaned.push([b.x, b.y, 0.0]);
        }
    }
    (cleaned.len() >= 3).then_some(cleaned)
}

// One padded, centre-sampled domain. Index edges canonically across the
// periodic seam and store the lift *change* of each directed connection.
struct Lattice<F> {
    grid: Grid2,
    nx: usize,
    ny: usize,
    periodic: bool,
    material: Vec<bool>,
    uniform: Option<bool>,
    inside: F,
}

type Edge = (usize, usize, bool); // lower endpoint x/y, vertical
struct Next {
    edge: Edge,
    point: Point2,
    lift: i32,
    seed: usize,
}

impl<F: Fn(Point2) -> bool + Sync> Lattice<F> {
    fn layout(domain: Aabb2, pitch: f64, periodic: bool, inside: F) -> Result<Self> {
        let grid = Grid2::from_pitch(domain, pitch)?;
        let [cols, rows] = grid.dimensions();
        // Three rows are needed to distinguish positive and negative
        // connections when both cross a periodic two-row lattice.
        let rows = if periodic { rows.max(3) } else { rows };
        let grid = Grid2::new(domain, [cols, rows])?;
        let [nx, ny] = [cols + 2, rows + if periodic { 0 } else { 2 }];
        if nx * ny > crate::MAX_CELLS {
            return Err(StockError::LimitExceeded(
                "Padded section exceeds the cell budget",
            ));
        }
        Ok(Self {
            grid,
            nx,
            ny,
            periodic,
            material: Vec::new(),
            uniform: None,
            inside,
        })
    }

    fn sample_material(&self) -> Vec<bool> {
        (0..self.nx * self.ny)
            .into_par_iter()
            .map(|i| self.sampled(self.point(i % self.nx, i / self.nx)))
            .collect()
    }

    fn sample(domain: Aabb2, pitch: f64, periodic: bool, inside: F) -> Result<Self> {
        let mut lattice = Self::layout(domain, pitch, periodic, inside)?;
        lattice.material = lattice.sample_material();
        Ok(lattice)
    }

    fn sample_plane(
        &mut self,
        model: &impl StockModel,
        frame: &PlaneFrame,
        query: tiles::Query,
        valid: impl Fn() -> bool,
    ) {
        if self.sample_uncut_box(model, frame) {
            return;
        }
        self.material = model
            .cache()
            .and_then(|cache| cache.plane_tiles.as_ref())
            .and_then(|charts| {
                charts.sample(
                    query,
                    frame,
                    self.grid,
                    |x, y| self.point(x, y),
                    |p| self.sampled(p),
                    valid,
                )
            })
            .unwrap_or_else(|| self.sample_material());
    }

    // On a native box seed every column starts full, with no cutting history.
    // On the signed translations recognized by plane_bounds, all interior
    // centres have the same axial coordinate. Slice, above and near therefore
    // have one answer throughout the half-open transverse bounds. Ask the
    // original predicate even at the top and bottom, preserving its rounding.
    fn sample_uncut_box(&mut self, model: &impl StockModel, frame: &PlaneFrame) -> bool {
        if !model.cache().is_some_and(|cache| cache.uncut_box) {
            return false;
        }
        let domain = self.grid.domain();
        let centres = Aabb2 {
            min: self.point(1, 1),
            max: self.point(self.nx - 2, self.ny - 2),
        };
        // Check actual rounded centres and padding. Neither a clipped
        // sliver nor a large translation need leave a half-cell margin.
        if !self.point(0, 0).cmplt(domain.min).all()
            || !self.point(self.nx - 1, self.ny - 1).cmpgt(domain.max).all()
            || !centres.min.cmpge(domain.min).all()
            || !centres.max.cmple(domain.max).all()
        {
            return false;
        }
        let Some((bounds, _, _)) = crate::commit::read_tiles::plane_bounds(frame, centres) else {
            return false;
        };
        let stock = model.bounds();
        if !(0..2).all(|i| bounds.min[i] >= stock.min[i] && bounds.max[i] < stock.max[i]) {
            return false;
        }
        self.uniform = Some(self.sampled(centres.min));
        true
    }

    fn point(&self, x: usize, y: usize) -> Point2 {
        self.grid.domain().min
            + self.grid.pitch()
                * Vec2::new(
                    x as f64 - 0.5,
                    y as f64 + if self.periodic { 0.5 } else { -0.5 },
                )
    }

    fn sampled(&self, mut p: Point2) -> bool {
        if self.periodic {
            p.y = p.y.rem_euclid(self.grid.domain().max.y);
        }
        (p.x >= self.grid.domain().min.x
            && p.x <= self.grid.domain().max.x
            && p.y >= self.grid.domain().min.y
            && p.y <= self.grid.domain().max.y)
            && (self.inside)(p)
    }

    fn edge_point(&self, (x, y, vertical): Edge) -> Point2 {
        let a = self.point(x, y);
        let b = self.point(x + usize::from(!vertical), y + usize::from(vertical));
        let mut lo: f64 = 0.0;
        let mut hi: f64 = 1.0;
        let sign = match self.uniform {
            Some(_) => x != 0 && y != 0 && x + 1 < self.nx && y + 1 < self.ny,
            None => self.material[x + self.nx * y],
        };
        for _ in 0..18 {
            let mid = lo.midpoint(hi);
            if self.sampled(a.lerp(b, mid)) == sign {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        // Keep adjacent crossings distinct if the boundary hits a sample vertex.
        let mut p = a.lerp(b, lo.midpoint(hi).clamp(1e-5, 1.0 - 1e-5));
        p.x =
            p.x.clamp(self.grid.domain().min.x, self.grid.domain().max.x);
        if !self.periodic {
            p.y =
                p.y.clamp(self.grid.domain().min.y, self.grid.domain().max.y);
        }
        p
    }

    // A full rectangular array with a one-cell empty border has exactly
    // one crossing per perimeter edge. Walk in the same order as the
    // general tracer, from its lexicographically first edge (0, 1, false)
    // around seed (1, 1). Keep the same bisection on every edge.
    fn perimeter(&self) -> PeriodicLoop {
        let (right, top) = (self.nx - 2, self.ny - 2);
        let edges = std::iter::once((0, 1, false))
            .chain((1..=right).map(|x| (x, 0, true)))
            .chain((1..=top).map(|y| (right, y, false)))
            .chain((1..=right).rev().map(|x| (x, top, true)))
            .chain((2..=top).rev().map(|y| (0, y, false)))
            .collect::<Vec<_>>();
        let mut points: Vec<_> = edges
            .into_par_iter()
            .map(|edge| self.edge_point(edge))
            .collect();
        // The ordinary loop adds a zero lift to every point after the
        // first, including the closing copy. Preserve signed zeros too.
        points.push(points[0]);
        for p in &mut points[1..] {
            *p += Point2::ZERO;
        }
        PeriodicLoop { points, winding: 0 }
    }

    fn loops(&self) -> Vec<(usize, PeriodicLoop)> {
        if let Some(full) = self.uniform {
            return if full {
                vec![(1 + self.nx, self.perimeter())]
            } else {
                Vec::new()
            };
        }
        // Find the crossings row by row, then place them, all in parallel:
        // each crossing's point is a search along its own edge.
        let rows = self.ny - usize::from(!self.periodic);
        let crossings: Vec<_> = (0..rows)
            .into_par_iter()
            .flat_map_iter(|y| {
                let y1 = (y + 1) % self.ny;
                let lifts = [0, 0, i32::from(y1 == 0), 0];
                (0..self.nx - 1).flat_map(move |x| {
                    let corners = [
                        x + self.nx * y,
                        x + 1 + self.nx * y,
                        x + 1 + self.nx * y1,
                        x + self.nx * y1,
                    ];
                    let signs = corners.map(|index| self.material[index]);
                    let sides = [
                        (x, y, false),
                        (x + 1, y, true),
                        (x, y1, false),
                        (x, y, true),
                    ];
                    let mixed = signs.iter().any(|s| *s != signs[0]);
                    (0..4)
                        .filter(move |&out| mixed && signs[out] && !signs[(out + 1) % 4])
                        .map(move |out| {
                            let mut start = out;
                            while signs[(start + 3) % 4] {
                                start = (start + 3) % 4;
                            }
                            let enter = (start + 3) % 4;
                            (
                                sides[out],
                                sides[enter],
                                lifts[enter] - lifts[out],
                                corners[out],
                            )
                        })
                })
            })
            .collect();
        let points: Vec<_> = crossings
            .par_iter()
            .map(|&(side, ..)| self.edge_point(side))
            .collect();
        let mut edges = BTreeMap::new();
        for ((side, edge, lift, seed), point) in crossings.into_iter().zip(points) {
            edges.insert(
                side,
                Next {
                    edge,
                    point,
                    lift,
                    seed,
                },
            );
        }
        let period = if self.periodic {
            self.grid.domain().max.y
        } else {
            0.0
        };
        let mut loops = Vec::new();
        while let Some((start, first)) = edges.pop_first() {
            let mut points = vec![first.point];
            let mut destination = first.edge;
            let mut winding = first.lift;
            while destination != start {
                let Some(next) = edges.remove(&destination) else {
                    break;
                };
                points.push(next.point + Point2::new(0.0, f64::from(winding) * period));
                winding += next.lift;
                destination = next.edge;
            }
            if destination == start {
                points.push(first.point + Point2::new(0.0, f64::from(winding) * period));
                loops.push((first.seed, PeriodicLoop { points, winding }));
            }
        }
        loops
    }
}
