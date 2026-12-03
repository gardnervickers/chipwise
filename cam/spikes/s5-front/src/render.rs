use std::error::Error;
use std::fmt::{self, Write};
use std::fs;
use std::path::Path;

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke,
    StrokeDash, Transform,
};

use crate::eval::{Evaluation, Metrics, Stroke as EvaluatedStroke};
use crate::section::{Level, MoveKind, PathPoint, Point};

const WIDTH: u32 = 1600;
const TITLE_HEIGHT: f64 = 213.0;
const MACHINIST_TITLE_HEIGHT: f64 = 42.0;
const MARGIN: f64 = 32.0;
const TAG_INSET: f64 = 6.0;
const TAG_ROW: f64 = 13.0;

const WHITE: Rgb = Rgb(255, 255, 255);
const INK: Rgb = Rgb(31, 45, 61);
const PANEL: Rgb = Rgb(242, 245, 249);
const STOCK: Rgb = Rgb(70, 79, 88);
const REMOVABLE: Rgb = Rgb(151, 163, 171);
const PART: Rgb = Rgb(222, 227, 231);
const RESIDUE: Rgb = Rgb(247, 212, 173);
const RAPID: Rgb = Rgb(184, 194, 204);
const ENTRY: Rgb = Rgb(109, 92, 143);
const REVERSAL: Rgb = Rgb(196, 35, 47);
const RETURN: Rgb = Rgb(221, 102, 17);
const LEAD_CROSSING: Rgb = Rgb(209, 0, 180);

#[derive(Clone, Copy)]
enum DiagnosticMark {
    TinyMove,
    ShortFamilyPass,
    FedAir,
}

impl DiagnosticMark {
    fn draw(self, canvas: &mut Canvas, [x, y]: Point) {
        let (color, vertices): (_, &[_]) = match self {
            Self::TinyMove => (Rgb(177, 76, 6), &[[0.0, -5.0], [5.0, 4.0], [-5.0, 4.0]]),
            Self::ShortFamilyPass => (
                Rgb(66, 53, 176),
                &[[-4.0, -4.0], [4.0, -4.0], [4.0, 4.0], [-4.0, 4.0]],
            ),
            Self::FedAir => (
                Rgb(0, 124, 144),
                &[[0.0, -5.0], [5.0, 0.0], [0.0, 5.0], [-5.0, 0.0]],
            ),
        };
        let [dx, dy] = vertices[0];
        let mut shape = DrawingPath::default();
        shape.move_to([x + dx, y + dy]);
        for &[dx, dy] in &vertices[1..] {
            shape.line_to([x + dx, y + dy]);
        }
        shape.close();
        canvas.path(shape, Some(color), Some(LineStyle::solid(WHITE, 1.0)));
    }
}

pub(crate) fn render_level(
    level: &Level,
    evaluation: &Evaluation,
    out_dir: &Path,
) -> Result<(), Box<dyn Error>> {
    let chart = Chart::new(level, &[evaluation])?;
    render_chart(level, evaluation, out_dir, chart)
}

pub(crate) fn render_pair(
    level: &Level,
    before: &Evaluation,
    after: &Evaluation,
    before_dir: &Path,
    after_dir: &Path,
) -> Result<(), Box<dyn Error>> {
    let chart = Chart::new(level, &[before, after])?;
    render_chart(level, before, before_dir, chart)?;
    render_chart(level, after, after_dir, chart)
}

