//! A sharp edge between an axial wall and an upper surface z = h(x, y).
//! The width, as for a level edge, is measured normal to the projected
//! wall in the setup plane. The axial leg generally varies along the wall.
use super::*;
use chipwise_geom::{
    Aabb3, Unit3, Vec2, Vec3,
    removal::{RemovalPlane, RemovalVolume},
};

/// Upper supporting face in the operation chart. The trim is carried by
/// the directed edge. Cylinders use the exposed, upper branch only.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Receiver {
    /// Inclined face with outward unit normal.
    Plane {
        /// Point on the face.
        origin: Point3,
        /// Surface normal.
        normal: Vec3,
    },
    /// Outside of a round bar or boss.
    Cylinder {
        /// Point on the axis.
        origin: Point3,
        /// Longitudinal unit vector.
        axis: Vec3,
        /// Outside radius in mm.
        radius: f64,
    },
}

impl Receiver {
    /// A horizontal upper plane uses the original level contour and arc
    /// construction. It needs no radial reserve for display-mesh error.
    pub fn is_level(self) -> bool {
        matches!(self, Self::Plane {normal,..} if normal.truncate().length() <= 1e-8)
    }

    /// Height and gradient on the upward-facing sheet, when regular.
    pub fn height(self, p: Point2) -> Option<(f64, Vec2)> {
        let (z, n) = match self {
            Self::Plane { origin, normal } => (
                origin.z - (p - origin.truncate()).dot(normal.truncate()) / normal.z,
                normal,
            ),
            Self::Cylinder {
                origin,
                axis,
                radius,
            } => {
                let axis = axis.try_normalize()?;
                let horizontal = axis.truncate();
                let direction = horizontal.try_normalize()?;
                let offset = p - origin.truncate();
                let across = offset.dot(direction.perp());
                let rise = (radius * radius - across * across).sqrt();
                let z = origin.z + (axis.z * offset.dot(direction) + rise) / horizontal.length();
                let delta = p.extend(z) - origin;
                (z, delta - axis * delta.dot(axis))
            }
        };
        (z.is_finite() && n.z > 0.).then(|| (z, -n.truncate() / n.z))
    }
}

struct Contact {
    edge: Point3,
    outer: Point3,
    tip: Point3,
    inward: Vec2,
    top_normal: Vec3,
    bevel_normal: Vec3,
    depth: f64,
}

struct Band<'a> {
    curve: Seg2,
    receiver: Receiver,
    cone: &'a Cone,
    offset: f64,
    curvature: f64,
    count: usize,
    width: f64,
    steps: usize,
}

impl Band<'_> {
    // Projected curvature alone misses axial acceleration on the bar
    // and the azimuth change of the conical contact on sloping faces.
    // Check the actual 3D tip at interior stations for every pass. Keep
    // unresolved intervals out of both cut generation and authorization.
    fn interval(&self, a: f64, b: f64, chord: f64) -> bool {
        let (steps, width) = (self.steps, self.width);
        (1..=steps).all(|step| {
            let at = |t| self.contact(t, width * step as f64 / steps as f64);
            let (Some(first), Some(last)) = (at(a), at(b)) else {
                return false;
            };
            [0.25, 0.5, 0.75].into_iter().all(|f| {
                at(a + (b - a) * f).is_some_and(|station| {
                    station.tip.distance(first.tip.lerp(last.tip, f)) <= chord
                })
            })
        })
    }

    fn contact(&self, t: f64, width: f64) -> Option<Contact> {
        let p = self.curve.point_at(t);
        let tangent = self.curve.tangent_at(t).ok()?.get();
        let inward = tangent.perp();
        let q = p + inward * width;
        let (top, gradient) = self.receiver.height(p)?;
        let (z, at_q) = self.receiver.height(q)?;
        let slope = self.cone.slope;
        // At the outer limit q, the cone and receiver agree in height
        // AND along the tangent. The latter fixes the azimuth of contact.
        // Offsetting the tip purely across the wall overcuts a rising rim.
        let along = slope * at_q.dot(tangent);
        let across = (1. - along * along).sqrt();
        if !across.is_finite() || across <= slope * at_q.dot(inward) {
            return None;
        }
        let g = inward * across + tangent * along;
        // Intersect q - rho*g with the tool-center offset of the wall.
        // Rationalizing the near root covers lines (k=0), inside arcs
        // (k>0) and outside arcs (k<0) without subtracting large radii.
        let k = self.curvature;
        let a = (width + self.offset) * (2. + k * (width - self.offset));
        let b = (1. + k * width) * across;
        let rho = a / (b + (b * b - k * a).sqrt());
        let depth = top - z + width * across / slope;
        if 1. - k * self.offset <= 0.
            || 1. + k * width <= 0.
            || !rho.is_finite()
            || rho < self.cone.start.r
            || rho > self.cone.end.r
            || depth <= 0.
        {
            return None;
        }
        let tip_z = z - self.cone.start.z - (rho - self.cone.start.r) / slope;
        Some(Contact {
            edge: p.extend(top),
            outer: q.extend(z),
            tip: (q - g * rho).extend(tip_z),
            inward,
            top_normal: (-gradient).extend(1.),
            bevel_normal: g.extend(-slope),
            depth,
        })
    }
}

