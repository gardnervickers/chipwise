use minijinja::{context, AutoEscape, Environment};

use crate::format::css_string;
use crate::{input::encode_segment, SheetModel};

const HTML: &str = include_str!("../../../cam/report/setup-sheet.html.j2");
const CSS: &str = include_str!("../../../cam/report/setup-sheet.css");

/// Render a self-contained HTML setup sheet with a link to the CLI-named text file.
pub fn render_html(sheet: &SheetModel) -> String {
    let stem = if sheet.stem.is_empty() {
        "job"
    } else {
        &sheet.stem
    };
    render_html_with_text_link(sheet, &format!("{}-setup-sheet.txt", encode_segment(stem)))
}

/// Render HTML with a relative link to the text route used by the server.
pub fn render_html_with_text_link(sheet: &SheetModel, text_filename: &str) -> String {
    let mut environment = Environment::new();
    environment.set_lstrip_blocks(true);
    environment.set_keep_trailing_newline(true);
    environment.set_auto_escape_callback(|_| AutoEscape::Html);
    environment
        .add_template("sheet.html", HTML)
        .expect("valid setup sheet HTML template");
    environment
        .get_template("sheet.html")
        .expect("embedded HTML template")
        .render(context! {
            sheet,
            css => CSS,
            print_footer => css_string(&sheet.footer),
            text_link => format!("./{text_filename}"),
        })
        .expect("setup sheet model matches the HTML template")
}

/// Render the intermediate model as pretty JSON with a terminal newline.
pub fn render_json(sheet: &SheetModel) -> String {
    serde_json::to_string_pretty(sheet).expect("serializable setup sheet model") + "\n"
}
