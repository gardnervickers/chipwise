//! Decode the old bad program directly. Planning a new route would remove
//! the counterexample from the input to verification.
use std::{collections::BTreeMap, sync::atomic::AtomicBool};

use chipwise::replay::{StockOutcome, verify_stock_motion};

use chipwise_cutter::{Assembly, AssemblyGeometry, Cutter, CutterShape};
use chipwise_dexel::{
    stock::{StockShape, seed},
    tool::{Component, Tool},
};
use chipwise_gcode::contract::{MachineConfig, Tool as ControllerTool};
use chipwise_kinematics::{Kinematics, Setup, profiles};
use chipwise_sim::motion::{MotionProgram, decode_with_tools};

// Actual ISO-TCP program emitted on b78fdcab6. Line 10 is a continuation
// with G99 active, so its XY motion is a rapid at the R plane.
const LEGACY_DRILL: &str = "(TOOL T1 H1 cutter)
G21 G90 G94 G17 G91.1 G40 G80 G97
G54
(OP 1: transfer)
T1 M6
G43 H1
S1200 M3
G0 X0.8 Y2 Z0.625
G17 G99 G81 X0.8 Y2 Z0.075 R0.625 G94 F100
X3.2 Y2
G80
G0 X3.2 Y2 Z3.625
M5 M9
M2
";

fn flat(diameter: f64, flute: f64, shank: f64) -> Assembly {
    Assembly::new(
        Cutter::new(CutterShape::Flat { diameter }, flute).unwrap(),
        AssemblyGeometry {
            stickout: flute + 2.,
            shank_diameter: shank,
            neck: None,
            gauge_length: None,
            spindle_nose: None,
        },
        None,
    )
    .unwrap()
}

fn decode(
    source: &str,
    kin: &dyn Kinematics,
    number: u32,
    initial: [f64; 3],
    tool: &Tool,
) -> MotionProgram {
    let config = MachineConfig {
        initial_machine_xyz: initial,
        initial_tool: Some(number),
        work_offsets: [("G54".into(), [0.; 3])].into(),
        tools: [(
            number,
            ControllerTool {
                length_mm: tool.gauge_length,
                diameter_mm: tool.diameter,
            },
        )]
        .into(),
        ..Default::default()
    };
    let gauges = BTreeMap::from([(number, tool.gauge_length)]);
    let read = decode_with_tools(source, &config, kin, &[], None, &gauges);
    assert!(read.findings.is_empty(), "{:?}", read.findings);
    assert_eq!(read.tools, [number]);
    read
}

fn fixture(
    mill: &Tool,
    drill: &Tool,
    kin: &dyn Kinematics,
    attached: bool,
    clear: bool,
    source: &str,
) -> (MotionProgram, usize) {
    let (lo, hi) = if clear { (0.1, 3.9) } else { (-0.1, 4.1) };
    let z = if attached { 0.125 } else { -0.125 };
    let prefix =
        format!("G21 G90 G94 G17 G54\nG43 H2\nS1200 M3\nG1 X{hi} F600\nY{hi}\nX{lo}\nY{lo}\n");
    // The four-cut prefix starts at the authored depth and has no fixture
    // or approach. The public Engine test supplies actual checked entry/exit.
    let prepared = decode(&prefix, kin, 2, [lo, lo, z + mill.gauge_length], mill);
    assert_eq!(prepared.moves.len(), 4);
    for (motion, (from, to)) in prepared.moves.iter().zip([
        ([lo, lo, z], [hi, lo, z]),
        ([hi, lo, z], [hi, hi, z]),
        ([hi, hi, z], [lo, hi, z]),
        ([lo, hi, z], [lo, lo, z]),
    ]) {
        for (f, expected) in [(0., from), (1., to)] {
            let actual = motion.pose(kin, f).tip;
            assert!(
                actual
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1e-9),
                "prefix pose {actual:?} expected {expected:?}"
            );
        }
        assert!(!motion.is_non_cutting());
    }
    let mut read = decode(
        source,
        kin,
        1,
        [
            0.8,
            if drill.diameter < 0.9 { 2.32 } else { 2. },
            3.625 + drill.gauge_length,
        ],
        drill,
    );
    let crossing = read
        .moves
        .iter()
        .position(|m| m.line == 10 && m.is_non_cutting())
        .unwrap();
    let witness = read.moves[crossing].pose(kin, 0.5).tip;
    assert_eq!(witness[0], 2.);
    assert!((witness[2] - 0.625).abs() < 1e-9);
    assert_eq!(read.moves.len(), 7);
    let prefix_count = prepared.moves.len();
    for m in &mut read.moves {
        assert_eq!(m.tool, Some(0));
        m.tool = Some(1);
        m.t0 += prepared.total;
        m.t1 += prepared.total;
    }
    read.moves.splice(0..0, prepared.moves);
    read.total += prepared.total;
    read.tools = vec![2, 1];
    (read, prefix_count + crossing)
}

