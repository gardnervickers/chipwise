//! An authored interval limits cutter contact on the surface, not the sweep
//! of the table or the angular position of the cutter centre.
use super::*;
use crate::intent::RotarySector;
use crate::spec::params::{SECTOR_END, SECTOR_SENSE, SECTOR_START};
use chipwise_camcore::{
    pattern::{Pass, PassInfo, PatternCtx},
    pipeline::{FingerprintHasher, PlanError, PlanErrorKind, Stage},
};
use chipwise_cutter::CutterShape;
use chipwise_geom::{
    Point3,
    tolerance::{ToleranceBudget, ToleranceStage},
};
use chipwise_toolpath::{Contact, Feed, MoveKind, MoveTag, PoseSample};
use std::f64::consts::TAU;

pub(super) const ONE_FACE: &str = "Pick one complete outside cylinder for an angular sector.";

pub(super) fn request(operation: PlanOperation<'_>) -> Result<RotarySector, String> {
    let angle = |param: &Param<f64>| {
        param
            .decode(parameter(operation, param))
            .filter(|angle| angle.abs() <= 360.)
            .ok_or_else(|| format!("Enter {} between −360° and 360°.", param.label()))
    };
    let start = angle(&SECTOR_START)?;
    let end = angle(&SECTOR_END)?;
    let sign = match parameter(operation, &SECTOR_SENSE) {
        None => 1.,
        value => match SECTOR_SENSE.decode(value) {
            Some("increasing") => 1.,
            Some("decreasing") => -1.,
            _ => return Err("Choose increasing or decreasing sector angles.".into()),
        },
    };
    let span = ((end - start) * sign).rem_euclid(360.);
    if !(0. < span && span < 360.) {
        return Err("The sector ends coincide. Enter distinct angles or choose Full turn.".into());
    }
    Ok(RotarySector {
        start_rad: start.rem_euclid(360.).to_radians(),
        sweep_rad: (sign * span).to_radians(),
    })
}

/// Angles on the support itself are measured about the cylinder centre.
/// They differ from both the authored polar angles and the machine angles.
#[derive(Clone, Copy)]
pub(super) struct Support {
    frame: RotaryFrame,
    face: u32,
    centre: Point3,
    radius: f64,
    first: Vec3,
    sweep: f64,
}

impl Support {
    pub(super) fn resolve(
        part: &crate::Part,
        target: &RotaryFinishIntent,
        range: RotarySector,
    ) -> Result<Self, String> {
        if target.band.boundary.is_some() {
            return Err(
                "Remove the separate machining boundary before choosing a contact sector.".into(),
            );
        }
        let [id] = target.band.faces.as_slice() else {
            return Err(ONE_FACE.into());
        };
        let unsupported = "Pick one uninterrupted outside STEP cylinder for an angular sector.";
        let index = id.0 as usize;
        let (base, normal, radius) = part
            .model
            .as_ref()
            .and_then(|m| m.source_cylinder(index, &part.analysis["faces"][index]))
            .ok_or("Select the cylindrical STEP face for the sector. This face has no verified cylinder.")?;
        let source = part
            .step_source()
            .ok_or(unsupported)?
            .geometry()
            .map_err(|_| unsupported)?;
        let face = source.faces.get(index).ok_or(unsupported)?;
        let frame = target.frame;
        let axis = frame.axis.get();
        let delta = base - frame.origin;
        let centre = delta - axis * delta.dot(axis);
        if source.frame_points_outward(index) != Some(true)
            || !source.solid_is_valid(face.solid.ok_or(unsupported)?)
        {
            return Err(unsupported.into());
        }
        if normal.get().cross(axis).length() > 1e-10 {
            return Err(
                "Align the cylinder parallel to the rotary axis before selecting a sector.".into(),
            );
        }
        if centre.length() >= radius {
            return Err("A contact sector requires the rotary axis to pass inside the cylinder. Check the setup axis and work zero.".into());
        }
        // A seam occurs twice, with opposite orientations. Every other trim
        // must be a rim of the support. The two rim planes enclose the whole
        // selected band. Reject interrupted faces even if their mesh wraps.
        let mut rims = Vec::new();
        for wire in &face.loops {
            if wire.edges.is_empty() || wire.vertex.is_some() {
                return Err(unsupported.into());
            }
            for &(edge, forward) in &wire.edges {
                if source.unresolved_edges().contains(&edge) {
                    return Err(unsupported.into());
                }
                if wire.edges.contains(&(edge, !forward)) {
                    continue;
                }
                let curve = &source.edges.get(edge).ok_or(unsupported)?.curve;
                let haecceity::geom::Curve::Circle {
                    frame: rim,
                    radius: r,
                } = curve
                else {
                    return Err(unsupported.into());
                };
                let p = Point3::from_array(rim.origin);
                if (*r - radius).abs() > 1e-7
                    || (p - base).cross(axis).length() > 1e-7
                    || Point3::from_array(rim.z).cross(axis).length() > 1e-10
                {
                    return Err(unsupported.into());
                }
                rims.push((p - frame.origin).dot(axis));
            }
        }
        rims.sort_by(f64::total_cmp);
        rims.dedup_by(|a, b| (*a - *b).abs() <= 1e-7);
        let [low, high] = rims[..] else {
            return Err(unsupported.into());
        };
        if target.band.axial_mm[0] < low - 1e-7 || target.band.axial_mm[1] > high + 1e-7 {
            return Err("The requested band extends beyond the selected cylinder. Move both band ends onto its face.".into());
        }
        let seam = axis.cross(frame.seam.get().cross(axis)).normalize();
        // A ray u from the table through contact P=C+R*N has zero
        // transverse component. Hence sin(angle(N)-angle(u))=-C·T(u)/R.
        // The outside intersection always has a positive radial component
        // because the table is strictly inside the cylinder. Lift that small
        // correction onto the authored branch without a second seam choice.
        let correction = |theta: f64| {
            let (s, c) = chipwise_trig::sin_cos(theta);
            let u = seam * c + axis.cross(seam) * s;
            chipwise_trig::asin(-centre.dot(axis.cross(u)) / radius)
        };
        let start = correction(range.start_rad);
        let end = correction(range.start_rad + range.sweep_rad);
        let sweep = range.sweep_rad + (end - start);
        if !(sweep * range.sweep_rad.signum() > 0. && sweep.abs() < TAU) {
            return Err("The contact sector is too small to distinguish its ends.".into());
        }
        let (s, c) = chipwise_trig::sin_cos(range.start_rad + start);
        let first = seam * c + axis.cross(seam) * s;
        Ok(Self {
            frame,
            face: id.0,
            centre,
            radius,
            first,
            sweep,
        })
    }

