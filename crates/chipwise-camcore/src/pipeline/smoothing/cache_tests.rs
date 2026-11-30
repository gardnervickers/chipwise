use chipwise_toolpath::MoveKind;

use crate::axis::{Admissible, ChartNormal};

use super::{tests::with_solver, *};

#[test]
fn changed_samples_invalidate_their_neighbor_certificates() {
    with_solver(&ChartNormal, &Admissible::All, 1.0, |solver| {
        let mut samples = [0.0_f64, 0.12, -0.04, 0.0]
            .into_iter()
            .enumerate()
            .map(|(i, tilt)| PoseSample {
                tip: Point3::new(i as f64, 0.0, 0.0),
                axis: Unit3::new(Vec3::new(tilt.sin(), 0.0, tilt.cos())).unwrap(),
                kind: MoveKind::Cut,
                feed: Feed::PerMinute(120.0),
                contact: None,
                tag: Default::default(),
            })
            .collect::<Vec<_>>();
        let baseline = samples.clone();
        let mut first_edge_estimates = Vec::new();
        let used = SmoothingOptions {
            max_turn_per_mm: 1.0,
        }
        .adjust(
            &mut samples,
            &[false; 4],
            solver.job,
            solver.env,
            |i, axis| {
                Ok(Some(PoseSample {
                    axis,
                    ..baseline[i].clone()
                }))
            },
            (
                |_, _| Ok(true),
                |i, from, to| {
                    // Make the middle chord reject the first smoothed field.
                    // Backing off the middle pose also revises edge zero.
                    if i == 1 && from.axis.angle_to(&Unit3::Z) < 0.06 {
                        return Ok(None);
                    }
                    let mut bound = ToleranceUse::default();
                    if i == 0 {
                        let contact = to.axis.angle_to(&Unit3::Z) / 100.0;
                        first_edge_estimates.push(contact);
                        bound.record(ToleranceStage::Contact, contact).unwrap();
                    }
                    Ok(Some(bound))
                },
            ),
        )
        .unwrap();
        let final_contact = samples[1].axis.angle_to(&Unit3::Z) / 100.0;
        assert_ne!(samples[1], baseline[1], "exercise a certified change");
        assert!(
            first_edge_estimates.len() > 1,
            "a revised endpoint must invalidate the edge's cached certificate"
        );
        assert_eq!(first_edge_estimates.last(), Some(&final_contact));
        assert_eq!(used.used(ToleranceStage::Contact), final_contact);
    });
}
