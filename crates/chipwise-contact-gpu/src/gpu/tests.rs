use chipwise_contact::ScalarCull;

use super::*;

#[derive(Default)]
struct Packet {
    centers: Vec<[f64; 2]>,
    min: [Vec<f64>; 2],
    max: [Vec<f64>; 2],
    reach: Vec<f64>,
}

impl Packet {
    fn bounds(&mut self, min: [f64; 2], max: [f64; 2], reach: f64) {
        self.min[0].push(min[0]);
        self.min[1].push(min[1]);
        self.max[0].push(max[0]);
        self.max[1].push(max[1]);
        self.reach.push(reach);
    }

    fn view(&self) -> RadialPacket<'_> {
        RadialPacket {
            centers: &self.centers,
            min: self.min.each_ref().map(Vec::as_slice),
            max: self.max.each_ref().map(Vec::as_slice),
            reach_squared: &self.reach,
        }
    }
}

fn adversarial_packets() -> Vec<Packet> {
    let mut packets = Vec::new();
    for offset in [0.0, 2.0_f64.powi(50), -2.0_f64.powi(50), 2.0_f64.powi(80)] {
        let mut packet = Packet {
            centers: vec![[offset; 2]],
            ..Packet::default()
        };
        for scale in [2.0_f64.powi(-21), 1.0, 8.0, 2.0_f64.powi(37)] {
            let center = [offset + scale, offset - scale];
            let near = scale + f64::from(f32::EPSILON) * scale / 2.0;
            packet.centers.extend([
                center,
                [offset + near.next_up(), offset - near.next_down()],
                [offset + 3.0 * scale, offset + 5.0 * scale],
            ]);
            for dx in [near.next_down(), near, near.next_up(), 3.0 * scale] {
                let point = [offset + dx, offset + 2.0 * scale];
                let [x, y] = std::array::from_fn(|axis| point[axis] - center[axis]);
                let exact = x * x + y * y;
                for reach in [exact.next_down(), exact, exact.next_up()] {
                    packet.bounds(point, point, reach);
                }
            }
        }
        // A real rejection even in the recentered huge-offset packets.
        let far = offset + 2.0_f64.powi(39);
        packet.bounds([far; 2], [far; 2], 1.0);
        packets.push(packet);
    }

    let tiny = f64::from(f32::from_bits(1));
    let huge = f64::from(f32::MAX);
    let mut edge = Packet {
        centers: vec![
            [-0.0, 0.0],
            [tiny, -tiny],
            [f64::from_bits(1), -0.0],
            [huge, -huge],
            [f64::MAX, -f64::MAX],
            [f64::NAN, 0.0],
            [0.0, f64::INFINITY],
            [3.0, 4.0],
            [-3.0, -4.0],
        ],
        ..Packet::default()
    };
    for (point, reach) in [
        ([0.0, -0.0], 0.0),
        ([tiny; 2], tiny * tiny),
        ([huge; 2], huge * huge),
        ([-f64::MAX; 2], f64::INFINITY),
        ([-0.0; 2], 25.0),
        ([100.0; 2], 1.0),
    ] {
        edge.bounds(point, point, reach);
    }
    edge.bounds([f64::NEG_INFINITY; 2], [f64::INFINITY; 2], 1.0);
    packets.push(edge);

    let mut overflowing_shift = Packet {
        centers: vec![[f64::MAX; 2], [-f64::MAX; 2]],
        ..Packet::default()
    };
    overflowing_shift.bounds([-f64::MAX; 2], [-f64::MAX; 2], f64::INFINITY);
    packets.push(overflowing_shift);
    packets
}

fn keys(matches: &[RadialMatch]) -> Vec<(u32, u32)> {
    matches
        .iter()
        .map(|hit| (hit.query, hit.candidate))
        .collect()
}

fn assert_conservative(packet: RadialPacket<'_>, result: &[(u32, u32)]) {
    let mut exact = Vec::new();
    ScalarCull.radial_candidates(packet, &mut exact);
    assert!(result.windows(2).all(|pair| pair[0] < pair[1]));
    for key in keys(&exact) {
        assert!(
            result.binary_search(&key).is_ok(),
            "lost exact pair {key:?}"
        );
    }
}

fn reference_keep(query: Record, bound: Record, up: bool) -> bool {
    if query[4] != 0.0 || bound[5] != 0.0 {
        return true;
    }
    let round = |value: f64| {
        // Enclose the f64 test operation before simulating upward f32
        // rounding, including operands whose exponent spread exceeds 53.
        let value = if up && value != 0.0 {
            value.next_up()
        } else {
            value
        };
        let rounded = value as f32;
        if up && f64::from(rounded) < value {
            rounded.next_up()
        } else {
            rounded
        }
    };
    let square_gap = |axis| {
        let low = round(f64::from(bound[axis]) - f64::from(query[axis + 2]));
        let high = round(f64::from(query[axis]) - f64::from(bound[axis + 2]));
        let gap = f64::from(0.0_f32.max(low).max(high));
        round(gap * gap)
    };
    round(f64::from(square_gap(0)) + f64::from(square_gap(1))) <= bound[4]
}

