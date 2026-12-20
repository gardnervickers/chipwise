use chipwise_geom::{Point3, Unit3};

use super::{Basis, Truth, cells};
use crate::fixtures::*;
use crate::{AnalyticStock, DexelStock, StockBlank};

fn box_blank(lo: Point3, hi: Point3) -> StockBlank {
    StockBlank::Box(bounds(lo, hi))
}

#[test]
fn translated_flipped_chart_assigns_tangent_faces_to_one_cell() {
    let stock = AnalyticStock::new(box_blank(p(1.0, 0.0, 0.0), p(2.0, 1.0, 1.0)), 0.01).unwrap();
    let flipped = plane(p(3.0, 1.0, 0.0), axis(-Point3::X), axis(-Point3::Y));
    let edges: [&[f64]; 3] = [&[0.0, 1.0, 2.0, 3.0], &[0.0, 1.0], &[0.0, 1.0]];
    let sites = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];
    let measured = cells(&stock, flipped, edges, &sites).unwrap();
    let [disjoint, full, tangent] = sites.map(|site| *measured.get(site).unwrap());
    assert_eq!(measured.frame(), flipped);
    assert_eq!(measured.edges(), edges);
    assert_eq!(disjoint.basis, Basis::AnalyticBox);
    assert_eq!(disjoint.support.empty, Truth::Yes);
    assert_eq!(full.support.full, Truth::Yes);
    assert_eq!(full.support.volume_mm3, [1.0, 1.0]);
    assert_eq!(tangent.support.empty, Truth::No);
    assert_eq!(tangent.support.full, Truth::No);
    assert_eq!(tangent.support.positive, Truth::No);
    assert_eq!(tangent.support.volume_mm3, [0.0, 0.0]);
    assert!(!tangent.sample.inside);
}

#[test]
fn sparse_union_keeps_partial_volume_and_ignores_repeated_sites() {
    let stock = AnalyticStock::new(box_blank(Point3::ZERO, p(130.0, 1.0, 1.0)), 0.01).unwrap();
    let mut x: Vec<_> = (-2..=129).map(f64::from).collect();
    x.splice(..3, [-2.0]);
    x.push(133.0);
    let edges: [&[f64]; 3] = [&x, &[0.0, 1.0, 2.0], &[0.0, 1.0]];
    let measured_sites: Vec<_> = (0..(x.len() - 1)).map(|i| [i, 0, 0]).collect();
    let measured = cells(&stock, xy(0.0), edges, &measured_sites).unwrap();
    let partial = measured.get([0, 0, 0]).unwrap();
    assert_eq!(partial.support.full, Truth::No);
    assert_eq!(partial.support.positive, Truth::Yes);
    assert_eq!(partial.support.volume_mm3, [1.0, 1.0]); // 1 of 3 mm³
    let mut sites = measured_sites.clone();
    sites.reverse();
    sites.extend(&measured_sites);
    assert_eq!(measured.union(&sites).unwrap().volume_mm3, [130.0; 2]);
    assert_eq!(measured.union(&[]).unwrap().full, Truth::Yes);
    assert_eq!(measured.union(&[]).unwrap().empty, Truth::Yes);
    assert!(measured.get([0, 1, 0]).is_none());
    assert!(measured.union(&[[0, 1, 0]]).is_err());
    assert!(measured.requires(&[[0, 0, 0]], &[[0, 1, 0]]).is_err());
}

