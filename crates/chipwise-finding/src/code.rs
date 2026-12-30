//! Built-in finding codes.
//!
//! Add a code here with a line in `text.rs` or a detail from its producer.
//! A code is a contract with saved reviews and with hosts: reword its line
//! freely, but never reuse the code for a different condition.

use crate::Code;

/// Scope of conditions the controller decoder names itself, such as
/// `controller.joint_limit`. Their line is the decoder's own detail.
pub const CONTROLLER: &str = "controller";

/// Scope of the conditions lowering names, such as `lower.travel_exceeded`:
/// the motion cannot be turned into machine joint moves. Their line is
/// lowering's own detail.
pub const LOWER: &str = "lower";

/// Scope of the conditions the post names, such as `post.unsupported_coolant`.
/// Their line is the post's own detail.
pub const POST: &str = "post";

/// Scope of the conditions a stock model names, such as
/// `stock.boundary_triangles`: it could not build or cut the in-process
/// stock. Their line is the model's own detail.
pub const STOCK: &str = "stock";

/// The stock model cannot hold the blank at a pitch the job tolerance
/// accepts. `observed` is the pitch the blank needs and `limit` the coarsest
/// the tolerance accepts, both in millimetres; `detail` names the tolerance
/// at which it fits.
pub const STOCK_TOO_LARGE: Code = Code::new("stock.too_large");

/// The cutter removes material inside the part beyond the tolerance.
pub const GOUGE: Code = Code::new("replay.gouge");
/// An apparent gouge no deeper than the part mesh's own deflection.
pub const GOUGE_WITHIN_MESH: Code = Code::new("replay.gouge_within_mesh");
/// The cutter meets stock on a rapid.
pub const RAPID_INTO_STOCK: Code = Code::new("replay.rapid_into_stock");
/// The cutter meets stock on a rapid that turns a rotary axis.
pub const ROTARY_RAPID_INTO_STOCK: Code = Code::new("replay.rotary_rapid_into_stock");
/// The cutter meets stock on a programmed feed move intended to clear stock.
pub const NONCUTTING_FEED_INTO_STOCK: Code = Code::new("replay.noncutting_feed_into_stock");
/// The shank or the holder meets stock.
pub const TOOL_CONTACT: Code = Code::new("replay.tool_contact");
/// Continuous clearance against the incoming stock could not be established.
/// A diagnostic, distinct from a proved collision and from leftover stock.
pub const STOCK_UNCERTAIN: Code = Code::new("replay.stock_uncertain");
/// Stock remains beyond the tolerance when the program ends.
pub const EXCESS: Code = Code::new("replay.excess");
/// A hole meant to be threaded still has its thread's material when the
/// job's last program ends: it was drilled, or not, but never tapped or
/// thread milled. `face` is a face of the hole and `detail` the thread.
pub const THREAD_NOT_CUT: Code = Code::new("replay.thread_not_cut");
/// A cutting move holds the tool off its planned axis: the program's rotary
/// words, read from the machine as the program finds it, give another tool
/// axis than lowering planned. `observed` is the largest angle in the
/// operation and `limit` the tolerance, both in degrees.
pub const AXIS_MISMATCH: Code = Code::new("replay.axis_mismatch");
/// The named operation supplied an exception to the part comparison.
pub const AUTHORIZED_REMOVAL: Code = Code::new("replay.authorized_removal");
/// The setup was replayed from its blank because the stock the previous
/// setup left could not be carried over.
pub const STOCK_FROM_BLANK: Code = Code::new("replay.stock_from_blank");
/// The setup's program could not be prepared for posting, for a reason no
/// layer located. `detail` carries the reason.
pub const NOT_POSTED: Code = Code::new("replay.not_posted");
/// The setup could not be replayed at all. `detail` carries the reason.
pub const UNAVAILABLE: Code = Code::new("replay.unavailable");
/// The program needs more stock sweeps than the simulator runs, so the
/// replay stopped at the located move and settled nothing after it.
/// `limit` is the most sweeps the simulator runs, a count.
pub const SWEEP_BUDGET: Code = Code::new("replay.sweep_budget");

