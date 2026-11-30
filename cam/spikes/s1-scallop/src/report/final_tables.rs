use serde_json::Value;
use std::{fmt::Write, fs, path::Path};

const SOLVERS: [&str; 6] = ["h0", "h1", "h2", "f", "f2", "mesh"];
const DISTANCE: &str = "/distance_error/p95_mm";
const JITTER: &str = "/unweighted_local/level_jitter/within_level_abs_p95_mm";
const OFFSET: &str = "/unweighted_local/level_jitter/abs_level_offset_p95_mm";
const GRADIENT: &str = "/unweighted_local/gradient/relative_abs_p95";

pub(super) fn render(output: &Path, link_prefix: &str) -> Result<String, String> {
    let mut markdown = String::from("\n## Solver sensitivity and cusp controls\n");
    let report = Report {
        output,
        link_prefix,
    };
    report.heat(&mut markdown)?;
    report.band(&mut markdown)?;
    report.tilted(&mut markdown)?;
    report.cusp(&mut markdown)?;
    report.convergence(&mut markdown)?;
    Ok(markdown)
}

struct Report<'a> {
    output: &'a Path,
    link_prefix: &'a str,
}

impl Report<'_> {
    fn read(&self, case: &str, row: &str) -> Result<Value, String> {
        let path = self.output.join(case).join(format!("{row}.json"));
        let bytes = fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        serde_json::from_slice(&bytes).map_err(|error| format!("{}: {error}", path.display()))
    }

    fn link(&self, case: &str, row: &str, label: &str) -> String {
        format!("[{label}]({}{case}/{row}.json)", self.link_prefix)
    }

    fn cell(&self, case: &str, row: &str, key: &str, precision: usize) -> Result<String, String> {
        let data = self.read(case, row)?;
        Ok(self.link(case, row, &number(&data, key, precision)))
    }

    fn heat(&self, out: &mut String) -> Result<(), String> {
        out.push_str("\n### Heat diffusion multiplier and boundary condition\n\n");
        out.push_str("The sweep uses the same physical time for H0, H1 and H2 on each case. The time is t = m·h², with h the mean working-mesh edge length. Sphere, sphere-apex and lobe-point use the good meshes. Ramp uses the CAD-style mesh. Mold uses common subdivision with all region boundary seeds. The coupon columns are p95 absolute distance in mm. Mold has no analytic distance, so its rows show the area-weighted p95 absolute Eikonal residual as an internal heat diagnostic.\n\n");
        out.push_str("| Case | Solver | m = 0.25 | m = 1 | m = 4 | m = 16 |\n| --- | --- | ---: | ---: | ---: | ---: |\n");
        for case in ["sphere", "sphere-apex", "ramp", "lobe-point", "mold"] {
            let key = if case == "mold" { GRADIENT } else { DISTANCE };
            for solver in ["h0", "h1", "h2"] {
                write!(out, "| {case} | {solver} |").unwrap();
                for m in ["025", "1", "4", "16"] {
                    let cell = self.cell(case, &format!("{solver}-cal-m{m}"), key, 4)?;
                    write!(out, " {cell} |").unwrap();
                }
                out.push('\n');
            }
        }

        out.push_str("\nThe boundary sweep holds the primary diffusion multiplier fixed on the unsubdivided working meshes. Dirichlet absorbs heat on the nonsource boundary. Average combines the Neumann and Dirichlet heat solutions before normalizing their gradient. The sphere rim is itself the source, so its absorbing boundary is empty. The mold rows again show the absolute Eikonal residual.\n\n");
        out.push_str("| Case | Solver | Neumann | Dirichlet | Average |\n| --- | --- | ---: | ---: | ---: |\n");
        for case in ["sphere", "sphere-apex", "ramp", "mold"] {
            let key = if case == "mold" { GRADIENT } else { DISTANCE };
            for solver in ["h0", "h2"] {
                write!(out, "| {case} | {solver} |").unwrap();
                for suffix in ["", "-dirichlet", "-average"] {
                    let row = format!("{solver}{suffix}");
                    let cell = self.cell(case, &row, key, 4)?;
                    write!(out, " {cell} |").unwrap();
                }
                out.push('\n');
            }
        }
        Ok(())
    }

    fn band(&self, out: &mut String) -> Result<(), String> {
        out.push_str("\n### Narrow-band grid spacing, width and order\n\n");
        out.push_str("The distance columns are p95 absolute error in mm. The 1 mm fin control measures shortcutting between sheets. Mold has no analytic truth. Its active voxel count is for the unweighted band, RSS is the whole isolated process peak, and planner time is the median of three trials with no verification replay.\n\n");
        out.push_str("| Case | Grid row | Step h (mm) | Half-width w (mm) | Order | Distance p95 (mm) | Active voxels | Peak RSS (MiB) | Planner (ms) |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for case in ["sphere", "ramp", "fin", "mold"] {
            let mut rows = vec![
                "f",
                "f2",
                "f-coarse",
                "f-coarse-order2",
                "f-fine",
                "f-fine-order2",
                "f-fine-fixed-width-order2",
                "f-thin-band",
                "f-wide-band",
                "f-wide-band-order2",
            ];
            if case == "fin" {
                rows[1] = "mesh";
            } else if case == "mold" {
                rows.extend(["work-f", "work-f2", "work-bridged-f", "work-bridged-f2"]);
            }
            for row in rows {
                let data = self.read(case, row)?;
                let link = self.link(case, row, row);
                let grid = if row == "mesh" {
                    ["—".into(), "—".into(), "—".into()]
                } else {
                    [
                        number(&data, "/settings/band_h_mm", 4),
                        number(&data, "/settings/band_halfwidth_mm", 4),
                        number(&data, "/settings/band_order", 0),
                    ]
                };
                writeln!(
                    out,
                    "| {case} | {link} | {} | {} | {} | {} | {} | {} | {} |",
                    grid[0],
                    grid[1],
                    grid[2],
                    number(&data, DISTANCE, 4),
                    number(&data, "/unweighted/solver/active_nodes", 0),
                    display(
                        value(&data, "/timing/peak_rss_bytes").map(|n| n / 1048576.),
                        1
                    ),
                    number(&data, "/timing/median_planner_ms", 1)
                )
                .unwrap();
            }
        }
        Ok(())
    }

    fn tilted(&self, out: &mut String) -> Result<(), String> {
        out.push_str("\n### Tilted bull on the ramp\n\n");
        out.push_str("Both variants replay the bull with the same fixed tool axis and differ in how the weighted field estimates cross-feed spacing. Crest is the area-weighted percentage within ±20% of the 5 µm target on measured interior crests. Residual p95 is measured over the interior area.\n\n");
        out.push_str("| Solver | Normal section crest (%) | Normal section residual p95 (µm) | Swept envelope crest (%) | Swept envelope residual p95 (µm) |\n| --- | ---: | ---: | ---: | ---: |\n");
        for solver in SOLVERS {
            let normal = self.read("ramp-tilted", solver)?;
            let envelope_row = format!("{solver}-envelope");
            let envelope = self.read("ramp-tilted", &envelope_row)?;
            writeln!(
                out,
                "| {solver} | {} | {} | {} | {} |",
                self.link("ramp-tilted", solver, &crest(&normal, "weighted")),
                residual(&normal, "weighted"),
                self.link("ramp-tilted", &envelope_row, &crest(&envelope, "weighted")),
                residual(&envelope, "weighted"),
            )
            .unwrap();
        }
        Ok(())
    }

    fn cusp(&self, out: &mut String) -> Result<(), String> {
        out.push_str("\n### Uniform spacing, weighted spacing and parallel replay\n\n");
        out.push_str("Crest compliance uses the scanline ridge where available and spacing-scale patch maxima otherwise. The raw pointwise fraction and residual p95 are area-based. Parallel uses a fixed XY stepover on the sphere and ramp. The closed lobe has no XY raster control.\n\n");
        out.push_str("| Case | Solver | Uniform crest (%) | Weighted crest (%) | Uniform pointwise (%) | Weighted pointwise (%) | Uniform residual p95 (µm) | Weighted residual p95 (µm) |\n| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for case in ["sphere", "ramp", "lobe"] {
            let rows = SOLVERS
                .into_iter()
                .chain((case != "lobe").then_some("parallel"));
            for row in rows {
                let data = self.read(case, row)?;
                writeln!(
                    out,
                    "| {case} | {} | {} | {} | {} | {} | {} | {} |",
                    self.link(case, row, row),
                    crest(&data, "uniform"),
                    crest(&data, "weighted"),
                    pointwise(&data, "uniform"),
                    pointwise(&data, "weighted"),
                    residual(&data, "uniform"),
                    residual(&data, "weighted"),
                )
                .unwrap();
            }
        }
        Ok(())
    }

    fn convergence(&self, out: &mut String) -> Result<(), String> {
        out.push_str("\n### Analytic distance and contour convergence\n\n");
        out.push_str("Errors are p95 absolute distance and within-level analytic jitter in mm. The level offset is the p95 absolute offset of a level's median analytic distance from its requested value, reported at 4×. Empirical orders use the corresponding error ratio log₂(Ecoarse/Efine) at each doubling of nominal resolution. Mesh marching has no diffusion time. The good sphere uses concentric rings with circumferential resolution scaled to the ring radius. The good ramp and lobe controls use structured meshes.\n\n");
        out.push_str("| Case | Tessellation | Solver | m | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |\n| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for case in ["sphere", "sphere-apex", "ramp-point", "lobe-point"] {
            for solver in ["h0", "h2", "mesh"] {
                let rows = [1, 2, 4].map(|factor| format!("{solver}-resolution-{factor}x"));
                let m = if solver == "mesh" {
                    "—".into()
                } else {
                    number(&self.read(case, &rows[0])?, "/settings/heat_m", 0)
                };
                write!(out, "| {case} | Good | {solver} | {m} |").unwrap();
                self.write_convergence(out, case, &rows)?;
            }
        }
        for case in ["ramp-point", "lobe-point"] {
            for (solver, multiplier) in [
                ("h0", Some(1)),
                ("h0", Some(4)),
                ("h0", Some(16)),
                ("h2", Some(1)),
                ("h2", Some(4)),
                ("h2", Some(16)),
                ("mesh", None),
            ] {
                let suffix = multiplier.map_or(String::new(), |m| format!("-m{m}"));
                write!(
                    out,
                    "| {case} | Unstructured | {solver} | {} |",
                    multiplier.map_or("—".into(), |m| m.to_string())
                )
                .unwrap();
                let rows =
                    [1, 2, 4].map(|factor| format!("{solver}-unstructured-{factor}x{suffix}"));
                self.write_convergence(out, case, &rows)?;
            }
        }
        out.push_str("\n### H1 diffusion time on the good sphere\n\n");
        out.push_str("Both rows use the same H1 target remesh edge and working-mesh resolutions. Common time measures h on the working mesh to compare H0/H1/H2 at equal physical diffusion time. Native time measures h on the remesh to compare H1 across working resolutions while maintaining diffusion at its discretization scale.\n\n");
        out.push_str("| H1 time basis | Actual t 1× / 2× / 4× (mm²) | Distance p95 1× / 2× / 4× (mm) | Distance order 1→2 / 2→4 | Jitter p95 1× / 2× / 4× (mm) | Jitter order 1→2 / 2→4 | Level offset p95 4× (mm) |\n| --- | ---: | ---: | ---: | ---: | ---: | ---: |\n");
        for (row, label) in [
            ("h1-resolution", "Common"),
            ("h1-local-resolution", "Native"),
        ] {
            let case = "sphere";
            let rows = [1, 2, 4].map(|factor| format!("{row}-{factor}x"));
            let times = rows
                .iter()
                .map(|row| {
                    self.read(case, row).map(|data| {
                        number(&data, "/unweighted/solver/heat/time_in_metric_squared", 4)
                    })
                })
                .collect::<Result<Vec<_>, _>>()?
                .join(" / ");
            write!(out, "| {label} | {times} |").unwrap();
            self.write_convergence(out, case, &rows)?;
        }
        Ok(())
    }

    fn write_convergence(
        &self,
        out: &mut String,
        case: &str,
        rows: &[String; 3],
    ) -> Result<(), String> {
        let data = [
            self.read(case, &rows[0])?,
            self.read(case, &rows[1])?,
            self.read(case, &rows[2])?,
        ];
        for key in [DISTANCE, JITTER] {
            let errors = data.each_ref().map(|row| value(row, key));
            let levels = rows
                .iter()
                .zip(errors)
                .map(|(row, err)| self.link(case, row, &display(err, 4)))
                .collect::<Vec<_>>();
            let [coarse, mid, fine] = errors;
            write!(
                out,
                " {} | {} / {} |",
                levels.join(" / "),
                order(coarse, mid),
                order(mid, fine)
            )
            .unwrap();
        }
        writeln!(out, " {} |", number(&data[2], OFFSET, 4)).unwrap();
        Ok(())
    }
}

