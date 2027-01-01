//! Layer › Copy SVG (#18300): an SVG text of the active layer, next to Copy CSS. The command
//! returns the text; the shell puts it on the clipboard as plain text. It changes nothing and adds
//! no history state.
//!
//! The `<svg>` element gives the layer's visible pixel bounds as its `width` and `height` in px:
//! a group's visible children together, a masked layer after its mask, a stroke or layer effects
//! included. Every coordinate is relative to the top-left of those bounds. What each layer becomes:
//! - a shape (or a fill layer with a vector mask): one `<path>` with `fill-rule="evenodd"`, its
//!   stroke, `fill-opacity` (the layer's Fill) and `opacity` when below 100 %, and its fill colour,
//!   with absolute path data of three decimals on a line of its own. A closed subpath starts at
//!   its topmost anchor (the leftmost of a tie) and runs clockwise, so a rectangle starts at its
//!   top-left and an ellipse at its top centre. A pixel mask leaves the path whole: only the
//!   bounds shrink;
//! - a type layer: a `<text>` at its first baseline with its font and size, the run colour on a
//!   `<tspan>`; paragraph type has a `<tspan>` per line;
//! - a pixel layer or the Background: an `<image>` at its bounds whose PNG data URI is empty;
//! - a group: its visible children, bottom first, each as its own element, with no wrapper.
//!   Smart objects and adjustment layers inside it write nothing (smart objects still count
//!   towards the bounds). A group's own Drop Shadow (not measured) wraps them in one `<g>`;
//! - a Drop Shadow: a `<filter>` in `<defs>` (offset, blur, flood, opacity, merge) and the element
//!   inside a `<g>` that uses it.
//!
//! Not measured, and written as the closest plain SVG: gradient and pattern fills (their first
//! colour), the alpha of a fill or stroke colour and a stroke's own opacity (`fill-opacity` and
//! `stroke-opacity`; a stroke at 0 % is left out), effects other than Drop Shadow, several styles
//! in one type layer (the first run's), vertical or warped type (as horizontal), open paths and
//! several subpaths (as they are), artboards and frames (as groups), clipping masks (as plain
//! layers), a group's own opacity and a smart object selected on its own (as an `<image>`).

use std::fmt::Write as _;
use std::sync::PoisonError;

use photocraft_doc::text::{Orientation, TextDirection, TextShape};
use photocraft_doc::{Document, Effect, Fill, Layer, LayerContent, LayerId, LineCap, LineJoin, Path, ShapeStroke, Subpath, TextLayer};
use photocraft_geom::{Point, Rect};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::{EngineError, Result, Session};

pub const ID: &str = "layer.copySvg";

fn bad(message: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: ID.into(), msg: message.into() }
}

/// Deepest group nesting followed; deeper layers are left out rather than recursing without end.
const MAX_DEPTH: usize = 256;

/// Rows rendered at a time while measuring a masked layer or one with effects, so a large layer
/// never needs its whole rectangle in memory.
const BAND_ROWS: i32 = 64;

/// The alpha below which a rendered pixel shows nothing in 8 bits.
const VISIBLE_ALPHA: f32 = 0.5 / 255.0;

/// Enabled exactly when Copy CSS is (#18301).
fn enabled(s: &Session) -> std::result::Result<(), String> {
    crate::layer_css_cmds::enabled(s)
}

/// A number as path data and filter values write it: always three decimals, rounded (60 is
/// `60.000`), and never `-0.000`.
pub fn fixed(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let s = format!("{v:.3}");
    if s == "-0.000" { "0.000".into() } else { s }
}

/// A length in px with at most three decimals and no trailing zeros (`24px`, `1.875px`).
fn px(v: f64) -> String {
    let s = fixed(v);
    format!("{}px", s.trim_end_matches('0').trim_end_matches('.'))
}

