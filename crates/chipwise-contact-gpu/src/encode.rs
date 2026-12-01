use chipwise_contact::RadialPacket;

// The host record layout matches the two WGSL structs (vec2 alignment and
// a 24-byte storage array stride). Center's last float is tail padding.
pub(super) type Record = [f32; 6];

const KEEP_CENTER: Record = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
const KEEP_CANDIDATE: Record = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0];
const MIN_COORD: f32 = 1.0 / (1_u64 << 20) as f32;
const MAX_COORD: f32 = (1_u64 << 40) as f32;
const MIN_REACH_SQUARED: f64 = f64::from_bits((1023 - 100) << 52);
const MAX_REACH_SQUARED: f64 = f64::from_bits((1023 + 100) << 52);
const REACH_MARGIN: f64 = 1.0 + 16.0 * f32::EPSILON as f64;

pub(super) fn origin(packet: &RadialPacket<'_>) -> [f64; 2] {
    packet
        .centers
        .first()
        .copied()
        .unwrap_or_default()
        .map(|value| if value.is_finite() { value } else { 0.0 })
}

fn endpoint(value: f64, origin: f64, up: bool) -> Option<f32> {
    if value != 0.0 && value.abs() < f64::from(f32::MIN_POSITIVE) {
        return None;
    }
    let shifted = value - origin;
    if !shifted.is_finite() {
        return None;
    }
    if shifted == 0.0 {
        // A nonzero difference of finite f64 values cannot round to zero.
        return Some(0.0);
    }
    // Enclose the real subtraction in f64 before converting to f32. A
    // zero origin needs no allowance because the subtraction is exact.
    let bound = if origin == 0.0 {
        shifted
    } else if up {
        shifted.next_up()
    } else {
        shifted.next_down()
    };
    let mut rounded = bound as f32;
    if up && f64::from(rounded) < bound {
        rounded = rounded.next_up();
    } else if !up && f64::from(rounded) > bound {
        rounded = rounded.next_down();
    }
    (MIN_COORD..=MAX_COORD)
        .contains(&rounded.abs())
        .then_some(rounded)
}

pub(super) fn center([x, y]: [f64; 2], [ox, oy]: [f64; 2]) -> Record {
    match (
        endpoint(x, ox, false),
        endpoint(y, oy, false),
        endpoint(x, ox, true),
        endpoint(y, oy, true),
    ) {
        (Some(lx), Some(ly), Some(hx), Some(hy)) => [lx, ly, hx, hy, 0.0, 0.0],
        _ => KEEP_CENTER,
    }
}

pub(super) fn candidate(packet: &RadialPacket<'_>, slot: usize, [ox, oy]: [f64; 2]) -> Record {
    let reach = packet.reach_squared[slot];
    if !(MIN_REACH_SQUARED..=MAX_REACH_SQUARED).contains(&reach) {
        return KEEP_CANDIDATE;
    }
    let [lx, ly] = packet.min.map(|axis| axis[slot]);
    let [hx, hy] = packet.max.map(|axis| axis[slot]);
    if lx > hx || ly > hy {
        return KEEP_CANDIDATE;
    }
    match (
        endpoint(lx, ox, false),
        endpoint(ly, oy, false),
        endpoint(hx, ox, true),
        endpoint(hy, oy, true),
    ) {
        (Some(lx), Some(ly), Some(hx), Some(hy)) => {
            let reach_squared = ((reach * REACH_MARGIN) as f32).next_up();
            [lx, ly, hx, hy, reach_squared, 0.0]
        }
        _ => KEEP_CANDIDATE,
    }
}