pub(crate) fn render_machinist(
    level: &Level,
    path: &[PathPoint],
    evaluation: &Evaluation,
    out_dir: &Path,
) -> Result<(), Box<dyn Error>> {
    let section = &level.section;
    let chart = Chart::from_points(
        section
            .stock_polylines
            .iter()
            .chain(&section.protected_polylines)
            .flatten()
            .copied()
            .chain(path.iter().map(|point| point.xy())),
        MACHINIST_TITLE_HEIGHT,
        0.0,
    )?;
    let mut canvas = Canvas::new(chart.height)?;
    canvas.path(
        region_path(&section.protected_polylines, chart),
        Some(PART),
        None,
    );
    canvas.path(
        region_path(&section.stock_polylines, chart),
        None,
        Some(LineStyle::solid(STOCK, 0.9)),
    );

    let passes = &evaluation.orderliness.passes;
    let mut owners = vec![None; path.len()];
    for (number, pass) in passes.iter().enumerate() {
        owners[pass.first_chord..=pass.last_chord].fill(Some(number));
    }
    let mut links = DrawingPath::default();
    let mut traverses = DrawingPath::default();
    for pair in path.windows(2) {
        let [from, to] = [pair[0].xy(), pair[1].xy()];
        if from == to {
            continue;
        }
        let lines = match pair[1].kind {
            MoveKind::Rapid | MoveKind::Retract => &mut traverses,
            MoveKind::Link => &mut links,
            _ => continue,
        };
        lines.append_segment(chart.screen(from), chart.screen(to));
    }
    canvas.path(
        traverses,
        None,
        Some(LineStyle {
            color: Rgb(169, 180, 189),
            width: 0.8,
            dash: Some([1.5, 4.0]),
        }),
    );
    canvas.path(
        links,
        None,
        Some(LineStyle {
            color: Rgb(124, 138, 150),
            width: 0.95,
            dash: Some([5.0, 3.0]),
        }),
    );

    // Entry chords without a pass tag take the color of the first contiguous pass.
    let mut next = None;
    for (owner, point) in owners.iter_mut().zip(path).rev() {
        match (*owner, point.kind) {
            (Some(_), _) => next = *owner,
            (None, MoveKind::Ramp | MoveKind::Lead) => *owner = next,
            (None, _) => next = None,
        }
    }
    let mut batches = Vec::new();
    batches.resize_with(passes.len().max(1), DrawingPath::default);
    let mut previous_owner = 0;
    for (index, pair) in path.windows(2).enumerate() {
        let [from, to] = [pair[0].xy(), pair[1].xy()];
        let owner = owners[index + 1].unwrap_or(previous_owner);
        previous_owner = owner;
        if from != to
            && matches!(
                pair[1].kind,
                MoveKind::Cut | MoveKind::WallContour | MoveKind::Lead | MoveKind::Ramp
            )
        {
            batches[owner].append_segment(chart.screen(from), chart.screen(to));
        }
    }
    for (number, lines) in batches.into_iter().enumerate() {
        canvas.path(
            lines,
            None,
            Some(LineStyle::solid(order_color(number, passes.len()), 2.0)),
        );
    }
    let starts = passes.iter().map(|pass| pass.start);
    draw_machinist_starts(&mut canvas, chart, starts);
    canvas.label(
        [MARGIN, 16.0],
        &format!("LEVEL {}   DEPTH {:.3} MM", level.level, level.depth),
        2,
        INK,
    );
    canvas
        .pixels
        .save_png(out_dir.join(format!("machinist-level-{}.png", level.level)))?;
    Ok(())
}

fn order_color(number: usize, passes: usize) -> Rgb {
    const RAMP: [Rgb; 9] = [
        Rgb(51, 43, 122),
        Rgb(48, 72, 135),
        Rgb(39, 101, 143),
        Rgb(35, 130, 140),
        Rgb(31, 152, 125),
        Rgb(58, 175, 99),
        Rgb(110, 197, 65),
        Rgb(181, 212, 42),
        Rgb(241, 221, 40),
    ];
    let last = RAMP.len() - 1;
    let along = number as f64 * last as f64 / passes.saturating_sub(1).max(1) as f64;
    let index = along.floor() as usize;
    RAMP[index].mix(RAMP[(index + 1).min(last)], along.fract())
}

fn draw_machinist_starts(canvas: &mut Canvas, chart: Chart, starts: impl Iterator<Item = Point>) {
    let points: Vec<_> = starts.map(|point| chart.screen(point)).collect();
    let mut placed = Vec::<[Point; 2]>::with_capacity(points.len());
    for (number, &[x, y]) in points.iter().enumerate() {
        let text = (number + 1).to_string();
        let width = 6.0 * text.len() as f64 + 2.0;
        let directions = [
            [0.0, -1.0],
            [1.0, 0.0],
            [0.0, 1.0],
            [-1.0, 0.0],
            [1.0, -1.0],
            [1.0, 1.0],
            [-1.0, -1.0],
            [-1.0, 1.0],
        ];
        let candidates = [2.0, 6.0, 10.0, 14.0, 18.0, 22.0]
            .into_iter()
            .flat_map(|offset| {
                directions.into_iter().map(move |[dx, dy]| {
                    let left = x + dx * (offset + width / 2.0) - width / 2.0;
                    let top = y + dy * (offset + 5.0) - 5.0;
                    [
                        left.floor().clamp(1.0, f64::from(WIDTH) - width - 1.0),
                        top.floor()
                            .clamp(chart.title_height, f64::from(chart.height) - 11.0),
                    ]
                })
            });
        let [left, top] = candidates
            .min_by_key(|&[left, top]| {
                let right = left + width;
                let bottom = top + 10.0;
                let collisions = placed
                    .iter()
                    .filter(|&&[[a, b], [c, d]]| {
                        left - 1.0 < c && a - 1.0 < right && top - 1.0 < d && b - 1.0 < bottom
                    })
                    .count();
                let start_covered = points
                    .iter()
                    .filter(|&&[px, py]| left <= px && px <= right && top <= py && py <= bottom)
                    .count();
                (collisions, start_covered)
            })
            .expect("fixed label candidates");
        let target = [x.clamp(left, left + width), y.clamp(top, top + 10.0)];
        if (target[0] - x).hypot(target[1] - y) > 6.0 {
            let mut leader = DrawingPath::default();
            leader.append_segment([x, y], target);
            canvas.path(
                leader,
                None,
                Some(LineStyle::solid(Rgb(142, 151, 159), 0.65)),
            );
        }
        canvas.circle([x, y], 1.65, order_color(number, points.len()), None);
        let [label_x, label_y] = [left + 1.0, top + 1.0];
        for [dx, dy] in [[-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]] {
            bitmap_text(
                &mut canvas.pixels,
                [label_x + dx, label_y + dy],
                &text,
                1,
                WHITE,
            );
        }
        canvas.label([label_x, label_y], &text, 1, INK);
        placed.push([[left, top], [left + width, top + 10.0]]);
    }
}