/// An opacity as an 8-bit value over 255, three decimals: 50 % is `0.502`, 70 % is `0.702`. A whole
/// percent lands half-way between two bytes as often as not, and rounds up; the nudge keeps 70 %,
/// stored as 0.69999999, at 179.
pub fn opacity(v: f32) -> String {
    let byte = (f64::from(v).clamp(0.0, 1.0) * 255.0 + 1e-3).round();
    fixed(byte / 255.0)
}

fn bytes(c: &photocraft_color::Color) -> [u8; 3] {
    c.to_rgb().map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn rgb(c: &photocraft_color::Color) -> String {
    let [r, g, b] = bytes(c);
    format!("rgb({r}, {g}, {b})")
}

fn hex(c: &photocraft_color::Color) -> String {
    let [r, g, b] = bytes(c);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// The one colour of a fill: a solid's, a gradient's first stop; a pattern has none.
fn paint_color(fill: &Fill) -> Option<photocraft_color::Color> {
    match fill {
        Fill::Solid(c) => Some(*c),
        Fill::Gradient { stops, .. } => stops.first().map(|(_, c)| *c),
        Fill::Pattern { .. } => None,
    }
}

/// `s` for an attribute value or element text: markup characters as entities, a space as
/// `&#32;` in text, and characters XML can't hold left out.
fn escape(s: &str, text: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if !text => out.push_str("&quot;"),
            ' ' if text => out.push_str("&#32;"),
            '\t' => out.push_str("&#9;"),
            '\u{0}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}' => {}
            _ => out.push(c),
        }
    }
    out
}

/// Where `l` shows anything in the document: its pixels' bounds, after its masks and with its
/// stroke and effects, on the canvas. A group's are its visible children's.
pub fn visible_bounds(doc: &Document, l: &Layer) -> Rect {
    shown_bounds(doc, l, 0)
}

fn shown_bounds(doc: &Document, l: &Layer, depth: usize) -> Rect {
    let canvas = doc.bounds();
    // A filter layer draws nothing in SVG (masked or not), so it adds nothing to its group's box.
    if matches!(l.content, LayerContent::Filter(_)) {
        return Rect::EMPTY;
    }
    let masked = l.mask.as_ref().is_some_and(|m| m.enabled) || l.vector_mask.as_ref().is_some_and(|m| m.enabled);
    // A shape's own bounds are its outline grown by a whole stroke width, more than a stroke shows.
    let shape = matches!(l.content, LayerContent::Shape(_));
    if masked || shape || photocraft_compose::effects::has_effects(l) || l.frame.is_some() {
        return rendered_bounds(doc, l);
    }
    match &l.content {
        LayerContent::Group(g) if g.artboard.is_none() => {
            if depth >= MAX_DEPTH {
                return Rect::EMPTY;
            }
            g.children.iter().filter(|c| c.visible).map(|c| shown_bounds(doc, c, depth + 1)).fold(Rect::EMPTY, union)
        }
        // A clear pixel shows nothing whatever colour it keeps (an imported PNG keeps one).
        LayerContent::Raster(surface) => surface.covered_bounds().intersect(&canvas),
        _ => photocraft_compose::layer_bounds(l, canvas).intersect(&canvas),
    }
}

fn union(a: Rect, b: Rect) -> Rect {
    if a.is_empty() {
        b
    } else if b.is_empty() {
        a
    } else {
        a.union(&b)
    }
}

/// The pixels of `l` that render with some alpha, the layer shown at full opacity. Rendered in
/// bands over where its composite can reach.
fn rendered_bounds(doc: &Document, l: &Layer) -> Rect {
    let canvas = doc.bounds();
    let mut shown = l.clone();
    shown.visible = true;
    shown.opacity = 1.0;
    // Measured as written: without the filter layers the SVG leaves out (a Minimum filter would
    // shrink the pixels and crop the shapes written whole).
    drop_filters(&mut shown, 0);
    let area = photocraft_compose::composite_bounds(&shown, canvas).unwrap_or(canvas).intersect(&canvas);
    let mut out = Rect::EMPTY;
    let mut y = area.y0;
    while y < area.y1 {
        let band = Rect::new(area.x0, y, area.x1, y.saturating_add(BAND_ROWS).min(area.y1));
        let buf = photocraft_compose::render_layer_in(doc, &shown, band);
        if buf.rect.is_empty() {
            // Too large to render: the whole band counts.
            out = union(out, band);
        } else {
            let w = buf.rect.width() as usize;
            for (i, p) in buf.px.iter().enumerate() {
                if p[3] > VISIBLE_ALPHA {
                    let (x, y) = (buf.rect.x0 + (i % w) as i32, buf.rect.y0 + (i / w) as i32);
                    out = union(out, Rect::new(x, y, x + 1, y + 1));
                }
            }
        }
        y = band.y1;
    }
    out
}

