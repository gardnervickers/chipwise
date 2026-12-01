struct Center {
    lo: vec2<f32>,
    hi: vec2<f32>,
    keep: f32,
}

struct Candidate {
    lo: vec2<f32>,
    hi: vec2<f32>,
    reach_squared: f32,
    keep: f32,
}

struct Packet {
    pairs: u32,
    candidates: u32,
    groups: u32,
    nonce: u32,
}

@group(0) @binding(0) var<storage, read> centers: array<Center>;
@group(0) @binding(1) var<storage, read> candidates: array<Candidate>;
@group(0) @binding(2) var<uniform> packet: Packet;
@group(0) @binding(3) var<storage, read_write> masks: array<u32>;

var<workgroup> words: array<atomic<u32>, 2>;

fn reject_pair(query: Center, bound: Candidate) -> bool {
    if query.keep != 0.0 || bound.keep != 0.0 {
        return false;
    }

    // Host intervals enclose the real coordinates relative to the same
    // origin. The nonnegative gap between those intervals on each axis is
    // at most the real gap. Endpoints are zero or have magnitude in
    // [2^-20, 2^40]. Nonzero endpoint differences are at least 2^-44
    // and at most 2^41, so the differences, squares and sum are normal
    // or zero and finite, regardless of rounding, signed zero and fusion.
    //
    // With u = 2^-23, WGSL correctly rounded +, - and * may err by up to
    // u relative to the real result. The computed squared distance is at
    // most (1+u)^4 times the squared interval gap (subtract twice per term,
    // multiply, add). Contraction only reduces the number of roundings.
    // For terms with a positive interval gap, the CPU's f64 subtraction,
    // square and sum give at least (1-2^-52)^4 times the real squared gap.
    // Other CPU terms are nonnegative and can be ignored in that bound.
    // Thus a computed distance <= ((1+u)/(1-2^-52))^4 times the CPU
    // distance. The host increases reach_squared by 16u before conversion
    // and rounds up another f32 step, which covers that ratio even with
    // host rounding. Only a strict comparison can reject a pair.
    // https://www.w3.org/TR/WGSL/#floating-point-accuracy
    let gap = max(vec2<f32>(0.0), max(bound.lo - query.hi, query.lo - bound.hi));
    let distance_squared = gap.x * gap.x + gap.y * gap.y;
    return distance_squared > bound.reach_squared;
}

@compute @workgroup_size(64)
fn cull(
    @builtin(workgroup_id) id: vec3<u32>,
    @builtin(num_workgroups) dims: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let group = id.x + id.y * dims.x;
    if group >= packet.groups {
        return;
    }
    if lane < 2u {
        atomicStore(&words[lane], 0u);
    }
    workgroupBarrier();

    let pair = group * 64u + lane;
    if pair < packet.pairs {
        let query = pair / packet.candidates;
        let candidate = pair % packet.candidates;
        if reject_pair(centers[query], candidates[candidate]) {
            atomicOr(&words[lane / 32u], 1u << (lane % 32u));
        }
    }
    workgroupBarrier();

    if lane < 2u {
        masks[group * 2u + lane] = atomicLoad(&words[lane]);
    }
    if group == 0u && lane == 0u {
        masks[arrayLength(&masks) - 1u] = packet.nonce;
    }
}
