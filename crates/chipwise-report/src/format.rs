use std::fmt::Write;

pub(crate) const MISSING: &str = "—";

pub(crate) fn opt<T>(value: Option<T>, format: impl FnOnce(T) -> String) -> String {
    value.map_or_else(|| MISSING.into(), format)
}

pub(crate) fn shown(text: &str) -> &str {
    if text.trim().is_empty() {
        MISSING
    } else {
        text
    }
}

fn minus(value: String) -> String {
    value.replace('-', "−")
}

pub(crate) fn length(value: f64) -> String {
    let value = if value.abs() < 0.05 { 0.0 } else { value };
    minus(format!("{value:.1}"))
}

pub(crate) fn posted_length(value: f64, decimals: usize) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    let text = format!("{value:.decimals$}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let fraction = fraction.trim_end_matches('0');
    let fraction = if fraction.is_empty() { "0" } else { fraction };
    minus(format!("{whole}.{fraction}"))
}

pub(crate) fn compact(value: f64) -> String {
    if value.round() == value {
        integer(value)
    } else {
        length(value)
    }
}

pub(crate) fn integer(value: f64) -> String {
    let value = if value.abs() < 0.5 { 0.0 } else { value };
    minus(format!("{value:.0}"))
}

pub(crate) fn signed(value: f64) -> String {
    if value > 0.0 {
        format!("+{}", length(value))
    } else {
        length(value)
    }
}

pub(crate) fn time(seconds: f64) -> String {
    let seconds = seconds.round() as u64;
    let (hours, minutes, seconds) = (seconds / 3600, seconds % 3600 / 60, seconds % 60);
    if hours == 0 {
        format!("{minutes}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

pub(crate) fn dimensions(size: [f64; 3], number: impl Fn(f64) -> String) -> String {
    size.map(number).join(" × ")
}

pub(crate) fn sentence(value: &str) -> String {
    let value = value.trim();
    if value.is_empty() || value.ends_with(['.', '!', '?']) {
        value.into()
    } else {
        format!("{value}.")
    }
}

pub(crate) fn escape_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for ch in input.chars() {
        output.push_str(match ch {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&#39;",
            _ => {
                output.push(ch);
                continue;
            }
        });
    }
    output
}

pub(crate) fn css_string(input: &str) -> String {
    let mut output = String::new();
    for ch in input.chars() {
        // Encode punctuation that could terminate the string or the style element.
        if matches!(ch, '"' | '\\' | '<' | '>') || ch.is_control() {
            write!(output, "\\{:x} ", ch as u32).unwrap();
        } else {
            output.push(ch);
        }
    }
    output
}

// Use ASCII shop notation, retaining unrecognised characters as code points.
pub(crate) fn ascii(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for ch in input.chars() {
        output.push_str(match ch {
            '−' | '–' | '—' | '‑' => "-",
            '×' => "x",
            '°' => " deg",
            'Ø' | 'ø' | '⌀' => "D",
            '…' => "...",
            '·' => "|",
            '≥' => ">=",
            '≤' => "<=",
            '’' | '‘' => "'",
            '“' | '”' => "\"",
            'µ' | 'μ' => "u",
            ch if ch.is_ascii_graphic() || ch == ' ' => {
                output.push(ch);
                continue;
            }
            ch if ch.is_whitespace() || ch.is_control() => " ",
            ch => {
                write!(output, "\\u{{{:x}}}", ch as u32).unwrap();
                continue;
            }
        });
    }
    output
}

pub(crate) fn wrap(input: &str, width: usize) -> Vec<String> {
    let mut lines = vec![String::new()];
    for word in input.split_ascii_whitespace() {
        let line = lines.last_mut().unwrap();
        if !line.is_empty() && line.len() + 1 + word.len() <= width {
            line.push(' ');
            line.push_str(word);
        } else {
            if !line.is_empty() {
                lines.push(String::new());
            }
            for (index, chunk) in word.as_bytes().chunks(width).enumerate() {
                if index > 0 {
                    lines.push(String::new());
                }
                lines
                    .last_mut()
                    .unwrap()
                    .push_str(std::str::from_utf8(chunk).unwrap());
            }
        }
    }
    lines
}
