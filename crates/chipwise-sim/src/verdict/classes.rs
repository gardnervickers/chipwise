//! Native labels run-length encoded along X. Regions use face adjacency
//! between runs, so a large volume of excess does not need a queue of voxels.
use super::*;
use std::collections::{HashMap, VecDeque};

pub(super) const MAX_RUNS: usize = 8_000_000;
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
    /// One-based cell offset inside a verdict block. A cycle through the
    /// runs of a component preserves its connectivity on cache hits.
    next: u16,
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
        self.append(Run {
            row: self.row,
            start: self.x,
            end,
            deepest: self.x,
            class: cell.class,
            tied: end - self.x > 1,
            next: 0,
            distance: cell.distance,
        });
    }

    fn append(&mut self, next: Run) {
        debug_assert_eq!(self.x, next.start);
        if let Some(run) = self.runs.last_mut().filter(|run| {
            run.row == self.row
                && run.class == next.class
                && run.cell().region() == next.cell().region()
        }) {
            run.end = next.end;
            if next.distance > run.distance {
                run.distance = next.distance;
                run.deepest = next.deepest;
                run.tied = next.tied;
            } else if next.distance == run.distance {
                run.tied = true;
            }
        } else {
            self.runs.push(next);
        }
        self.x = next.end;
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
    pub(super) fn bytes(&self) -> usize {
        self.runs.capacity() * size_of::<Run>() + self.rows.capacity() * size_of::<u32>()
    }

    pub(super) fn len(&self) -> usize {
        self.runs.len()
    }

    /// The block keeps X runs, with X in grid coordinates. A row's maxima
    /// and multiplicity are sufficient to join it to adjacent blocks.
    pub(super) fn block(
        begin: [usize; 3],
        end: [usize; 3],
        canceled: &AtomicBool,
        interior: bool,
        mut cell: impl FnMut([usize; 3]) -> Cell,
    ) -> Result<Self, String> {
        let mut runs = Vec::new();
        let mut rows = Vec::with_capacity((end[1] - begin[1]) * (end[2] - begin[2]) + 1);
        for z in begin[2]..end[2] {
            check_canceled(canceled)?;
            for y in begin[1]..end[1] {
                let row = rows.len() as u32;
                rows.push(runs.len() as u32);
                let mut writer = RowWriter {
                    runs: &mut runs,
                    row,
                    x: begin[0] as u16,
                };
                if interior {
                    writer.push(
                        end[0] as u16,
                        Cell {
                            class: STOCK,
                            distance: 0.0,
                        },
                    );
                    continue;
                }
                for x in begin[0]..end[0] {
                    writer.push((x + 1) as u16, cell([x, y, z]));
                }
            }
        }
        rows.push(runs.len() as u32);
        let mut block = Self {
            nx: end[0] - begin[0],
            rows,
            runs,
        };
        block.link_components(begin, end);
        Ok(block)
    }

    /// Record each block's local face-connected components. The global
    /// join then needs only the faces on the six sides of each block.
    fn link_components(&mut self, begin: [usize; 3], end: [usize; 3]) {
        const _: () = assert!(REPLAY_TILE.pow(3) <= u16::MAX as usize);
        let ny = end[1] - begin[1];
        let nz = end[2] - begin[2];
        let mut seen = vec![false; self.runs.len()];
        let mut queue = Vec::new();
        for id in 0..self.runs.len() {
            let Some(kind) = self.runs[id].cell().region() else {
                continue;
            };
            if seen[id] {
                continue;
            }
            seen[id] = true;
            queue.clear();
            queue.push(id);
            let mut i = 0;
            while let Some(&current) = queue.get(i) {
                self.adjacent(current, ny, nz, false, |neighbor| {
                    if !seen[neighbor] && self.runs[neighbor].cell().region() == Some(kind) {
                        seen[neighbor] = true;
                        queue.push(neighbor);
                    }
                });
                i += 1;
                let next = self.runs[queue.get(i).copied().unwrap_or(id)];
                let row = next.row as usize;
                let local = next.start as usize - begin[0]
                    + REPLAY_TILE * (row % ny + REPLAY_TILE * (row / ny));
                self.runs[current].next = (local + 1) as u16;
            }
        }
    }

    pub(super) fn join(
        grid: Grid,
        blocks: &[(Arc<VerdictBlock>, Option<[u8; 32]>)],
        canceled: &AtomicBool,
    ) -> Result<Self, String> {
        let [_, ny, _] = grid.dims;
        let [bx, by, _] = grid.dims.map(|n| n.div_ceil(REPLAY_TILE));
        let (joined, _) = Self::build(grid, canceled, |row, writer, _| {
            let y = row % ny;
            let z = row / ny;
            let start = (z / REPLAY_TILE * by + y / REPLAY_TILE) * bx;
            let height = REPLAY_TILE.min(ny - y / REPLAY_TILE * REPLAY_TILE);
            let local = z % REPLAY_TILE * height + y % REPLAY_TILE;
            for (block, _) in &blocks[start..start + bx] {
                let Block::Cells { runs, .. } = &block.0 else {
                    unreachable!("cell block")
                };
                for &segment in &runs.runs[runs.row(local)] {
                    // Keep the local run boundaries. Merging at an X seam
                    // would drop one of the two component links.
                    writer.runs.push(Run {
                        row: row as u32,
                        ..segment
                    });
                    writer.x = segment.end;
                }
            }
        })?;
        Ok(joined)
    }

    pub(super) fn labels(&self) -> Vec<u8> {
        self.runs
            .iter()
            .flat_map(|run| std::iter::repeat_n(run.class, (run.end - run.start) as usize))
            .collect()
    }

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

    pub(super) fn regions(
        &self,
        sim: &Simulation,
        part: &PartMesh,
        canceled: &AtomicBool,
    ) -> Result<Vec<Region>, String> {
        let grid = sim.grid();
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
                    distance = distance.min(sim.authorized_distance(sim.removal(source), point));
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
                    sim.end_time(),
                    canceled,
                )?);
                Ok(())
            },
        )?;
        Ok(regions)
    }

    fn adjacent(
        &self,
        id: usize,
        ny: usize,
        nz: usize,
        seams_only: bool,
        mut add: impl FnMut(usize),
    ) {
        let run = self.runs[id];
        let row = run.row as usize;
        let y = row % ny;
        let z = row / ny;
        let face = |p: usize| !seams_only || p.is_multiple_of(REPLAY_TILE);
        let same = self.row(row);
        if id > same.start && face(run.start as usize) {
            add(id - 1);
        }
        if id + 1 < same.end && face(run.end as usize) {
            add(id + 1);
        }
        let neighbors = [
            (y > 0 && face(y)).then(|| row - 1),
            (y + 1 < ny && face(y + 1)).then_some(row + 1),
            (z > 0 && face(z)).then(|| row - ny),
            (z + 1 < nz && face(z + 1)).then_some(row + ny),
        ];
        for row in neighbors.into_iter().flatten() {
            let row = self.row(row);
            let first = self.runs[row.clone()].partition_point(|other| other.end <= run.start);
            for neighbor in row.start + first..row.end {
                if self.runs[neighbor].start >= run.end {
                    break;
                }
                add(neighbor);
            }
        }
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
                if run.next != 0 {
                    let next = (run.next - 1) as usize;
                    let within = [
                        next % REPLAY_TILE,
                        next / REPLAY_TILE % REPLAY_TILE,
                        next / (REPLAY_TILE * REPLAY_TILE),
                    ];
                    let neighbor =
                        std::array::from_fn(|a| start[a] / REPLAY_TILE * REPLAY_TILE + within[a]);
                    add(self.at(grid.index(neighbor)));
                }
                self.adjacent(id, ny, nz, run.next != 0, add);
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
        let grid = self.grid();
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
        let grid = self.grid();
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
                    samples,
                );
                writer.push((x + 1) as u16, cell);
            }
        })?;
        profile_phase("part classification", started);
        let started = std::time::Instant::now();
        self.regions = runs.regions(self, part, canceled)?;
        profile_phase("region grouping", started);
        self.classes = Classes::Runs(runs);
        self.final_deviation = samples;
        self.summarize_regions();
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
        let grid = self.grid();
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

