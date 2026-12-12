use serde_json::{Value, json};
use std::{path::Path, process::Command, time::Instant};

#[test]
fn g43_5_tool_vectors_match_angle_program_stock_and_final_winding() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../cam/gcode-fixtures/linuxcnc/rotary/tcp");
    let [explicit, vector] = ["table-ac-vector-reference.ngc", "table-ac-vector.ngc"].map(|name| {
        let start = Instant::now();
        let result = Command::new(env!("CARGO_BIN_EXE_chipwise-gcode"))
            .arg("sim")
            .arg(fixture.join(name))
            .arg("--machine")
            .arg(fixture.join("table-ac.yaml"))
            .arg("--stock")
            .arg(fixture.join("side-slot-stock.json"))
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{name}: {}\n{}",
            String::from_utf8_lossy(&result.stderr),
            String::from_utf8_lossy(&result.stdout),
        );
        let report: Value = serde_json::from_slice(&result.stdout).unwrap();
        eprintln!(
            "{name}: {:?} wall, {:.6} s program",
            start.elapsed(),
            report["total"].as_f64().unwrap()
        );
        report
    });

    // Compare removed volume, so a large uncut blank cannot dilute the error.
    let initial_volume = 20.0 * 12.0 * 12.0;
    let removed =
        |report: &Value| initial_volume - report["summary"]["remainingMm3"].as_f64().unwrap();
    let desired = removed(&explicit);
    let actual = removed(&vector);
    eprintln!(
        "AC slot removal was {desired:.9} mm³ with angles and {actual:.9} mm³ with tool vectors"
    );
    assert!(
        desired > 30.0,
        "Reference failed to machine the slot: {desired:.6} mm³"
    );
    assert!(
        (desired - actual).abs() <= desired * 0.005,
        "Tool vector removed {actual:.6} mm³ and explicit angles removed {desired:.6} mm³"
    );

    for report in [explicit, vector] {
        assert_eq!(report["problems"], json!([]), "{report}");
        assert_eq!(report["joints"], json!(["x", "y", "z", "a", "c"]));
        let segments = &report["segments"];
        let last = segments["count"].as_u64().unwrap() as usize - 1;
        assert_eq!(segments["interp"][last], 1);
        let target = segments["to"].as_array().unwrap();
        for (axis, angle) in [(3, 90.0), (4, 450.0)] {
            let actual = target[last * 5 + axis].as_f64().unwrap();
            assert!(
                (actual - angle).abs() < 1e-8,
                "Final axis {axis}: {actual}° vs {angle}°"
            );
        }
        let turns = report["summary"]["windingTurnsByAxis"]["c"]
            .as_f64()
            .unwrap();
        assert!((turns - 1.25).abs() < 1e-8);
        // A turns with C but stays under a quarter turn: the summary is C's.
        let a = report["summary"]["windingTurnsByAxis"]["a"]
            .as_f64()
            .unwrap();
        assert!((a - 0.25).abs() < 1e-8);
        assert_eq!(report["summary"]["windingTurns"].as_f64(), Some(turns));
    }
}
