//! A one-sided extension of a slope band, measured *on* the indexed drive.
//! Every admissible point has a witness path to a shared seam edge. The path
//! stays on the steep facets and crosses only paired, selected edges. Sampling
//! crossings can shorten the achieved overlap. It cannot jump a gap or grant
//! a cut based on the distance through air.
use super::*;

#[derive(Clone, Copy)]
struct Reach {
    source: [Point3; 2],
    remaining: f64,
}

impl Reach {
    fn distance(&self, p: Point3) -> f64 {
        let [a, b] = self.source;
        let d = b - a;
        if d.length_squared() == 0. {
            return p.distance(a);
        }
        let t = ((p - a).dot(d) / d.length_squared()).clamp(0., 1.);
        p.distance(a.lerp(b, t))
    }
}

pub(crate) struct Crossover {
    reaches: BTreeMap<u32, Vec<Reach>>,
    pub(crate) steepest: f64,
}

impl Crossover {
    pub(crate) fn build(
        domain: &ContactDomain,
        mesh: &TriMesh,
        selection: &Selection,
        axis: Unit3,
        width: f64,
        stopped: impl Fn() -> bool,
    ) -> Result<Self, &'static str> {
        let Some((min, max)) = selection.slope.filter(|&(a, b)| {
            a >= 0. && a <= b && b < std::f64::consts::FRAC_PI_2 && width.is_finite() && width > 0.
        }) else {
            return Err("Set Slope to below 90 degrees and a positive crossover distance.");
        };
        if !selection.containment.is_empty()
            || selection.height.is_some()
            || mesh.triangles().len() > domain.physical
        {
            return Err(
                "Crossover needs continuous selected faces without a height range, boundary or filled opening.",
            );
        }
        let mut blocked = BTreeSet::new();
        for zone in &selection.avoid {
            match &zone.geometry {
                AvoidGeometry::Faces(ids)
                | AvoidGeometry::ProtectedFaces(ids)
                | AvoidGeometry::ProtectedFlat { faces: ids, .. }
                | AvoidGeometry::RetainedFlat { faces: ids, .. } => {
                    blocked.extend(ids.iter().copied())
                }
                _ => {
                    return Err(
                        "Use Avoid faces for a crossover. A chart or volume exclusion cannot define a surface route.",
                    );
                }
            }
        }
        let slope = |i: u32| {
            let id = mesh.face_of()[i as usize];
            if blocked.contains(&id)
                || !domain.is_bound(id)
                || matches!(&selection.target,Target::Faces(ids) if !ids.contains(&id))
            {
                return None;
            }
            let angle = mesh.triangle_normal(i)?.angle_to(&axis);
            (angle >= min && angle < std::f64::consts::FRAC_PI_2).then_some(angle)
        };
        let mut result = Self {
            reaches: BTreeMap::new(),
            steepest: max,
        };
        let mut links: BTreeMap<u32, Vec<(u32, [Point3; 2])>> = BTreeMap::new();
        let mut seeds = Vec::new();
        for (k, edge) in mesh.edge_adjacency().into_iter().enumerate() {
            if k % 1024 == 0 && stopped() {
                return Err("Crossover canceled.");
            }
            let [first, second] = edge.uses.as_slice() else {
                continue;
            };
            if first.forward == second.forward {
                continue;
            }
            let [a, b] = [first.triangle, second.triangle];
            let (Some(sa), Some(sb)) = (slope(a), slope(b)) else {
                continue;
            };
            if sa <= max && sb <= max {
                continue;
            }
            let [u, v] = edge.vertices;
            let edge = if first.forward { [u, v] } else { [v, u] };
            if mesh
                .triangle_normal(a)
                .unwrap()
                .get()
                .dot(mesh.triangle_normal(b).unwrap().get())
                <= 0.
                || !domain.matched(mesh.face_of()[a as usize], mesh.face_of()[b as usize], edge)
            {
                continue;
            }
            let ends = edge.map(|i| mesh.vertices()[i as usize]);
            if sa > max && sb > max {
                links.entry(a).or_default().push((b, ends));
                links.entry(b).or_default().push((a, ends));
            } else {
                seeds.push((if sa > max { a } else { b }, ends));
            }
        }
        if seeds.is_empty() {
            return Err(
                "No connected steep and shallow facets at Slope to. Check the selected faces or clear Crossover.",
            );
        }