#[test]
fn only_analytic_distance_or_prior_cut_certifies_an_interior_cell() {
    let blank = box_blank(Point3::ZERO, p(12.0, 12.0, 10.0));
    let analytic = AnalyticStock::new(
        StockBlank::Cylinder {
            start: p(6.0, 6.0, 0.0),
            end: p(6.0, 6.0, 10.0),
            radius: 6.0,
        },
        0.01,
    )
    .unwrap();
    let dexel = DexelStock::new(blank, settings(0.5)).unwrap();
    let edges: [&[f64]; 3] = [&[5.5, 6.5, 9.0], &[5.5, 6.5], &[7.0, 8.0]];
    let inside = [0, 0, 0];
    let straddling = [1, 0, 0];
    let sites = [inside, straddling];
    let certified = cells(&analytic, xy(0.0), edges, &sites).unwrap();
    assert_eq!(
        certified.get(inside).unwrap().basis,
        Basis::BoundaryDistance
    );
    assert_eq!(certified.requires(&[inside], &[]).unwrap(), Truth::Yes);

    let incoming = cells(&dexel, xy(0.0), edges, &sites).unwrap();
    assert_eq!(incoming.sampling_pitch_mm(), Some(0.5));
    assert!(incoming.sampling_error_mm() > 0.0);
    let before = *incoming.get(inside).unwrap();
    assert!(before.sample.inside);
    assert_eq!(before.basis, Basis::Unresolved);
    assert_eq!(incoming.requires(&[inside], &[]).unwrap(), Truth::Unknown);
    assert_eq!(incoming.requires(&[inside], &[inside]).unwrap(), Truth::No);

    let slot = path(
        "slot",
        "flat",
        vec![lines(Unit3::Z, &[p(6.0, 2.0, 6.0), p(6.0, 10.0, 6.0)])],
    );
    let cut = commit(&dexel, &slot, &table(&[("flat", flat(2.0, 6.0))]));
    let measured = cells(&cut, xy(0.0), edges, &sites).unwrap();
    assert_eq!(measured.get(inside).unwrap().basis, Basis::CuttingHistory);
    assert_eq!(measured.requires(&[], &[inside]).unwrap(), Truth::Yes);
    assert_eq!(
        measured.get(straddling).unwrap().support.empty,
        Truth::Unknown
    );
    assert_eq!(
        *cells(&dexel, xy(0.0), edges, &sites)
            .unwrap()
            .get(inside)
            .unwrap(),
        before
    );
}

#[test]
fn tilted_tangencies_and_invalid_partitions_stay_uncertain_or_fail() {
    let stock = AnalyticStock::new(box_blank(Point3::ZERO, p(2.0, 2.0, 2.0)), 0.01).unwrap();
    let frame = plane(
        p(2.0, 1.0, 0.5),
        axis(p(1.0, 1.0, 0.0)),
        axis(p(-1.0, 1.0, 0.0)),
    );
    let edges: [&[f64]; 3] = [&[0.0, 1.0], &[0.0, 1.0], &[0.0, 1.0]];
    let site = [0, 0, 0];
    let report = cells(&stock, frame, edges, &[site]).unwrap();
    assert_eq!(report.get(site).unwrap().basis, Basis::Unresolved);
    let bad = [&[0.0, 0.0][..], edges[1], edges[2]];
    assert!(cells(&stock, frame, bad, &[site]).is_err());
    assert!(cells(&stock, frame, edges, &[[0, 0, usize::MAX]]).is_err());
}

#[test]
fn cyclic_axes_intersect_exactly_and_unrepresentable_translation_defers() {
    let stock = AnalyticStock::new(box_blank(Point3::ZERO, p(1.0, 2.0, 3.0)), 0.01).unwrap();
    let cyclic = plane(Point3::ZERO, Unit3::Y, Unit3::Z);
    let site = [0, 0, 0];
    let report = cells(
        &stock,
        cyclic,
        [&[1.0, 3.0], &[2.0, 4.0], &[0.0, 1.0]],
        &[site],
    )
    .unwrap();
    let measured = report.get(site).unwrap();
    assert_eq!(measured.basis, Basis::AnalyticBox);
    assert_eq!(measured.centre, p(0.5, 2.0, 3.0));
    assert_eq!(measured.support.volume_mm3, [1.0; 2]);
    assert_eq!(measured.support.full, Truth::No);

    let edge = 2.0_f64.powi(53);
    let stock =
        AnalyticStock::new(box_blank(p(edge - 1.0, 0.0, 0.0), p(edge, 1.0, 1.0)), 0.01).unwrap();
    let translated = plane(p(edge, 0.0, 0.0), Unit3::X, Unit3::Y);
    let report = cells(
        &stock,
        translated,
        [&[0.25, 0.5], &[0.0, 1.0], &[0.0, 1.0]],
        &[site],
    )
    .unwrap();
    let measured = report.get(site).unwrap();
    assert!(measured.sample.inside); // A rounded point on the boundary.
    assert_eq!(measured.basis, Basis::Unresolved);
    assert_eq!(measured.support.positive, Truth::Unknown);
}