    pub(super) fn length(self) -> f64 {
        self.sweep.abs() * self.radius
    }
}

pub(super) struct ContactRows<'a> {
    pub support: Support,
    pub layout: RotaryFinish,
    pub rows: &'a [f64],
    pub offset: f64,
    pub clear_radius: f64,
    pub feed: f64,
    pub plunge: f64,
}

impl ContactRows<'_> {
    // Bound chord error of the cutter's active corner centre Q=P+bN.
    // It travels a circle of radius R+b. In local tool coordinates Q is
    // b along the tool and l across it, where |l| <= land. Slerp by dA
    // adds at most (b+land)*dA²/8 plus |dl|*dA/4 for the moving land point.
    fn arc_steps(&self, land: f64, corner: f64, limit: f64) -> f64 {
        let r = self.support.radius;
        let e = self.support.centre.length();
        let gap = r - e;
        // On a flat A=N. At a corner Q·T is fixed, so |dA/dφ| <=
        // (R+b)/(Q·A). Q·A is at least R+b-e when clamping reduces
        // |Q·T|, and otherwise |Q·T| <= b by the tool offset limit.
        let rate = (r + corner) / (gap * (gap + 2. * corner)).sqrt();
        let slide = if land == 0. { 0. } else { e };
        let k = r + corner + (land + corner) * rate * rate + 2. * slide * rate;
        let per_rad = (k / (8. * limit))
            .sqrt()
            .max(rate / std::f64::consts::FRAC_PI_4);
        (self.support.sweep.abs() * per_rad).ceil().max(1.)
    }

    /// In the cross-section let N be the outward support normal and T the
    /// positive transverse direction of the tool. The corner centre P+bN
    /// lies on the tool axis for a ball. For a flat or bull it is displaced
    /// by the land radius towards the active side. On the flat, N itself is
    /// the tool axis and the contact can lie anywhere across that land.
    fn pose(
        &self,
        along: f64,
        fraction: f64,
        land: f64,
        corner: f64,
    ) -> Result<PoseSample, &'static str> {
        let Support {
            frame,
            face,
            centre,
            radius,
            first,
            sweep,
        } = self.support;
        let axis = frame.axis.get();
        let (s, c) = chipwise_trig::sin_cos(sweep * fraction);
        let n = first * c + axis.cross(first) * s;
        let p = centre + radius * n;
        let q = p + corner * n;
        let d = self.offset + (q.dot(axis.cross(n)) - self.offset).clamp(-land, land);
        let h = q.length_squared() - d * d;
        let unreachable =
            "This contact offset cannot reach the sector with the cutting end. Reduce the offset.";
        if h <= 0. {
            return Err(unreachable);
        }
        let a = Unit3::new(q * h.sqrt() - axis.cross(q) * d).ok_or(unreachable)?;
        if n.dot(a.get()) <= 0. {
            return Err(unreachable);
        }
        let origin = frame.origin + along * axis;
        let tip = origin + (h.sqrt() - corner) * a.get() + self.offset * axis.cross(a.get());
        Ok(PoseSample {
            tip,
            axis: a,
            kind: MoveKind::Cut,
            feed: Feed::PerMinute(self.feed),
            contact: Some(Contact {
                point: origin + p,
                normal: Unit3::new(n).ok_or(unreachable)?,
            }),
            tag: MoveTag {
                source: vec![face],
                ..Default::default()
            },
        })
    }

    // Approach and leave along the cylinder at the solved angular station.
    // Neither move extends a finishing arc onto the other side of its limit.
    fn clear(&self, edge: &PoseSample, entering: bool) -> PoseSample {
        let frame = self.support.frame;
        let along = (edge.tip - frame.origin).dot(frame.axis.get());
        let [low, high] = self.layout.axial;
        let run = if along - low < high - along {
            (high - along).min(LINE_RAMP_MM)
        } else {
            -(along - low).min(LINE_RAMP_MM)
        };
        let rise = self.clear_radius - (edge.tip - frame.origin).dot(edge.axis.get());
        PoseSample {
            tip: edge.tip + run * frame.axis.get() + rise * edge.axis.get(),
            axis: edge.axis,
            kind: if entering {
                MoveKind::Ramp
            } else {
                MoveKind::Cut
            },
            feed: Feed::PerMinute(if entering { self.plunge } else { self.feed }),
            contact: None,
            tag: MoveTag::default(),
        }
    }
}

