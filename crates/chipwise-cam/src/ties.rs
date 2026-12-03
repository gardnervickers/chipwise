//! Picks by a float key that do not depend on its last bits. Platforms can
//! differ there (libm, fused multiply-add), so keys within a relative 1e-9
//! of the extreme count as tied, and position decides among tied items.

const RELATIVE: f64 = 1e-9;

fn tied(key: f64, extreme: f64) -> bool {
    key == extreme || (key - extreme).abs() <= RELATIVE * key.abs().max(extreme.abs()).max(1.0)
}

fn keyed<T>(items: impl IntoIterator<Item = T>, key: impl Fn(&T) -> f64) -> Vec<(T, f64)> {
    items
        .into_iter()
        .map(|item| {
            let value = key(&item);
            (item, value)
        })
        .collect()
}

/// The first item whose key ties the smallest, as `min_by` picks on exact ties.
pub(crate) fn first_min<T>(
    items: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> f64,
) -> Option<T> {
    let items = keyed(items, key);
    let low = items.iter().map(|(_, value)| *value).reduce(f64::min)?;
    items
        .into_iter()
        .find(|(_, value)| tied(*value, low))
        .map(|(item, _)| item)
}

/// The last item whose key ties the largest, as `max_by` picks on exact ties.
pub(crate) fn last_max<T>(
    items: impl IntoIterator<Item = T>,
    key: impl Fn(&T) -> f64,
) -> Option<T> {
    let items = keyed(items, key);
    let high = items.iter().map(|(_, value)| *value).reduce(f64::max)?;
    items
        .into_iter()
        .rev()
        .find(|(_, value)| tied(*value, high))
        .map(|(item, _)| item)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_ties_pick_by_position() {
        let near = [3.0, 1.0 + 1e-12, 1.0, 2.0];
        assert_eq!(
            first_min(near.iter().enumerate(), |(_, v)| **v),
            Some((1, &(1.0 + 1e-12)))
        );
        let far = [3.0, 1.0 + 1e-6, 1.0];
        assert_eq!(
            first_min(far.iter().enumerate(), |(_, v)| **v).map(|(i, _)| i),
            Some(2)
        );
        let high = [5.0, 5.0 - 1e-12, 1.0];
        assert_eq!(
            last_max(high.iter().enumerate(), |(_, v)| **v).map(|(i, _)| i),
            Some(1)
        );
        assert_eq!(
            first_min([f64::INFINITY, f64::INFINITY], |v| *v),
            Some(f64::INFINITY)
        );
        assert_eq!(first_min(Vec::<f64>::new(), |v| *v), None);
    }
}