fn render_chart(
    level: &Level,
    evaluation: &Evaluation,
    out_dir: &Path,
    chart: Chart,
) -> Result<(), Box<dyn Error>> {
    let mut canvas = Canvas::new(chart.height)?;
    let section = &level.section;
    canvas.path(
        region_path(&section.protected_polylines, chart),
        Some(PART),
        None,
    );
    let mut residue = DrawingPath::default();
    for &[[left, bottom], [right, top]] in &evaluation.reachable_residue_spans {
        residue.move_to(chart.screen([left, top]));
        residue.line_to(chart.screen([right, top]));
        residue.line_to(chart.screen([right, bottom]));
        residue.line_to(chart.screen([left, bottom]));
        residue.close();
    }
    canvas.path(residue, Some(RESIDUE), None);
    canvas.path(
        region_path(&section.stock_polylines, chart),
        None,
        Some(LineStyle::solid(STOCK, 1.35)),
    );
    canvas.path(
        region_path(&section.removable_polylines, chart),
        None,
        Some(LineStyle::solid(REMOVABLE, 0.75)),
    );

    draw_strokes(&mut canvas, chart, evaluation, false);
    draw_strokes(&mut canvas, chart, evaluation, true);

    draw_pass_starts(&mut canvas, chart, evaluation);
    for point in &evaluation.reversals {
        canvas.ring(chart.screen(*point), 5.75, REVERSAL);
    }
    for point in &evaluation.station_return_points {
        canvas.ring(chart.screen(*point), 7.0, RETURN);
    }
    for point in &evaluation.lead_crossings {
        canvas.ring(chart.screen(*point), 8.25, LEAD_CROSSING);
    }
    let diagnostics = &evaluation.orderliness;
    let groups = [
        (
            DiagnosticMark::TinyMove,
            "TINY MOVES",
            &diagnostics.tiny_moves,
        ),
        (
            DiagnosticMark::ShortFamilyPass,
            "SHORT FAMILY PASSES",
            &diagnostics.short_family_passes,
        ),
        (DiagnosticMark::FedAir, "FED AIR", &diagnostics.fed_air),
    ];
    for (mark, _, events) in groups {
        for event in events {
            mark.draw(&mut canvas, chart.screen(event.at));
        }
    }
    draw_title(&mut canvas, level, &evaluation.metrics);
    for (index, (mark, name, events)) in groups.into_iter().enumerate() {
        let x = MARGIN + 195.0 * index as f64;
        mark.draw(&mut canvas, [x + 5.0, 193.0]);
        canvas.label(
            [x + 16.0, 190.0],
            &format!("{name} {}", events.len()),
            1,
            INK,
        );
    }

    canvas.svg.push_str("</svg>\n");
    fs::write(
        out_dir.join(format!("level-{}.svg", level.level)),
        canvas.svg,
    )?;
    canvas
        .pixels
        .save_png(out_dir.join(format!("level-{}.png", level.level)))?;
    Ok(())
}

