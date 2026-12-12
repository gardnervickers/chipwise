//! Self-contained offline viewer. Input strings enter the DOM as text only.
use crate::Report;

pub fn html(report: &Report) -> String {
    page(serde_json::to_string(&report.with_summary()).expect("load report is JSON serializable"))
}

fn page(json: String) -> String {
    // A tool name containing </script> would otherwise terminate the data block.
    include_str!("plot.html").replacen("__REPORT__", &json.replace('<', "\\u003c"), 1)
}

#[cfg(test)]
mod tests {
    #[test]
    fn report_text_cannot_close_the_script_tag() {
        let name = "</ScRiPt><script>alert('x')</script>__REPORT__";
        let html = super::page(serde_json::to_string(name).unwrap());
        let data = html
            .split_once(r#"id="report">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0;
        assert!(!data.contains('<'));
        assert_eq!(serde_json::from_str::<String>(data).unwrap(), name);
    }
}
