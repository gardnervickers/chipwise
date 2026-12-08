//! The codes this crate has a line for.
//!
//! Add a code here together with its line in `text.rs`. A code is a
//! contract with saved reviews and with hosts: reword its line freely, but
//! never reuse the code for a different condition.

use crate::Code;

/// Scope of conditions the controller decoder names itself, such as
/// `controller.joint_limit`. Their line is the decoder's own detail.
pub const CONTROLLER: &str = "controller";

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
/// The setup was replayed from its blank because the stock the previous
/// setup left could not be carried over.
pub const STOCK_FROM_BLANK: Code = Code::new("replay.stock_from_blank");
/// The setup's program could not be posted, so its planned motion was
/// replayed instead. `detail` carries the post's reason.
pub const NOT_POSTED: Code = Code::new("replay.not_posted");