pub(crate) fn side_by_side(
    before: &Path,
    after: &Path,
    output: &Path,
) -> Result<(), Box<dyn Error>> {
    let before = Pixmap::load_png(before)?;
    let after = Pixmap::load_png(after)?;
    let gap = 16;
    let label_height = 36;
    let width = before
        .width()
        .checked_add(after.width())
        .and_then(|width| width.checked_add(gap))
        .ok_or("comparison image is too wide")?;
    let height = before
        .height()
        .max(after.height())
        .checked_add(label_height)
        .ok_or("comparison image is too tall")?;
    let mut result = Pixmap::new(width, height).ok_or("invalid comparison image dimensions")?;
    result.fill(PANEL.skia());
    let right = (before.width() + gap) as i32;
    for (x, image, label) in [(0, &before, "BEFORE"), (right, &after, "AFTER")] {
        result.draw_pixmap(
            x,
            label_height as i32,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
        bitmap_text(&mut result, [f64::from(x) + 14.0, 10.0], label, 2, INK);
    }
    result.save_png(output)?;
    Ok(())
}

#[derive(Clone, Copy)]
struct Chart {
    min_x: f64,
    max_y: f64,
    scale: f64,
    height: u32,
    title_height: f64,
}

impl Chart {
    fn new(level: &Level, evaluations: &[&Evaluation]) -> Result<Self, Box<dyn Error>> {
        let section = &level.section;
        let points = section
            .stock_polylines
            .iter()
            .chain(&section.protected_polylines)
            .chain(&section.removable_polylines)
            .flatten()
            .copied()
            .chain(
                evaluations
                    .iter()
                    .flat_map(|evaluation| &evaluation.strokes)
                    .flat_map(|stroke| [stroke.from, stroke.to]),
            );
        let tag_height = evaluations.iter().fold(0.0_f64, |height, evaluation| {
            height.max(TagGrid::new(evaluation.passes.len()).required_height())
        });
        Self::from_points(points, TITLE_HEIGHT, tag_height)
    }

    fn from_points(
        mut points: impl Iterator<Item = Point>,
        title_height: f64,
        tag_height: f64,
    ) -> Result<Self, Box<dyn Error>> {
        let first = points.next().unwrap_or([0.0, 0.0]);
        let mut min = first;
        let mut max = first;
        for point in points {
            for axis in 0..2 {
                min[axis] = min[axis].min(point[axis]);
                max[axis] = max[axis].max(point[axis]);
            }
        }
        let half_span = (max[0] - min[0]).max(max[1] - min[1]).max(1.0) * 0.5;
        for axis in 0..2 {
            if max[axis] == min[axis] {
                min[axis] -= half_span;
                max[axis] += half_span;
            }
        }
        let x_span = max[0] - min[0];
        let y_span = max[1] - min[1];
        if x_span <= 0.0 || y_span <= 0.0 {
            return Err("cannot draw a chart with zero area".into());
        }
        let scale = (f64::from(WIDTH) - 2.0 * MARGIN) / x_span;
        let min_height = title_height + 2.0 * TAG_INSET + tag_height;
        let height = (title_height + 2.0 * MARGIN + y_span * scale)
            .max(min_height)
            .ceil();
        if !height.is_finite() || height > f64::from(i32::MAX) {
            return Err("chart image is too tall".into());
        }
        Ok(Self {
            min_x: min[0],
            max_y: max[1],
            scale,
            height: height as u32,
            title_height,
        })
    }

    fn screen(self, [x, y]: Point) -> Point {
        [
            MARGIN + (x - self.min_x) * self.scale,
            self.title_height + MARGIN + (self.max_y - y) * self.scale,
        ]
    }
}

fn region_path(loops: &[Vec<Point>], chart: Chart) -> DrawingPath {
    let mut path = DrawingPath::default();
    for contour in loops {
        if let Some((&start, body)) = contour.split_first() {
            path.move_to(chart.screen(start));
            for &point in body {
                path.line_to(chart.screen(point));
            }
            path.close();
        }
    }
    path
}

fn draw_strokes(canvas: &mut Canvas, chart: Chart, evaluation: &Evaluation, cutting: bool) {
    let mut path = DrawingPath::default();
    let mut active_style = None;
    let mut previous_end = None;
    for stroke in evaluation
        .strokes
        .iter()
        .filter(|stroke| stroke.engagement_deg.is_some() == cutting)
    {
        if stroke.from == stroke.to {
            if matches!(stroke.kind, MoveKind::Rapid | MoveKind::Retract) {
                canvas.circle(chart.screen(stroke.from), 1.3, RAPID, None);
            }
            continue;
        }
        let style = stroke_style(stroke, evaluation.metrics.aim_deg);
        if active_style != Some(style) {
            if let Some(previous_style) = active_style {
                canvas.path(std::mem::take(&mut path), None, Some(previous_style));
            }
            active_style = Some(style);
            previous_end = None;
        }
        if previous_end != Some(stroke.from) {
            path.move_to(chart.screen(stroke.from));
        }
        path.line_to(chart.screen(stroke.to));
        previous_end = Some(stroke.to);
    }
    if let Some(style) = active_style {
        canvas.path(path, None, Some(style));
    }
}

fn stroke_style(stroke: &EvaluatedStroke, aim: f64) -> LineStyle {
    if stroke.kind.is_entry() {
        return LineStyle::solid(ENTRY, 1.2);
    }
    if let Some(angle) = stroke.engagement_deg {
        let ratio = if aim > 0.0 { angle / aim } else { 0.0 };
        return LineStyle::solid(engagement_color(ratio), 1.5);
    }
    match stroke.kind {
        MoveKind::Rapid | MoveKind::Retract => LineStyle {
            color: RAPID,
            width: 0.85,
            dash: Some([0.4, 3.5]),
        },
        _ => LineStyle {
            color: Rgb(120, 132, 143),
            width: 1.0,
            dash: Some([4.0, 2.7]),
        },
    }
}

fn engagement_color(ratio: f64) -> Rgb {
    let blue = Rgb(35, 104, 208);
    let green = Rgb(24, 145, 87);
    let red = Rgb(216, 49, 38);
    // Quantize paint colors so adjacent samples can share a drawing path.
    let ratio = (ratio.clamp(0.0, 1.5) * 80.0).round() / 80.0;
    if ratio < 0.9 {
        blue.mix(green, ((ratio - 0.5) / 0.4).clamp(0.0, 1.0))
    } else if ratio <= 1.1 {
        green
    } else if ratio < 1.20 {
        green.mix(red, (ratio - 1.1) / 0.10)
    } else {
        red.mix(Rgb(155, 21, 32), (ratio - 1.20) / 0.30)
    }
}

struct TagGrid {
    column: f64,
    columns: usize,
    passes: usize,
}

impl TagGrid {
    fn new(passes: usize) -> Self {
        let column = 6.0 * passes.to_string().len() as f64 + 6.0;
        let columns = ((f64::from(WIDTH) - 2.0 * TAG_INSET) / column).floor() as usize;
        Self {
            column,
            columns,
            passes,
        }
    }

    fn required_height(&self) -> f64 {
        self.passes.div_ceil(self.columns) as f64 * TAG_ROW
    }

    fn centers(&self, height: u32) -> Vec<Point> {
        let rows =
            ((f64::from(height) - TITLE_HEIGHT - 2.0 * TAG_INSET) / TAG_ROW).floor() as usize;
        (0..rows)
            .flat_map(|row| {
                (0..self.columns).map(move |col| {
                    [
                        TAG_INSET + (col as f64 + 0.5) * self.column,
                        TITLE_HEIGHT + TAG_INSET + (row as f64 + 0.5) * TAG_ROW,
                    ]
                })
            })
            .collect()
    }
}

fn draw_pass_starts(canvas: &mut Canvas, chart: Chart, evaluation: &Evaluation) {
    let starts: Vec<_> = evaluation
        .passes
        .iter()
        .map(|pass| chart.screen(pass.at))
        .collect();
    if starts.is_empty() {
        return;
    }
    let grid = TagGrid::new(starts.len());
    let all_slots = grid.centers(chart.height);
    let marks: Vec<_> = starts
        .iter()
        .copied()
        .chain(
            evaluation
                .reversals
                .iter()
                .chain(&evaluation.station_return_points)
                .chain(&evaluation.lead_crossings)
                .map(|p| chart.screen(*p)),
        )
        .collect();
    // Leave arrowheads and event rings clear when the plot has enough room.
    let mut slots: Vec<_> = all_slots
        .iter()
        .copied()
        .filter(|[x, y]| {
            marks.iter().all(|[mx, my]| {
                (x - mx).abs() > grid.column / 2.0 + 11.0 || (y - my).abs() > TAG_ROW / 2.0 + 11.0
            })
        })
        .collect();
    if slots.len() < starts.len() {
        slots = all_slots;
    }

    let mut leaders = DrawingPath::default();
    let mut labels = Vec::with_capacity(starts.len());
    for (index, &[x, y]) in starts.iter().enumerate() {
        let dist_sq = |[px, py]: Point| (px - x).powi(2) + (py - y).powi(2);
        let (slot, _) = slots
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| dist_sq(**a).total_cmp(&dist_sq(**b)))
            .expect("tag grid allocated a slot for each pass");
        let [cx, cy] = slots.swap_remove(slot);
        let text = (index + 1).to_string();
        let width = 6.0 * text.len() as f64 + 3.0;
        let left = (cx - width / 2.0).floor();
        let top = (cy - 5.5).floor();
        let target = [x.clamp(left, left + width), y.clamp(top, top + 11.0)];
        if dist_sq(target) > 4.0 {
            leaders.move_to([x, y]);
            leaders.line_to(target);
        }
        labels.push(([left, top], width, text));
    }
    canvas.path(
        leaders,
        None,
        Some(LineStyle::solid(Rgb(141, 151, 161), 0.65)),
    );
    for ([x, y], width, text) in labels {
        canvas.rectangle([x, y], width, 11.0, WHITE);
        canvas.label([x + 2.0, y + 2.0], &text, 1, INK);
    }
    for (&at, pass) in starts.iter().zip(&evaluation.passes) {
        draw_pass_arrow(canvas, at, pass.heading);
    }
}