/// Take the filter layers out of `l`'s groups, to `MAX_DEPTH`. The layers clipped to a filter
/// layer taken out are released: the SVG writes them whole, so they must not clip to the layer
/// below instead.
fn drop_filters(l: &mut Layer, depth: usize) {
    if depth >= MAX_DEPTH {
        return;
    }
    if let Some(children) = l.children_mut() {
        let mut base_is_filter = false;
        for c in children.iter_mut() {
            if !c.clipped {
                base_is_filter = matches!(c.content, LayerContent::Filter(_));
            } else if base_is_filter {
                c.clipped = false;
            }
        }
        children.retain(|c| !matches!(c.content, LayerContent::Filter(_)));
        for c in children {
            drop_filters(c, depth + 1);
        }
    }
}

/// The names of the visible filter layers in `l` (itself included) that the SVG leaves out.
fn filters_left_out(l: &Layer, depth: usize, out: &mut Vec<String>) {
    if (depth > 0 && !l.visible) || depth >= MAX_DEPTH {
        return;
    }
    if matches!(l.content, LayerContent::Filter(_)) {
        out.push(l.name.clone());
    }
    for c in l.children().unwrap_or_default() {
        filters_left_out(c, depth + 1, out);
    }
}

/// `sub` starting at its topmost anchor (the leftmost of a tie) and running clockwise on screen,
/// when it is closed; an open subpath keeps its order.
fn normalized(sub: &Subpath) -> Vec<photocraft_doc::Knot> {
    let mut knots = sub.knots.clone();
    if !sub.closed || knots.len() < 2 {
        return knots;
    }
    // y down: a positive shoelace sum is clockwise on screen.
    let n = knots.len();
    let area: f64 = (0..n)
        .map(|i| {
            let (a, b) = (knots[i].anchor, knots[(i + 1) % n].anchor);
            a.x * b.y - b.x * a.y
        })
        .sum();
    if area < 0.0 {
        knots.reverse();
        for k in &mut knots {
            std::mem::swap(&mut k.in_ctrl, &mut k.out_ctrl);
        }
    }
    const TIE: f64 = 1e-6;
    let first = (0..n)
        .min_by(|&i, &j| {
            let (a, b) = (knots[i].anchor, knots[j].anchor);
            if (a.y - b.y).abs() > TIE { a.y.total_cmp(&b.y) } else { a.x.total_cmp(&b.x) }
        })
        .unwrap_or(0);
    knots.rotate_left(first);
    knots
}

/// Absolute path data of `path` moved by `-origin`: M, then L for a straight segment and C for a
/// curve, and Z after a closed subpath's segment back to its start.
fn path_data(path: &Path, origin: Point) -> String {
    let at = |p: Point| format!("{},{}", fixed(p.x - origin.x), fixed(p.y - origin.y));
    let same = |a: Point, b: Point| (a.x - b.x).abs() < 1e-9 && (a.y - b.y).abs() < 1e-9;
    let mut d = Vec::new();
    for sub in &path.subpaths {
        let knots = normalized(sub);
        let Some(start) = knots.first() else { continue };
        d.push(format!("M{}", at(start.anchor)));
        let n = knots.len();
        let count = if sub.closed { n } else { n - 1 };
        for i in 0..count {
            let (a, b) = (&knots[i], &knots[(i + 1) % n]);
            if same(a.out_ctrl, a.anchor) && same(b.in_ctrl, b.anchor) {
                d.push(format!("L{}", at(b.anchor)));
            } else {
                d.push(format!("C{} {} {}", at(a.out_ctrl), at(b.in_ctrl), at(b.anchor)));
            }
        }
        if sub.closed {
            d.push("Z".into());
        }
    }
    d.join(" ")
}

