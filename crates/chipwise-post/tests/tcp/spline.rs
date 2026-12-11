use super::*;
use chipwise_kinematics::LoweredSpline;
use chipwise_toolpath::CubicSpline;

fn job(rise: f64, bend: f64) -> Job {
    let curve = CubicSpline::new([
        Point3::new(1.0, 0.0, 3.0),
        Point3::new(3.0, bend, 3.0),
        Point3::new(5.0, bend, 3.0 + rise),
        Point3::new(7.0, 0.0, 3.0 + rise),
    ])
    .unwrap();
    let source = Source { span: 2, index: 0 };
    let joints_at = |f| {
        let [x, y, z] = curve.point(f).to_array();
        [x, y, z, 0.0, 0.0, 0.0]
    };
    let mut items = vec![LoweredItem::Move(movement(
        TcpMotion::Rapid,
        [0.0; 6],
        joints_at(0.0),
    ))];
    for i in 0..8 {
        let mut chord = movement(
            TcpMotion::Linear,
            joints_at(f64::from(i) / 8.0),
            joints_at(f64::from(i + 1) / 8.0),
        );
        chord.source = source;
        chord.semantic = MoveKind::Link;
        items.push(LoweredItem::Move(chord));
    }
    let mut job = Job::new("xyz", items);
    job.lowered.splines.push(LoweredSpline {
        op: 0,
        source,
        curve,
        chord_tolerance_mm: 0.05,
        native_travel_checked: true,
    });
    job
}

#[test]
fn spline_native_is_opt_in_and_readback_checks_controls() {
    let mut job = job(0.0, 1.0);
    // Native splines post in exact path, and also with no path mode written,
    // where the controller's own mode applies (#363).
    let native = Options {
        native_splines: true,
        path_mode: Some(chipwise_post::PathMode::Exact),
        ..Options::default()
    };
    let ordinary = Options::default();
    let controller = job.post(
        "linuxcnc-tcp",
        &Options {
            native_splines: true,
            ..Options::default()
        },
    );
    assert!(controller.text.contains("G17 G5 X7 Y0 I2 J1 P-2 Q1"));
    assert_eq!(controller.checks.splines, 1);
    assert!(!controller.text.contains("G61") && !controller.text.contains("G64"));
    let posted = job.post("linuxcnc-tcp", &native);
    assert!(posted.text.contains("G17 G5 X7 Y0 I2 J1 P-2 Q1"));
    assert_eq!(posted.checks.splines, 1);
    assert_eq!(
        posted
            .decoded_moves
            .iter()
            .filter(|entry| entry.spline)
            .count(),
        1
    );
    let spline_line = posted.decoded_moves[1].line;
    assert!(
        posted.move_lines[1..]
            .iter()
            .all(|entry| entry.lines.unwrap().contains(spline_line))
    );
    let mutated = posted.text.replace("P-2 Q1", "P-2 Q2");
    let failure = job.verify("linuxcnc-tcp", &native, &mutated);
    assert_eq!(failure.kind, ErrorKind::Readback);
    assert_eq!(failure.line, Some(spline_line));
    assert!(posted.text.contains("(CAM move: link)"));
    let wrong_semantic = posted.text.replace("(CAM move: link)", "(CAM move: cut)");
    assert_eq!(
        job.verify("linuxcnc-tcp", &native, &wrong_semantic).kind,
        ErrorKind::Readback
    );
    let wrong_path_mode = posted.text.replace("\nG61\n", "\nG64\n");
    assert_eq!(
        job.verify("linuxcnc-tcp", &native, &wrong_path_mode).kind,
        ErrorKind::Readback
    );

    let fallback = job.post("linuxcnc-tcp", &ordinary).text;
    assert!(!fallback.contains("G17 G5 "));
    let iso = job.post("iso-tcp", &native).text;
    assert!(!iso.contains("G17 G5 "));
    job.lowered.splines.clear();
    assert_eq!(fallback, job.post("linuxcnc-tcp", &ordinary).text);
}

#[test]
fn spline_nonplanar_geometry_falls_back_even_when_enabled() {
    let job = job(0.25, 1.0);
    let native = Options {
        native_splines: true,
        ..Options::default()
    };
    let posted = job.post("linuxcnc-tcp", &native);
    assert!(!posted.text.contains("G17 G5 "));
    assert_eq!(
        posted.text,
        job.post("linuxcnc-tcp", &Options::default()).text
    );
}

#[test]
fn spline_collinear_controls_fall_back_on_the_linuxcnc_biarc_singularity() {
    let job = job(0.0, 0.0);
    let native = Options {
        native_splines: true,
        ..Options::default()
    };
    let posted = job.post("linuxcnc-tcp", &native);
    assert_eq!(posted.checks.splines, 0);
    assert_eq!(
        posted.text,
        job.post("linuxcnc-tcp", &Options::default()).text
    );
}