#[test]
fn legacy_decoded_crossing_reports_hidden_stock() {
    let profile = profiles::named("xyz").unwrap();
    let kin = profile.kinematics(&Setup::default()).unwrap();
    let mill = Tool::from_assembly(2, &flat(4., 3., 4.));
    let drill = Tool::from_assembly(1, &flat(0.9, 3., 0.9));
    let shape = StockShape::Box {
        min: [0.; 3],
        max: [4., 4., 1.],
    };
    // All four cuts remain at least 2.1 mm from (2,2,0.8). During
    // the rapid, the axis passes through (2,2) with tip Z0.625. The
    // witness lies in the flute by 0.175 mm and inside blank by 0.2 mm.
    for (attached, clear) in [(true, false), (false, false), (true, true), (false, true)] {
        let (read, crossing) = fixture(&mill, &drill, kin.as_ref(), attached, clear, LEGACY_DRILL);
        let audit = verify_stock_motion(
            seed::shape(shape).unwrap(),
            kin.as_ref(),
            &read.moves,
            &[mill.clone(), drill.clone()],
            &AtomicBool::new(false),
        )
        .unwrap();
        let collision = audit.issues.iter().any(|issue| {
            issue.index == crossing
                && issue.component == Some(Component::Cutter)
                && matches!(issue.outcome, StockOutcome::Contact(_))
        });
        assert_eq!(
            collision, !clear,
            "attached={attached} clear={clear}: {audit:?}"
        );
        if clear {
            assert!(
                audit.is_clear(),
                "clear case must retain valid retracts and rapid: {audit:?}"
            );
        }
    }
}

#[test]
fn narrow_flute_misses_but_its_shank_hits_the_hidden_stock() {
    let profile = profiles::named("xyz").unwrap();
    let kin = profile.kinematics(&Setup::default()).unwrap();
    let mill = Tool::from_assembly(2, &flat(4., 3., 4.));
    let drill = Tool::from_assembly(1, &flat(0.2, 0.25, 0.70));
    let source = LEGACY_DRILL.replace("Y2", "Y2.32");
    let shape = StockShape::Box {
        min: [0.; 3],
        max: [4., 4., 1.],
    };
    let (read, crossing) = fixture(&mill, &drill, kin.as_ref(), true, false, &source);
    let audit = verify_stock_motion(
        seed::shape(shape).unwrap(),
        kin.as_ref(),
        &read.moves,
        &[mill, drill],
        &AtomicBool::new(false),
    )
    .unwrap();
    // The cutter goes no lower than Y2.22, beyond the pillar's Y2.1
    // edge. The shank reaches Y1.97 between Z0.875 and the stock top,
    // so (2,2.05,0.95) is a strict material witness inside the shank.
    assert!(
        audit.issues.iter().any(|issue| issue.index == crossing
            && issue.component == Some(Component::Shank)
            && matches!(issue.outcome, StockOutcome::Contact(_))),
        "{audit:?}"
    );
    assert!(
        !audit.issues.iter().any(|issue| issue.index == crossing
            && issue.component == Some(Component::Cutter)
            && matches!(issue.outcome, StockOutcome::Contact(_))),
        "{audit:?}"
    );
}
