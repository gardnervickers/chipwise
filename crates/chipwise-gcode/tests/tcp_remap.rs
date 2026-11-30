#![forbid(unsafe_code)]

use chipwise_gcode::{
    contract::{EventKind, Interpolation, MachineConfig, RotaryAxis, TcpCodes, Tool},
    linuxcnc::{interpret, interpret_with_tcp_frames},
};

#[test]
fn configured_m_remap_preserves_tool_length_and_switches_frames() {
    let source = "T3 M6\nG43 H7\nM151\nG1 X4 F20\nM152\nG0 X5\nM2\n";
    let base = MachineConfig {
        tools: [
            (
                3,
                Tool {
                    length_mm: 0.0,
                    diameter_mm: 1.0,
                },
            ),
            (
                7,
                Tool {
                    length_mm: 12.0,
                    diameter_mm: 0.0,
                },
            ),
        ]
        .into(),
        ..MachineConfig::default()
    };
    assert_eq!(
        interpret(source, &base).diagnostics[0].code,
        "unsupported_code"
    );
    let config = MachineConfig {
        tcp_m: Some([151, 152]),
        ..base
    };
    assert_eq!(
        interpret(source, &config).diagnostics[0].code,
        "tcp_requires_kinematics"
    );
    let decoded = interpret_with_tcp_frames(source, &config, |mut point, _, on, tool| {
        assert_eq!(tool, Some(3));
        point[0] += if on { 1.0 } else { -1.0 };
        Ok(point)
    });
    assert!(decoded.diagnostics.is_empty());
    assert_eq!(decoded.segments.len(), 2);
    assert_eq!(decoded.segments[0].start_work, [1.0, 0.0, -12.0]);
    assert_eq!(decoded.segments[0].interpolation, Interpolation::Tcp);
    assert_eq!(decoded.segments[1].start_work, [3.0, 0.0, -12.0]);
    assert_eq!(decoded.segments[1].interpolation, Interpolation::Joint);
    assert!(
        decoded
            .segments
            .iter()
            .all(|s| s.tool_length_offset.unwrap().h == 7)
    );
    assert_eq!(
        decoded
            .events
            .iter()
            .filter(|event| event.kind == EventKind::TcpModeChange)
            .map(|event| event.line)
            .collect::<Vec<_>>(),
        [3, 5]
    );
}

#[test]
fn tcp_cycles_are_opt_in_and_reject_rotary_words() {
    let source = "G43.4\nG99 G81 X1 Z-2 R0 F50\nG80\nM2\n";
    let base = MachineConfig {
        tcp: Some(TcpCodes::default()),
        rotary_a: Some(RotaryAxis::default()),
        ..MachineConfig::default()
    };
    fn decode(
        source: &str,
        config: &MachineConfig,
    ) -> chipwise_gcode::contract::InterpretedProgram {
        interpret_with_tcp_frames(source, config, |point, _, _, _| Ok(point))
    }
    assert_eq!(decode(source, &base).diagnostics[0].line, Some(2));
    let config = MachineConfig {
        tcp_cycles: true,
        ..base
    };
    let decoded = decode(source, &config);
    assert!(decoded.diagnostics.is_empty());
    assert_eq!(decoded.segments.len(), 3);
    assert!(
        decoded
            .segments
            .iter()
            .all(|s| s.interpolation == Interpolation::Tcp)
    );
    let moved = source.replace("X1", "X1 A1");
    assert_eq!(decode(&moved, &config).diagnostics[0].line, Some(2));
}

#[test]
fn tcp_peck_at_rounded_bottom_has_no_extra_stroke() {
    let config = MachineConfig {
        initial_machine_xyz: [0.0, 0.0, 3.5268],
        tcp: Some(TcpCodes::default()),
        tcp_cycles: true,
        ..MachineConfig::default()
    };
    let decoded = interpret_with_tcp_frames(
        "G43.4\nG99 G83 Z1.5268 R3.5268 Q1 F120\nG80\nM2\n",
        &config,
        |point, _, _, _| Ok(point),
    );
    assert!(decoded.diagnostics.is_empty());
    let depths: Vec<_> = decoded
        .segments
        .iter()
        .filter(|s| s.feed_mm_min.is_some())
        .map(|s| s.end_work[2])
        .collect();
    assert_eq!(depths, [2.5268, 1.5268]);
}
