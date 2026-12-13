"""Generate the plate benchmark from the existing posted-roughing driver."""

import sys
from pathlib import Path

root = Path(__file__).resolve().parents[3]
source = (root / "docs/research/depth-width/roughing_depth_order.rs").read_text()


def replace(old, new):
    global source
    assert source.count(old) == 1, old
    source = source.replace(old, new)


replace(
    "stock: Stock::grown([2., 2., 1.], [2., 2., 1.]),",
    "stock: Stock::grown([0.; 3], [0., 0., 1.]),",
)
replace("        suggest: false,", "        three_axis: true,\n        suggest: false,")
replace(
    "    let op = &mut job.operations[0];",
    """    let op = &mut job.operations[0];
    for (env, setting) in [
        ("CW_WIDTH_PCT", "max_engagement_pct"),
        ("CW_WIDTH_MM", "stepover_mm"),
        ("CW_WIDTH_FEED", "feed_mm_min"),
        ("CW_WIDTH_RPM", "spindle_rpm"),
        ("CW_WIDTH_STEPDOWN_MM", "stepdown_mm"),
    ] {
        if let Ok(value) = std::env::var(env) {
            op.overrides.insert(setting.into(), json!(value.parse::<f64>()?));
        }
    }
    for setting in ["radial_allowance_mm", "bottom_allowance_mm"] {
        op.overrides.insert(setting.into(), json!(0.2));
    }""",
)
replace(
    "        if let Some((_, model, tool, step, crop)) = built_in.iter().find(|row| row.0 == case) {",
    """        if case == "plate" {
            let path = std::env::var_os("CW_PLATE_STEP").ok_or("Set CW_PLATE_STEP")?;
            let model = std::fs::read(path)?;
            measure(case, &model, "em6", None, None, path_step)?;
        } else if let Some((_, model, tool, step, crop)) = built_in.iter().find(|row| row.0 == case) {""",
)
replace(
    "    ring_integral_mm_rad: f64,",
    """    ring_integral_mm_rad: f64,
    stock_sides: [f64; 2],
    leading_angle_deg: f64,""",
)
replace(
    "        let p95 = |samples: &[&Probe], by: fn(&Probe) -> f64| {",
    """        let p95 = |samples: &[&Probe], by: fn(&Probe) -> f64| {
            let seconds = samples.iter().map(|p| p.duration).sum::<f64>();""",
)
replace(
    "        let joint_peak = engaged",
    """        let mut radial: Vec<_> = engaged.iter().copied().filter(|p| p.ae.is_some()).collect();
        radial.sort_by(|a, b| a.ae.unwrap().total_cmp(&b.ae.unwrap()));
        let radial_p95 = p95(&radial, |p| p.ae.unwrap());
        radial.sort_by(|a, b| a.leading_angle_deg.total_cmp(&b.leading_angle_deg));
        let leading_p95 = p95(&radial, |p| p.leading_angle_deg);
        let leading_peak = radial.last().map(|p| json!([p.leading_angle_deg, p.line, p.tip]));
        let stock_side_seconds: [f64; 3] = std::array::from_fn(|i| {
            engaged.iter().filter(|p| {
                let [right, left] = p.stock_sides;
                let amount = right + left;
                amount > 0. && match i {
                    0 => right >= 0.9 * amount,
                    1 => left >= 0.9 * amount,
                    _ => right < 0.9 * amount && left < 0.9 * amount,
                }
            }).map(|p| p.duration).sum()
        });
        let joint_peak = engaged""",
)
replace(
    '            "equivalent_width_peak_mm_line_tip": radial_peak,',
    """            "equivalent_width_peak_mm_line_tip": radial_peak,
            "equivalent_width_p95_mm": radial_p95,
            "leading_angle_p95_deg": leading_p95,
            "leading_angle_peak_deg_line_tip": leading_peak,
            "predominant_stock_right_left_mixed_s": stock_side_seconds,""",
)
replace(
    "                    output.push(Probe {",
    """                    let mut stock_sides = [0.; 2];
                    let quarter_turn = std::f64::consts::FRAC_PI_2;
                    let mut leading_angle = 0.0_f64;
                    for band in e.bands.iter().filter(|b| b.resolution == BandResolution::Resolved) {
                        let height = band.axial_mm[1] - band.axial_mm[0];
                        let mut band_leading = 0.0;
                        for angle in &band.angles {
                            stock_sides[0] += height * (angle.end_rad.min(0.) - angle.start_rad.min(0.));
                            stock_sides[1] += height * (angle.end_rad.max(0.) - angle.start_rad.max(0.));
                            band_leading += (angle.end_rad.min(quarter_turn) - angle.start_rad.max(-quarter_turn)).max(0.);
                        }
                        leading_angle = leading_angle.max(band_leading);
                    }
                    output.push(Probe {""",
)
replace(
    "                        ring_integral_mm_rad,",
    """                        ring_integral_mm_rad,
                        stock_sides,
                        leading_angle_deg: leading_angle.to_degrees(),""",
)
replace(
    '        "stepdown_mm": setting("stepdown_mm"), "stepover_mm": setting("stepover_mm"),',
    """        "stepdown_mm": setting("stepdown_mm"), "stepover_mm": setting("stepover_mm"),
        "fine_stepdown_mm": setting("fine_stepdown_mm"),""",
)
replace(
    "    let findings: Vec<_> = verified",
    """    let witnesses = std::env::var("CW_WIDTH_WITNESSES")
        .ok()
        .map(|text| serde_json::from_str::<BTreeMap<String, [f64; 3]>>(&text))
        .transpose()?
        .unwrap_or_default();
    let votes: BTreeMap<_, _> = witnesses.into_iter().map(|(name, point)| {
        let work = frame.work(point);
        (name, json!([point, s.contains(work, -1.), s.contains(work, f64::INFINITY)]))
    }).collect();
    let findings: Vec<_> = verified""",
)
replace(
    '            "crop_depth_bands": depth_bands,',
    """            "crop_depth_bands": depth_bands,
            "stock_witnesses": votes,""",
)

if len(sys.argv) != 2:
    sys.exit("usage: width_driver.py OUTPUT_RS")
Path(sys.argv[1]).write_text(source)
