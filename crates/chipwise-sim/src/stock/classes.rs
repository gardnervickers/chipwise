//! Native labels run-length encoded along X. Regions use face adjacency
//! between runs, so a large volume of excess does not need a queue of voxels.
use super::*;
use std::collections::{HashMap, VecDeque};

const MAX_RUNS: usize = 8_000_000;
const MAX_TIE_WORDS: usize = 2_000_000;

pub(super) enum Classes {
    Unclassified,
    Dense(Vec<u8>),
    Runs(RunGrid),
}

impl Classes {
    pub(super) fn at(&self, index: usize) -> u8 {
        match self {
            Self::Unclassified => AIR,
            Self::Dense(cells) => cells[index],
            Self::Runs(grid) => grid.runs[grid.at(index)].class,
        }
    }

    pub(super) fn has_leftover(&self, start: usize, end: usize) -> bool {
        match self {
            Self::Unclassified => false,
            Self::Dense(cells) => cells[start..=end].contains(&LEFTOVER),
            Self::Runs(grid) => grid.runs[grid.at(start)..=grid.at(end)]
                .iter()
                .any(|run| run.class == LEFTOVER),
        }
    }

    pub(super) fn deviation_candidates(
        &self,
        row: usize,
        nx: usize,
        mut visit: impl FnMut(usize, u8),
    ) {
        let is_candidate = |class| matches!(class, LEFTOVER | GOUGE | COLLISION_GOUGE);
        match self {
            Self::Unclassified => {}
            Self::Dense(cells) => {
                for (x, &class) in cells[row * nx..(row + 1) * nx].iter().enumerate() {
                    if is_candidate(class) {
                        visit(x, class);
                    }
                }
            }
            Self::Runs(grid) => {
                for run in &grid.runs[grid.row(row)] {
                    if is_candidate(run.class) {
                        for x in run.start..run.end {
                            visit(x as usize, run.class);
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Run {
    row: u32,
    start: u16,
    end: u16,
    deepest: u16,
    class: u8,
    tied: bool,
    distance: f32,
}

struct RowWriter<'a> {
    runs: &'a mut Vec<Run>,
    row: u32,
    x: u16,
}

impl RowWriter<'_> {
    fn push(&mut self, end: u16, cell: Cell) {
        if self.x == end {
            return;
        }
        if let Some(run) = self.runs.last_mut().filter(|run| {
            run.row == self.row && run.class == cell.class && run.cell().region() == cell.region()
        }) {
            run.end = end;
            if cell.distance > run.distance {
                run.distance = cell.distance;
                run.deepest = self.x;
                run.tied = end - self.x > 1;
            } else if cell.distance == run.distance {
                run.tied = true;
            }
        } else {
            self.runs.push(Run {
                row: self.row,
                start: self.x,
                end,
                deepest: self.x,
                class: cell.class,
                tied: end - self.x > 1,
                distance: cell.distance,
            });
        }
        self.x = end;
    }
}

impl Run {
    fn cell(self) -> Cell {
        Cell {
            class: self.class,
            distance: self.distance,
        }
    }

    fn indices(self, nx: usize) -> std::ops::Range<usize> {
        let offset = self.row as usize * nx;
        offset + self.start as usize..offset + self.end as usize
    }
}

pub(super) struct RunGrid {
    nx: usize,
    rows: Vec<u32>,
    runs: Vec<Run>,
}

impl RunGrid {
    /// Generate rows in parallel, keeping only run endpoints and the largest
    /// deviation within each run. The run budget is shared by all workers.
    fn build(
        grid: Grid,
        canceled: &AtomicBool,
        write_row: impl Fn(usize, &mut RowWriter<'_>, &mut Samples) + Sync,
    ) -> Result<(Self, Samples), String> {
        let [nx, ny, nz] = grid.dims;
        let count = std::sync::atomic::AtomicUsize::new(0);
        let chunks = (0..(ny * nz).div_ceil(64))
            .into_par_iter()
            .map(|chunk| {
                let first = chunk * 64;
                let mut runs: Vec<Run> = Vec::new();
                let mut samples = Samples::default();
                for row in first..(first + 64).min(ny * nz) {
                    check_canceled(canceled)?;
                    let start = runs.len();
                    let mut writer = RowWriter {
                        runs: &mut runs,
                        row: row as u32,
                        x: 0,
                    };
                    write_row(row, &mut writer, &mut samples);
                    writer.push(nx as u16, Cell::default());
                    let added = runs.len() - start;
                    if count.fetch_add(added, Ordering::Relaxed) + added > MAX_RUNS {
                        return Err(format!(
                            "Stock classification needs more than {MAX_RUNS} voxel runs"
                        ));
                    }
                }
                Ok((runs, samples))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut runs = Vec::with_capacity(count.into_inner());
        let mut rows = Vec::with_capacity(ny * nz + 1);
        let mut samples = Samples::default();
        for (chunk, observations) in chunks {
            samples.merge(observations);
            for run in chunk {
                if run.start == 0 {
                    rows.push(runs.len() as u32);
                }
                runs.push(run);
            }
        }
        rows.push(runs.len() as u32);
        Ok((Self { nx, rows, runs }, samples))
    }

    fn row(&self, row: usize) -> std::ops::Range<usize> {
        self.rows[row] as usize..self.rows[row + 1] as usize
    }

    fn at(&self, index: usize) -> usize {
        let row = self.row(index / self.nx);
        let x = (index % self.nx) as u16;
        row.start + self.runs[row].partition_point(|run| run.end <= x)
    }

    fn regions(
        &self,
        sim: &Simulation,
        part: &PartMesh,
        canceled: &AtomicBool,
    ) -> Result<Vec<Region>, String> {
        let grid = sim.grid;
        let nx = grid.dims[0];
        let mut regions = Vec::new();
        self.visit_components(
            grid,
            |kind, index| {
                let indices = grid.xyz(index);
                let point = grid.point(indices);
                let mut distance = part.distance(point);
                if kind == RegionKind::Gouge
                    && sim.removal.is_some()
                    && let Material::Removed { source, .. } = sim.material(point, indices)
                {
                    distance =
                        distance.min(sim.authorized_distance(&sim.sweeps[source as usize], point));
                }
                distance as f32
            },
            canceled,
            |kind, component, members| {
                members.sort_unstable();
                regions.push(sim.region(
                    kind,
                    component,
                    members.iter().flat_map(|&id| self.runs[id].indices(nx)),
                    sim.moves.last().map_or(0.0, RecordedMove::end_time),
                    canceled,
                )?);
                Ok(())
            },
        )?;
        Ok(regions)
    }

    fn visit_components(
        &self,
        grid: Grid,
        distance_at: impl Fn(RegionKind, usize) -> f32,
        canceled: &AtomicBool,
        mut visit: impl FnMut(RegionKind, RegionCells, &mut [usize]) -> Result<(), String>,
    ) -> Result<(), String> {
        let [nx, ny, nz] = grid.dims;
        let mut seen = vec![false; self.runs.len()];
        let mut members = Vec::new();
        for (id, root) in self.runs.iter().enumerate() {
            if id % 2048 == 0 {
                check_canceled(canceled)?;
            }
            let Some(kind) = root.cell().region() else {
                continue;
            };
            if seen[id] {
                continue;
            }
            seen[id] = true;
            members.clear();
            members.push(id);
            let mut low = [usize::MAX; 3];
            let mut high = [0; 3];
            let mut count = 0;
            let mut deepest = id;
            let mut tied = root.tied;
            let mut next = 0;
            while let Some(&id) = members.get(next) {
                if next % 2048 == 0 {
                    check_canceled(canceled)?;
                }
                next += 1;
                let run = self.runs[id];
                let row = run.row as usize;
                let y = row % ny;
                let z = row / ny;
                let start = [run.start as usize, y, z];
                let end = [run.end as usize - 1, y, z];
                for axis in 0..3 {
                    low[axis] = low[axis].min(start[axis]);
                    high[axis] = high[axis].max(end[axis]);
                }
                count += (run.end - run.start) as usize;
                if run.distance > self.runs[deepest].distance {
                    deepest = id;
                    tied = run.tied;
                } else if id != deepest && run.distance == self.runs[deepest].distance {
                    tied = true;
                }

                let mut add = |neighbor: usize| {
                    if !seen[neighbor] && self.runs[neighbor].cell().region() == Some(kind) {
                        seen[neighbor] = true;
                        members.push(neighbor);
                    }
                };
                let same = self.row(row);
                if id > same.start {
                    add(id - 1);
                }
                if id + 1 < same.end {
                    add(id + 1);
                }
                let neighbors = [
                    (y > 0).then(|| row - 1),
                    (y + 1 < ny).then_some(row + 1),
                    (z > 0).then(|| row - ny),
                    (z + 1 < nz).then_some(row + ny),
                ];
                for row in neighbors.into_iter().flatten() {
                    let row = self.row(row);
                    let first =
                        self.runs[row.clone()].partition_point(|other| other.end <= run.start);
                    for neighbor in row.start + first..row.end {
                        if self.runs[neighbor].start >= run.end {
                            break;
                        }
                        add(neighbor);
                    }
                }
            }
            let run = self.runs[deepest];
            let deepest = if tied {
                self.first_deepest(
                    grid,
                    &distance_at,
                    kind,
                    root.indices(nx).start,
                    run.distance,
                    canceled,
                )?
            } else {
                run.row as usize * nx + run.deepest as usize
            };
            visit(
                kind,
                RegionCells {
                    min: std::array::from_fn(|axis| {
                        grid.coordinate(axis, low[axis]) - grid.pitch[axis] / 2.0
                    }),
                    max: std::array::from_fn(|axis| {
                        grid.coordinate(axis, high[axis]) + grid.pitch[axis] / 2.0
                    }),
                    deepest,
                    distance: run.distance,
                    count,
                },
                &mut members,
            )?;
        }
        Ok(())
    }

    /// The dense review picks the first deepest cell in voxel BFS order.
    /// Replay that order for tied maxima, with a packed, lazy visited set.
    fn first_deepest(
        &self,
        grid: Grid,
        distance_at: impl Fn(RegionKind, usize) -> f32,
        kind: RegionKind,
        root: usize,
        max: f32,
        canceled: &AtomicBool,
    ) -> Result<usize, String> {
        let mut seen = HashMap::<usize, u64>::from([(root / 64, 1 << (root % 64))]);
        let mut frontier = VecDeque::from([root]);
        while let Some(index) = frontier.pop_front() {
            if seen.len() > MAX_TIE_WORDS {
                return Err(format!(
                    "Tied stock deviation exceeds the region budget of {MAX_TIE_WORDS} visited words"
                ));
            }
            if index % 1024 == 0 {
                check_canceled(canceled)?;
            }
            let indices = grid.xyz(index);
            let run = self.runs[self.at(index)];
            if run.distance == max
                && (indices[0] == run.deepest as usize
                    || run.tied && distance_at(kind, index) == max)
            {
                return Ok(index);
            }
            for axis in 0..3 {
                for step in [-1, 1] {
                    let value = indices[axis] as isize + step;
                    if value < 0 || value >= grid.dims[axis] as isize {
                        continue;
                    }
                    let mut neighbor = indices;
                    neighbor[axis] = value as usize;
                    let neighbor = grid.index(neighbor);
                    if self.runs[self.at(neighbor)].cell().region() != Some(kind) {
                        continue;
                    }
                    let word = seen.entry(neighbor / 64).or_default();
                    let bit = 1 << (neighbor % 64);
                    if *word & bit == 0 {
                        *word |= bit;
                        frontier.push_back(neighbor);
                    }
                }
            }
        }
        unreachable!("component maximum belongs to a reachable run")
    }
}

impl Simulation {
    pub(super) fn scoped_leftover_witness_runs(
        &self,
        distance_at: impl Fn(usize) -> Option<f32> + Sync,
        canceled: &AtomicBool,
    ) -> Result<Option<Point>, String> {
        let Classes::Runs(source) = &self.classes else {
            return Ok(None);
        };
        let grid = self.grid;
        let nx = grid.dims[0];
        let started = std::time::Instant::now();
        let (runs, _) = RunGrid::build(grid, canceled, |row, writer, _| {
            for run in &source.runs[source.row(row)] {
                if run.class != LEFTOVER {
                    continue;
                }
                for x in run.start..run.end {
                    if let Some(distance) = distance_at(row * nx + usize::from(x)) {
                        writer.push(x, Cell::default());
                        writer.push(
                            x + 1,
                            Cell {
                                class: LEFTOVER,
                                distance,
                            },
                        );
                    }
                }
            }
        })?;
        profile_phase("leftover review classification", started);
        let started = std::time::Instant::now();
        let mut witness = None;
        runs.visit_components(
            grid,
            |_, index| distance_at(index).unwrap_or_default(),
            canceled,
            |_, component, _| {
                if witness.is_none_or(|(distance, _): (f32, usize)| {
                    !component.distance.total_cmp(&distance).is_lt()
                }) {
                    witness = Some((component.distance, component.deepest));
                }
                Ok(())
            },
        )?;
        profile_phase("leftover review grouping", started);
        Ok(witness.map(|(_, index)| grid.point(grid.xyz(index))))
    }

    pub(super) fn classify_runs(
        &mut self,
        part: &PartMesh,
        crossings: &[Vec<f64>],
        tolerance: f64,
        canceled: &AtomicBool,
    ) -> Result<(), String> {
        let grid = self.grid;
        let [nx, ny, _] = grid.dims;
        let started = std::time::Instant::now();
        let (runs, samples) = RunGrid::build(grid, canceled, |row, writer, samples| {
            let y = row % ny;
            let z = row / ny;
            let py = grid.coordinate(1, y);
            let pz = grid.coordinate(2, z);
            for x in 0..nx {
                let point = [grid.coordinate(0, x), py, pz];
                let cell = self.classify_cell(
                    [x, y, z],
                    point,
                    Some((part, &crossings[x + y * nx])),
                    tolerance,
                    |gouge, distance| samples.observe(gouge, distance),
                );
                writer.push((x + 1) as u16, cell);
            }
        })?;
        profile_phase("part classification", started);
        let started = std::time::Instant::now();
        self.regions = runs.regions(self, part, canceled)?;
        profile_phase("region grouping", started);
        self.summarize_regions();
        self.classes = Classes::Runs(runs);
        self.final_deviation = samples;
        Ok(())
    }

    pub(super) fn review_runs(
        &self,
        part: &PartMesh,
        in_scope: impl Fn(Point, &SurfaceHit) -> bool + Sync,
        represented: impl Fn(Point, &SurfaceHit) -> bool + Sync,
        canceled: &AtomicBool,
    ) -> Result<LeftoverReview, String> {
        let maximum = std::sync::atomic::AtomicU64::new(0);
        let grid = self.grid;
        let ny = grid.dims[1];
        let Classes::Runs(source) = &self.classes else {
            return Ok(LeftoverReview::default());
        };
        let started = std::time::Instant::now();
        let (runs, _) = RunGrid::build(grid, canceled, |row, writer, _| {
            let mut row_max = 0.0f64;
            for run in &source.runs[source.row(row)] {
                if run.class != LEFTOVER {
                    continue;
                }
                for x in run.start..run.end {
                    let point = grid.point([x as usize, row % ny, row / ny]);
                    let Some(hit) = part
                        .nearest_surface(point)
                        .filter(|hit| in_scope(point, hit))
                    else {
                        continue;
                    };
                    row_max = row_max.max(hit.distance);
                    if !represented(point, &hit) {
                        writer.push(x, Cell::default());
                        writer.push(
                            x + 1,
                            Cell {
                                class: LEFTOVER,
                                distance: hit.distance as f32,
                            },
                        );
                    }
                }
            }
            if row_max > 0.0 {
                maximum.fetch_max(row_max.to_bits(), Ordering::Relaxed);
            }
        })?;
        profile_phase("leftover review classification", started);
        let started = std::time::Instant::now();
        let regions = runs.regions(self, part, canceled)?;
        profile_phase("leftover review grouping", started);
        Ok(LeftoverReview {
            max_mm: f64::from_bits(maximum.into_inner()),
            regions,
        })
    }
}