fn draw_pass_arrow(canvas: &mut Canvas, at: Point, heading: Point) {
    let [dx, dy] = [heading[0], -heading[1]];
    let length = dx.hypot(dy);
    if length > 0.0 {
        let [x, y] = [dx / length, dy / length];
        let mut arrow = DrawingPath::default();
        arrow.move_to([at[0] + 3.0 * x - 3.0 * y, at[1] + 3.0 * y + 3.0 * x]);
        arrow.line_to([at[0] + 11.0 * x, at[1] + 11.0 * y]);
        arrow.line_to([at[0] + 3.0 * x + 3.0 * y, at[1] + 3.0 * y - 3.0 * x]);
        arrow.close();
        canvas.path(arrow, Some(INK), Some(LineStyle::solid(WHITE, 0.65)));
    }
}

fn draw_title(canvas: &mut Canvas, level: &Level, metrics: &Metrics) {
    canvas.rectangle([0.0, 0.0], f64::from(WIDTH), TITLE_HEIGHT, PANEL);
    canvas.rectangle([0.0, TITLE_HEIGHT - 1.0], f64::from(WIDTH), 1.0, PART);
    canvas.label(
        [MARGIN, 17.0],
        &format!(
            "LEVEL {}   DEPTH {:.3} MM   AIM {:.1} DEG",
            level.level, level.depth, metrics.aim_deg
        ),
        3,
        INK,
    );

    let columns: [&[String]; 4] = [
        &[
            format!("LATERAL CUT {:.1} MM", metrics.lateral_cut_mm),
            format!("LINK {:.1} MM", metrics.link_mm),
            format!("RAPID {:.1} MM", metrics.rapid_mm),
            format!("EST CYCLE {:.2} S", metrics.est_cycle_s),
        ],
        &[
            format!("PASSES {}", metrics.pass_count),
            format!("SHORT PASSES {}", metrics.short_passes),
            format!("REVERSALS {}", metrics.in_cut_reversals),
            format!("STATION RETURNS {}", metrics.station_returns),
            format!(
                "TIGHT TURNS {} / ENTRY SPIRALS {}",
                metrics.tight_turns, metrics.entry_spirals
            ),
        ],
        &[
            format!("COUNTER-FLOW {:.1}%", 100.0 * metrics.counter_flow_fraction),
            format!(
                "LAT P50/95/MAX {:.1}/{:.1}/{:.1}",
                metrics.engagement_p50_deg, metrics.engagement_p95_deg, metrics.engagement_max_deg,
            ),
            format!(
                "UNDER HALF AIM {:.1}%",
                100.0 * metrics.under_half_aim_fraction
            ),
            format!("TIGHT RADIUS {:.1} MM", metrics.tight_radius_mm),
            format!(
                "ENTRY {:.1} MM / {:.1} DEG MAX",
                metrics.entry_mm, metrics.entry_max_deg
            ),
        ],
        &[
            format!("LIFTS {}", metrics.lifts),
            format!("REACHABLE RESIDUE {:.2} MM2", metrics.reachable_residue_mm2),
            format!("TOTAL RESIDUE {:.2} MM2", metrics.total_residue_mm2),
            format!(
                "LOW CUT {:.0} MM / WALL {:.0} MM",
                metrics.low_load_cut_mm, metrics.wall_contour_mm
            ),
        ],
    ];
    for (column, lines) in columns.iter().enumerate() {
        let x = MARGIN + 388.0 * column as f64;
        for (line, text) in lines.iter().enumerate() {
            canvas.label([x, 52.0 + 21.0 * line as f64], text, 2, INK);
        }
    }
    for (index, (ratio, label)) in [(0.3, "LOW ENGAGEMENT"), (1.0, "ON AIM"), (1.25, "OVER AIM")]
        .into_iter()
        .enumerate()
    {
        let x = MARGIN + 170.0 * index as f64;
        canvas.rectangle([x, 172.0], 22.0, 3.0, engagement_color(ratio));
        canvas.label([x + 29.0, 170.0], label, 1, INK);
    }
    canvas.ring([554.0, 173.0], 4.0, REVERSAL);
    canvas.label([564.0, 170.0], "IN-CUT REVERSAL", 1, INK);
    canvas.ring([699.0, 173.0], 4.0, RETURN);
    canvas.label([709.0, 170.0], "STATION RETURN", 1, INK);
    canvas.ring([844.0, 173.0], 4.0, LEAD_CROSSING);
    canvas.label(
        [854.0, 170.0],
        &format!("CROSSING LEAD CHORDS {}", metrics.crossing_leads),
        1,
        INK,
    );
    canvas.rectangle([1054.0, 172.0], 22.0, 3.0, ENTRY);
    canvas.label([1083.0, 170.0], "ENTRY", 1, INK);
    canvas.rectangle([1140.0, 171.0], 22.0, 5.0, RESIDUE);
    canvas.label([1169.0, 170.0], "REACHABLE RESIDUE", 1, INK);
}