impl Chamfer {
    pub(super) fn rising(
        &self,
        ctx: &PatternCtx<'_>,
        notes: &mut Vec<SkipNote>,
        passes: &mut Vec<Pass>,
        mut cells: Option<&mut Vec<RemovalVolume>>,
    ) -> Result<(), PlanError> {
        if self.receivers.is_empty() {
            return Ok(());
        }
        let cones = Cone::from_profile(ctx.cutter.profile());
        let width = self.settings.width - self.settings.stock_to_leave;
        if width <= 0. {
            return Err(error(
                ctx,
                None,
                "No chamfer width remains after allowance.",
            ));
        }
        let steps = (width / self.settings.max_pass_width.unwrap_or(width)).ceil();
        if steps > 4096. {
            return Err(error(ctx, None, "Chamfer width requires too many passes."));
        }
        for edge in &self.edges {
            let Some(&receiver) = self.receivers.get(&edge.id) else {
                continue;
            };
            if receiver.is_level() {
                continue;
            }
            if let Target::Faces(faces) = &self.source_target
                && !edge.faces.iter().any(|f| faces.contains(f))
            {
                continue;
            }
            if edge.modeled.is_some() || edge.wall_draft != 0. {
                return Err(error(
                    ctx,
                    None,
                    "A rising edge requires a sharp axial wall.",
                ));
            }
            let curve = edge.curve;
            let k = -curve.sweep() / curve.length();
            let chord = ctx.tolerance.share(ToleranceStage::Tessellation) / 4.;
            let radius_factor = 1. + k.abs() * self.settings.width;
            // Leave half the chord budget for motion across the receiver.
            let increment = (4. * chord / (k.abs() * radius_factor)).sqrt().min(0.25);
            let count = (curve.length() / increment).ceil().max(1.);
            if count * steps > 65536. {
                return Err(error(
                    ctx,
                    None,
                    "Rising chamfer exceeds the subdivision limit.",
                ));
            }
            let n = count as usize;
            let fraction = |i: usize| i as f64 / count;
            let omitted = |start: usize, end: usize, reason, why: &str| {
                let p = curve.point_at((fraction(start) + fraction(end)) * 0.5);
                let z = receiver.height(p).map_or(edge.top, |x| x.0);
                Ok::<_, PlanError>(SkipNote {
                    edge: edge.id.clone(),
                    at: lift(ctx, p, z)?,
                    reason,
                    detail: Some(format!(
                        "{why} Skipped {:.3} mm of projected edge ({:.1}–{:.1}%).",
                        curve.length() * fraction(end - start),
                        fraction(start) * 100.,
                        fraction(end) * 100.
                    )),
                })
            };
            let Some(band) = cones.iter().find_map(|cone| {
                let tip = self.settings.tip_offset.unwrap_or(0.05);
                let offset = cone.start.r + tip * cone.slope;
                let band = Band {
                    curve,
                    receiver,
                    cone,
                    offset,
                    curvature: k,
                    count: n,
                    width,
                    steps: steps as usize,
                };
                // A steep section can be inaccessible even when there is
                // ample room elsewhere on this edge.
                (0..n)
                    .any(|i| {
                        band.contact(fraction(i).midpoint(fraction(i + 1)), self.settings.width)
                            .is_some()
                    })
                    .then_some(band)
            }) else {
                notes.push(omitted(
                    0,
                    n,
                    SkipReason::CutterMismatch,
                    "The cone cannot reach the requested width on both faces.",
                )?);
                continue;
            };
            let allowed = ctx
                .region
                .map(|region| region.segment_intervals(curve))
                .transpose()
                .map_err(|err| error(ctx, None, err.to_string()))?;
            let mut states = Vec::with_capacity(n);
            for i in 0..n {
                ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                let t = fraction(i).midpoint(fraction(i + 1));
                // Never grant a cell across an excluded interval, even
                // when both adjacent sample midpoints are inside.
                if allowed.as_ref().is_some_and(|ranges| {
                    !ranges
                        .iter()
                        .any(|range| range.start <= fraction(i) && fraction(i + 1) <= range.end)
                }) {
                    states.push(Some(SkipReason::Clearance));
                    continue;
                }
                let state = if let Some(c) = band.contact(t, self.settings.width)
                    && band.interval(fraction(i), fraction(i + 1), chord)
                {
                    if band.prepared(ctx, &c, t, self.settings.width)? {
                        None
                    } else {
                        Some(SkipReason::UnpreparedStock)
                    }
                } else {
                    Some(SkipReason::CutterMismatch)
                };
                states.push(state);
            }
            let mut start = 0;
            while start < n {
                let state = states[start];
                let mut end = start + 1;
                while end < n && states[end] == state {
                    end += 1;
                }
                if let Some(reason) = state {
                    notes.push(omitted(
                        start,
                        end,
                        reason,
                        match reason {
                            SkipReason::UnpreparedStock => "Prepare the wall and upper face first.",
                            SkipReason::Clearance => "Excluded by selection limits.",
                            _ => "The cone cannot reach this part of the edge.",
                        },
                    )?);
                } else {
                    let closed = curve.from() == curve.to() && start == 0 && end == n;
                    let pad = if self.protect_sharp_caps && !closed {
                        let reach = band.offset + self.settings.width;
                        let pad = (reach * count / curve.length()).ceil() as usize;
                        let reason = SkipReason::TooShort {
                            path_mm: curve.length() * fraction(end - start),
                            end_mm: reach,
                        };
                        if 2 * pad >= end - start {
                            notes.push(omitted(
                                start,
                                end,
                                reason,
                                "No room between protected ends.",
                            )?);
                            start = end;
                            continue;
                        }
                        notes.push(omitted(
                            start,
                            start + pad,
                            SkipReason::ProtectedEnd,
                            "Protected start of open chamfer.",
                        )?);
                        notes.push(omitted(
                            end - pad,
                            end,
                            SkipReason::ProtectedEnd,
                            "Protected end of open chamfer.",
                        )?);
                        pad
                    } else {
                        0
                    };
                    if let Some(cells) = cells.as_deref_mut() {
                        // The cutter can sweep into the protected end pads.
                        // Grant no material for a wholly omitted run.
                        for i in start..end {
                            let (a, b) = (fraction(i), fraction(i + 1));
                            let c = band
                                .contact(a.midpoint(b), self.settings.width)
                                .ok_or_else(|| error(ctx, None, "Missing rising edge contact."))?;
                            cells.push(cell(ctx, &c, curve, a, b)?);
                        }
                    } else {
                        let reverse = self.guide_edges.get(&edge.id).is_some_and(|g| g.1);
                        band.stroke(ctx, passes, start + pad..=end - pad, reverse)?;
                    }
                }
                start = end;
            }
        }
        Ok(())
    }
}