#[test]
fn a_positive_tiny_cell_can_have_a_zero_volume_lower_bound() {
    let stock = AnalyticStock::new(box_blank(Point3::ZERO, Point3::ONE), 0.01).unwrap();
    let tiny = 2.0_f64.powi(-600);
    let report = cells(
        &stock,
        xy(0.0),
        [&[0.0, tiny], &[0.0, tiny], &[0.0, 1.0]],
        &[[0, 0, 0]],
    )
    .unwrap();
    let support = report.get([0, 0, 0]).unwrap().support;
    assert_eq!(support.full, Truth::Yes);
    assert_eq!(support.positive, Truth::Yes);
    assert_eq!(support.volume_mm3, [0.0, f64::from_bits(1)]);
}

type Certificate = crate::Result<Option<(Basis, super::Support)>>;

struct Spans {
    last: Certificate,
}

impl crate::StockModel for Spans {
    fn bounds(&self) -> chipwise_geom::Aabb3 {
        bounds(Point3::ZERO, p(6.0, 1.0, 1.0))
    }

    fn pitch(&self) -> f64 {
        0.25
    }

    fn contains(&self, point: Point3) -> bool {
        (0.0..1.0).contains(&point.y)
            && (0.0..1.0).contains(&point.z)
            && ((0.0..0.5).contains(&point.x) || (3.0..4.5).contains(&point.x))
    }

    fn cell_support_native(&self, _: &crate::PlaneFrame, local: [[f64; 2]; 3]) -> Certificate {
        match local[0][0] {
            0.0 => certified_volume(0.5),
            2.0 => Ok(Some((
                Basis::Provider,
                super::Support {
                    full: Truth::Unknown,
                    empty: Truth::Yes,
                    positive: Truth::No,
                    volume_mm3: [0.0, 1.0],
                },
            ))),
            _ => self.last.clone(),
        }
    }

    fn height(&self, _: Point3, _: Unit3) -> crate::Result<Option<f64>> {
        unreachable!("a cell survey never samples stock heights")
    }

    fn mesh(&self) -> crate::Result<Option<chipwise_geom::TriMesh>> {
        unreachable!("a cell survey never meshes stock")
    }
}

fn certified_volume(volume: f64) -> Certificate {
    Ok(Some((
        Basis::Provider,
        super::Support {
            full: Truth::No,
            empty: Truth::No,
            positive: Truth::Yes,
            volume_mm3: [volume; 2],
        },
    )))
}

#[test]
fn an_erased_provider_preserves_disjoint_spans_and_certified_gaps() {
    let edges: [&[f64]; 3] = [&[0.0, 2.0, 3.0, 6.0], &[0.0, 1.0], &[0.0, 1.0]];
    let sites = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];
    let run = |stock: &dyn crate::StockView| cells(stock, xy(0.0), edges, &sites).unwrap();
    let before = run(&Spans {
        last: certified_volume(1.5),
    });
    let after = run(&Spans { last: Ok(None) });
    for site in sites {
        assert_eq!(
            before.get(site).unwrap().sample,
            after.get(site).unwrap().sample
        );
    }
    assert_eq!(before.get(sites[1]).unwrap().basis, Basis::Provider);
    assert_eq!(before.get(sites[1]).unwrap().support.volume_mm3, [0.0; 2]);
    assert_eq!(before.requires(&[], &[sites[1]]).unwrap(), Truth::Yes);
    assert_eq!(before.union(&sites).unwrap().volume_mm3, [2.0; 2]);
    assert_eq!(after.union(&sites).unwrap().volume_mm3, [0.5, 3.5]);
    assert_eq!(after.get(sites[2]).unwrap().basis, Basis::Unresolved);
}

