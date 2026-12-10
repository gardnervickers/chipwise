//! A stock-on-face finding depends on the native uncut stretches of each ray,
//! including their individual endpoints, and the oriented surface they meet.
//! Per-axis integer tallies yield the same area across worker counts.

use std::sync::Mutex;

use chipwise_cam::traces::{TraceStore, input_key};
use chipwise_dexel::stock::{UNCUT, axes, check_canceled};
use sha2::{Digest, Sha256};

use super::{AtomicBool, FaceInputs, Finding, Simulation};

pub(crate) struct Reviews(Mutex<TraceStore<[u8; 32], (), Vec<Finding>>>);

impl Default for Reviews {
    fn default() -> Self {
        Self(Mutex::new(TraceStore::new(64, 1024 * 1024)))
    }
}

impl Reviews {
    pub(crate) fn stats(&self) -> chipwise_cam::traces::TraceStats {
        self.0.lock().expect("stock-on-face traces").stats()
    }

    pub(super) fn findings(
        &self,
        stock: &Simulation,
        input: &FaceInputs<'_>,
        canceled: &AtomicBool,
    ) -> Result<Vec<Finding>, String> {
        if !self.0.lock().expect("stock-on-face traces").is_enabled() {
            return input.evaluate(stock, canceled);
        }
        let Some(stock_key) = stock_key(stock, canceled)? else {
            return input.evaluate(stock, canceled);
        };
        let Some(key) = input_key(&(stock_key, input)) else {
            return input.evaluate(stock, canceled);
        };
        if let Some(notes) = self
            .0
            .lock()
            .expect("stock-on-face traces")
            .get(&key, |(), _| true)
        {
            check_canceled(canceled)?;
            return Ok(notes.clone());
        }
        let findings = input.evaluate(stock, canceled)?;
        check_canceled(canceled)?;
        let bytes = serde_json::to_vec(&findings)
            .expect("findings serialize")
            .len();
        self.0
            .lock()
            .expect("stock-on-face traces")
            .insert(key, (), findings.clone(), bytes * 2);
        Ok(findings)
    }
}