/// No replay covers the current revision of the setup's program, so
/// nothing about it is verified yet.
pub const VERIFICATION_PENDING: Code = Code::new("release.verification_pending");
/// The program about to leave differs from the one the replay decoded.
pub const PROGRAM_DIFFERS: Code = Code::new("release.program_differs");

/// The ball nose cannot cover this incoming stock sample without
/// intersecting the model mesh. `observed` is the sample's distance to
/// that surface and `limit` the finish band, both in mm. Independent of
/// routing. Neither a measured residual nor a claim about other points.
pub const BALL_OBSTRUCTION: Code = Code::new("plan.ball_obstruction");

/// An authored keep-out is clear of both the setup's stock and its workholding.
pub const DETACHED_KEEP_OUT: Code = Code::new("plan.detached_keep_out");

/// The height above the vise jaws exceeds the supported ratio to grip depth.
pub const GRIP_HEIGHT: Code = Code::new("workholding.grip_height");

/// The narrow side of the vise grip is too short.
pub const GRIP_WIDTH: Code = Code::new("workholding.grip_width");

/// The weaker jaw's sampled stock coverage falls below the threshold in percent.
pub const JAW_COVERAGE: Code = Code::new("workholding.jaw_coverage");

/// The stock backing at the vise jaws could not be checked.
pub const JAW_COVERAGE_UNKNOWN: Code = Code::new("workholding.jaw_coverage_unknown");

/// The jaws reach the part envelope with insufficient side stock.
pub const JAW_WALL_CONTACT: Code = Code::new("workholding.jaw_wall_contact");

/// The extent of jaw overlap exceeds the limit set by the side stock.
pub const JAW_SIDE_CLEARANCE: Code = Code::new("workholding.jaw_side_clearance");

/// The unsupported bar length exceeds the chuck-only support limit.
pub const CHUCK_OVERHANG: Code = Code::new("workholding.chuck_overhang");

/// No support contact could be established.
pub const SUPPORT_MISSING: Code = Code::new("workholding.support_missing");

/// The estimated supported fraction is below the threshold in percent.
pub const SUPPORT_PERCENT: Code = Code::new("workholding.support_percent");

/// The projected center of gravity lies outside the estimated support polygon.
pub const COG_OUTSIDE: Code = Code::new("workholding.cog_outside");

/// The projected center of gravity is close to the edge of the estimated support polygon.
pub const COG_MARGIN: Code = Code::new("workholding.cog_margin");

/// The center of gravity margin could not be established.
pub const COG_UNKNOWN: Code = Code::new("workholding.cog_unknown");

/// The radial cut overhang exceeds the estimated seat limit.
pub const CUT_OVERHANG: Code = Code::new("workholding.cut_overhang");

/// The axial cut overhang exceeds the estimated seat limit.
pub const AXIAL_OVERHANG: Code = Code::new("workholding.axial_overhang");

/// The dimensionless holding factor falls below its threshold.
pub const HOLDING_FACTOR: Code = Code::new("workholding.holding_factor");

/// Some cuts lack an established clamp contact or preload.
pub const HOLDING_UNKNOWN: Code = Code::new("workholding.holding_unknown");

/// Some cuts lack a cutting load estimate.
pub const LOAD_UNKNOWN: Code = Code::new("workholding.load_unknown");

/// The material's nominal holding capacity is provisional.
pub const PROVISIONAL_CAPACITY: Code = Code::new("workholding.provisional_capacity");

/// The holding factor check was skipped because there were no cuts to rate.
pub const NO_CHECKED_CUTS: Code = Code::new("workholding.no_checked_cuts");

/// The available inputs did not establish a holding factor.
pub const HOLDING_FACTOR_UNKNOWN: Code = Code::new("workholding.holding_factor_unknown");