#[test]
fn cpu_reference_never_drops_exact_pairs() {
    let mut rejected = 0;
    let mut uncertain = 0;
    for case in adversarial_packets() {
        let packet = case.view();
        let origin = encode::origin(&packet);
        for up in [false, true] {
            let mut result = Vec::new();
            for (q, &xy) in packet.centers.iter().enumerate() {
                let query = encode::center(xy, origin);
                for c in 0..packet.reach_squared.len() {
                    let bound = encode::candidate(&packet, c, origin);
                    let keep = reference_keep(query, bound, up);
                    if query[4] != 0.0 || bound[5] != 0.0 {
                        uncertain += 1;
                        assert!(keep);
                    }
                    if keep {
                        result.push((q as u32, c as u32));
                    } else {
                        rejected += 1;
                    }
                }
            }
            assert_conservative(case.view(), &result);
        }
    }
    assert!(rejected > 0 && uncertain > 0);
}

#[test]
fn bitmap_decode_is_ordered_and_rejects_out_of_range_bits() {
    let mut out = Vec::new();
    let params = [65, 5, 2, 7];
    decode_mask(&[!0x8000_0003, !1, 0, 0, 7], params, &mut out).unwrap();
    assert_eq!(keys(&out), [(0, 0), (0, 1), (6, 1), (6, 2), (12, 4)]);
    assert_eq!(
        decode_mask(&[0, 0, 2, 0, 7], params, &mut out),
        Err(Fallback::Readback)
    );
}

#[test]
fn zero_reject_mask_keeps_every_pair() {
    let mut out = Vec::new();
    // The buffer can retain extra capacity from a larger packet.
    decode_mask(&[0, 0, 0, 0, u32::MAX, 0, 7], [65, 5, 2, 7], &mut out).unwrap();
    let expected: Vec<_> = (0..65).map(|i| (i / 5, i % 5)).collect();
    assert_eq!(keys(&out), expected);
}

#[test]
fn stale_or_cleared_nonce_rejects_readback() {
    let mut out = Vec::new();
    for nonce in [6, 0] {
        assert_eq!(
            decode_mask(&[0, 0, nonce], [1, 1, 1, 7], &mut out),
            Err(Fallback::Readback)
        );
        assert!(out.is_empty());
    }
}

#[test]
fn shader_validates_without_an_adapter() {
    let shader = wgpu::naga::front::wgsl::parse_str(SHADER).unwrap();
    wgpu::naga::valid::Validator::new(
        wgpu::naga::valid::ValidationFlags::all(),
        wgpu::naga::valid::Capabilities::empty(),
    )
    .validate(&shader)
    .unwrap();
}

fn open_device() -> Option<GpuCull> {
    match GpuCull::try_new(0) {
        Ok(gpu) => {
            let info = gpu.adapter_info().unwrap();
            println!("GPU adapter {:?} ({:?})", info.device_type, info.backend);
            Some(gpu)
        }
        Err(error @ InitError::NoAdapter(_)) => {
            println!("Skipping device test: {error}");
            None
        }
        Err(error) => panic!("{error}"),
    }
}

#[test]
fn device_never_drops_exact_pairs_and_is_deterministic() {
    let Some(mut gpu) = open_device() else {
        return;
    };
    // Exercise the two-dimensional dispatch and padded workgroup tail
    // with the same small adversarial packets.
    gpu.gpu
        .as_mut()
        .unwrap()
        .limits
        .max_compute_workgroups_per_dimension = 4;
    let mut rejected = 0;
    let mut out = Vec::new();
    for case in adversarial_packets() {
        gpu.radial_candidates(case.view(), &mut out);
        let first = keys(&out);
        assert_conservative(case.view(), &first);
        rejected += case.centers.len() * case.reach.len() - first.len();
        for _ in 0..3 {
            gpu.radial_candidates(case.view(), &mut out);
            assert_eq!(keys(&out), first);
        }
    }
    let stats = gpu.stats();
    assert_eq!(stats.gpu_packets, stats.packets, "{stats:?}");
    assert!(rejected > 0);
}

fn assert_simd(gpu: &GpuCull, input: &Packet) {
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    SimdCull.radial_candidates(input.view(), &mut expected);
    gpu.radial_candidates(input.view(), &mut actual);
    let bits = |hits: &[RadialMatch]| {
        hits.iter()
            .map(|hit| (hit.query, hit.candidate, hit.distance_squared.to_bits()))
            .collect::<Vec<_>>()
    };
    assert_eq!(bits(&expected), bits(&actual));
}

#[test]
fn unavailable_device_falls_back_and_counts_packets() {
    let gpu = GpuCull::new(0, None);
    let input = adversarial_packets().remove(0);
    assert_simd(&gpu, &input);
    let stats = gpu.stats();
    let pairs = input.centers.len() * input.reach.len();
    assert_eq!(
        (stats.packets, stats.fallbacks, stats.unavailable),
        (1, 1, 1)
    );
    assert_eq!(stats.pair_histogram[pairs.ilog2() as usize], 1);
    assert_eq!(stats.pairs, pairs as u64);
}