fn stock_key(stock: &Simulation, canceled: &AtomicBool) -> Result<Option<[u8; 32]>, String> {
    check_canceled(canceled)?;
    let Some(mesh) = stock.part() else {
        return Ok(None);
    };
    let grid = stock.grid();
    let mut hash = Sha256::new();
    for n in grid.dims {
        hash.update((n as u64).to_le_bytes());
    }
    for coordinate in grid.min.into_iter().chain(grid.max).chain(grid.pitch) {
        hash.update(coordinate.to_le_bytes());
    }
    for axis in 0..3 {
        let (u, v) = axes(axis);
        let slots = grid.dims[u] * grid.dims[v];
        for slot in 0..slots {
            if slot % 1024 == 0 {
                check_canceled(canceled)?;
            }
            for run in stock.runs(axis, slot).filter(|run| run.source == UNCUT) {
                hash.update([1]);
                hash.update(run.range.low.to_le_bytes());
                hash.update(run.range.high.to_le_bytes());
            }
            hash.update([0]);
        }
    }
    hash.update(mesh.surface_fingerprint());
    Ok(Some(hash.finalize().into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stock_left::Owner;
    use chipwise_dexel::{
        part::PartMesh,
        stock::{Settings, StockShape},
    };
    use chipwise_sim::verdict::simulate_poses;
    use chipwise_verify::Context;
    use std::collections::BTreeMap;

    // A broad horizontal target with 2 mm of uncut stock above it.
    fn coupon(height: f64, face: usize, stock_top: f64, pitch: f64) -> Simulation {
        slab([4.0; 2], height, face, stock_top, pitch)
    }

    fn slab(
        [width, length]: [f64; 2],
        height: f64,
        face: usize,
        stock_top: f64,
        pitch: f64,
    ) -> Simulation {
        let positions = (0..8)
            .map(|index| {
                [
                    if index & 1 == 0 { 0. } else { width },
                    if index & 2 == 0 { 0. } else { length },
                    if index & 4 == 0 { 0. } else { height },
                ]
            })
            .collect();
        let triangles = vec![
            [0, 2, 1],
            [1, 2, 3],
            [4, 5, 7],
            [4, 7, 6],
            [0, 4, 6],
            [0, 6, 2],
            [1, 3, 7],
            [1, 7, 5],
            [0, 1, 5],
            [0, 5, 4],
            [2, 6, 7],
            [2, 7, 3],
        ];
        let mut ids = vec![99; triangles.len()];
        ids[2..4].fill(face);
        let mesh = PartMesh::with_face_ids(positions, triangles, ids).unwrap();
        simulate_poses(
            &[],
            StockShape::Box {
                min: [0., 0., 0.],
                max: [width, length, stock_top],
            },
            &BTreeMap::new(),
            Some(&mesh),
            Settings {
                spacing: Some(pitch),
                ..Settings::default()
            },
        )
        .unwrap()
    }

    fn inputs(allowance: f64) -> FaceInputs<'static> {
        FaceInputs {
            owners: BTreeMap::from([(
                7,
                Owner {
                    op: "finish".into(),
                    allowance,
                    radius: None,
                },
            )]),
            declared: Default::default(),
            corners: Vec::new(),
            drill_points: Vec::new(),
            areas: vec![(7, 16.), (99, 0.25)],
            threads: Vec::new(),
            context: Context {
                setup: Some("top"),
                ops: &[],
                tolerance: 0.01,
                mesh_deflection: 0.,
                excess: false,
            },
        }
    }

    #[test]
    fn stock_face_traces_match_a_fresh_judgement_across_edits() {
        let canceled = AtomicBool::new(false);
        let store = Reviews::default();
        let original = coupon(1., 7, 3., 0.25);
        let changed_face = coupon(1., 8, 3., 0.25);
        let raised = coupon(2., 7, 3., 0.25);
        let shallow_stock = coupon(1., 7, 1., 0.25);
        for (stock, allowance, face_with_stock) in [
            (&original, 0., Some(7)),
            (&original, 3., None),
            (&changed_face, 3., Some(8)),
            (&raised, 0., Some(7)),
            (&shallow_stock, 0., None),
        ] {
            let args = inputs(allowance);
            let fresh = args.evaluate(stock, &canceled).unwrap();
            let face = fresh
                .iter()
                .find(|finding| finding.code == chipwise_finding::code::STOCK_ON_FACE)
                .and_then(|finding| finding.face);
            assert_eq!(face, face_with_stock);
            for _ in 0..2 {
                let result = store.findings(stock, &args, &canceled).unwrap();
                assert_eq!(
                    serde_json::to_vec(&result).unwrap(),
                    serde_json::to_vec(&fresh).unwrap()
                );
            }
        }
        let mut corners = inputs(0.);
        corners.corners.push(chipwise_verify::InsideCorner {
            from: [2., 2., 0.],
            to: [2., 2., 3.],
            radius: 4.,
        });
        let fresh = corners.evaluate(&original, &canceled).unwrap();
        assert!(
            fresh
                .iter()
                .all(|f| f.code != chipwise_finding::code::STOCK_ON_FACE)
        );
        assert_eq!(
            serde_json::to_vec(&store.findings(&original, &corners, &canceled).unwrap()).unwrap(),
            serde_json::to_vec(&fresh).unwrap()
        );
        let cache = store.0.lock().unwrap();
        if cache.is_enabled() {
            assert_eq!(cache.stats().hits, 5);
        }
        drop(cache);
        assert!(
            store
                .findings(&original, &inputs(0.), &AtomicBool::new(true))
                .is_err()
        );
    }

    #[test]
    #[ignore = "timing coupon; run with --ignored --nocapture"]
    fn measure_stock_face_reviews() {
        let stock = coupon(1., 7, 3., 0.25);
        let args = inputs(0.);
        let canceled = AtomicBool::new(false);
        let store = Reviews::default();
        store.findings(&stock, &args, &canceled).unwrap();
        for warm in [false, true, false, true] {
            let started = std::time::Instant::now();
            for _ in 0..50 {
                let findings = if warm {
                    store.findings(&stock, &args, &canceled)
                } else {
                    args.evaluate(&stock, &canceled)
                }
                .unwrap();
                std::hint::black_box(findings);
            }
            eprintln!(
                "50 stock-face reviews, cached={warm}: {:?}",
                started.elapsed()
            );
        }
    }

    #[test]
    fn projected_area_and_reporting_cutoff_are_independent_of_worker_count() {
        let canceled = AtomicBool::new(false);
        let owners = inputs(0.);
        // The first grid has 7 × 10 unequal pitch cells on its top face. The
        // second grid's 2 × 4 cells have a cutoff set by the coarser Z pitch.
        for (width, length, stock_top, spacing, cutoff) in [
            (0.8_f64, 1.25, 1., 0.125, 1.0_f64),
            (0.78125, 2.0, 1.25, 0.625, 1.5625),
        ] {
            for (width, relation) in [
                (width.next_down().next_down(), -1),
                (width, 0),
                (width.next_up(), 1),
            ] {
                // The 0.04 mm skin is thick enough to report, and thinner
                // than half a Z cell: only Z rays project onto the top.
                let stock = slab([width, length], stock_top - 0.04, 7, stock_top, spacing);
                let grid = stock.grid();
                assert_ne!(grid.pitch[0], grid.pitch[1]);
                assert_eq!(
                    chipwise_verify::least_area_mm2(stock.resolution_mm()),
                    cutoff
                );
                let expected =
                    (grid.dims[0] * grid.dims[1]) as f64 * (grid.pitch[0] * grid.pitch[1]);
                assert_eq!(expected.total_cmp(&cutoff) as i8, relation);
                let results: Vec<_> = [1, 2, 4]
                    .map(|workers| {
                        rayon::ThreadPoolBuilder::new()
                            .num_threads(workers)
                            .build()
                            .unwrap()
                            .install(|| {
                                let raw =
                                    stock.face_stock(|_| 0.02, |_, _| false, &canceled).unwrap();
                                let top = raw.iter().find(|item| item.face == 7).unwrap();
                                let notes = chipwise_verify::stock_on_faces(
                                    &stock,
                                    &owners.context,
                                    &|_| None,
                                    Default::default(),
                                    &canceled,
                                )
                                .unwrap();
                                let reported = notes
                                    .iter()
                                    .find(|note| note.face == Some(7))
                                    .and_then(|note| note.area_mm2);
                                (top.area_mm2, reported)
                            })
                    })
                    .into_iter()
                    .collect();
                let expected = (expected, (relation >= 0).then_some(expected));
                assert_eq!(results, [expected; 3]);
            }
        }
    }

    #[test]
    fn decimal_pitch_reviews_reuse_the_fresh_finding_bytes() {
        let stock = coupon(1., 7, 3., 0.1);
        let store = Reviews::default();
        let canceled = AtomicBool::new(false);
        let args = inputs(0.);
        let fresh = serde_json::to_vec(&args.evaluate(&stock, &canceled).unwrap()).unwrap();
        for _ in 0..2 {
            let findings = store.findings(&stock, &args, &canceled).unwrap();
            assert_eq!(serde_json::to_vec(&findings).unwrap(), fresh);
        }
        if store.0.lock().unwrap().is_enabled() {
            assert_eq!(store.stats().hits, 1);
        }
    }
}