#[test]
fn cell_provider_errors_and_inconsistent_proofs_reject_the_request() {
    let edges: [&[f64]; 3] = [&[0.0, 2.0, 3.0, 6.0], &[0.0, 1.0], &[0.0, 1.0]];
    let sites = [[0, 0, 0], [1, 0, 0], [2, 0, 0]];
    for last in [
        certified_volume(4.0),
        certified_volume(f64::NAN),
        certified_volume(0.0),
    ] {
        assert!(matches!(
            cells(&Spans { last }, xy(0.0), edges, &sites),
            Err(crate::StockError::InvalidInput(_))
        ));
    }
    let provider_error = crate::StockError::Geometry("unavailable proof".into());
    let stock = Spans {
        last: Err(provider_error.clone()),
    };
    assert_eq!(
        cells(&stock, xy(0.0), edges, &sites).unwrap_err(),
        provider_error
    );

    // The provider's partial nonempty claim contradicts the enclosure proof.
    let out_of_bounds: [&[f64]; 3] = [&[7.0, 8.0], edges[1], edges[2]];
    let stock = Spans {
        last: certified_volume(0.5),
    };
    assert!(matches!(
        cells(&stock, xy(0.0), out_of_bounds, &[[0, 0, 0]]),
        Err(crate::StockError::InvalidInput(
            "Contradictory cell support proofs"
        ))
    ));
}

#[test]
fn provider_facts_follow_only_when_all_feasible_cases_agree() {
    let edges: [&[f64]; 3] = [&[3.0, 6.0], &[0.0, 1.0], &[0.0, 1.0]];
    let unknown = super::Support {
        full: Truth::Unknown,
        empty: Truth::Unknown,
        positive: Truth::Unknown,
        volume_mm3: [0.0, 3.0],
    };
    let measure = |support| {
        cells(
            &Spans {
                last: Ok(Some((Basis::Provider, support))),
            },
            xy(0.0),
            edges,
            &[[0, 0, 0]],
        )
        .unwrap()
        .get([0, 0, 0])
        .unwrap()
        .support
    };
    let full = measure(super::Support {
        full: Truth::Yes,
        ..unknown
    });
    assert_eq!(
        (full.empty, full.positive, full.volume_mm3),
        (Truth::No, Truth::Yes, [3.0; 2])
    );
    let sub_capacity = measure(super::Support {
        volume_mm3: [0.5, 2.0],
        ..unknown
    });
    assert_eq!(
        (sub_capacity.full, sub_capacity.empty, sub_capacity.positive),
        (Truth::No, Truth::No, Truth::Yes)
    );
    let exact_capacity = measure(super::Support {
        volume_mm3: [3.0; 2],
        ..unknown
    });
    assert_eq!(
        (
            exact_capacity.full,
            exact_capacity.empty,
            exact_capacity.positive
        ),
        (Truth::Unknown, Truth::No, Truth::Yes)
    );
    let zero = measure(super::Support {
        volume_mm3: [0.0; 2],
        ..unknown
    });
    assert_eq!(
        (zero.full, zero.empty, zero.positive),
        (Truth::No, Truth::Unknown, Truth::No)
    );

    let out_of_bounds: [&[f64]; 3] = [&[7.0, 8.0], edges[1], edges[2]];
    let stock = Spans {
        last: Ok(Some((
            Basis::Provider,
            super::Support {
                full: Truth::Yes,
                volume_mm3: [0.0, 1.0],
                ..unknown
            },
        ))),
    };
    assert!(matches!(
        cells(&stock, xy(0.0), out_of_bounds, &[[0, 0, 0]]),
        Err(crate::StockError::InvalidInput(
            "Contradictory cell support proofs"
        ))
    ));
}
