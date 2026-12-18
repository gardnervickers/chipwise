use chipwise_geom::{
    Point2, Vec2,
    plane2d::{Plane2dError, Region2, Seg2},
};

/// Fit the translation in the wall development and its radial endpoint in
/// the row development. Both erosions already include the wall allowance.
/// A normal can cross an island or leave and re-enter a tapered pocket, so
/// only the wall interval connected to the starting station is usable.
pub(super) fn fit(
    centres: &Region2,
    rows: &Region2,
    row_scale: f64,
    from: Point2,
    inward: Vec2,
    preferred: f64,
) -> Result<Option<f64>, Plane2dError> {
    // Aim for the middle of the available strip, up to the preferred lead.
    let reach = 2.0 * preferred;
    let to = from + inward * reach;
    let wall = centres.segment_intervals(Seg2::Line { from, to })?;
    let Some(span) = wall.first().filter(|span| span.start <= super::SPAN_EPS) else {
        return Ok(None);
    };
    let row = |p: Point2| Point2::new(p.x, p.y * row_scale);
    let radial = rows.segment_intervals(Seg2::Line {
        from: row(from),
        to: row(to),
    })?;
    let Some(clear) = radial.first() else {
        return Ok(None);
    };
    let start = span.start.max(clear.start);
    let end = span.end.min(clear.end);
    let lead = (0.5 * (start + end) * reach).min(preferred);
    if lead <= start * reach || lead >= end * reach {
        return Ok(None);
    }
    let inside = from + inward * lead;
    Ok((centres.interior_component(inside, 0.0).is_some()
        && rows.interior_component(row(inside), 0.0).is_some())
    .then_some(lead))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_endpoint_beyond_an_island_cannot_justify_the_translation() {
        let rect = Region2::rectangle(Point2::new(0., -2.), Point2::new(6., 2.)).unwrap();
        let hole = Region2::circle(Point2::new(1., 0.), 0.5).unwrap();
        let centres = Region2::from_contours(
            vec![
                rect.components()[0].outer.clone(),
                hole.components()[0].outer.clone(),
            ],
            1e-9,
        )
        .unwrap();
        let length = fit(&centres, &rect, 1., Point2::ZERO, Vec2::X, 2.)
            .unwrap()
            .unwrap();
        assert!((length - 0.25).abs() < 1e-9);
        let beyond = Region2::rectangle(Point2::new(1.5, -1.), Point2::new(6., 1.)).unwrap();
        assert_eq!(
            fit(&centres, &beyond, 1., Point2::ZERO, Vec2::X, 2.).unwrap(),
            None
        );
    }

    #[test]
    fn a_taper_uses_local_width_and_radial_entry_uses_its_own_scale() {
        use chipwise_geom::plane2d::Contour2;
        let a = Point2::ZERO;
        let b = Point2::new(8., 0.);
        let c = Point2::new(0., 8.);
        let segments = [(a, b), (b, c), (c, a)].map(|(from, to)| Seg2::Line { from, to });
        let triangle = Region2::from_contours(
            vec![Contour2::new(segments.into(), true, 1e-9).unwrap()],
            1e-9,
        )
        .unwrap();
        let lead =
            |x, scale| fit(&triangle, &triangle, scale, Point2::new(x, 0.), Vec2::Y, 2.).unwrap();
        assert_eq!(lead(1., 1.), Some(2.));
        assert!((lead(7., 1.).unwrap() - 0.5).abs() < 1e-9);
        assert!((lead(7., 1.05).unwrap() - 0.5 / 1.05).abs() < 1e-9);
        assert_eq!(lead(8., 1.), None);
    }
}
