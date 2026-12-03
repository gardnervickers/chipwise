//! Account for each exported cut chord through reconstruction and NC decoding.

use std::{collections::BTreeMap, ops::RangeInclusive};

use chipwise_camcheck::posted::PostedReplay;
use chipwise_geom::{Chart, Part, Point3, PointIn, Rigid};
use chipwise_toolpath::{Move, MoveKind};
use serde::Serialize;

#[derive(Default, Serialize)]
pub(super) struct LevelCoverage {
    exported_cut_chords: usize,
    zero_length_exported_cut_chords: usize,
    reconstructed_cut_moves: usize,
    merged_collinear_cut_chords: usize,
    reconstructed_cut_length_mm: f64,
    maximum_frame_roundtrip_error_mm: f64,
    posted_cut_moves: usize,
    posted_cut_length_mm: f64,
    maximum_posted_endpoint_error_mm: f64,
    reconstructed_cut_moves_without_posted_motion: Vec<ChordRange>,
}

#[derive(Serialize)]
struct ChordRange {
    first_chord: usize,
    last_chord: usize,
    from_chart: [f64; 3],
    to_chart: [f64; 3],
}

struct CutMove {
    level: usize,
    chords: RangeInclusive<usize>,
    endpoints: [Point3; 2],
}

pub(super) struct CutCoverage {
    levels: Vec<LevelCoverage>,
    canonical: BTreeMap<usize, CutMove>,
    frame: Rigid<Chart, Part>,
}

impl CutCoverage {
    pub(super) fn new(levels: usize, frame: Rigid<Chart, Part>) -> Self {
        Self {
            levels: (0..levels).map(|_| LevelCoverage::default()).collect(),
            canonical: BTreeMap::new(),
            frame,
        }
    }

    pub(super) fn record_zero_length(&mut self, level: usize) {
        self.levels[level].exported_cut_chords += 1;
        self.levels[level].zero_length_exported_cut_chords += 1;
    }

    pub(super) fn record_move(
        &mut self,
        level: usize,
        item: usize,
        chords: RangeInclusive<usize>,
        endpoints: [Point3; 2],
        movement: &Move,
    ) {
        let tally = &mut self.levels[level];
        let merged = chords.end() - chords.start();
        tally.exported_cut_chords += merged + 1;
        tally.reconstructed_cut_moves += 1;
        tally.merged_collinear_cut_chords += merged;
        tally.reconstructed_cut_length_mm += endpoints[0].distance(endpoints[1]);
        let mapped_endpoints = [movement.curve.start(), movement.curve.end()];
        for (mapped, endpoint) in mapped_endpoints.into_iter().zip(endpoints) {
            let mapped = self
                .frame
                .inverse()
                .apply_point(PointIn::new(mapped))
                .into_inner();
            tally.maximum_frame_roundtrip_error_mm = tally
                .maximum_frame_roundtrip_error_mm
                .max(mapped.distance(endpoint));
        }
        self.canonical.insert(
            item,
            CutMove {
                level,
                chords,
                endpoints,
            },
        );
    }

    pub(super) fn finish(mut self, replay: &PostedReplay) -> Vec<LevelCoverage> {
        let chart = |point| {
            self.frame
                .inverse()
                .apply_point(PointIn::new(point))
                .into_inner()
        };
        let mut posted = BTreeMap::<usize, [Point3; 2]>::new();
        for (origin, &rapid) in replay
            .sweep
            .motion
            .origins
            .iter()
            .zip(&replay.commanded_rapid)
        {
            if origin.kind != MoveKind::Cut || rapid {
                continue;
            }
            let (from, to) = (chart(origin.from.tip), chart(origin.to.tip));
            let tally = &mut self.levels[self.canonical[&origin.item].level];
            tally.posted_cut_moves += 1;
            tally.posted_cut_length_mm += from.distance(to);
            posted
                .entry(origin.item)
                .and_modify(|p| p[1] = to)
                .or_insert([from, to]);
        }
        for (item, cut) in self.canonical {
            let tally = &mut self.levels[cut.level];
            if let Some(endpoints) = posted.get(&item) {
                for (&actual, expected) in endpoints.iter().zip(cut.endpoints) {
                    tally.maximum_posted_endpoint_error_mm = tally
                        .maximum_posted_endpoint_error_mm
                        .max(actual.distance(expected));
                }
            } else {
                tally
                    .reconstructed_cut_moves_without_posted_motion
                    .push(ChordRange {
                        first_chord: *cut.chords.start(),
                        last_chord: *cut.chords.end(),
                        from_chart: cut.endpoints[0].to_array(),
                        to_chart: cut.endpoints[1].to_array(),
                    });
            }
        }
        self.levels
    }
}