/// A three-arm cross leaves its block along all axes. The first maximum
/// in row order is X; the first in the voxel BFS is Y, tied with Z.
#[test]
fn joined_blocks_preserve_face_adjacency_and_bfs_ties() {
    let n = REPLAY_TILE + 2;
    let grid = Grid::new([0.; 3], [n as f64; 3], 1.).unwrap();
    let classify = |p: [usize; 3]| {
        if p.iter().filter(|&&v| v == 0).count() >= 2 || p == [n - 1; 3] {
            let peak = p[0] == n - 1 || p[1] == n - 2 || p[2] == n - 2;
            Cell {
                class: LEFTOVER,
                distance: if peak { 2. } else { 1. },
            }
        } else {
            Cell::default()
        }
    };
    let mut blocks = Vec::new();
    for z in [0, REPLAY_TILE] {
        for y in [0, REPLAY_TILE] {
            for x in [0, REPLAY_TILE] {
                let begin = [x, y, z];
                let end = begin.map(|i| (i + REPLAY_TILE).min(n));
                let runs = RunGrid::block(begin, end, &NEVER_CANCELED, false, classify).unwrap();
                blocks.push((
                    Arc::new(VerdictBlock(Block::Cells {
                        runs,
                        samples: Samples::default(),
                    })),
                    None,
                ));
            }
        }
    }
    let joined = RunGrid::join(grid, &blocks, &NEVER_CANCELED).unwrap();
    let mut found = Vec::new();
    joined
        .visit_components(
            grid,
            |_, i| classify(grid.xyz(i)).distance,
            &NEVER_CANCELED,
            |_, c, _| {
                found.push((c.count, grid.xyz(c.deepest)));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(found, vec![(3 * n - 2, [0, n - 2, 0]), (1, [n - 1; 3])]);
}
