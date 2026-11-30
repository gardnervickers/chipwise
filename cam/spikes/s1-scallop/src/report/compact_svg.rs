//! Preserve the generated geometry while shortening path commands.

fn square_path(data: &str, tail: &str, pitch: i32) -> Option<String> {
    let filled = tail.strip_prefix("\" fill=\"")?.strip_suffix("\"/>")?;
    let square = format!("h{pitch}v{pitch}h-{pitch}z");
    let mut previous = [0, 0];
    let mut shorter = String::new();
    for (i, xy) in data.strip_suffix(&square)?.split(&square).enumerate() {
        let point = parse_xy(xy.strip_prefix('M')?)?;
        let absolute = format!("M{} {}", point[0], point[1]);
        let relative = format!("m{} {}", point[0] - previous[0], point[1] - previous[1]);
        if i != 0 && relative.len() < absolute.len() {
            shorter.push_str(&relative);
        } else {
            shorter.push_str(&absolute);
        }
        shorter.push_str(&format!("h{pitch}"));
        previous = [point[0] + pitch, point[1]];
    }
    // With the default butt caps, a horizontal stroke with this width
    // occupies exactly the original square after shifting by half the pitch.
    Some(format!(
        r#"<path d="{shorter}" fill="none" stroke="{filled}" stroke-width="{pitch}" transform="translate(0 {})"/>"#,
        f64::from(pitch) * 0.5
    ))
}

fn parse_xy(value: &str) -> Option<[i32; 2]> {
    let (x, y) = value.split_once(' ')?;
    Some([x.parse().ok()?, y.parse().ok()?])
}

fn line_path(data: &str) -> Option<String> {
    let mut shorter = String::new();
    let mut previous: Option<[i32; 2]> = None;
    let commands = data.match_indices(['M', 'L']).collect::<Vec<_>>();
    if commands.first()?.0 != 0 {
        return None;
    }
    for (i, &(index, op)) in commands.iter().enumerate() {
        let end = commands.get(i + 1).map_or(data.len(), |&(i, _)| i);
        let [x, y] = parse_xy(&data[index + 1..end])?;
        let absolute = format!("{op}{x} {y}");
        let relative = previous.map(|[u, v]| match (op, x - u, y - v) {
            ("L", 0, dy) => format!("v{dy}"),
            ("L", dx, 0) => format!("h{dx}"),
            ("L", dx, dy) => format!("l{dx} {dy}"),
            (_, dx, dy) => format!("m{dx} {dy}"),
        });
        shorter.push_str(
            relative
                .as_ref()
                .filter(|s| s.len() < absolute.len())
                .unwrap_or(&absolute),
        );
        previous = Some([x, y]);
    }
    Some(shorter)
}

pub(super) fn compact(document: &str) -> String {
    let mut output = String::with_capacity(document.len());
    for line in document.lines() {
        let replacement = line.strip_prefix("<path d=\"").and_then(|path| {
            let end = path.find('"')?;
            let (data, tail) = path.split_at(end);
            if data.ends_with("h6v6h-6z") {
                square_path(data, tail, 6)
            } else if data.ends_with("h5v5h-5z") {
                square_path(data, tail, 5)
            } else {
                line_path(data).map(|d| format!("<path d=\"{d}{tail}"))
            }
        });
        output.push_str(replacement.as_deref().unwrap_or(line));
        output.push('\n');
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortens_axis_aligned_round_trip() {
        assert_eq!(
            line_path("M100 200L106 200L106 190M100 200").unwrap(),
            "M100 200h6v-10m-6 10"
        );
        assert!(line_path("M10 20L11 22 9 24Z").is_none());
    }
}
