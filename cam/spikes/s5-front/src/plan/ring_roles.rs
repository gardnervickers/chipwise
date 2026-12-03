//! Normalize complete boundary sets for the nonzero fill and offset kernels.

use crate::section::{Level, Polylines, Section, bounds};

use super::{field::Polygon, fronts_pde::area};

pub(super) fn normalize(level: &Level, mapped: Option<Level>) -> Option<Level> {
    let section = mapped
        .as_ref()
        .map_or(&level.section, |level| &level.section);
    let flips: Vec<_> = sets(section).into_iter().map(wrong_winding).collect();
    if flips.iter().all(Vec::is_empty) {
        return mapped;
    }
    let mut level = mapped.unwrap_or_else(|| level.clone());
    let section = &mut level.section;
    for (rings, indices) in [
        &mut section.stock_polylines,
        &mut section.removable_polylines,
        &mut section.centre_domain_polylines,
        &mut section.protected_polylines,
    ]
    .into_iter()
    .chain(section.approach_stock_polylines.iter_mut())
    .zip(flips)
    {
        for index in indices {
            rings[index][1..].reverse();
        }
    }
    Some(level)
}

fn sets(section: &Section) -> Vec<&Polylines> {
    [
        &section.stock_polylines,
        &section.removable_polylines,
        &section.centre_domain_polylines,
        &section.protected_polylines,
    ]
    .into_iter()
    .chain(section.approach_stock_polylines.iter())
    .collect()
}

fn wrong_winding(rings: &Polylines) -> Vec<usize> {
    let info: Vec<_> = rings
        .iter()
        .map(|ring| (area(ring), bounds(std::slice::from_ref(ring))))
        .collect();
    let mut polygons = vec![None; rings.len()];
    let mut flips = Vec::new();
    for (i, &(area, extent)) in info.iter().enumerate() {
        let Some((low, high)) = extent else { continue };
        if area == 0.0 {
            continue;
        }
        let mut parents = 0;
        for (j, &(other_area, extent)) in info.iter().enumerate() {
            let Some((lo, hi)) = extent else { continue };
            if other_area.abs() > area.abs()
                && (0..2).all(|axis| lo[axis] <= low[axis] && high[axis] <= hi[axis])
            {
                let polygon = polygons[j]
                    .get_or_insert_with(|| Polygon::new(std::slice::from_ref(&rings[j])));
                parents += usize::from(polygon.contains_ring(&rings[i]));
            }
        }
        if parents % 2 == usize::from(area > 0.0) {
            flips.push(i);
        }
    }
    flips
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outer_hole_and_island_roles_survive_reflection_and_permutation() {
        let rectangle = |inset: f64| {
            vec![
                [inset, inset],
                [10.0 - inset, inset],
                [10.0 - inset, 10.0 - inset],
                [inset, 10.0 - inset],
            ]
        };
        let rings = vec![rectangle(3.0), rectangle(1.0), rectangle(2.0)];
        assert_eq!(wrong_winding(&rings), [2]);
        let reflected = rings
            .into_iter()
            .rev()
            .map(|ring| ring.into_iter().map(|[x, y]| [-x, y]).collect())
            .collect();
        assert_eq!(wrong_winding(&reflected), [1, 2]);
    }

    #[test]
    fn crossing_a_concave_boundary_does_not_make_a_hole() {
        let outline = vec![
            [0.0, 0.0],
            [5.0, 0.0],
            [5.0, 5.0],
            [4.0, 5.0],
            [4.0, 2.0],
            [1.0, 2.0],
            [1.0, 5.0],
            [0.0, 5.0],
        ];
        let crossing = vec![[0.5, 4.0], [2.5, 1.0], [4.5, 4.0]];
        assert!(wrong_winding(&vec![outline, crossing]).is_empty());
    }
}
