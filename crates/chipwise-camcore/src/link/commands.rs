//! Identity for the zero-gap stock proof only. Stock lowering selects
//! chords from geometry and tolerance, then uses numeric speeds to time
//! them. Hash the two inputs in one traversal. A different rate still
//! needs a valid stock clock before the geometry can be reused.
use crate::pipeline::FingerprintHasher;
use chipwise_geom::{Curve3, Point3};
use chipwise_toolpath::{Feed, Move, MoveKind, MoveTag, PoseSample, Span, Toolpath};
use sha2::{Digest as _, Sha256};

/// Exact path inputs to a stock check. These digests alone prove no
/// clearance. The caller must bind the assembly, stock, error budget,
/// check policy and any other inputs to each completed proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StockCommandKey {
    /// Every input except positive numeric speeds on explicit moves.
    pub geometry: [u8; 32],
    /// Ordered speeds, with their positions and modes held by geometry.
    /// On a difference, revalidate with [super::stock_clock_valid].
    pub rates: [u8; 32],
}

// Counts frame variable-length lists. Every coordinate is its original
// IEEE representation, including signed zero. No geometric tolerance is
// an identity tolerance.
fn point(hash: &mut Sha256, p: Point3) -> Option<()> {
    if !p.is_finite() {
        return None;
    }
    for x in p.to_array() {
        hash.update(x.to_le_bytes());
    }
    Some(())
}

fn command(
    hash: &mut Sha256,
    rates: &mut Sha256,
    kind: MoveKind,
    feed: Feed,
    tag: &MoveTag,
) -> Option<()> {
    let mode = match feed {
        Feed::Rapid => 0,
        Feed::PerMinute(rate) | Feed::PerRevolution(rate) => {
            if !rate.is_finite() || rate <= 0. {
                return None;
            }
            rates.update(rate.to_le_bytes());
            if matches!(feed, Feed::PerMinute(_)) {
                1
            } else {
                2
            }
        }
    };
    let MoveTag {
        pass,
        source,
        compensation,
        wear,
        chip_clearance,
        axial_rise,
        rapid_clearance_certified,
    } = tag;
    hash.update([
        kind as u8,
        mode,
        *compensation as u8,
        wear.map_or(u8::MAX, |w| w as u8),
        *chip_clearance as u8,
        axial_rise.is_some() as u8,
        *rapid_clearance_certified as u8,
        pass.is_some() as u8,
    ]);
    if let Some(rise) = axial_rise {
        hash.update(FingerprintHasher::exact_value(rise)?.as_bytes());
    }
    if let Some(pass) = pass {
        hash.update(pass.to_le_bytes());
    }
    hash.update((source.len() as u64).to_le_bytes());
    for id in source {
        hash.update(id.to_le_bytes());
    }
    Some(())
}

/// Fingerprint ordered canonical commands for stock approvals only.
/// Machine lowering, stock history, posting and replay have separate keys.
pub fn stock_command_key(path: &Toolpath) -> Option<StockCommandKey> {
    let mut hash = Sha256::new();
    let mut rates = Sha256::new();
    let Toolpath {
        op,
        tool,
        spans,
        tolerance,
    } = path;
    hash.update(b"chipwise/stock-commands/2");
    hash.update(FingerprintHasher::exact_value(&(op, tool, tolerance, spans.len()))?.as_bytes());
    for span in spans {
        match span {
            Span::ConstantAxis { axis, moves } => {
                hash.update([0]);
                point(&mut hash, axis.get())?;
                hash.update((moves.len() as u64).to_le_bytes());
                for Move {
                    curve,
                    kind,
                    feed,
                    tag,
                } in moves
                {
                    match curve {
                        Curve3::Line { from, to } => {
                            hash.update([0]);
                            point(&mut hash, *from)?;
                            point(&mut hash, *to)?;
                        }
                        Curve3::Arc { .. } | Curve3::Helix { .. } => {
                            hash.update([1]);
                            hash.update(FingerprintHasher::exact_value(curve)?.as_bytes());
                        }
                    }
                    command(&mut hash, &mut rates, *kind, *feed, tag)?;
                }
            }
            Span::Simultaneous { samples, rule } => {
                hash.update([1, *rule as u8]);
                hash.update((samples.len() as u64).to_le_bytes());
                for PoseSample {
                    tip,
                    axis,
                    kind,
                    feed,
                    contact,
                    tag,
                } in samples
                {
                    point(&mut hash, *tip)?;
                    point(&mut hash, axis.get())?;
                    hash.update([contact.is_some() as u8]);
                    if let Some(contact) = contact {
                        hash.update(FingerprintHasher::exact_value(contact)?.as_bytes());
                    }
                    command(&mut hash, &mut rates, *kind, *feed, tag)?;
                }
            }
            Span::Spline {
                axis,
                curve,
                kind,
                feed,
                tag,
            } => {
                hash.update([2]);
                hash.update(FingerprintHasher::exact_value(&(axis, curve))?.as_bytes());
                command(&mut hash, &mut rates, *kind, *feed, tag)?;
            }
            // Keep cycle semantics (including tapping pitch), spindle
            // changes, dwells and clearance requests exact.
            Span::Cycle { .. } | Span::Reposition { .. } | Span::Event(_) => {
                hash.update([3]);
                hash.update(FingerprintHasher::exact_value(span)?.as_bytes());
            }
        }
    }
    Some(StockCommandKey {
        geometry: hash.finalize().into(),
        rates: rates.finalize().into(),
    })
}