/// The SVG of one layer, built element by element.
struct Writer<'a> {
    doc: &'a Document,
    /// The top-left of the copied layer's bounds, which every coordinate is relative to.
    origin: Point,
    out: String,
    /// Drop Shadow filters written so far, for their ids.
    filters: usize,
}

impl Writer<'_> {
    fn line(&mut self, s: &str) {
        self.out.push_str(s);
        self.out.push('\n');
    }

    /// The element of `l`; `nested` for a layer inside the copied group, where hidden layers and
    /// smart objects write nothing.
    fn layer(&mut self, l: &Layer, nested: bool, depth: usize) {
        if nested && (!l.visible || matches!(l.content, LayerContent::Smart(_))) {
            return;
        }
        let shadow = photocraft_compose::effects::has_effects(l)
            .then(|| {
                l.effects.items.iter().find_map(|e| match e {
                    Effect::DropShadow(s) if s.common.enabled => Some(s),
                    _ => None,
                })
            })
            .flatten();
        let mut element = String::new();
        if let Some(children) = l.children()
            && depth < MAX_DEPTH
        {
            // The children's elements, each on its own; only a group's own Drop Shadow wraps them.
            let before = std::mem::take(&mut self.out);
            for c in children {
                self.layer(c, true, depth + 1);
            }
            element = std::mem::replace(&mut self.out, before);
        }
        match &l.content {
            LayerContent::Shape(sh) => self.path(&mut element, l, &sh.path, sh.fill.as_ref(), sh.stroke.as_ref()),
            LayerContent::Fill(f) => {
                if let Some(mask) = &l.vector_mask {
                    self.path(&mut element, l, &mask.path, Some(f), None);
                }
            }
            LayerContent::Text(t) => self.text(&mut element, l, t),
            LayerContent::Raster(_) | LayerContent::Smart(_) => self.image(&mut element, l),
            // An SVG holds no adjustment or filter layer: they draw nothing of their own.
            LayerContent::Adjustment(_) | LayerContent::Filter(_) | LayerContent::Group(_) => {}
        }
        if element.is_empty() {
            return;
        }
        match shadow {
            Some(s) => {
                let id = format!("Filter_{}", self.filters);
                self.filters += 1;
                let angle = if s.use_global_light { self.doc.global_light.angle } else { s.angle };
                // As the canvas offsets a shadow: away from the light, by whole pixels.
                let a = f64::from(angle).to_radians();
                let distance = f64::from(s.distance);
                let (dx, dy) = ((-a.cos() * distance).round(), (a.sin() * distance).round());
                // The canvas blurs a shadow with two box passes of the size; a Gaussian of the
                // same variance stands in for them.
                let size = f64::from(s.size);
                let deviation = ((size * size - 1.0) / 6.0).max(0.0).sqrt();
                self.line("<defs>");
                self.line(&format!("<filter id=\"{id}\" filterUnits=\"userSpaceOnUse\">"));
                self.line(&format!("<feOffset in=\"SourceAlpha\" dx=\"{}\" dy=\"{}\" result=\"offset\"/>", fixed(dx), fixed(dy)));
                self.line(&format!("<feGaussianBlur in=\"offset\" stdDeviation=\"{}\" result=\"blur\"/>", fixed(deviation)));
                self.line(&format!("<feFlood flood-color=\"{}\" result=\"flood\"/>", rgb(&s.color)));
                self.line("<feComposite in=\"flood\" in2=\"blur\" operator=\"in\" result=\"color\"/>");
                self.line("<feComponentTransfer in=\"color\" result=\"shadow\">");
                self.line(&format!("<feFuncA type=\"linear\" slope=\"{}\"/>", opacity(s.common.opacity)));
                self.line("</feComponentTransfer>");
                self.line("<feMerge>");
                self.line("<feMergeNode in=\"shadow\"/>");
                self.line("<feMergeNode in=\"SourceGraphic\"/>");
                self.line("</feMerge>");
                self.line("</filter>");
                self.line("</defs>");
                self.line(&format!("<g filter=\"url(#{id})\">"));
                self.out.push_str(&element);
                self.line("</g>");
            }
            None => self.out.push_str(&element),
        }
    }

    fn path(&self, out: &mut String, l: &Layer, path: &Path, fill: Option<&Fill>, stroke: Option<&ShapeStroke>) {
        let mut attrs = vec![("fill-rule", "evenodd".to_string())];
        // A stroke at 0 % draws nothing, as on the canvas.
        if let Some(s) = stroke.filter(|s| s.width > 0.0 && s.opacity > 0.0) {
            let paint = paint_color(&s.paint);
            let color = paint.map_or_else(|| "none".into(), |c| rgb(&c));
            let cap = match s.cap {
                LineCap::Butt => "butt",
                LineCap::Round => "round",
                LineCap::Square => "square",
            };
            let join = match s.join {
                LineJoin::Miter => "miter",
                LineJoin::Round => "round",
                LineJoin::Bevel => "bevel",
            };
            attrs.push(("stroke", color));
            attrs.push(("stroke-width", px(f64::from(s.width))));
            attrs.push(("stroke-linecap", cap.into()));
            attrs.push(("stroke-linejoin", join.into()));
            // Not measured: the stroke's own opacity and its colour's alpha.
            let stroke_alpha = s.opacity * paint.map_or(1.0, |c| c.alpha);
            if stroke_alpha < 1.0 {
                attrs.push(("stroke-opacity", opacity(stroke_alpha)));
            }
        }
        let paint = fill.and_then(paint_color);
        // The layer's Fill, and (not measured) the fill colour's own alpha, which apply to the fill alone.
        let fill_alpha = l.fill_opacity * paint.map_or(1.0, |c| c.alpha);
        if fill_alpha < 1.0 {
            attrs.push(("fill-opacity", opacity(fill_alpha)));
        }
        if l.opacity < 1.0 {
            attrs.push(("opacity", opacity(l.opacity)));
        }
        attrs.push(("fill", paint.map_or_else(|| "none".into(), |c| rgb(&c))));
        let attrs: Vec<String> = attrs.into_iter().map(|(k, v)| format!("{k}=\"{v}\"")).collect();
        let _ = writeln!(out, "<path {}", attrs.join(" "));
        let _ = writeln!(out, "d=\"{}\"/>", path_data(path, self.origin));
    }

    fn image(&self, out: &mut String, l: &Layer) {
        let b = visible_bounds(self.doc, l);
        if b.is_empty() {
            return;
        }
        let x = f64::from(b.x0) - self.origin.x;
        let y = f64::from(b.y0) - self.origin.y;
        let fade = if l.opacity < 1.0 { format!(" opacity=\"{}\"", opacity(l.opacity)) } else { String::new() };
        let _ = writeln!(
            out,
            "<image x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\"{fade} xlink:href=\"data:image/png;base64,\"/>",
            px(x),
            px(y),
            px(f64::from(b.width())),
            px(f64::from(b.height()))
        );
    }

    fn text(&self, out: &mut String, l: &Layer, t: &TextLayer) {
        let markers = paragraph_markers(t);
        if t.text.is_empty() && markers.iter().all(Option::is_none) {
            return;
        }
        let dpi = self.doc.resolution_dpi.max(1.0);
        let style = t.runs.first().map(|r| &r.style);
        let size_pt = style.map_or(t.size_pt, |s| s.size_pt);
        let family = style.map(|s| s.font_family.as_str()).filter(|f| !f.is_empty()).unwrap_or(&t.font_family);
        let color = style.map_or(t.color, |s| s.color);
        let paragraph = matches!(t.shape, TextShape::Box { .. });
        let layout = photocraft_text::shared().lock().unwrap_or_else(PoisonError::into_inner).layout(t, dpi);
        let with_marker = |marker: Option<&str>, text: &str, rtl: bool| -> String {
            let trimmed = if paragraph { text.trim_end_matches([' ', '\r', '\n']) } else { text.trim_end_matches(['\r', '\n']) };
            let line = match (marker, trimmed.is_empty()) {
                (Some(m), true) => m.to_string(),
                (Some(m), false) => format!("{m} {trimmed}"),
                (None, _) => trimmed.to_string(),
            };
            if rtl && marker.is_some() { format!("\u{202B}{line}\u{202C}") } else { line }
        };
        let mut prev_paragraph = None;
        let lines: Vec<(String, Point)> = if layout.lines.is_empty() {
            if paragraph {
                photocraft_text::layout::split_paragraphs(&t.text)
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, range)| {
                        let text = t.text.get(range)?;
                        let marker = markers.get(i).and_then(Option::as_deref);
                        Some((with_marker(marker, text, paragraph_is_rtl(t, i)), t.transform.apply(Point::new(0.0, 0.0))))
                    })
                    .collect()
            } else {
                let marker = markers.first().and_then(Option::as_deref);
                vec![(with_marker(marker, &t.text, paragraph_is_rtl(t, 0)), t.transform.apply(Point::new(0.0, 0.0)))]
            }
        } else {
            layout
                .lines
                .iter()
                .filter_map(|line| {
                    let text = t.text.get(line.range.clone())?;
                    let first_in_para = prev_paragraph.replace(line.paragraph) != Some(line.paragraph);
                    let marker = first_in_para.then(|| markers.get(line.paragraph).and_then(Option::as_deref)).flatten();
                    Some((
                        with_marker(marker, text, paragraph_is_rtl(t, line.paragraph)),
                        t.transform.apply(Point::new(f64::from(line.x0), f64::from(line.baseline))),
                    ))
                })
                .collect()
        };
        let Some((_, first)) = lines.first() else { return };
        let fade = if l.opacity < 1.0 { format!(" opacity=\"{}\"", opacity(l.opacity)) } else { String::new() };
        let _ = write!(
            out,
            "<text kerning=\"auto\" font-family=\"{}\" font-size=\"{}\" x=\"{}\" y=\"{}\"{fade} fill=\"#000000\">",
            escape(family, false),
            px(f64::from(size_pt) * f64::from(dpi) / 72.0),
            px(first.x - self.origin.x),
            px(first.y - self.origin.y)
        );
        // The left edge of the type's own pixels, without its effects (a shadow cast left would move the lines): 0 for
        // type copied on its own, its offset inside a group.
        let own = t.cache.as_ref().map(photocraft_raster::Surface::covered_bounds).filter(|b| !b.is_empty());
        let left = if paragraph { px(f64::from(own.unwrap_or_else(|| visible_bounds(self.doc, l)).x0) - self.origin.x) } else { String::new() };
        for (i, (text, at)) in lines.iter().enumerate() {
            let placed = match i {
                0 => String::new(),
                // Paragraph type starts each next line at its bounds' left edge, a line lower.
                _ if paragraph => format!(" x=\"{left}\" dy=\"1.2em\""),
                _ => format!(" x=\"{}\" y=\"{}\"", px(at.x - self.origin.x), px(at.y - self.origin.y)),
            };
            let _ = write!(out, "<tspan{placed} fill=\"{}\">{}</tspan>", hex(&color), escape(text, true));
        }
        out.push_str("</text>\n");
    }
}

