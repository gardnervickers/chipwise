use std::fmt::Write;

use minijinja::{context, Environment, Error, ErrorKind};

use crate::{
    format::{ascii, wrap, MISSING},
    model::SheetModel,
};

const TEMPLATE: &str = include_str!("../../../cam/report/setup-sheet.txt.j2");
const PAGE_WIDTH: usize = 110;
const TABLE_INDENT: &str = "  ";
const COLUMN_GAP: &str = "  ";

fn shop_text(text: &str) -> String {
    ascii(&text.replace("–−", " to −"))
}

fn cell_text(text: &str) -> String {
    shop_text(text)
        .split_ascii_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn cell_width(text: &str) -> usize {
    cell_text(text).len()
}

fn shorten(text: &str, width: usize) -> String {
    if text.len() <= width {
        return text.to_owned();
    }
    if width <= 3 {
        return ".".repeat(width);
    }
    format!("{}...", text[..width - 3].trim_end())
}

fn run_file(name: &str, lines: &str, width: usize) -> String {
    let name = cell_text(name);
    if lines == MISSING {
        return shorten(&name, width);
    }
    let count = format!("{lines} lines");
    let name_width = width.saturating_sub(count.len() + 1);
    if name_width == 0 {
        count
    } else {
        format!("{} {count}", shorten(&name, name_width))
    }
}

fn run_origin(origin: &str, wcs: &str, width: usize) -> Vec<String> {
    if origin == MISSING {
        return vec![wcs.into()];
    }
    let abbreviated = origin
        .replace("front-left", "FL")
        .replace("front-right", "FR")
        .replace("back-left", "BL")
        .replace("back-right", "BR")
        .replace(" centre", " ctr")
        .replace("Z0 remaining stock top", "Z0 rem top")
        .replace("Z0 stock top", "Z0 top")
        .replace(" bottom", " btm");
    let origin = format!("{wcs} {abbreviated}");
    if origin.contains('\n') {
        origin
            .lines()
            .flat_map(|line| wrap(&cell_text(line), width))
            .collect()
    } else {
        vec![origin]
    }
}

fn run_side(side: &str) -> String {
    let Some((orientation, change)) = side.split_once(" (") else {
        return side.into();
    };
    match change.trim_end_matches(')') {
        "flip about X" => format!("{orientation} flip X"),
        "flip about Y" => format!("{orientation} flip Y"),
        "flip 180°" => format!("{orientation} flip"),
        "rotate 90° about X" => format!("{orientation} 90 X"),
        "rotate 90° about Y" => format!("{orientation} 90 Y"),
        _ => side.into(),
    }
}

fn run_holding(holding: &str) -> String {
    if holding == "Vise, soft jaws" {
        "Soft jaws".into()
    } else if let Some(grip) = holding
        .strip_prefix("Vise, grip ")
        .and_then(|text| text.strip_suffix(" mm, soft jaws"))
    {
        format!("Soft jaws {grip}mm")
    } else {
        holding
            .replace("Vise, grip ", "Vise grip ")
            .replace(" mm", "mm")
    }
}

fn paragraph(text: &str, prefix: Option<&str>) -> String {
    let prefix = prefix.unwrap_or("");
    let continuation = " ".repeat(prefix.len());
    wrap(&shop_text(text), PAGE_WIDTH - prefix.len())
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let lead = if i == 0 { prefix } else { &continuation };
            format!("{lead}{line}").trim_end().to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Positive widths align left. Negative widths align right.
fn columns(cells: Vec<String>, widths: Vec<i32>) -> Result<String, Error> {
    let sizes: Vec<_> = widths
        .iter()
        .map(|width| width.unsigned_abs() as usize)
        .collect();
    let total = sizes.iter().sum::<usize>()
        + TABLE_INDENT.len()
        + COLUMN_GAP.len() * widths.len().saturating_sub(1);
    if cells.len() != widths.len() || sizes.contains(&0) || total > PAGE_WIDTH {
        return Err(Error::new(
            ErrorKind::InvalidOperation,
            "Invalid setup-sheet table widths",
        ));
    }
    let mut row = TABLE_INDENT.to_owned();
    for (i, cell) in cells.iter().enumerate() {
        if i > 0 {
            row.push_str(COLUMN_GAP);
        }
        let width = sizes[i];
        let item = shorten(&cell_text(cell), width);
        if widths[i] < 0 {
            write!(row, "{item:>width$}").unwrap();
        } else {
            write!(row, "{item:<width$}").unwrap();
        }
    }
    Ok(row.trim_end().to_owned())
}

fn label(text: &str, width: usize) -> String {
    let width = width.max(text.len() + 1);
    format!("{text:<width$}")
}

/// Render the setup sheet's offline, ASCII text twin.
pub fn render_text(sheet: &SheetModel) -> String {
    let mut env = Environment::new();
    env.set_lstrip_blocks(true);
    env.set_trim_blocks(true);
    env.set_keep_trailing_newline(true);
    env.add_filter("paragraph", paragraph);
    env.add_filter("columns", columns);
    env.add_filter("cell_width", cell_width);
    env.add_filter("run_file", run_file);
    env.add_filter("run_origin", run_origin);
    env.add_filter("run_side", run_side);
    env.add_filter("run_holding", run_holding);
    env.add_filter("label", label);
    env.add_template("setup-sheet.txt", TEMPLATE)
        .expect("the embedded setup-sheet text template must parse");
    env.get_template("setup-sheet.txt")
        .unwrap()
        .render(context! { sheet => sheet })
        .expect("the setup-sheet model must render as text")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{build_model, ReportInput};
    use serde_json::json;

    #[test]
    fn wraps_long_labels_and_preserves_shop_notation() {
        let input: ReportInput = serde_json::from_value(json!({
            "job": {
                "file": { "name": format!("{}.step", "part".repeat(45)) },
                "setups": [{
                    "name": format!("{}⌀6×45°", "fixture".repeat(30)),
                    "ops": [{ "name": "Drill\tØ6 × 2", "params": { "zBottom": -2 } }],
                }],
            }
        }))
        .unwrap();
        let text = render_text(&build_model(&input));
        assert!(text.is_ascii());
        assert!(text.lines().all(|line| line.len() <= PAGE_WIDTH));
        assert!(text.contains("Drill D6 x 2"));
        assert!(text.contains("-2.0"));
    }

    #[test]
    fn posts_line_counts_and_full_five_digit_section_ranges_on_one_row() {
        let input: ReportInput = serde_json::from_value(json!({
            "job": {
                "rev": 1,
                "setups": [{
                    "id": "top",
                    "wcs": "G54",
                    "origin": { "reference": "stock", "x": "min", "y": "min", "z": "stockTop" },
                    "ops": [{ "id": "rough", "name": "3D roughing" }]
                }]
            },
            "post": {
                "rev": 1,
                "files": [{ "setup": "top", "name": "manifold_setup1.ngc", "lines": 10112, "bytes": 312991 }],
                "sections": [{ "setup": "top", "op": "rough", "startLine": 1884, "endLine": 10110 }],
                "export": { "eligible": true }
            }
        }))
        .unwrap();
        let text = render_text(&build_model(&input));
        let run_row = text
            .lines()
            .find(|line| line.contains("10112 lines"))
            .unwrap();
        assert!(run_row.contains("G54 stock FL, Z0 top"));
        assert!(run_row.contains("manifold_setup1.ngc 10112 lines"));
        assert!(!run_row.contains("bytes"));
        assert!(text
            .lines()
            .any(|line| line.contains("3D roughing") && line.contains("1884-10110")));
        assert!(text.lines().all(|line| line.len() <= PAGE_WIDTH));
    }

    #[test]
    fn older_flip_snapshots_use_the_detailed_touch_off_in_run_order() {
        let touch_off = "X110.00 = the part-facing side of the end stop, \
                         Y0 = the fixed jaw's contact plane, \
                         Z0 = the common top of the seating parallels";
        let input: ReportInput = serde_json::from_value(json!({
            "job": {
                "setups": [
                    { "side": "top", "wcs": "G54" },
                    {
                        "side": "bottom", "wcs": "G55", "touchOff": touch_off,
                        "touchOffLabels": ["end stop", "fixed jaw", "top of supports"],
                        "origin": { "reference": "part", "x": "min", "y": "min", "z": "bottom" },
                        "flipViseJaws": [
                            { "min": [0, 0, 0], "max": [1, 1, 6] },
                            { "min": [0, 3, 0], "max": [1, 4, 6] }
                        ]
                    }
                ]
            }
        }))
        .unwrap();
        let sheet = build_model(&input);
        assert_eq!(sheet.setups[1].origin.replace('\n', ", "), touch_off);
        let text = render_text(&sheet);
        let (_, run_order) = text.split_once("RUN ORDER\n").unwrap();
        let run_order = run_order.split_once("\n\n").unwrap().0;
        for datum in [
            "G55 X110.00",
            "end stop",
            "fixed jaw's",
            "seating parallels",
        ] {
            assert!(run_order.contains(datum), "{run_order}");
        }
        assert!(text.lines().all(|line| line.len() <= PAGE_WIDTH));
    }
}
