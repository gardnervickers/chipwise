use chipwise_cutter::CutterShape;
use chipwise_geom::{Curve3, Point3, Unit3};
use chipwise_stockview::{
    EngagementDensity, LocalStockClearance, Pose, StockAbove, StockView, swept_stock_above,
};
use chipwise_toolpath::{MoveKind, Span};

use crate::pipeline::{
    FinishStockLimit, FixedAxisCurve, OpInput, PlanEnv, PlanError, PlanErrorKind, ResolvedPass,
    Stage, resolved_curve,
};

use super::{FinishStockLimits, stock::stock_height};

const MAX_AXIAL_SWEEP_SPLITS: u8 = 4;
const MIN_SPLIT_LENGTH_MM: f64 = 1.0;

pub(super) struct Check<'a, 'job, 'env> {
    job: &'a OpInput<'job>,
    env: &'a PlanEnv<'env>,
    stock: &'a dyn StockView,
    scoped: Option<&'a LocalStockClearance<'a>>,
    limits: FinishStockLimits,
    wall: bool,
}

impl<'a, 'job, 'env> Check<'a, 'job, 'env> {
    pub(super) fn new(
        job: &'a OpInput<'job>,
        env: &'a PlanEnv<'env>,
        stock: Option<&'a dyn StockView>,
        scoped: Option<&'a LocalStockClearance<'a>>,
        limits: FinishStockLimits,
        wall: bool,
        witness: Option<Point3>,
    ) -> Result<Self, PlanError> {
        let stock = stock.ok_or_else(|| {
            PlanError::new(
                &job.op,
                Stage::Linking,
                witness,
                PlanErrorKind::InvalidInput,
                "Finishing requires an incoming stock model. Check the job stock setup.",
            )
        })?;
        Ok(Self {
            job,
            env,
            stock,
            scoped,
            limits,
            wall,
        })
    }

    pub(super) fn pass(&self, pass: &ResolvedPass) -> Result<(), PlanError> {
        for (index, pair) in pass.samples.windows(2).enumerate() {
            if !pair[1].kind.is_cutting() {
                continue;
            }
            if pair[0].axis != pair[1].axis {
                return Err(PlanError::new(
                    &self.job.op,
                    Stage::Linking,
                    Some(pair[0].tip),
                    PlanErrorKind::InvalidInput,
                    "Incoming-stock finishing limits require a fixed tool axis on each cutting move.",
                ));
            }
            self.curve(resolved_curve(pass, index, pair), pair[0].axis)?;
        }
        Ok(())
    }

