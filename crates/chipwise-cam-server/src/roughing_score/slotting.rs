//! Sample the leading semicircle of a level flat-end-mill pass against its
//! actual stock prefix. A slot needs a common axial layer at both flanks
//! and all sampled azimuths in between. This is independent of feed and RPM.
use chipwise_cam::{
    Planned,
    engagement_path::{Chord, Cutter, path},
};
use chipwise_engagement::{Bounds, EngagementModel, Point, Settings};
use serde::Serialize;

const LEADING_SECTORS: usize = 24;
const MAX_STATIONS: usize = 600_000;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Slotting {
    pub sampled_distance_mm: f64,
    pub longest_run_mm: f64,
    pub cutter_diameter_mm: f64,
    pub axial_threshold_mm: f64,
    pub samples: usize,
    pub longest_move: Option<u64>,
    pub longest_point: Option<Point>,
    pub sustained: bool,
}

impl Slotting {
    pub fn qualify(&self) -> Result<(), String> {
        if self.sustained {
            Err(format!(
                "Sampled full-width side cutting for {:.1} mm continuously (cutter diameter {:.1} mm).",
                self.longest_run_mm, self.cutter_diameter_mm
            ))
        } else {
            Ok(())
        }
    }
}

pub(super) fn from_plan(
    plan: &Planned,
    id: &str,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Slotting, String> {
    let path = path(plan, id)?;
    let model = EngagementModel::with_geometries(
        vec![path.stock],
        path.moves,
        Settings::default(),
        path.geometries,
    )?;
    measure(&model, &path.selected, path.cutter, check)
}

// The angular stations are centered in the same 7.5° bins used by the force
// replay for a four-flute cutter. Test alternating flanks first. One cleared
// flank rules out a full slot without computing the remaining 22 columns.
fn leading_rays() -> [[f64; 2]; LEADING_SECTORS] {
    std::array::from_fn(|i| {
        let flank = if i % 2 == 0 { -1. } else { 1. };
        let angle = flank * (90. - (i / 2) as f64 * 7.5 - 3.75);
        let (s, c) = angle.to_radians().sin_cos();
        [c, s]
    })
}

#[derive(Default)]
struct Columns {
    common: Vec<[f64; 2]>,
    stock: Vec<[f64; 2]>,
    overlap: Vec<[f64; 2]>,
}

impl Columns {
    fn full(
        &mut self,
        model: &EngagementModel,
        index: usize,
        tip: Point,
        rim: &[[f64; 2]; LEADING_SECTORS],
        radius: f64,
        other_z: f64,
        min_depth: f64,
    ) -> Result<bool, String> {
        let lo = tip[2].min(other_z);
        let hi = tip[2].max(other_z);
        self.common.clear();
        self.common.push([lo, hi]);
        for [dx, dy] in rim {
            // Every sampled ray faces forward on the flat tool. Its rim cannot
            // be cleared by the earlier part of this same straight chord.
            model.stock().try_intervals_into(
                tip[0] + dx,
                tip[1] + dy,
                index,
                0.,
                lo,
                hi,
                &mut self.stock,
            )?;
            self.overlap.clear();
            let (mut i, mut j) = (0, 0);
            while i < self.common.len() && j < self.stock.len() {
                let a = self.common[i];
                let b = self.stock[j];
                let shared = [a[0].max(b[0]), a[1].min(b[1])];
                if shared[1] - shared[0] >= min_depth {
                    self.overlap.push(shared);
                }
                if a[1] <= b[1] {
                    i += 1;
                } else {
                    j += 1;
                }
            }
            if self.overlap.is_empty() {
                return Ok(false);
            }
            std::mem::swap(&mut self.common, &mut self.overlap);
        }
        let bounds = Bounds {
            min: [tip[0] - radius, tip[1] - radius, lo],
            max: [tip[0] + radius, tip[1] + radius, hi],
        };
        if model.stock().has_unknown_before(index, bounds) {
            return Err(
                "Unknown preceding cutter prevents full-width engagement assessment".into(),
            );
        }
        Ok(true)
    }
}

pub(super) fn measure(
    model: &EngagementModel,
    chords: &[Chord],
    cutter: Cutter,
    check: &impl Fn() -> Result<(), String>,
) -> Result<Slotting, String> {
    let radius = cutter.tool.radius;
    let diameter = 2. * radius;
    let mut result = Slotting {
        sampled_distance_mm: 0.,
        longest_run_mm: 0.,
        cutter_diameter_mm: diameter,
        axial_threshold_mm: (diameter * 0.001).min(0.01),
        samples: 0,
        longest_move: None,
        longest_point: None,
        sustained: false,
    };
    let rays = leading_rays();
    let mut columns = Columns::default();
    let mut run = 0.;
    let mut start = None;
    let mut previous = None;
    let mut next_check = 0;
    for (chord_index, chord) in chords.iter().enumerate() {
        if chord_index % 256 == 0 {
            check()?;
        }
        let m = &model.stock().moves()[chord.index];
        if previous.is_some_and(|point: Point| {
            point
                .into_iter()
                .zip(m.from)
                .any(|(a, b)| (a - b).abs() > 1e-7)
        }) {
            run = 0.;
        }
        previous = Some(m.to);
        let dx = m.to[0] - m.from[0];
        let dy = m.to[1] - m.from[1];
        let length = dx.hypot(dy);
        // A setup/display frame round trip may add a few ulps to a level pass.
        let z_epsilon = 64. * f64::EPSILON * m.from[2].abs().max(m.to[2].abs()).max(1.);
        if m.rapid
            || (m.from[2] - m.to[2]).abs() > z_epsilon
            || length == 0.
            || model.stock().already_cleared(chord.index)
        {
            run = 0.;
            continue;
        }
        let n = (length / (diameter / 4.)).ceil().max(1.) as usize;
        if n > MAX_STATIONS - result.samples {
            return Err("Lateral engagement path exceeds the slot assessment budget".into());
        }

        let axis = [dx / length, dy / length];
        let rim = rays.map(|[c, s]| {
            [
                radius * (axis[0] * c - axis[1] * s),
                radius * (axis[1] * c + axis[0] * s),
            ]
        });
        let interval = length / n as f64;
        let other_z = m.from[2] + f64::from(m.dir) * cutter.tool.flute_length;
        for j in 0..n {
            if result.samples == next_check {
                check()?;
                next_check += 2048;
            }
            result.samples += 1;
            let t = (j as f64 + 0.5) / n as f64;
            let tip = [m.from[0] + t * dx, m.from[1] + t * dy, m.from[2]];
            if !columns.full(
                model,
                chord.index,
                tip,
                &rim,
                radius,
                other_z,
                result.axial_threshold_mm,
            )? {
                run = 0.;
                continue;
            }
            if run == 0. {
                start = Some((chord.native_id, tip));
            }
            run += interval;
            result.sampled_distance_mm += interval;
            if run > result.longest_run_mm {
                result.longest_run_mm = run;
                (result.longest_move, result.longest_point) = start.unzip();
            }
        }
    }
    result.sustained = result.longest_run_mm >= diameter * (1. - 1e-10);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roughing_score::tests::trial;
    use camlib::motion::MoveKind;

    fn inspect(
        moves: &[(Point, Point, MoveKind)],
        start: usize,
        feed: f64,
        stock: Option<Vec<Bounds>>,
    ) -> Slotting {
        let p = trial(moves, start, feed);
        let model = EngagementModel::with_geometries(
            stock.unwrap_or_else(|| vec![p.stock]),
            p.moves,
            Settings::default(),
            p.geometries,
        )
        .unwrap();
        measure(&model, &p.selected, p.cutter, &|| Ok(())).unwrap()
    }

    #[test]
    fn a_full_slot_crosses_native_motion_boundaries_and_is_independent_of_feed() {
        let moves: Vec<_> = (0..16)
            .map(|i| {
                let x = f64::from(i) - 8.;
                ([x, 0., -0.04], [x + 1., 0., -0.04], MoveKind::Cut)
            })
            .collect();
        for feed in [120., 1_200.] {
            let audit = inspect(&moves, 0, feed, None);
            assert!(audit.sustained);
            assert_eq!(audit.longest_move, Some(10));
            assert_eq!(audit.longest_point, Some([-7.5, 0., -0.04]));
            assert!((audit.sampled_distance_mm - 16.).abs() < 1e-10);
            assert!((audit.longest_run_mm - 16.).abs() < 1e-10);
            assert!(audit.qualify().is_err());
        }
    }

    #[test]
    fn stock_history_side_cuts_and_ramps_do_not_count_as_lateral_slotting() {
        let cleared = ([-12., 1., -2.], [12., 1., -2.], MoveKind::Cut);
        let cut = ([-8., 0., -2.], [8., 0., -2.], MoveKind::Link);
        let fresh = inspect(&[cut], 0, 600., None);
        assert!(fresh.sustained, "a loaded horizontal link is a cut");
        let after = inspect(&[cleared, cut], 1, 600., None);
        assert_eq!(after.sampled_distance_mm, 0.);
        assert_eq!(after.longest_move, None);
        let ramp = ([-8., 5., 0.], [8., 5., -2.], MoveKind::Lead);
        let plunge = ([5., -5., 1.], [5., -5., -2.], MoveKind::Plunge);
        assert_eq!(inspect(&[ramp, plunge], 0, 600., None).samples, 0);
    }

    #[test]
    fn separate_transient_contacts_and_disjoint_axial_layers_do_not_form_a_slot() {
        let motions = [
            ([-9., 0., -1.], [-6., 0., -1.], MoveKind::Lead),
            ([-6., 0., -1.], [4., 0., 1.], MoveKind::Rapid),
            ([4., 0., -1.], [7., 0., -1.], MoveKind::Cut),
        ];
        let audit = inspect(&motions, 0, 600., None);
        assert!(!audit.sustained);
        assert_eq!(audit.longest_run_mm, 3.);
        assert_eq!(audit.sampled_distance_mm, 6.);
        let stepped = vec![
            Bounds {
                min: [-20., -10., -2.],
                max: [20., 0., -1.1],
            },
            Bounds {
                min: [-20., 0., -0.9],
                max: [20., 10., 0.],
            },
        ];
        let pass = ([-8., 0., -2.], [8., 0., -2.], MoveKind::Cut);
        assert_eq!(
            inspect(&[pass], 0, 600., Some(stepped)).sampled_distance_mm,
            0.
        );
    }
}
