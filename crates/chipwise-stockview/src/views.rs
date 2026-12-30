//! Height and radial dilation fields on rectangular, cell-centred grids.
use crate::{
    Key, MAX_CELLS, PlaneFrame, Profile, Result, StockError, StockModel, bits, nonnegative,
    positive,
};
use chipwise_cutter::ProfileSegment;
use chipwise_geom::{Aabb2, Point2, Point3, PointIn, Unit3, UnitIn, Vec2};
use rayon::prelude::*;
use serde::Serialize;
use std::sync::Arc;

/// Rectangle sampled at pixel centres, with X varying fastest.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Grid2 {
    domain: Aabb2,
    dimensions: [usize; 2],
    pitch: Vec2,
    /// The corner the cell centres are measured from, and the cell of that
    /// grid this one starts at. A grid made by [Self::window] keeps both
    /// from the grid it was cut from; any other grid starts at its own
    /// corner.
    #[serde(skip)]
    origin: Point2,
    #[serde(skip)]
    first: [usize; 2],
}

impl Grid2 {
    pub fn new(domain: Aabb2, dimensions: [usize; 2]) -> Result<Self> {
        let size = domain.extent();
        if !domain.min.is_finite()
            || !domain.max.is_finite()
            || !size.is_finite()
            || size.min_element() <= 0.0
        {
            return Err(StockError::InvalidInput("Invalid chart rectangle"));
        }
        if dimensions.contains(&0) {
            return Err(StockError::InvalidInput("Grid dimensions must be positive"));
        }
        if dimensions[0]
            .checked_mul(dimensions[1])
            .is_none_or(|n| n > MAX_CELLS)
        {
            return Err(StockError::LimitExceeded(
                "Stock grid exceeds the cell budget",
            ));
        }
        let pitch = size / Vec2::new(dimensions[0] as f64, dimensions[1] as f64);
        if !pitch.is_finite()
            || pitch.min_element() <= 0.0
            || (domain.min + pitch * 0.5).cmple(domain.min).any()
            || (domain.max - pitch * 0.5).cmpge(domain.max).any()
        {
            return Err(StockError::InvalidInput(
                "Grid has unrepresentable cell coordinates",
            ));
        }
        Ok(Self {
            domain,
            dimensions,
            pitch,
            origin: domain.min,
            first: [0, 0],
        })
    }

    /// The cells of this grid in a range of columns and rows, as a grid of
    /// their own. Its cells are this grid's cells: [Self::center] gives the
    /// same centres, bit for bit, so a field sampled on a window holds the
    /// values the whole field holds there. Its domain is the rectangle those
    /// cells cover, to rounding.
    pub fn window(
        self,
        columns: std::ops::Range<usize>,
        rows: std::ops::Range<usize>,
    ) -> Result<Self> {
        if columns.is_empty()
            || rows.is_empty()
            || columns.end > self.dimensions[0]
            || rows.end > self.dimensions[1]
        {
            return Err(StockError::InvalidInput("Grid window is outside its grid"));
        }
        let first = [self.first[0] + columns.start, self.first[1] + rows.start];
        let dimensions = [columns.len(), rows.len()];
        let corner = |cells: [usize; 2]| {
            self.origin + self.pitch * Vec2::new(cells[0] as f64, cells[1] as f64)
        };
        Ok(Self {
            domain: Aabb2 {
                min: corner(first),
                max: corner([first[0] + dimensions[0], first[1] + dimensions[1]]),
            },
            dimensions,
            pitch: self.pitch,
            origin: self.origin,
            first,
        })
    }

    pub fn from_pitch(domain: Aabb2, pitch: f64) -> Result<Self> {
        positive(pitch, "Grid pitch must be positive and finite")?;
        let size = domain.extent() / pitch;
        Self::new(domain, [size.x.ceil() as usize, size.y.ceil() as usize])
    }

    pub fn domain(self) -> Aabb2 {
        self.domain
    }

    pub fn dimensions(self) -> [usize; 2] {
        self.dimensions
    }

    pub fn pitch(self) -> Vec2 {
        self.pitch
    }

    pub fn len(self) -> usize {
        self.dimensions[0] * self.dimensions[1]
    }

    pub fn is_empty(self) -> bool {
        false
    }

    pub fn center(self, col: usize, row: usize) -> Option<Point2> {
        (col < self.dimensions[0] && row < self.dimensions[1]).then(|| self.cell(col, row))
    }

    pub(crate) fn at(self, i: usize) -> Point2 {
        let width = self.dimensions[0];
        self.cell(i % width, i / width)
    }