fn paragraph_is_rtl(t: &TextLayer, paragraph: usize) -> bool {
    let ranges = photocraft_text::layout::split_paragraphs(&t.text);
    let Some(range) = ranges.get(paragraph) else { return false };
    let paragraphs = t.paragraph_runs();
    let run_ends: Vec<usize> = paragraphs
        .iter()
        .scan(0usize, |end, run| {
            *end = end.saturating_add(run.len);
            Some(*end)
        })
        .collect();
    let run = run_ends.partition_point(|&end| end <= range.start).min(paragraphs.len().saturating_sub(1));
    match paragraphs.get(run).map(|p| p.style.direction).unwrap_or_default() {
        TextDirection::Ltr => false,
        TextDirection::Rtl => true,
        TextDirection::Auto => t.orientation == Orientation::Horizontal && photocraft_text::starts_rtl(t.text.get(range.clone()).unwrap_or_default()),
    }
}

/// List marker string for each laid-out paragraph of `t` (stripped of control/line-break characters as layout does).
fn paragraph_markers(t: &TextLayer) -> Vec<Option<String>> {
    let paras = t.paragraph_runs();
    let run_ends: Vec<usize> = paras
        .iter()
        .scan(0usize, |end, run| {
            *end = end.saturating_add(run.len);
            Some(*end)
        })
        .collect();
    let last_run = paras.len().saturating_sub(1);
    let pranges = photocraft_text::layout::split_paragraphs(&t.text);
    let pstyles: Vec<&photocraft_doc::text::ParagraphStyle> =
        pranges.iter().map(|r| &paras[run_ends.partition_point(|&end| end <= r.start).min(last_run)].style).collect();
    let numbers = photocraft_doc::text::list_numbers(&pstyles);
    pstyles
        .into_iter()
        .zip(numbers)
        .map(|(ps, n)| {
            ps.list.as_ref().and_then(|list| {
                let marker: String = list.marker_text(n).chars().filter(|c| !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')).collect();
                (!marker.is_empty()).then_some(marker)
            })
        })
        .collect()
}

/// The SVG Copy SVG writes for `l` in `doc`: LF line endings and no newline after `</svg>`.
pub fn svg(doc: &Document, l: &Layer) -> String {
    let bounds = visible_bounds(doc, l);
    let origin = if bounds.is_empty() { Point::new(0.0, 0.0) } else { Point::new(f64::from(bounds.x0), f64::from(bounds.y0)) };
    let mut w = Writer { doc, origin, out: String::new(), filters: 0 };
    w.line(&format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" xmlns:xlink=\"http://www.w3.org/1999/xlink\" width=\"{}px\" height=\"{}px\">",
        bounds.width(),
        bounds.height()
    ));
    w.layer(l, false, 0);
    w.out.push_str("</svg>");
    w.out
}

