//! The codes this crate has a line for.
//!
//! Add a code here together with its line in `text.rs`. A code is a
//! contract with saved reviews and with hosts: reword its line freely, but
//! never reuse the code for a different condition.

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

/// The cutter removes material inside the part beyond the tolerance.
pub const GOUGE: Code = Code::new("replay.gouge");
/// An apparent gouge no deeper than the part mesh's own deflection.
pub const GOUGE_WITHIN_MESH: Code = Code::new("replay.gouge_within_mesh");
/// The cutter meets stock on a rapid.
pub const RAPID_INTO_STOCK: Code = Code::new("replay.rapid_into_stock");
/// The cutter meets stock on a rapid that turns a rotary axis.
pub const ROTARY_RAPID_INTO_STOCK: Code = Code::new("replay.rotary_rapid_into_stock");
/// The shank or the holder meets stock.
pub const TOOL_CONTACT: Code = Code::new("replay.tool_contact");
/// Stock remains beyond the tolerance when the program ends.
pub const EXCESS: Code = Code::new("replay.excess");
/// A face of the part keeps stock when the job's last program ends: more
/// than the allowance its finishing toolpath leaves, or than the tolerance
/// when none finishes it. `face` is the face, `observed` the thickest stock
/// on it, `limit` what it may keep and `area_mm2` how much of it is covered.
pub const STOCK_ON_FACE: Code = Code::new("replay.stock_on_face");
/// A hole meant to be threaded still has its thread's material when the
/// job's last program ends: it was drilled, or not, but never tapped or
/// thread milled. `face` is a face of the hole and `detail` the thread.
pub const THREAD_NOT_CUT: Code = Code::new("replay.thread_not_cut");
/// A face of the part is smaller than the replay's rays resolve, so stock
/// left on it would not be found: it is neither known finished nor known
/// unfinished. `face` is the face, `area_mm2` its area and `resolution` the
/// ray spacing.
pub const FACE_UNRESOLVED: Code = Code::new("replay.face_unresolved");
/// A cutting move holds the tool off its planned axis: the program's rotary
/// words, read from the machine as the program finds it, give another tool
/// axis than lowering planned. `observed` is the largest angle in the
/// operation and `limit` the tolerance, both in degrees.
pub const AXIS_MISMATCH: Code = Code::new("replay.axis_mismatch");
/// The setup was replayed from its blank because the stock the previous
/// setup left could not be carried over.
pub const STOCK_FROM_BLANK: Code = Code::new("replay.stock_from_blank");
/// The setup's program could not be prepared for posting, for a reason no
/// layer located. `detail` carries the reason.
pub const NOT_POSTED: Code = Code::new("replay.not_posted");
/// The setup could not be replayed at all. `detail` carries the reason.
pub const UNAVAILABLE: Code = Code::new("replay.unavailable");
