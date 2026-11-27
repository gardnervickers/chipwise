use std::fmt::Write;

use minijinja::{context, Environment, Error, ErrorKind};

use crate::{
    format::{ascii, wrap},
    model::SheetModel,
};

const TEMPLATE: &str = include_str!("../../../cam/report/setup-sheet.txt.j2");
const PAGE_WIDTH: usize = 110;
const TABLE_INDENT: &str = "  ";
const COLUMN_GAP: &str = "  ";

fn shop_text(text: &str) -> String {
    ascii(&text.replace("–−", " to −"))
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
    let wrapped: Vec<_> = cells
        .iter()
        .zip(&sizes)
        .map(|(cell, &width)| wrap(&shop_text(cell), width))
        .collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(0);
    let mut row = String::new();
    for level in 0..height {
        if level > 0 {
            row.push('\n');
        }
        let mut line = TABLE_INDENT.to_owned();
        for (i, cell) in wrapped.iter().enumerate() {
            if i > 0 {
                line.push_str(COLUMN_GAP);
            }
            let item = cell.get(level).map_or("", String::as_str);
            let width = sizes[i];
            if widths[i] < 0 {
                write!(line, "{item:>width$}").unwrap();
            } else {
                write!(line, "{item:<width$}").unwrap();
            }
        }
        row.push_str(line.trim_end());
    }
    Ok(row)
}

fn label(text: &str, width: usize) -> String {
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
}