fn copy_svg(s: &mut Session, p: &Value) -> Result<Value> {
    let p = p.as_object().ok_or_else(|| bad("expected an object"))?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let id = match p.get("layer") {
        None | Some(Value::Null) => match st.selected_layers() {
            [id] => *id,
            [] => return Err(bad("no layer selected")),
            _ => return Err(bad("more than one layer is selected")),
        },
        Some(v) => LayerId(v.as_u64().ok_or_else(|| bad("`layer` must be an unsigned integer"))?),
    };
    let layer = st.doc.layer(id).ok_or(EngineError::NoLayer(id))?;
    // SVG has no filter layer: the copy leaves each one out and says so.
    let mut left_out = Vec::new();
    filters_left_out(layer, 0, &mut left_out);
    let warnings: Vec<String> = left_out.iter().map(|n| format!("layer \"{n}\": filter layers are not written in SVG; it was left out")).collect();
    Ok(json!({"svg": svg(&st.doc, layer), "warnings": warnings}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: ID,
        label: "Copy SVG",
        menu: &["Layer"],
        shortcut: None,
        params: r#"{"layer":id?} (no layer: the selected layer) → {"svg": text, "warnings": [text]} (each filter layer left out); the app puts the text on the clipboard"#,
        enabled,
        run: copy_svg,
        journal: false,
    }]
}

#[cfg(test)]
#[path = "layer_copy_svg_tests.rs"]
mod tests;