impl Pattern for ContactRows<'_> {
    fn fingerprint(&self, h: &mut FingerprintHasher) {
        h.write_str("chipwise/rotary-contact-sector");
        self.layout.fingerprint(h);
        let Support {
            frame,
            face,
            centre,
            radius,
            first,
            sweep,
        } = self.support;
        h.write_value(&(
            frame,
            face,
            centre,
            radius,
            first,
            sweep,
            self.rows,
            self.offset,
            self.clear_radius,
            self.feed,
            self.plunge,
        ));
    }

    fn generate(&self, ctx: &PatternCtx<'_>) -> Result<Vec<Pass>, PlanError> {
        let invalid = |message: &str| {
            PlanError::new(
                ctx.op,
                Stage::Pattern,
                None,
                PlanErrorKind::InvalidInput,
                message,
            )
        };
        let along = self.layout.style == FinishStyle::Axial;
        let zigzag = self.layout.direction == LineDirection::Zigzag;
        let [low, high] = self.layout.axial;
        let Stepover::Distance(pitch) = self.layout.stepover else {
            return Err(invalid("Choose the distance between passes."));
        };
        let count = if along {
            (self.support.length() / pitch).ceil().max(1.) + 1.
        } else {
            self.rows.len() as f64
        };
        let (land, corner) = match *ctx.cutter.shape() {
            CutterShape::Ball { diameter } => (0., diameter / 2.),
            CutterShape::Flat { diameter } => (diameter / 2., 0.),
            CutterShape::Bull {
                diameter,
                corner_radius,
            } => (diameter / 2. - corner_radius, corner_radius),
            _ => {
                return Err(invalid(
                    "Choose a ball, flat or corner-radius end mill for a contact sector.",
                ));
            }
        };
        let limit = ctx
            .tolerance
            .share(ToleranceStage::Contact)
            .min(ToleranceBudget::finishing().share(ToleranceStage::Contact));
        let steps = if along {
            1.
        } else {
            self.arc_steps(land, corner, limit)
        };
        if count > rows::MAX_ROWS as f64 || count * (steps + 1.) > 1_000_000. {
            return Err(invalid(
                "The angular sector needs too many samples. Increase the stepover or loosen the tolerance.",
            ));
        }
        let count = count as usize;
        let steps = steps as usize;
        let mut passes = Vec::new();
        let mut samples = Vec::new();
        for row in 0..count {
            let reverse = zigzag && row % 2 == 1;
            for i in 0..=steps {
                if i % 256 == 0 {
                    ctx.cancellation.check(ctx.op, Stage::Pattern)?;
                }
                let t = (if reverse { steps - i } else { i }) as f64 / steps as f64;
                let (x, f) = if along {
                    (
                        if t == 0. { low } else { high },
                        row as f64 / (count - 1) as f64,
                    )
                } else {
                    (self.rows[row], t)
                };
                let mut pose = self.pose(x, f, land, corner).map_err(invalid)?;
                if samples.is_empty() {
                    samples.push(self.clear(&pose, true));
                    pose.kind = MoveKind::Ramp;
                    pose.feed = Feed::PerMinute(self.plunge);
                }
                samples.push(pose);
            }
            // Alternating arcs share an edge. The step follows its straight
            // generator with the tool axis held fixed. Other rows return clear.
            if along || !zigzag || row + 1 == count {
                samples.push(self.clear(samples.last().unwrap(), false));
                let mut info = PassInfo::cut(passes.len() as u32, self.layout.level);
                info.prepared_entry = true;
                passes.push(Pass::Poses {
                    info,
                    samples: std::mem::take(&mut samples),
                });
            }
        }
        Ok(passes)
    }
}