        // Dijkstra on sampled edge crossings. The only continuous sources
        // are the actual seam segments. Every later leg is a straight line
        // inside one convex triangle. A bounded queue refuses large jobs.
        const LIMIT: usize = 262144;
        let mut costs = BTreeMap::new();
        let mut pending: BTreeSet<(u64, usize)> = BTreeSet::new();
        let mut stations: Vec<(u32, Point3)> = Vec::new();
        loop {
            let (tri, spent, reach) = if let Some((tri, source)) = seeds.pop() {
                (
                    tri,
                    0.,
                    Reach {
                        source,
                        remaining: width,
                    },
                )
            } else if let Some((key, index)) = pending.pop_first() {
                let (tri, p) = stations[index];
                (
                    tri,
                    f64::from_bits(key),
                    Reach {
                        source: [p, p],
                        remaining: width - f64::from_bits(key),
                    },
                )
            } else {
                break;
            };
            if stations.len() > LIMIT {
                return Err(
                    "Crossover exceeds the surface sampling budget. Select fewer faces or reduce overlap.",
                );
            }
            if stopped() {
                return Err("Crossover canceled.");
            }
            result.steepest = result.steepest.max(slope(tri).unwrap());
            result.reaches.entry(tri).or_default().push(reach);
            for &(other, [a, b]) in links.get(&tri).into_iter().flatten() {
                let steps = (6. * a.distance(b) / width).ceil().clamp(1., 32.) as usize;
                for i in 0..=steps {
                    let p = a.lerp(b, i as f64 / steps as f64);
                    let cost = spent + reach.distance(p);
                    if cost >= width {
                        continue;
                    }
                    let key = cost.to_bits();
                    let entry = costs.entry((tri, other, i)).or_insert_with(|| {
                        let index = stations.len();
                        stations.push((other, p));
                        (u64::MAX, index)
                    });
                    if key < entry.0 {
                        pending.remove(entry);
                        entry.0 = key;
                        pending.insert(*entry);
                    }
                }
            }
        }
        Ok(result)
    }

    pub(crate) fn covers(&self, tri: u32, ends: [Point3; 2]) -> bool {
        let Some(reaches) = self.reaches.get(&tri) else {
            return false;
        };
        // Distance to one segment is convex. When the ends have different
        // witnesses, prove a union of covered subintervals, never just the ends.
        fn covered(reaches: &[Reach], a: Point3, b: Point3, depth: u8) -> bool {
            let mut left = false;
            let mut right = false;
            for r in reaches {
                let l = r.distance(a) <= r.remaining;
                let h = r.distance(b) <= r.remaining;
                if l && h {
                    return true;
                }
                left |= l;
                right |= h;
            }
            if !(left && right) || depth == 0 {
                return false;
            }
            let mid = a.lerp(b, 0.5);
            covered(reaches, a, mid, depth - 1) && covered(reaches, mid, b, depth - 1)
        }
        covered(reaches, ends[0], ends[1], 8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crossover_requires_coverage_between_the_two_witnesses() {
        let ends = [Point3::ZERO, Point3::X];
        let band = |remaining| Crossover {
            reaches: BTreeMap::from([(
                1,
                ends.map(|p| Reach {
                    source: [p, p],
                    remaining,
                })
                .to_vec(),
            )]),
            steepest: 1.,
        };
        assert!(!band(0.49).covers(1, ends));
        assert!(band(0.51).covers(1, ends));
        assert!(!band(0.51).covers(0, ends));
    }
}