impl Band<'_> {
    fn prepared(
        &self,
        ctx: &PatternCtx<'_>,
        c: &Contact,
        t: f64,
        width: f64,
    ) -> Result<bool, PlanError> {
        let placement = Placement {
            offset: self.offset,
            top: c.edge.z,
            width,
            reserve: 0.,
            depth: c.depth,
            tip_below_wall: c.edge.z - c.tip.z - c.depth,
            slope: self.cone.slope,
            wall_draft: 0.,
            sharp: true,
            guide: None,
        };
        // A drilled wall can already be on size while extra
        // stock above the requested bevel remains unmachined.
        let above = c.outer + Vec3::Z * 2. * ctx.tolerance.total();
        let at = lift(ctx, above.truncate(), above.z)?;
        Ok(edges::stock_ready(ctx, self.curve, t, placement)?
            && !ctx
                .stock
                .map(|stock| stock.occupied(at))
                .transpose()
                .map_err(|e| error(ctx, Some(at), e.to_string()))?
                .is_some_and(|s| s.inside))
    }

    fn stroke(
        &self,
        ctx: &PatternCtx<'_>,
        passes: &mut Vec<Pass>,
        range: std::ops::RangeInclusive<usize>,
        reverse: bool,
    ) -> Result<(), PlanError> {
        let (steps, width, count) = (self.steps, self.width, self.count);
        for step in 1..=steps {
            let mut points = Vec::new();
            for i in range.clone() {
                let t = i as f64 / count as f64;
                let c = self
                    .contact(t, width * step as f64 / steps as f64)
                    .ok_or_else(|| {
                        error(ctx, None, "Cannot reach the intermediate chamfer width.")
                    })?;
                points.push(c.tip);
            }
            if reverse {
                points.reverse();
            }
            let mut path = ChartPath::new(
                points
                    .windows(2)
                    .map(|ab| Seg2::Line {
                        from: ab[0].truncate(),
                        to: ab[1].truncate(),
                    })
                    .collect(),
            );
            path.depths = Some(points.iter().map(|p| p.z).collect());
            let mut info = PassInfo::cut(passes.len() as u32, points[0].z);
            info.stock_front = Some(step as u32);
            passes.push(Pass::Chart {
                info,
                path,
                projection: Some(Projection::CheckOnly),
            });
        }
        Ok(())
    }
}