    pub(super) fn entries(&self, spans: &[Span]) -> Result<(), PlanError> {
        for span in spans {
            if let Span::ConstantAxis { axis, moves } = span {
                for motion in moves {
                    if motion.kind.is_cutting() && motion.kind != MoveKind::Cut {
                        self.curve(motion.curve, *axis)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn link_clear(&self, curve: Curve3, axis: Unit3) -> Result<bool, PlanError> {
        match self.curve(curve, axis) {
            Ok(()) => Ok(true),
            Err(error) if error.kind == PlanErrorKind::ExcessFinishStock => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn axial_stock(
        &self,
        curve: Curve3,
        axis: Unit3,
        depth: f64,
        radius: f64,
        splits: u8,
    ) -> Result<StockAbove, PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let path = FixedAxisCurve::new(curve, axis);
        let result = self.scoped.map_or_else(
            || swept_stock_above(self.stock, &path, depth, radius),
            |stock| stock.swept_above(&path, depth, radius),
        );
        // Each exact subsegment retains its own stock sweep budget. Short
        // sections can certify a long near-tangent row without rebuilding
        // the cut history or substituting a sampled path for the line.
        if result == StockAbove::Unresolved
            && splits > 0
            && let Curve3::Line { from, to } = curve
            && from.distance(to) > MIN_SPLIT_LENGTH_MM
            && (to - from).dot(axis.get()) == 0.0
        {
            let mid = from.lerp(to, 0.5);
            let first = self.axial_stock(
                Curve3::Line { from, to: mid },
                axis,
                depth,
                radius,
                splits - 1,
            )?;
            if let StockAbove::Clear { top_bound_mm } = first {
                let second = self.axial_stock(
                    Curve3::Line { from: mid, to },
                    axis,
                    depth,
                    radius,
                    splits - 1,
                )?;
                return Ok(match second {
                    StockAbove::Clear {
                        top_bound_mm: other,
                    } => StockAbove::Clear {
                        top_bound_mm: top_bound_mm.max(other),
                    },
                    failure => failure,
                });
            }
            return Ok(first);
        }
        Ok(result)
    }

    fn curve(&self, curve: Curve3, axis: Unit3) -> Result<(), PlanError> {
        self.env.cancellation.check(&self.job.op, Stage::Linking)?;
        let tool = self.env.assembly.cutter();
        let cutter = tool.profile();
        let tolerance = self.env.tolerance.total();
        let radius = cutter.max_radius();
        let corner = match *tool.shape() {
            CutterShape::Bull { corner_radius, .. } => corner_radius,
            _ => 0.0,
        };
        let floor_radius = radius - corner;
        // Wall stock within one radial finishing bite is checked as flank
        // engagement. Keep at least the central half-radius under the depth
        // limit even when the requested stepover is wider.
        let width = self.limits.max_width_mm + tolerance;
        let wall_band = if self.wall {
            width
        } else {
            width.min(floor_radius / 2.0)
        };
        let sweep_radius = floor_radius - wall_band;
        let skin = self.limits.skin_mm + tolerance;
        let mut depth = self.limits.max_depth_mm + tolerance;
        if let Curve3::Line { from, to } = curve
            && Unit3::new(to - from)
                .is_some_and(|direction| direction.get().dot(axis.get()) < -1.0 + 1e-12)
        {
            depth = skin;
        }
        let axial_stock =
            self.axial_stock(curve, axis, depth, sweep_radius, MAX_AXIAL_SWEEP_SPLITS)?;
        let top_bound = match axial_stock {
            StockAbove::Clear { top_bound_mm } => top_bound_mm,
            StockAbove::Occupied { tip, point } => {
                let offset = (point - tip.tip).dot(axis.get());
                let column = point - axis.get() * offset;
                let height = stock_height(self.stock, column, axis)
                    .unwrap_or(offset)
                    .max(offset);
                if self.wall {
                    let radial = (column - tip.tip).length();
                    let thickness = floor_radius - radial;
                    return Err(self.refusal(
                        column,
                        FinishStockLimit::Width,
                        format!(
                            "Incoming stock stands {height:.2} mm above the programmed tip and extends at least {thickness:.2} mm into the cutter. The wall finishing radial stock limit is {width:.2} mm. Rough this first."
                        ),
                    ));
                }
                return Err(self.refusal(
                    column,
                    FinishStockLimit::Depth,
                    format!(
                        "Incoming stock stands {height:.2} mm above the programmed tip. The finishing depth limit is {depth:.2} mm."
                    ),
                ));
            }
            StockAbove::Unresolved => {
                if self.wall {
                    return Err(self.refusal(
                        curve.start(),
                        FinishStockLimit::Width,
                        format!("Could not verify the {width:.2} mm radial stock limit along this wall. Rough this first."),
                    ));
                }
                return Err(self.refusal(
                    curve.start(),
                    FinishStockLimit::Depth,
                    format!("Could not verify that incoming stock stays within the {depth:.2} mm finishing depth limit along this cut."),
                ));
            }
        };
        if self.wall || top_bound <= skin || width >= 2.0 * radius {
            return Ok(());
        }

        // The cylindrical flank uses the stepover limit. On a bull-nose
        // corner, allow contact around the floor fillet and check for slotting
        // across the leading flank of that smaller ring.
        let step = (self.limits.max_width_mm / 2.0).clamp(0.05, 0.50);
        let density = EngagementDensity {
            axial_step_mm: 0.10,
            ..EngagementDensity::default()
        };
        let length = curve.length();
        let intervals = (length / step).ceil() as usize;
        for i in 0..=intervals {
            self.env.cancellation.check(&self.job.op, Stage::Linking)?;
            let s = length * i as f64 / intervals.max(1) as f64;
            let tip = curve.point_at(s);
            let engagement = self
                .stock
                .engagement(cutter, Pose { tip, axis }, curve.tangent_at(s), density)
                .map_err(|error| {
                    self.refusal(
                        tip,
                        FinishStockLimit::Width,
                        format!("Could not check finishing engagement in incoming stock. {error}"),
                    )
                })?;
            if engagement.ae_mm.is_none() {
                continue;
            }
            for band in engagement
                .bands
                .iter()
                .filter(|band| band.sample_z_mm > skin && band.axial_mm[0] < band.axial_mm[1])
            {
                let angle = band
                    .angles
                    .iter()
                    .map(|a| a.end_rad - a.start_rad)
                    .sum::<f64>()
                    .min(std::f64::consts::PI);
                let immersion = band.radius_mm * (1.0 - angle.cos());
                let corner_slot = angle >= 0.75 * std::f64::consts::PI;
                if immersion > width && (band.radius_mm == radius || corner_slot) {
                    return Err(self.refusal(tip, FinishStockLimit::Width, format!(
                        "Incoming stock engages {immersion:.2} mm of cutter width at {:.2} mm above the programmed tip. The finishing width limit is {width:.2} mm above the {skin:.2} mm floor skin.",
                        band.sample_z_mm,
                    )));
                }
            }
        }
        Ok(())
    }

    fn refusal(&self, at: Point3, limit: FinishStockLimit, message: String) -> PlanError {
        let mut error = PlanError::new(
            &self.job.op,
            Stage::Linking,
            Some(at),
            PlanErrorKind::ExcessFinishStock,
            message,
        );
        error.finish_stock_limit = Some(limit);
        error
    }
}
