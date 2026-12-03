use std::fmt::Write;

use serde::Deserialize;

use crate::format::{compact, escape_html, length};

#[derive(Default)]
pub(crate) struct DiagramInput<'a> {
    pub setup: usize,
    pub stock: Option<Bounds>,
    pub part: Option<Bounds>,
    pub vise: Option<Vise>,
    pub parallels: bool,
    pub origin_known: bool,
    pub wcs: &'a str,
    pub origin_xy: &'a str,
    pub origin_z: &'a str,
    pub flip_touch_off: Option<&'a str>,
    pub fixtures: Vec<Fixture<'a>>,
    pub features: Vec<Feature>,
    pub lowest_side_cut: Option<f64>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
pub(crate) struct Bounds {
    pub min: [f64; 3],
    pub max: [f64; 3],
}

impl Bounds {
    fn valid(self) -> bool {
        self.min.iter().zip(self.max).all(|(&min, max)| {
            min.is_finite() && max.is_finite() && (max - min).is_finite() && min < max
        })
    }

    fn xy(self) -> Rect {
        Rect {
            x: Span::new(self.min[0], self.max[0]),
            y: Span::new(self.min[1], self.max[1]),
        }
    }

    fn xz(self) -> Rect {
        Rect {
            x: Span::new(self.min[0], self.max[0]),
            y: Span::new(self.min[2], self.max[2]),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Vise {
    pub axis: char,
    pub jaw_width: f64,
    pub grip: Option<f64>,
    pub soft_jaws: bool,
    pub flip_jaws: Option<[Bounds; 2]>,
}

pub(crate) struct Fixture<'a> {
    pub id: &'a str,
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub height: Option<f64>,
    pub keep_out: bool,
    pub mounted_z: Option<[f64; 2]>,
}

pub(crate) struct Feature {
    pub geometry: FeatureGeometry,
    pub hidden: bool,
}

pub(crate) enum FeatureGeometry {
    Hole { center: [f64; 2], diameter: f64 },
    Pocket { center: [f64; 2], size: [f64; 2] },
    Island { center: [f64; 2], diameter: f64 },
}

pub(crate) struct Drawing {
    pub top: String,
    pub front: String,
    pub caption: String,
}

#[derive(Clone, Copy, PartialEq)]
struct Span {
    min: f64,
    max: f64,
}

impl Span {
    fn new(min: f64, max: f64) -> Self {
        Self { min, max }
    }

    fn width(self) -> f64 {
        self.max - self.min
    }

    fn center(self) -> f64 {
        self.min + self.width() / 2.0
    }

    fn union(self, other: Self) -> Self {
        Self::new(self.min.min(other.min), self.max.max(other.max))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Rect {
    x: Span,
    y: Span,
}

impl Rect {
    fn centered(center: [f64; 2], size: [f64; 2]) -> Option<Self> {
        if !center.iter().all(|value| value.is_finite())
            || !size.iter().all(|&value| value.is_finite() && value > 0.0)
        {
            return None;
        }

        let [x, y] = center;
        let [w, h] = size;
        let rect = Self {
            x: Span::new(x - w / 2.0, x + w / 2.0),
            y: Span::new(y - h / 2.0, y + h / 2.0),
        };

        [rect.x, rect.y]
            .iter()
            .all(|span| span.width().is_finite() && span.width() > 0.0)
            .then_some(rect)
    }

    fn union(self, other: Self) -> Self {
        Self {
            x: self.x.union(other.x),
            y: self.y.union(other.y),
        }
    }
}

struct Projection {
    scale: f64,
    world_x: f64,
    world_y: f64,
    page_y: f64,
}

impl Projection {
    fn x(&self, x: f64) -> f64 {
        190.0 + (x - self.world_x) * self.scale
    }

    fn y(&self, y: f64) -> f64 {
        self.page_y - (y - self.world_y) * self.scale
    }

    fn rect(&self, svg: &mut String, rect: Rect, style: &str) {
        let x = self.x(rect.x.min);
        let y = self.y(rect.y.max);
        let w = rect.x.width() * self.scale;
        let h = rect.y.width() * self.scale;
        write!(
            svg,
            r#"<rect x="{x:.2}" y="{y:.2}" width="{w:.2}" height="{h:.2}" {style}/>"#
        )
        .unwrap();
    }

    fn circle(&self, svg: &mut String, center: [f64; 2], diameter: f64, style: &str) {
        let cx = self.x(center[0]);
        let cy = self.y(center[1]);
        let r = diameter * self.scale / 2.0;
        write!(
            svg,
            r#"<circle cx="{cx:.2}" cy="{cy:.2}" r="{r:.2}" {style}/>"#
        )
        .unwrap();
    }
}

// The drawing uses schematic jaw depths and parallels because the job describes jaw width and grip.
const JAW_DEPTH: f64 = 10.0;
const BASE_BELOW_STOCK: f64 = 12.0;
const STOCK_STYLE: &str =
    r##"fill="#f1f3f5" stroke="#111418" stroke-width="1.4" stroke-dasharray="5 3""##;
const PART_STYLE: &str = r##"fill="#fff" stroke="#111418" stroke-width="1.6""##;
const MONO: &str = r#"font-family="ui-monospace,monospace""#;
const BOLD: &str = r#"font-weight="700""#;
const LABEL_HALO: &str =
    r##"paint-order="stroke fill" stroke="#fff" stroke-width="3" stroke-linejoin="round""##;
const INK: &str = "#111418";
const GREY: &str = "#3d444d";
const RED: &str = "#b3261e";

fn jaw_rects(stock: Rect, vise: Vise) -> [Rect; 2] {
    let width = |span: Span| {
        let half = vise.jaw_width / 2.0;
        Span::new(span.center() - half, span.center() + half)
    };
    match vise.axis {
        'Y' => [
            Rect {
                x: Span::new(stock.x.min - JAW_DEPTH, stock.x.min),
                y: width(stock.y),
            },
            Rect {
                x: Span::new(stock.x.max, stock.x.max + JAW_DEPTH),
                y: width(stock.y),
            },
        ],
        _ => [
            Rect {
                x: width(stock.x),
                y: Span::new(stock.y.max, stock.y.max + JAW_DEPTH),
            },
            Rect {
                x: width(stock.x),
                y: Span::new(stock.y.min - JAW_DEPTH, stock.y.min),
            },
        ],
    }
}

struct Scene<'a> {
    stock: Bounds,
    part: Option<Bounds>,
    vise: Option<Vise>,
    jaws: Option<[Rect; 2]>,
    fixtures: Vec<(&'a Fixture<'a>, Rect)>,
    parallels: bool,
    lowest_side_cut: Option<f64>,
    top: Projection,
    front: Projection,
}

impl<'a> Scene<'a> {
    fn new(input: &'a DiagramInput<'a>) -> Option<Self> {
        let stock = input.stock.filter(|bounds| bounds.valid());
        let part = input.part.filter(|bounds| bounds.valid());
        let envelope = stock.or(part)?;
        let vise = input.vise.filter(|vise| {
            matches!(vise.axis, 'X' | 'Y') && vise.jaw_width.is_finite() && vise.jaw_width > 0.0
        });
        let flip_jaws = vise.and_then(|vise| vise.flip_jaws);
        let jaws = vise.map(|vise| {
            flip_jaws.map_or_else(
                || jaw_rects(envelope.xy(), vise),
                |jaws| jaws.map(Bounds::xy),
            )
        });
        let fixtures: Vec<_> = input
            .fixtures
            .iter()
            .filter_map(|item| Rect::centered(item.center, item.size).map(|rect| (item, rect)))
            .collect();
        let parallels = vise.is_some() && input.parallels;
        let lowest_side_cut = input.lowest_side_cut.filter(|cut| cut.is_finite());

        let mut xy = envelope.xy();
        let mut z = envelope.xz().y;
        if let Some(part) = part {
            xy = xy.union(part.xy());
            z = z.union(part.xz().y);
        }
        if let Some(jaws) = jaws {
            xy = xy.union(jaws[0]).union(jaws[1]);
            if let Some(jaws) = flip_jaws {
                z = z.union(jaws[0].xz().y).union(jaws[1].xz().y);
            } else {
                z = z.union(Span::new(
                    envelope.min[2] - BASE_BELOW_STOCK,
                    envelope.max[2],
                ));
            }
        }
        for (item, rect) in &fixtures {
            xy = xy.union(*rect);
            if let Some([low, high]) = item.mounted_z {
                z = z.union(Span::new(low, high));
            } else if let Some(height) = clamp_height(item) {
                z = z.union(Span::new(envelope.max[2], envelope.max[2] + height));
            }
        }
        if input.origin_known {
            let arrows = Span::new(0.0, 25.0);
            xy = xy.union(Rect {
                x: arrows,
                y: arrows,
            });
            z = z.union(Span::new(0.0, 0.0));
        }
        if let Some(cut_z) = lowest_side_cut {
            z = z.union(Span::new(cut_z, cut_z));
        }

        let scale = 2.0_f64
            .min(300.0 / xy.x.width())
            .min(188.0 / xy.y.width())
            .min(112.0 / z.width());
        if !scale.is_finite() || scale <= 0.0 {
            return None;
        }

        let make_projection = |world_y, page_y| Projection {
            scale,
            world_x: xy.x.center(),
            world_y,
            page_y,
        };
        Some(Self {
            stock: envelope,
            part,
            vise,
            jaws,
            fixtures,
            parallels,
            lowest_side_cut,
            top: make_projection(xy.y.center(), 134.0),
            front: make_projection(z.center(), 76.0),
        })
    }
}

fn clamp_height(item: &Fixture<'_>) -> Option<f64> {
    item.height
        .filter(|height| !item.keep_out && height.is_finite() && *height > 0.0)
}

pub(crate) fn draw(input: &DiagramInput<'_>) -> Drawing {
    let Some(scene) = Scene::new(input) else {
        return Drawing {
            top: unavailable(270),
            front: unavailable(150),
            caption: "Setup geometry unavailable.".into(),
        };
    };

    let mut caption = vec!["Dashed = stock, solid = part."];
    if input.features.iter().any(|feature| feature.hidden) {
        caption.push("Dotted = features from earlier setups (underneath).");
    }
    if scene.fixtures.iter().any(|(fixture, _)| fixture.keep_out) {
        caption.push("Red hatch = keep-outs.");
    }

    Drawing {
        top: draw_top(input, &scene),
        front: draw_front(input, &scene),
        caption: caption.join(" "),
    }
}

fn unavailable(height: u32) -> String {
    let mut svg = open_svg(height, "Setup geometry unavailable.");
    label(
        &mut svg,
        200.0,
        f64::from(height) / 2.0,
        "Geometry unavailable",
        r#"text-anchor="middle""#,
    );
    svg.push_str("</svg>");
    svg
}

fn open_svg(height: u32, aria: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 {height}" role="img" aria-label="{}" font-family="system-ui,sans-serif" font-size="9" fill="{GREY}">"#,
        escape_html(aria)
    )
}

fn label(svg: &mut String, x: f64, y: f64, words: &str, style: &str) {
    write!(
        svg,
        r#"<text x="{x:.2}" y="{y:.2}" {style}>{}</text>"#,
        escape_html(words)
    )
    .unwrap();
}

fn line(svg: &mut String, x1: f64, y1: f64, x2: f64, y2: f64, style: &str) {
    write!(
        svg,
        r#"<line x1="{x1:.2}" y1="{y1:.2}" x2="{x2:.2}" y2="{y2:.2}" {style}/>"#
    )
    .unwrap();
}

fn defs(svg: &mut String, id: &str) {
    write!(
        svg,
        r##"<defs>
        <pattern id="{id}-jaw" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line x1="0" y1="0" x2="0" y2="5" stroke="#6b737d" stroke-width="1.2"/></pattern>
        <pattern id="{id}-keepout" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><line x1="0" y1="0" x2="0" y2="5" stroke="{RED}" stroke-width="1"/></pattern>
        <marker id="{id}-arrow" viewBox="0 0 8 8" refX="7" refY="4" markerWidth="7" markerHeight="7" orient="auto"><path d="M0 0 L8 4 L0 8 z" fill="{INK}"/></marker>
        </defs>"##
    )
    .unwrap();
}

fn jaw_style(id: &str) -> String {
    format!(r#"fill="url(#{id}-jaw)" stroke="{INK}""#)
}

fn draw_top(input: &DiagramInput<'_>, scene: &Scene<'_>) -> String {
    let id = format!("diagram-{}-top", input.setup);
    let titled_bounds = if input.setup > 1 {
        scene.part.unwrap_or(scene.stock)
    } else {
        scene.stock
    };
    let rect = titled_bounds.xy();
    let noun = if scene.part.is_some() && (input.setup > 1 || input.stock.is_none()) {
        "part"
    } else {
        "stock"
    };
    let width = compact(rect.x.width());
    let depth = compact(rect.y.width());
    let mut aria = format!(
        "Top view of setup {} looking down negative Z. The {noun} is {width} by {depth} mm.",
        input.setup
    );
    if let Some(vise) = scene.vise {
        let jaws = if vise.soft_jaws {
            "soft jaws"
        } else {
            "fixed and moving jaws"
        };
        write!(aria, " The {jaws} run along {}.", vise.axis).unwrap();
    }
    for (item, _) in &scene.fixtures {
        let kind = if item.keep_out { "Keep-out" } else { "Clamp" };
        write!(aria, " {kind} {}.", item.id).unwrap();
    }
    if input.origin_known {
        if let Some(touch_off) = input.flip_touch_off {
            write!(aria, " {} {touch_off}.", input.wcs).unwrap();
        } else {
            write!(aria, " {} X0 Y0 at {}.", input.wcs, input.origin_xy).unwrap();
        }
        aria.push_str(" X positive points right and Y positive points back.");
    }
    aria.push_str(" The operator side is at the front.");
    let mut svg = open_svg(270, &aria);
    defs(&mut svg, &id);
    let view = &scene.top;

    if input.stock.is_some_and(Bounds::valid) {
        view.rect(&mut svg, scene.stock.xy(), STOCK_STYLE);
    }
    if let Some(part) = scene.part {
        let coincides = part.xy().x.min == scene.stock.xy().x.min
            && part.xy().x.max == scene.stock.xy().x.max
            && part.xy().y.min == scene.stock.xy().y.min
            && part.xy().y.max == scene.stock.xy().y.max;
        view.rect(&mut svg, part.xy(), PART_STYLE);
        if input.stock.is_some_and(Bounds::valid) && coincides && scene.stock.max[2] > part.max[2] {
            view.rect(
                &mut svg,
                scene.stock.xy(),
                r##"fill="none" stroke="#6b737d" stroke-dasharray="5 3""##,
            );
        }
    }
    if let Some((vise, jaws)) = scene.vise.zip(scene.jaws) {
        top_jaws(&mut svg, view, vise, jaws, &id);
    }

    for feature in &input.features {
        draw_feature(&mut svg, view, feature);
    }
    for (item, rect) in &scene.fixtures {
        let (style, color) = if item.keep_out {
            (
                format!(r#"fill="url(#{id}-keepout)" stroke="{RED}" stroke-width="1.2""#),
                RED,
            )
        } else {
            (format!(r##"fill="#c9ced4" stroke="{INK}""##), INK)
        };
        view.rect(&mut svg, *rect, &style);
        label(
            &mut svg,
            view.x(rect.x.min) + 4.0,
            view.y(rect.y.max) - 3.0,
            item.id,
            &format!(r#"{MONO} {BOLD} fill="{color}""#),
        );
    }

    top_dimensions(&mut svg, view, rect, noun, &width, &depth);
    if input.origin_known {
        top_origin(&mut svg, view, input.wcs, &id);
    }
    label(
        &mut svg,
        190.0,
        262.0,
        "FRONT · OPERATOR SIDE",
        r#"text-anchor="middle" font-weight="600" letter-spacing="1.5""#,
    );
    svg.push_str("</svg>");
    svg
}

fn top_jaws(svg: &mut String, view: &Projection, vise: Vise, jaws: [Rect; 2], id: &str) {
    for (index, jaw) in jaws.into_iter().enumerate() {
        let name = match (vise.soft_jaws, index) {
            (true, _) => "soft jaw",
            (false, 0) => "fixed jaw",
            _ => "moving jaw",
        };
        view.rect(svg, jaw, &jaw_style(id));
        match vise.axis {
            'Y' => label(
                svg,
                view.x(jaw.x.center()),
                view.y(jaw.y.min) + 12.0,
                name,
                r#"text-anchor="middle""#,
            ),
            _ => label(
                svg,
                view.x(jaw.x.max) + 4.0,
                view.y(jaw.y.center()) + 3.0,
                name,
                "",
            ),
        }
    }
}

fn draw_feature(svg: &mut String, view: &Projection, feature: &Feature) {
    let hidden = r##"fill="none" stroke="#6b737d" stroke-dasharray="2 2""##;
    let style = if feature.hidden {
        hidden
    } else {
        r##"fill="#fff" stroke="#3d444d""##
    };
    match feature.geometry {
        FeatureGeometry::Hole { center, diameter }
        | FeatureGeometry::Island { center, diameter } => {
            if Rect::centered(center, [diameter; 2]).is_some() {
                view.circle(svg, center, diameter, style);
            }
        }
        FeatureGeometry::Pocket { center, size } => {
            if let Some(rect) = Rect::centered(center, size) {
                let style = if feature.hidden {
                    hidden
                } else {
                    r##"fill="#e3e7eb" stroke="#3d444d" rx="4""##
                };
                view.rect(svg, rect, style);
            }
        }
    }
}

fn top_dimensions(
    svg: &mut String,
    view: &Projection,
    rect: Rect,
    noun: &str,
    width: &str,
    depth: &str,
) {
    let left = view.x(rect.x.min);
    let right = view.x(rect.x.max);
    let top = view.y(rect.y.max);
    let bottom = view.y(rect.y.min);
    let middle = (top + bottom) / 2.0;
    let rule = r##"stroke="#6b737d" stroke-width=".8""##;
    line(svg, left, 30.0, right, 30.0, rule);
    line(svg, left, 26.0, left, 34.0, rule);
    line(svg, right, 26.0, right, 34.0, rule);
    line(svg, 378.0, top, 378.0, bottom, rule);
    line(svg, 374.0, top, 382.0, top, rule);
    line(svg, 374.0, bottom, 382.0, bottom, rule);
    label(
        svg,
        (left + right) / 2.0,
        26.0,
        &format!("{noun} {width}"),
        &format!(r#"{MONO} text-anchor="middle""#),
    );
    label(
        svg,
        365.0,
        middle,
        &format!("{noun} {depth}"),
        &format!(r#"{MONO} text-anchor="middle" transform="rotate(90 365 {middle:.2})""#),
    );
}

fn top_origin(svg: &mut String, view: &Projection, wcs: &str, id: &str) {
    let x = view.x(0.0);
    let y = view.y(0.0);
    let x_end = view.x(25.0);
    let y_end = view.y(25.0);
    let stroke = format!(r#"stroke="{INK}" stroke-width="1.6" marker-end="url(#{id}-arrow)""#);
    line(svg, x, y, x_end, y, &stroke);
    line(svg, x, y, x, y_end, &stroke);
    write!(
        svg,
        r##"<g transform="translate({x:.2} {y:.2})"><circle r="6" fill="#fff" stroke="{INK}" stroke-width="1.6"/><path d="M0 -6 A6 6 0 0 1 6 0 L0 0 Z M0 6 A6 6 0 0 1 -6 0 L0 0 Z" fill="{INK}"/></g>"##
    )
    .unwrap();
    let style = format!(r#"{MONO} {BOLD} font-size="10" fill="{INK}""#);
    label(svg, x_end + 4.0, y + 3.0, "X+", &style);
    label(svg, x - 7.0, y_end - 7.0, "Y+", &style);

    let label_x = (x - 46.0).clamp(16.0, 275.0);
    let label_wcs = if wcs == "—" {
        "X0 Y0".to_string()
    } else {
        format!("{wcs} X0 Y0")
    };
    label(svg, label_x, 248.0, &label_wcs, &style);
    line(
        svg,
        label_x + 30.0,
        240.0,
        x - 3.0,
        y + 6.0,
        &format!(r#"stroke="{INK}" stroke-width=".8""#),
    );
}

fn draw_front(input: &DiagramInput<'_>, scene: &Scene<'_>) -> String {
    let id = format!("diagram-{}-front", input.setup);
    let view = &scene.front;
    let stock = scene.stock.xz();
    let stock_height = stock.y.width();
    let part_top = scene
        .part
        .filter(|part| (part.max[2] - stock.y.max).abs() > 1e-6);
    let grip = scene
        .vise
        .and_then(|vise| vise.grip)
        .filter(|&grip| grip.is_finite() && grip >= 0.0 && grip <= stock_height);
    let flip_jaws = scene.vise.and_then(|vise| vise.flip_jaws);
    let jaw_top =
        flip_jaws.map_or_else(|| stock.y.min + grip.unwrap_or(0.0), |jaws| jaws[0].max[2]);
    let support_height =
        flip_jaws.map_or(stock_height, |_| stock.y.max - jaw_top + grip.unwrap_or(0.));
    let underneath = front_sentence(scene.parallels, grip, support_height);
    let mut aria = format!(
        "Front view of setup {} looking along positive Y. Height {} mm.",
        input.setup,
        length(stock_height)
    );
    if input.origin_known {
        write!(aria, " Z0 {}.", input.origin_z).unwrap();
    }
    if let Some(part) = part_top {
        write!(aria, " Part top Z {} mm.", length(part.max[2])).unwrap();
    }
    if let Some(grip) = grip {
        write!(aria, " Vise grip {} mm.", length(grip)).unwrap();
    }
    if let Some(z) = scene.lowest_side_cut {
        write!(aria, " Lowest side cut Z {} mm (grip limit).", length(z)).unwrap();
    }
    for (item, _) in &scene.fixtures {
        if let Some([low, high]) = item.mounted_z {
            write!(
                aria,
                " Fixture {} Z {}–{} mm.",
                item.id,
                compact(low),
                compact(high)
            )
            .unwrap();
        } else if let Some(height) = clamp_height(item) {
            write!(aria, " Clamp {} h{} mm.", item.id, compact(height)).unwrap();
        }
    }
    if !underneath.is_empty() {
        write!(aria, " {underneath}.").unwrap();
    }
    let mut svg = open_svg(150, &aria);
    defs(&mut svg, &id);
    if scene.parallels && flip_jaws.is_none() {
        let parallel_width = (stock.x.width() / 5.0).min(10.0);
        for end in [stock.x.min, stock.x.max - parallel_width] {
            let margin =
                if end == stock.x.min { 5.0 } else { -5.0 } * (stock.x.width() / 25.0).min(1.0);
            let parallel = Rect {
                x: Span::new(end + margin, end + margin + parallel_width),
                y: Span::new(stock.y.min - 7.0, stock.y.min),
            };
            view.rect(&mut svg, parallel, r##"fill="#fff" stroke="#3d444d""##);
        }
    }
    if input.stock.is_some_and(Bounds::valid) {
        view.rect(&mut svg, stock, STOCK_STYLE);
    }
    if let Some(part) = scene.part {
        view.rect(&mut svg, part.xz(), PART_STYLE);
    }
    if let Some((vise, jaws)) = scene.vise.zip(scene.jaws) {
        for (index, jaw) in jaws
            .iter()
            .take(if vise.axis == 'Y' { 2 } else { 1 })
            .enumerate()
        {
            let jaw = Rect {
                x: jaw.x,
                y: flip_jaws.map_or_else(
                    || Span::new(stock.y.min - BASE_BELOW_STOCK, jaw_top),
                    |jaws| jaws[index].xz().y,
                ),
            };
            view.rect(
                &mut svg,
                jaw,
                &format!(r#"{} opacity=".85""#, jaw_style(&id)),
            );
        }
    }
    if let Some(grip) = grip {
        label(
            &mut svg,
            392.0,
            view.y(jaw_top) + 8.0,
            &format!("grip {}", length(grip)),
            &format!(r#"{MONO} text-anchor="end""#),
        );
    }

    front_clamps(&mut svg, view, &scene.fixtures, stock.y.max);
    front_references(&mut svg, input, scene, part_top);
    if !underneath.is_empty() {
        label(
            &mut svg,
            190.0,
            146.0,
            &underneath,
            r#"text-anchor="middle""#,
        );
    }
    svg.push_str("</svg>");
    svg
}

fn front_sentence(parallels: bool, grip: Option<f64>, stock_height: f64) -> String {
    let mut words = Vec::new();
    if parallels {
        words.push("On parallels".to_string());
    }
    if let Some(grip) = grip {
        let stock = if parallels { "stock" } else { "Stock" };
        words.push(format!(
            "{stock} stands {} mm proud of the jaws",
            length(stock_height - grip)
        ));
    }
    words.join(" · ")
}

fn front_clamps(
    svg: &mut String,
    view: &Projection,
    fixtures: &[(&Fixture<'_>, Rect)],
    stock_top: f64,
) {
    let mut projected: Vec<(Rect, String)> = Vec::new();
    for (item, rect) in fixtures {
        if let Some(span) = item
            .mounted_z
            .map(|[low, high]| Span::new(low, high))
            .or_else(|| clamp_height(item).map(|height| Span::new(stock_top, stock_top + height)))
        {
            let clamp = Rect { x: rect.x, y: span };
            // Opposing clamps can occupy the same silhouette when looking along Y.
            if let Some((_, ids)) = projected.iter_mut().find(|(shape, _)| *shape == clamp) {
                write!(ids, "/{}", item.id).unwrap();
            } else {
                projected.push((clamp, item.id.to_string()));
            }
        }
    }
    for (clamp, ids) in projected {
        view.rect(svg, clamp, r##"fill="#c9ced4" stroke="#111418""##);
        label(
            svg,
            view.x(clamp.x.center()),
            view.y(clamp.y.max) - 3.0,
            &format!("{ids} h{}", compact(clamp.y.width())),
            &format!(r#"{MONO} {BOLD} text-anchor="middle""#),
        );
    }
}

fn front_references(
    svg: &mut String,
    input: &DiagramInput<'_>,
    scene: &Scene<'_>,
    part_top: Option<Bounds>,
) {
    let view = &scene.front;
    if input.origin_known {
        let y = view.y(0.0);
        line(svg, 20.0, y, 360.0, y, &format!(r#"stroke="{INK}""#));
        label(
            svg,
            20.0,
            y - 5.0,
            &format!("Z0 {}", input.origin_z),
            &format!("{MONO} {BOLD}"),
        );
    }
    if let Some(part) = part_top {
        let y = view.y(part.max[2]);
        line(
            svg,
            view.x(part.max[0]),
            y,
            360.0,
            y,
            r##"stroke="#6b737d" stroke-width=".8""##,
        );
    }
    if let Some(cut) = scene.lowest_side_cut {
        let y = view.y(cut);
        let label_y = if input.origin_known && (y - view.y(0.0)).abs() <= 20.0 {
            if y < 110.0 {
                y + 12.0
            } else {
                y - 36.0
            }
        } else {
            y - 5.0
        };
        line(
            svg,
            20.0,
            y,
            360.0,
            y,
            &format!(r#"stroke="{RED}" stroke-dasharray="4 3""#),
        );
        label(
            svg,
            20.0,
            label_y,
            &format!("lowest side cut Z {} (grip limit)", length(cut)),
            &format!(r#"{MONO} {LABEL_HALO} fill="{RED}""#),
        );
    }
    if let Some(part) = part_top {
        label(
            svg,
            396.0,
            view.y(part.max[2]) + 12.0,
            &format!("part top Z {}", length(part.max[2])),
            &format!(r#"{MONO} {LABEL_HALO} text-anchor="end""#),
        );
    }
}