    fn cell(self, col: usize, row: usize) -> Point2 {
        let [col, row] = [self.first[0] + col, self.first[1] + row];
        self.origin + self.pitch * Vec2::new(col as f64 + 0.5, row as f64 + 0.5)
    }

    /// Exact sampling identity including the parent origin of a clipped window.
    pub fn sampling_bits(self) -> impl Iterator<Item = u64> {
        self.key()
    }

    pub(crate) fn key(self) -> impl Iterator<Item = u64> {
        [
            self.dimensions[0] as u64,
            self.dimensions[1] as u64,
            self.first[0] as u64,
            self.first[1] as u64,
        ]
        .into_iter()
        .chain(rect_key(self.domain))
        .chain(bits([self.origin.x, self.origin.y]))
    }
}

pub(crate) fn rect_key(rect: Aabb2) -> impl Iterator<Item = u64> {
    bits([rect.min.x, rect.min.y, rect.max.x, rect.max.y])
}

pub(crate) fn frame_key(frame: &PlaneFrame) -> Key {
    frame.representation_bits().to_vec()
}

pub(crate) fn lift(frame: &PlaneFrame, point: Point2) -> Point3 {
    frame
        .apply_point(PointIn::new(point.extend(0.0)))
        .into_inner()
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Bitmap {
    pub grid: Grid2,
    pub periodic_rows: bool,
    pub material: Vec<bool>,
}

impl Bitmap {
    /// Row grows along chart Y or S, wrapping when periodic. Column grows along X.
    pub fn at(&self, col: usize, row: usize) -> Option<bool> {
        let [nx, ny] = self.grid.dimensions();
        (col < nx && (self.periodic_rows || row < ny))
            .then(|| self.material.get(col + nx * (row % ny)).copied())
            .flatten()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeightField {
    pub grid: Grid2,
    pub heights_mm: Vec<Option<f64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DropField {
    pub grid: Grid2,
    pub tip_heights_mm: Vec<Option<f64>>,
}

/// Cells along one side of a tile in [top_within].
const TILE_CELLS: usize = 32;

/// The greatest of `heights` at the cell centres of `grid` within `reach`
/// of `center`, or `None` when none of them holds material. `heights` gives
/// the field over a window of the grid. With `tiles` the windows are fixed
/// tiles of the grid, so a cache of fields serves every footprint that
/// reaches a tile; without, one window covers the footprint. Either way the
/// heights are the grid's own ([Grid2::window]), so the answer is the same.
pub(crate) fn top_within(
    grid: Grid2,
    center: Point2,
    reach: f64,
    tiles: bool,
    heights: impl Fn(Grid2) -> Result<Arc<HeightField>>,
) -> Result<Option<f64>> {
    let pitch = grid.pitch();
    let [nx, ny] = grid.dimensions();
    let min = grid.domain().min;
    let cell = |value: f64, pitch: f64, count: usize| {
        ((value / pitch).floor().max(0.0) as usize).min(count - 1)
    };
    if center.x + reach < min.x
        || center.y + reach < min.y
        || center.x - reach > grid.domain().max.x
        || center.y - reach > grid.domain().max.y
    {
        return Ok(None);
    }
    let columns = cell(center.x - reach - min.x, pitch.x, nx)
        ..cell(center.x + reach - min.x, pitch.x, nx) + 1;
    let rows = cell(center.y - reach - min.y, pitch.y, ny)
        ..cell(center.y + reach - min.y, pitch.y, ny) + 1;
    // The window holding a cell: its tile, or the footprint's own.
    let window = |column: usize, row: usize| {
        if tiles {
            let span = |cell: usize, count: usize| {
                let first = cell / TILE_CELLS * TILE_CELLS;
                first..(first + TILE_CELLS).min(count)
            };
            (span(column, nx), span(row, ny))
        } else {
            (columns.clone(), rows.clone())
        }
    };
    let mut top: Option<f64> = None;
    // The window the last cell was in: neighbouring cells share it.
    let mut held: Option<([usize; 2], Arc<HeightField>)> = None;
    for row in rows.clone() {
        for column in columns.clone() {
            let Some(at) = grid.center(column, row) else {
                continue;
            };
            if at.distance_squared(center) > reach * reach {
                continue;
            }
            let (along, across) = window(column, row);
            let first = [along.start, across.start];
            if held.as_ref().is_none_or(|(known, _)| *known != first) {
                held = Some((first, heights(grid.window(along, across)?)?));
            }
            let Some((_, field)) = &held else {
                unreachable!("a window was just read");
            };
            let [width, _] = field.grid.dimensions();
            if let Some(height) = field.heights_mm[column - first[0] + width * (row - first[1])] {
                top = Some(top.map_or(height, |top| top.max(height)));
            }
        }
    }
    Ok(top)
}

pub(crate) fn heightfield(
    model: &impl StockModel,
    frame: &PlaneFrame,
    grid: Grid2,
) -> Result<Arc<HeightField>> {
    let mut key = frame_key(frame);
    key.extend(grid.key());
    crate::cached(model.cache().map(|cache| &cache.heights), key, || {
        let up = frame.apply_unit(UnitIn::new(Unit3::Z)).into_inner();
        if [
            grid.domain.min,
            grid.domain.max,
            Point2::new(grid.domain.min.x, grid.domain.max.y),
            Point2::new(grid.domain.max.x, grid.domain.min.y),
        ]
        .into_iter()
        .any(|p| !lift(frame, p).is_finite())
        {
            return Err(StockError::InvalidInput(
                "Unrepresentable heightfield coordinates",
            ));
        }
        let heights_mm = (0..grid.len())
            .into_par_iter()
            .map(|i| model.height(lift(frame, grid.at(i)), up))
            .collect::<Result<Vec<_>>>()?;
        Ok(HeightField { grid, heights_mm })
    })
}

pub(crate) fn drop_field(
    model: &impl StockModel,
    frame: &PlaneFrame,
    grid: Grid2,
    cutter: &Profile,
    allowance: f64,
) -> Result<Arc<DropField>> {
    nonnegative(allowance, "Cutter allowance must be finite and nonnegative")?;
    let mut key = frame_key(frame);
    key.extend(grid.key());
    key.push(allowance.to_bits());
    key.extend(profile_key(cutter));
    crate::cached(model.cache().map(|cache| &cache.drops), key, || {
        let inverted = cutter.inverted().offset(allowance).map_err(geometry)?;
        let top = inverted.z_range().1;
        let kernel = inverted.translated(-top).map_err(geometry)?;
        let radius = kernel.max_radius();
        // Include neighbouring source heights outside the requested output rectangle.
        let [nx, ny] = grid.dimensions();
        let kx = (radius / grid.pitch.x).ceil() as usize;
        let ky = (radius / grid.pitch.y).ceil() as usize;
        let padded = |n: usize, k: usize| {
            n.checked_add(k.saturating_mul(2))
                .ok_or(StockError::LimitExceeded(
                    "Drop kernel exceeds the grid budget",
                ))
        };
        let [px, py] = [padded(nx, kx)?, padded(ny, ky)?];
        let padding = grid.pitch * Vec2::new(kx as f64, ky as f64);
        let input = Grid2::new(
            Aabb2 {
                min: grid.domain.min - padding,
                max: grid.domain.max + padding,
            },
            [px, py],
        )?;
        let klen = (2 * kx + 1).saturating_mul(2 * ky + 1);
        if grid.len().saturating_mul(klen) > 1_000_000_000 {
            return Err(StockError::LimitExceeded(
                "Drop field exceeds the work budget",
            ));
        }
        let height = heightfield(model, frame, input)?;
        let stencil: Vec<_> = (0..=2 * ky)
            .flat_map(|y| (0..=2 * kx).map(move |x| (x, y)))
            .filter_map(|(x, y)| {
                let d = ((x as f64 - kx as f64) * grid.pitch.x)
                    .hypot((y as f64 - ky as f64) * grid.pitch.y);
                upper_at_radius(&kernel, d).map(|h| (x + y * px, h + top))
            })
            .collect();
        let tip_heights_mm = (0..grid.len())
            .into_par_iter()
            .map(|i| {
                let start = i % nx + i / nx * px;
                stencil
                    .iter()
                    .filter_map(|&(offset, dz)| height.heights_mm[start + offset].map(|h| h + dz))
                    .reduce(f64::max)
            })
            .collect();
        Ok(DropField {
            grid,
            tip_heights_mm,
        })
    })
}

pub(crate) fn profile_key(cutter: &Profile) -> Key {
    let mut key = Vec::new();
    for &segment in cutter.segments() {
        key.extend(bits([
            segment.start().r,
            segment.start().z,
            segment.end().r,
            segment.end().z,
        ]));
        key.push(segment.role() as u64);
        match segment {
            ProfileSegment::Line { .. } => key.push(0),
            ProfileSegment::Arc { center, ccw, .. } => {
                key.extend([1, center.r.to_bits(), center.z.to_bits(), u64::from(ccw)]);
            }
        }
    }
    key
}

fn upper_at_radius(profile: &Profile, radius: f64) -> Option<f64> {
    // Every meridian slab is monotone in radius apart from arcs with a
    // radial extremum, which the cutter's bounding-cylinder query retains.
    let (mut lo, mut hi) = profile.z_range();
    if radius > profile.max_radius() {
        return None;
    }
    if profile.radius_at(hi).is_some_and(|r| r >= radius) {
        return Some(hi);
    }
    for _ in 0..45 {
        let middle = lo.midpoint(hi);
        if profile
            .bounding_cylinder(middle, hi)
            .is_some_and(|c| c.r_max >= radius)
        {
            lo = middle;
        } else {
            hi = middle;
        }
    }
    Some(lo.midpoint(hi))
}

pub(crate) fn geometry(error: impl std::fmt::Display) -> StockError {
    StockError::Geometry(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_matrices_can_sample_different_material() {
        use crate::{AnalyticStock, StockBlank};
        use chipwise_geom::{Aabb3, glam::DQuat};

        // The same cyclic permutation, evaluated via two different
        // formulas. Quaternion rotation cancels the small Z coordinate
        // between two terms of magnitude 64 mm.
        let exact = PlaneFrame::from_axes(Point3::ZERO, Unit3::Y, Unit3::Z, 0.).unwrap();
        let ordinary = PlaneFrame::from_rotation_translation(
            DQuat::from_xyzw(0.5, 0.5, 0.5, 0.5),
            Point3::ZERO,
        )
        .unwrap();
        assert_eq!(exact.to_matrix(), ordinary.to_matrix());
        let h = f64::EPSILON;
        let grid = Grid2::new(
            Aabb2 {
                min: Point2::new(127., 0.),
                max: Point2::new(129., 2. * h),
            },
            [1, 1],
        )
        .unwrap();
        assert_eq!(lift(&exact, grid.at(0)).z, h);
        assert_eq!(lift(&ordinary, grid.at(0)).z, 0.);
        let source = || {
            AnalyticStock::new(
                StockBlank::Box(Aabb3 {
                    min: Point3::new(-1., 127., h / 2.),
                    max: Point3::new(1., 129., 1.),
                }),
                0.01,
            )
            .unwrap()
        };
        let a = heightfield(&source(), &exact, grid).unwrap();
        let b = heightfield(&source(), &ordinary, grid).unwrap();
        assert_eq!(a.heights_mm, [Some(1.)]);
        assert_eq!(b.heights_mm, [None]);
        for order in [[exact, ordinary], [ordinary, exact]] {
            let stock = source();
            for frame in order {
                let result = heightfield(&stock, &frame, grid).unwrap();
                let expected = if frame == exact { &a } else { &b };
                assert_eq!(result.heights_mm, expected.heights_mm);
                let again = heightfield(&stock, &frame, grid).unwrap();
                assert!(Arc::ptr_eq(&result, &again));
            }
        }
    }

    /// A field whose height at a centre is a fixed function of its bits,
    /// with holes, read through windows as a stock would give them.
    fn synthetic(window: Grid2) -> Result<Arc<HeightField>> {
        let heights_mm = (0..window.len())
            .map(|i| {
                let at = window.at(i);
                let bits = at.x.to_bits() ^ at.y.to_bits().rotate_left(29);
                let mixed = bits.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 40;
                (mixed % 7 != 0).then(|| (mixed % 1000) as f64 * 0.01 + at.x * 0.1)
            })
            .collect();
        Ok(Arc::new(HeightField {
            grid: window,
            heights_mm,
        }))
    }

    #[test]
    fn a_footprint_top_is_the_same_from_tiles_and_from_its_own_window() {
        let grid = Grid2::from_pitch(
            Aabb2 {
                min: Point2::new(-13.7, 4.1),
                max: Point2::new(61.9, 47.3),
            },
            0.37,
        )
        .unwrap();
        let whole = synthetic(grid).unwrap();
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut random = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut empty = 0;
        for _ in 0..500 {
            let center = Point2::new(-20.0 + 90.0 * random(), -2.0 + 56.0 * random());
            let reach = 0.1 + 9.0 * random();
            let brute = (0..grid.len())
                .filter(|&i| grid.at(i).distance_squared(center) <= reach * reach)
                .filter_map(|i| whole.heights_mm[i])
                .reduce(f64::max);
            for tiles in [true, false] {
                let top = top_within(grid, center, reach, tiles, synthetic).unwrap();
                assert_eq!(
                    top.map(f64::to_bits),
                    brute.map(f64::to_bits),
                    "{center:?} {reach} tiles {tiles}"
                );
            }
            empty += usize::from(brute.is_none());
        }
        assert!(empty > 10 && empty < 300, "{empty} footprints off the grid");
    }
}