#[derive(Clone, Copy, PartialEq)]
struct Rgb(u8, u8, u8);

impl Rgb {
    fn skia(self) -> Color {
        Color::from_rgba8(self.0, self.1, self.2, 255)
    }

    fn paint(self) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(self.skia());
        paint
    }

    fn mix(self, other: Self, t: f64) -> Self {
        let mix = |a: u8, b: u8| (f64::from(a) * (1.0 - t) + f64::from(b) * t).round() as u8;
        Self(
            mix(self.0, other.0),
            mix(self.1, other.1),
            mix(self.2, other.2),
        )
    }
}

impl fmt::Display for Rgb {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "#{:02x}{:02x}{:02x}", self.0, self.1, self.2)
    }
}

#[derive(Clone, Copy, PartialEq)]
struct LineStyle {
    color: Rgb,
    width: f32,
    dash: Option<[f32; 2]>,
}

impl LineStyle {
    fn solid(color: Rgb, width: f32) -> Self {
        Self {
            color,
            width,
            dash: None,
        }
    }

    fn skia(self) -> Stroke {
        Stroke {
            width: self.width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            dash: self
                .dash
                .and_then(|dash| StrokeDash::new(dash.to_vec(), 0.0)),
            ..Stroke::default()
        }
    }
}

#[derive(Default)]
struct DrawingPath {
    svg: String,
    pixels: PathBuilder,
    last: Option<Point>,
}