#[test]
fn helper_uses_simd_if_setup_fails_or_work_is_below_threshold() {
    let gpu = GpuCull::try_new_or_simd(usize::MAX);
    assert_simd(&gpu, &adversarial_packets().remove(0));
    let stats = gpu.stats();
    assert_eq!(stats.fallbacks, 1);
    if let Some(info) = gpu.adapter_info() {
        println!("GPU adapter {:?} ({:?})", info.device_type, info.backend);
        assert_eq!(stats.below_threshold, 1);
    } else {
        assert_eq!(stats.unavailable, 1);
    }
}

#[test]
fn empty_packets_clear_previous_matches_without_using_a_device() {
    let gpu = GpuCull::new(0, None);
    let mut out = vec![RadialMatch {
        query: 0,
        candidate: 0,
        distance_squared: 0.0,
    }];
    gpu.radial_candidates(Packet::default().view(), &mut out);
    assert!(out.is_empty());
    let stats = gpu.stats();
    assert_eq!(stats.packets, 1);
    assert_eq!(stats.empty_packets, 1);
    assert_eq!(stats.fallbacks, 0);
}

#[test]
fn device_threshold_busy_limits_and_loss_fall_back() {
    let Some(mut gpu) = open_device() else {
        return;
    };
    let input = adversarial_packets().remove(0);
    gpu.min_pairs = usize::MAX;
    assert_simd(&gpu, &input);
    gpu.min_pairs = 0;
    {
        let device = gpu.gpu.as_ref().unwrap();
        let _occupied = device.slots.each_ref().map(|slot| slot.lock().unwrap());
        assert_simd(&gpu, &input);
    }
    let device = gpu.gpu.as_mut().unwrap();
    let limit = device.limits.max_storage_buffer_binding_size;
    device.limits.max_storage_buffer_binding_size = 8;
    assert_simd(&gpu, &input);
    let device = gpu.gpu.as_mut().unwrap();
    device.limits.max_storage_buffer_binding_size = limit;
    device.device.destroy();
    assert_simd(&gpu, &input);
    let stats = gpu.stats();
    assert_eq!(stats.fallbacks, 4, "{stats:?}");
    assert_eq!(stats.below_threshold, 1);
    assert_eq!(stats.busy, 1);
    assert_eq!(stats.limits, 1);
    assert_eq!(stats.unavailable + stats.readback_errors, 1);
}

#[test]
fn mapping_errors_and_timeouts_are_recoverable() {
    let (tx, rx) = mpsc::channel();
    assert_eq!(
        await_mapping(Ok(wgpu::PollStatus::Poll), &rx, Duration::ZERO),
        Err(Fallback::Timeout)
    );
    tx.send(Err(wgpu::BufferAsyncError)).unwrap();
    assert_eq!(
        await_mapping(Ok(wgpu::PollStatus::Poll), &rx, Duration::ZERO),
        Err(Fallback::Readback)
    );
    assert_eq!(
        await_mapping(Err(wgpu::PollError::Timeout), &rx, Duration::ZERO),
        Err(Fallback::Timeout)
    );
}

#[test]
fn packet_shape_checks_dispatch_and_buffer_limits() {
    let input = adversarial_packets().remove(0);
    let pairs = input.centers.len() * input.reach.len();
    let limits = Limits::default();
    assert!(PacketShape::new(&input.view(), pairs, &limits).is_some());
    assert!(PacketShape::new(&input.view(), usize::MAX, &limits).is_none());
    assert!(
        PacketShape::new(
            &input.view(),
            pairs,
            &Limits {
                max_compute_workgroups_per_dimension: 1,
                ..limits.clone()
            }
        )
        .is_none()
    );
    assert!(
        PacketShape::new(
            &input.view(),
            pairs,
            &Limits {
                max_buffer_size: 8,
                ..limits
            }
        )
        .is_none()
    );
}

#[test]
fn packet_shape_includes_nonce_in_mask_buffer_limit() {
    let mut input = Packet {
        centers: vec![[0.0; 2]; 257],
        ..Packet::default()
    };
    for _ in 0..257 {
        input.bounds([0.0; 2], [1.0; 2], 1.0);
    }
    let pairs = input.centers.len() * input.reach.len();
    let mask_bytes = pairs.div_ceil(WORKGROUP_SIZE as usize) as u64 * 8;
    let mut limits = Limits {
        max_storage_buffer_binding_size: mask_bytes,
        ..Limits::default()
    };
    assert!(PacketShape::new(&input.view(), pairs, &limits).is_none());
    limits.max_storage_buffer_binding_size += NONCE_BYTES;
    let shape = PacketShape::new(&input.view(), pairs, &limits).unwrap();
    assert_eq!(shape.bytes[2], mask_bytes + NONCE_BYTES);
}