// Intersect the two supporting half-spaces with the local bevel and
// mitre planes. Each cell covers only one prepared source interval.
fn cell(
    ctx: &PatternCtx<'_>,
    c: &Contact,
    curve: Seg2,
    start: f64,
    end: f64,
) -> Result<RemovalVolume, PlanError> {
    let at = |p: Point3| lift(ctx, p.truncate(), p.z);
    let origin = at(c.edge)?;
    let band = ctx.tolerance.total() * 0.55;
    let plane = |p: Point3, n: Vec3| -> Result<_, PlanError> {
        let normal = Unit3::new(at(c.edge + n)? - origin)
            .ok_or_else(|| error(ctx, Some(origin), "Invalid bevel plane."))?;
        Ok(RemovalPlane {
            normal,
            at: at(p)? + normal.get() * band,
        })
    };
    let cap = |t, sign| {
        let tangent = curve
            .tangent_at(t)
            .map_err(|e| error(ctx, Some(origin), e.to_string()))?
            .get();
        plane(
            curve.point_at(t).extend(c.edge.z),
            tangent.extend(0.) * sign,
        )
    };
    let planes = vec![
        plane(c.edge, c.top_normal)?,
        plane(c.edge, (-c.inward).extend(0.))?,
        plane(c.outer, c.bevel_normal)?,
        cap(start, -1.)?,
        cap(end, 1.)?,
    ];
    let bounds = Aabb3::from_points([origin, at(c.outer)?, at(c.edge - Vec3::Z * c.depth)?])
        .expanded(curve.length() * (end - start) + 2. * band);
    RemovalVolume::new(bounds, planes)
        .ok_or_else(|| error(ctx, Some(origin), "Invalid rising bevel cell."))
}