impl DrawingPath {
    fn move_to(&mut self, [x, y]: Point) {
        write!(self.svg, "M{x:.2},{y:.2}").unwrap();
        self.pixels.move_to(x as f32, y as f32);
        self.last = Some([x, y]);
    }

    fn line_to(&mut self, [x, y]: Point) {
        write!(self.svg, "L{x:.2},{y:.2}").unwrap();
        self.pixels.line_to(x as f32, y as f32);
        self.last = Some([x, y]);
    }

    fn append_segment(&mut self, from: Point, to: Point) {
        if self.last != Some(from) {
            self.move_to(from);
        }
        self.line_to(to);
    }

    fn close(&mut self) {
        self.svg.push('Z');
        self.pixels.close();
        self.last = None;
    }
}

struct Canvas {
    svg: String,
    pixels: Pixmap,
}

impl Canvas {
    fn new(height: u32) -> Result<Self, Box<dyn Error>> {
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{WIDTH}\" height=\"{height}\" viewBox=\"0 0 {WIDTH} {height}\">\n<rect width=\"100%\" height=\"100%\" fill=\"{WHITE}\"/>\n"
        );
        let mut pixels = Pixmap::new(WIDTH, height).ok_or("invalid level image dimensions")?;
        pixels.fill(WHITE.skia());
        Ok(Self { svg, pixels })
    }

    fn path(&mut self, path: DrawingPath, fill: Option<Rgb>, line: Option<LineStyle>) {
        let Some(pixel_path) = path.pixels.finish() else {
            return;
        };
        write!(self.svg, "<path d=\"{}\" ", path.svg).unwrap();
        if let Some(fill) = fill {
            write!(self.svg, "fill=\"{fill}\" fill-rule=\"nonzero\" ").unwrap();
            self.pixels.fill_path(
                &pixel_path,
                &fill.paint(),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        } else {
            self.svg.push_str("fill=\"none\" ");
        }
        if let Some(style) = line {
            let LineStyle { color, width, dash } = style;
            write!(
                self.svg,
                "stroke=\"{color}\" stroke-width=\"{width}\" stroke-linecap=\"round\" stroke-linejoin=\"round\" "
            )
            .unwrap();
            if let Some([on, off]) = dash {
                write!(self.svg, "stroke-dasharray=\"{on} {off}\" ").unwrap();
            }
            self.pixels.stroke_path(
                &pixel_path,
                &color.paint(),
                &style.skia(),
                Transform::identity(),
                None,
            );
        }
        self.svg.push_str("/>\n");
    }

    fn rectangle(&mut self, [x, y]: Point, width: f64, height: f64, color: Rgb) {
        writeln!(
            self.svg,
            "<rect x=\"{x:.2}\" y=\"{y:.2}\" width=\"{width:.2}\" height=\"{height:.2}\" fill=\"{color}\"/>"
        )
        .unwrap();
        let rect = Rect::from_xywh(x as f32, y as f32, width as f32, height as f32).unwrap();
        self.pixels
            .fill_rect(rect, &color.paint(), Transform::identity(), None);
    }

    fn ring(&mut self, at: Point, radius: f64, color: Rgb) {
        self.circle(at, radius, color, Some(1.6));
    }

    fn circle(&mut self, [x, y]: Point, radius: f64, color: Rgb, width: Option<f32>) {
        write!(
            self.svg,
            "<circle cx=\"{x:.2}\" cy=\"{y:.2}\" r=\"{radius:.2}\""
        )
        .unwrap();
        if let Some(width) = width {
            writeln!(
                self.svg,
                " fill=\"none\" stroke=\"{color}\" stroke-width=\"{width}\"/>"
            )
            .unwrap();
        } else {
            writeln!(self.svg, " fill=\"{color}\"/>").unwrap();
        }
        let mut path = PathBuilder::new();
        path.push_circle(x as f32, y as f32, radius as f32);
        if let Some(path) = path.finish() {
            if let Some(width) = width {
                self.pixels.stroke_path(
                    &path,
                    &color.paint(),
                    &LineStyle::solid(color, width).skia(),
                    Transform::identity(),
                    None,
                );
            } else {
                self.pixels.fill_path(
                    &path,
                    &color.paint(),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
    }

    fn label(&mut self, at: Point, text: &str, scale: u32, color: Rgb) {
        let [x, y] = at;
        let baseline = y + 7.0 * f64::from(scale);
        let escaped = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        writeln!(
            self.svg,
            "<text x=\"{x:.2}\" y=\"{baseline:.2}\" font-family=\"monospace\" font-size=\"{}\" font-weight=\"600\" fill=\"{color}\">{escaped}</text>",
            9 * scale
        )
        .unwrap();
        bitmap_text(&mut self.pixels, at, text, scale, color);
    }
}

fn bitmap_text(pixels: &mut Pixmap, [x, y]: Point, text: &str, scale: u32, color: Rgb) {
    let mut glyphs = PathBuilder::new();
    let scale = scale as f32;
    for (index, letter) in text.bytes().enumerate() {
        let start = x.round() as f32 + 6.0 * index as f32 * scale;
        for (row, mask) in glyph(letter).into_iter().enumerate() {
            for col in 0..5 {
                if mask & (1 << (4 - col)) != 0 {
                    let rect = Rect::from_xywh(
                        start + col as f32 * scale,
                        y.round() as f32 + row as f32 * scale,
                        scale,
                        scale,
                    )
                    .unwrap();
                    glyphs.push_rect(rect);
                }
            }
        }
    }
    if let Some(path) = glyphs.finish() {
        pixels.fill_path(
            &path,
            &color.paint(),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

// Five-bit rows, from top to bottom, for the letters used in the bitmap labels.
fn glyph(letter: u8) -> [u8; 7] {
    match letter {
        b'A' => [14, 17, 17, 31, 17, 17, 17],
        b'B' => [30, 17, 17, 30, 17, 17, 30],
        b'C' => [14, 17, 16, 16, 16, 17, 14],
        b'D' => [30, 17, 17, 17, 17, 17, 30],
        b'E' => [31, 16, 16, 30, 16, 16, 31],
        b'F' => [31, 16, 16, 30, 16, 16, 16],
        b'G' => [14, 17, 16, 23, 17, 17, 15],
        b'H' => [17, 17, 17, 31, 17, 17, 17],
        b'I' => [31, 4, 4, 4, 4, 4, 31],
        b'J' => [7, 2, 2, 2, 2, 18, 12],
        b'K' => [17, 18, 20, 24, 20, 18, 17],
        b'L' => [16, 16, 16, 16, 16, 16, 31],
        b'M' => [17, 27, 21, 21, 17, 17, 17],
        b'N' => [17, 25, 21, 19, 17, 17, 17],
        b'O' => [14, 17, 17, 17, 17, 17, 14],
        b'P' => [30, 17, 17, 30, 16, 16, 16],
        b'Q' => [14, 17, 17, 17, 21, 18, 13],
        b'R' => [30, 17, 17, 30, 20, 18, 17],
        b'S' => [15, 16, 16, 14, 1, 1, 30],
        b'T' => [31, 4, 4, 4, 4, 4, 4],
        b'U' => [17, 17, 17, 17, 17, 17, 14],
        b'V' => [17, 17, 17, 17, 17, 10, 4],
        b'W' => [17, 17, 17, 21, 21, 27, 17],
        b'X' => [17, 17, 10, 4, 10, 17, 17],
        b'Y' => [17, 17, 10, 4, 4, 4, 4],
        b'Z' => [31, 1, 2, 4, 8, 16, 31],
        b'0' => [14, 17, 19, 21, 25, 17, 14],
        b'1' => [4, 12, 4, 4, 4, 4, 14],
        b'2' => [14, 17, 1, 2, 4, 8, 31],
        b'3' => [30, 1, 1, 14, 1, 1, 30],
        b'4' => [2, 6, 10, 18, 31, 2, 2],
        b'5' => [31, 16, 16, 30, 1, 1, 30],
        b'6' => [14, 16, 16, 30, 17, 17, 14],
        b'7' => [31, 1, 2, 4, 8, 8, 8],
        b'8' => [14, 17, 17, 14, 17, 17, 14],
        b'9' => [14, 17, 17, 15, 1, 1, 14],
        b'.' => [0, 0, 0, 0, 0, 12, 12],
        b'-' => [0, 0, 0, 31, 0, 0, 0],
        b'/' => [1, 1, 2, 4, 8, 16, 16],
        b'%' => [25, 25, 2, 4, 8, 19, 19],
        _ => [0; 7],
    }
}
