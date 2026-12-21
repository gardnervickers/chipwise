//! Join interrupted bores before feature picking and operation grouping.
use super::{LEVEL_EPS, Tri, disk_meets, mesh_triangles, truthy};
use chipwise_geom::Vec3;
use serde_json::{Value, json};

#[derive(Clone, Copy)]
struct Segment {
    mouth: Vec3,
    axis: Vec3,
    diameter: f64,
    length: f64,
}

impl Segment {
    fn read(feature: &Value, analysis: &Value) -> Option<Self> {
        let record = &feature["record"];
        let id = feature["id"].as_str()?;
        if feature["family"] != "holes"
            || record["bottom"] != "through"
            || [
                "cbore",
                "spotface",
                "csink",
                "outer_steps",
                "reverse_entry",
                "exit_obstructions",
            ]
            .iter()
            .any(|key| truthy(record.get(*key)))
            || analysis["recognized_threads"][id]["basis"] == "authored_thread"
            || analysis["resume"]["answers"]
                .get(format!("hole.function:{id}"))
                .is_some()
        {
            return None;
        }
        let vector = |key: &str| {
            serde_json::from_value(record[key].clone())
                .ok()
                .map(Vec3::from_array)
        };
        Some(Self {
            mouth: vector("location")?,
            axis: vector("axis")?.try_normalize()?,
            diameter: record["diameter"].as_f64()?,
            length: record["depth"].as_f64()?,
        })
    }

    /// A shared axis is insufficient. A separate web may span the gap.
    /// Test its whole open interval using the same disk as hole approach.
    fn extend(&self, other: Self, triangles: &[Tri]) -> Option<Self> {
        if self.diameter != other.diameter || self.axis.cross(other.axis).length() > 1e-6 {
            return None;
        }
        let delta = other.mouth - self.mouth;
        let a = delta.dot(self.axis);
        if (delta - self.axis * a).length() > 1e-5 {
            return None;
        }
        let b = a + self.axis.dot(other.axis) * other.length;
        let (start, end) = if a.min(b) > self.length {
            (self.length, a.min(b))
        } else {
            (a.max(b), 0.)
        };
        if end - start <= 2. * LEVEL_EPS {
            return None;
        }
        let x = self.axis.any_orthonormal_vector();
        let y = self.axis.cross(x);
        if triangles.iter().any(|triangle| {
            let local = triangle.map(|point| {
                let offset = Vec3::from_array(point) - self.mouth;
                [x.dot(offset), y.dot(offset), self.axis.dot(offset)]
            });
            local.iter().any(|v| v[2] > start + LEVEL_EPS)
                && local.iter().any(|v| v[2] < end - LEVEL_EPS)
                && disk_meets((0., 0.), self.diameter / 2. - LEVEL_EPS, &local)
        }) {
            return None;
        }
        let first = 0f64.min(a).min(b);
        Some(Self {
            mouth: self.mouth + self.axis * first,
            length: self.length.max(a).max(b) - first,
            ..*self
        })
    }
}

pub(crate) fn join_prongs(analysis: &mut Value, mesh: &Value) -> Result<(), String> {
    if truthy(mesh.get("missing")) {
        return Ok(());
    }
    let features = analysis["features"]
        .as_array()
        .map_or(&[][..], Vec::as_slice);
    // Respect explicit answers on an entire hole pattern, too.
    let answered: std::collections::HashSet<_> = features
        .iter()
        .filter(|f| f["family"] == "hole_patterns")
        .filter(|f| {
            f["id"].as_str().is_some_and(|id| {
                analysis["resume"]["answers"]
                    .get(format!("hole.function:{id}"))
                    .is_some()
            })
        })
        .flat_map(|f| f["members"].as_array().into_iter().flatten())
        .filter_map(Value::as_str)
        .collect();
    let mut segments: Vec<_> = analysis["features"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, f)| !f["id"].as_str().is_some_and(|id| answered.contains(id)))
        .filter_map(|(i, f)| Some((i, Segment::read(f, analysis)?)))
        .collect();
    if segments.len() < 2 {
        return Ok(());
    }
    let mut triangles = None;
    let mut removed = std::collections::HashSet::new();
    while let Some((i, mut segment)) = segments.pop() {
        // Most hole patterns have distinct axes. Avoid constructing a
        // triangle list or sorting the pattern in that common case.
        let coaxial = |other: Segment| {
            segment.diameter == other.diameter
                && segment.axis.cross(other.axis).length() <= 1e-6
                && (other.mouth - segment.mouth).cross(segment.axis).length() <= 1e-5
        };
        if !segments.iter().any(|(_, other)| coaxial(*other)) {
            continue;
        }
        // Work outwards from the seed. Merging distant jaws first can
        // swallow a shorter intermediate wall before its face is recorded.
        let distance = |other: Segment| {
            let centre = |s: Segment| s.mouth + s.axis * (s.length / 2.);
            (centre(other) - centre(segment)).length()
        };
        segments.sort_by(|a, b| distance(a.1).total_cmp(&distance(b.1)));
        let mut j = 0;
        if triangles.is_none() {
            triangles = Some(mesh_triangles(mesh)?);
        }
        while j < segments.len() {
            let (k, other) = segments[j];
            if (other.mouth - segment.mouth).cross(segment.axis).length() > 1e-5
                || segment.diameter != other.diameter
            {
                j += 1;
                continue;
            }
            let Some(joined) = segment.extend(other, triangles.as_deref().unwrap()) else {
                j += 1;
                continue;
            };
            segment = joined;
            let faces = analysis["features"][k]["faces"].clone();
            let old = analysis["features"][k]["id"].as_str().unwrap().to_owned();
            removed.insert(old.clone());
            let kept = analysis["features"][i]["id"].as_str().unwrap().to_owned();
            if let Some(guesses) = analysis["recognized_threads"].as_object_mut() {
                guesses.remove(&old);
                guesses.remove(&kept);
            }
            let feature = &mut analysis["features"][i];
            feature["record"]["location"] = json!(joined.mouth.to_array());
            feature["record"]["depth"] = json!(joined.length);
            if let Some(walls) = feature["faces"].as_array_mut() {
                walls.extend(faces.as_array().into_iter().flatten().cloned());
            }
            // The separate walls provide no evidence that a thread crosses
            // the gaps, even when their size matches a common tap drill.
            feature["record"]["interrupted"] = json!(true);
            segments.remove(j);
            j = 0;
        }
    }
    if !removed.is_empty() {
        analysis["features"].as_array_mut().unwrap().retain(|f| {
            let removed_member =
                |value: &Value| value.as_str().is_some_and(|id| removed.contains(id));
            !removed_member(&f["id"])
                && !(f["family"] == "hole_patterns"
                    && f["members"]
                        .as_array()
                        .is_some_and(|members| members.iter().any(removed_member)))
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn joining_prongs_requires_a_clear_gap() {
        let a = Segment {
            mouth: Vec3::ZERO,
            axis: Vec3::X,
            length: 3.,
            diameter: 5.2,
        };
        let b = Segment {
            mouth: Vec3::X * 9.,
            axis: -Vec3::X,
            ..a
        };
        assert_eq!(a.extend(b, &[]).unwrap().length, 9.);
        assert!(
            a.extend(b, &[[[4., -4., -4.], [4., 4., -4.], [4., 0., 4.]]])
                .is_none()
        );
        assert!(
            a.extend(
                Segment {
                    mouth: b.mouth + Vec3::Y * 0.1,
                    ..b
                },
                &[]
            )
            .is_none()
        );
        assert!(a.extend(Segment { diameter: 5.3, ..b }, &[]).is_none());
    }
}