fn order(coarse: Option<f64>, fine: Option<f64>) -> String {
    display(
        coarse
            .zip(fine)
            .filter(|(a, b)| *a > 1e-8 && *b > 1e-8)
            .map(|(a, b)| (a / b).log2()),
        2,
    )
}

fn value(data: &Value, key: &str) -> Option<f64> {
    data.pointer(key).and_then(Value::as_f64)
}

fn display(value: Option<f64>, precision: usize) -> String {
    value.map_or_else(|| "—".into(), |v| format!("{v:.precision$}"))
}

fn number(data: &Value, key: &str, precision: usize) -> String {
    display(value(data, key), precision)
}

fn crest(data: &Value, phase: &str) -> String {
    let ridge = format!("/{phase}_cusp/scanline_ridge/fraction_interior_within_20_percent");
    let peak = format!("/{phase}_cusp/spacing_scale_peak/area_fraction_within_20_percent");
    display(
        value(data, &ridge)
            .or_else(|| value(data, &peak))
            .map(|v| v * 100.),
        1,
    )
}

fn pointwise(data: &Value, phase: &str) -> String {
    let key = format!("/{phase}_cusp/interior/area_fraction_within_20_percent");
    display(value(data, &key).map(|v| v * 100.), 1)
}

fn residual(data: &Value, phase: &str) -> String {
    let key = format!("/{phase}_cusp/interior/p95_mm");
    display(value(data, &key).map(|v| v * 1000.), 2)
}
