//! `document.checkLayout`: what is wrong with the layout of the active document (#33212), for
//! agents and scripts that otherwise write their own overlap, bounds and contrast checks. It reads
//! what is drawn, not the numbers a script asked for, and changes nothing. Kinds, severities and
//! wording follow the suite's `design.audit` where the rule is the same.
//!
//! Deliberate cases stay out of the list: pictures and shapes may bleed off the canvas (only one
//! that is wholly outside is reported), a second text layer with the same words is a hand-made
//! shadow, and one big word that runs off the edge is decoration, reported once as a low note (a
//! line of Chinese or Japanese has no spaces to count words by, so it is never one word).

use std::collections::{BTreeSet, HashSet};

use photocraft_doc::{Document, Layer, LayerContent, LayerId, TextLayer};
use photocraft_geom::Rect;
use photocraft_text::{TextEngine, TextLayout};
use serde_json::{Value, json};

use crate::color_cmds::ColorExt;
use crate::commands::CommandSpec;
use crate::type_cmds::cut_text;
use crate::{EngineError, Result, Session};

mod contrast;
mod overlap;
mod shown;

const ID: &str = "document.checkLayout";
/// The `kind` in `unchecked` of a layer `layers` names that does not show: none of its checks ran.
const HIDDEN: &str = "all";

/// Pixels an edge may be passed by: anti-aliasing, not a mistake.
const EDGE_SLACK: i32 = 1;
/// A word at least this share of the shorter side of its canvas or artboard is decoration when it
/// runs off the edge.
const DECORATIVE_SHARE: f64 = 0.2;
/// Characters a message quotes.
const QUOTED: usize = 12;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    fn id(self) -> &'static str {
        match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        }
    }
}

/// What a layer has to stay inside: the canvas, or the artboard that clips it.
#[derive(Clone)]
struct Frame {
    board: Option<LayerId>,
    label: String,
    rect: Rect,
}

/// A visible layer with what its groups mean for it.
struct Seen<'a> {
    layer: &'a Layer,
    frame: Frame,
    /// The layer's opacity and fill opacity times those of its groups.
    opacity: f32,
    /// A group around it is already reported as outside.
    reported: bool,
    /// Named by `layers`, itself or through a group.
    asked: bool,
}

/// A type layer that draws something.
struct Text<'a> {
    seen: &'a Seen<'a>,
    text: &'a TextLayer,
    /// Where its letters are, off the canvas too.
    ink: Rect,
    /// The smallest type size, in document pixels.
    size: f64,
    large: bool,
    decorative: bool,
}

#[derive(Default)]
struct Report {
    findings: Vec<(Severity, Value)>,
    unchecked: Vec<Value>,
}

impl Report {
    fn find(&mut self, severity: Severity, kind: &str, layer: &Layer, message: String, numbers: Value) {
        let mut row = json!({"kind": kind, "severity": severity.id(), "layer": layer.id.0, "name": layer.name, "message": message});
        if let (Some(row), Value::Object(numbers)) = (row.as_object_mut(), numbers) {
            row.extend(numbers);
        }
        self.findings.push((severity, row));
    }

    fn skip(&mut self, kind: &str, layer: &Layer, reason: impl Into<String>) {
        self.unchecked.push(json!({"kind": kind, "layer": layer.id.0, "name": layer.name, "reason": reason.into()}));
    }
}

fn xywh(r: Rect) -> [i64; 4] {
    [i64::from(r.x0), i64::from(r.y0), i64::from(r.width()), i64::from(r.height())]
}

/// The visible layers, topmost first, and the layers `asked` names that do not show, with why.
fn visible<'a>(doc: &'a Document, asked: Option<&HashSet<LayerId>>) -> (Vec<Seen<'a>>, Vec<(&'a Layer, &'static str)>) {
    struct Level {
        hidden: bool,
        frame: Frame,
        opacity: f32,
        reported: bool,
        asked: bool,
    }
    let canvas = Frame { board: None, label: "the canvas".into(), rect: doc.bounds() };
    let mut around: Vec<Level> = vec![Level { hidden: false, frame: canvas, opacity: 1.0, reported: false, asked: asked.is_none() }];
    // Whether the last layer that is not clipped shows, at each depth: a clipped one shows only with it.
    let mut bases: Vec<bool> = Vec::new();
    let (mut out, mut unseen) = (Vec::new(), Vec::new());
    for (_, depth, layer) in doc.walk() {
        around.truncate(depth + 1);
        bases.truncate(depth + 1);
        bases.resize(depth + 1, true);
        let Some(parent) = around.last() else { continue };
        let mut hidden = parent.hidden || !layer.visible || layer.opacity <= 0.0;
        let base_hidden = layer.clipped && !bases[depth];
        if layer.clipped {
            hidden |= base_hidden;
        } else {
            bases[depth] = !hidden;
        }
        if hidden && asked.is_some_and(|ids| ids.contains(&layer.id)) {
            let reason = if parent.hidden {
                "a group around the layer is hidden, so none of it shows"
            } else if !layer.visible {
                "the layer is hidden, so none of it shows"
            } else if layer.opacity <= 0.0 {
                "the layer's opacity is 0%, so none of it shows"
            } else {
                "the layer it is clipped to is hidden, so none of it shows"
            };
            unseen.push((layer, reason));
        }
        let frame = match &layer.content {
            LayerContent::Group(g) if g.artboard.is_some() => {
                let rect = g.artboard.as_ref().map_or(Rect::EMPTY, |a| a.rect);
                Frame { board: Some(layer.id), label: format!("the artboard {:?}", layer.name), rect }
            }
            _ => parent.frame.clone(),
        };
        let opacity = parent.opacity * layer.opacity * layer.fill_opacity;
        let asked = parent.asked || asked.is_some_and(|ids| ids.contains(&layer.id));
        let mut reported = parent.reported;
        if !hidden {
            out.push(Seen { layer, frame: frame.clone(), opacity, reported, asked });
            reported |= asked && wholly_outside(layer, &frame).is_some();
        }
        around.push(Level { hidden, frame, opacity, reported, asked });
    }
    out.reverse();
    unseen.reverse();
    (out, unseen)
}

/// Where `layer` draws, when that is known and all of it is outside `frame`.
fn wholly_outside(layer: &Layer, frame: &Frame) -> Option<Rect> {
    let drawn = extent(layer)?;
    (!drawn.is_empty() && drawn.intersect(&frame.rect).is_empty()).then_some(drawn)
}

/// Where `layer` draws, off the canvas too. `None` for a layer without an extent of its own: a
/// fill, an adjustment, an artboard, a shape that shows everywhere, a group holding one of these.
fn extent(layer: &Layer) -> Option<Rect> {
    match &layer.content {
        LayerContent::Group(g) if g.artboard.is_none() => {
            let shown = || g.children.iter().filter(|c| c.visible);
            shown().map(extent).try_fold(Rect::EMPTY, |all, child| Some(all.union(&child?)))
        }
        LayerContent::Group(_) | LayerContent::Fill(_) | LayerContent::Adjustment(_) | LayerContent::Filter(_) => None,
        // The rendered shape is clipped to the canvas, its geometry is not.
        LayerContent::Shape(sh) if sh.path.inverted || sh.density < 1.0 => None,
        LayerContent::Shape(sh) => photocraft_compose::shape_bounds(sh),
        LayerContent::Raster(_) | LayerContent::Text(_) | LayerContent::Smart(_) => layer.surface().map(photocraft_compose::bounds::content_bounds),
    }
}

/// How far `r` passes each edge of `inside`, for the edges it passes by more than `slack`.
fn past(r: Rect, inside: Rect, slack: i32) -> Vec<(&'static str, i64)> {
    let d = |a: i32, b: i32| i64::from(a) - i64::from(b);
    [("left", d(inside.x0, r.x0)), ("top", d(inside.y0, r.y0)), ("right", d(r.x1, inside.x1)), ("bottom", d(r.y1, inside.y1))]
        .into_iter()
        .filter(|(_, by)| *by > i64::from(slack))
        .collect()
}

fn sides(past: &[(&'static str, i64)]) -> (String, Value) {
    let said: Vec<String> = past.iter().map(|(side, by)| format!("{by}px past the {side}")).collect();
    let map: serde_json::Map<String, Value> = past.iter().map(|(side, by)| ((*side).to_owned(), json!(by))).collect();
    (said.join(", "), Value::Object(map))
}

fn draws_nothing(cluster: &str) -> bool {
    cluster
        .chars()
        .all(|c| c.is_whitespace() || c.is_control() || matches!(c, '\u{AD}' | '\u{200B}'..='\u{200F}' | '\u{2060}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'))
}

/// Whether `text` is one word: no space in it, and not a line of a script that is written without
/// spaces between words (Chinese, Japanese, Thai and the like), where no space says nothing.
fn one_word(text: &str) -> bool {
    let text = text.trim();
    let unspaced = |c: char| {
        matches!(c,
            '\u{0E00}'..='\u{0EFF}' // Thai, Lao
            | '\u{1000}'..='\u{109F}' // Myanmar
            | '\u{1780}'..='\u{17FF}' // Khmer
            | '\u{3040}'..='\u{30FF}' // Hiragana, Katakana
            | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' | '\u{20000}'..='\u{3FFFF}' // Han
            | '\u{FF66}'..='\u{FF9F}') // half-width Katakana
    };
    !text.contains(char::is_whitespace) && (text.chars().count() <= 1 || !text.chars().any(unspaced))
}

/// The smallest size of the letters `laid` draws, in document pixels, and whether all of them are
/// large text for WCAG: 24 px, or 18.66 px bold, and 18 pt, or 14 pt bold, in print as well.
fn type_size(t: &TextLayer, laid: &TextLayout, dpi: f32) -> (f64, bool) {
    let scale = t.transform.determinant().abs().sqrt();
    let drawn: BTreeSet<usize> = laid
        .glyphs
        .iter()
        .zip(&laid.glyph_ranges)
        .filter(|(_, range)| t.text.get((*range).clone()).is_some_and(|s| !draws_nothing(s)))
        .map(|(glyph, _)| glyph.style as usize)
        .collect();
    let (mut smallest, mut large) = (f64::INFINITY, true);
    for style in drawn.into_iter().filter_map(|i| laid.styles.get(i)) {
        let px = f64::from(style.size_pt) * f64::from(laid.px_per_pt) * scale;
        let pt = px * 72.0 / f64::from(dpi.max(1.0));
        let bold = style.weight >= 700;
        large &= (px >= 24.0 && pt >= 18.0) || (bold && px >= 18.66 && pt >= 14.0);
        smallest = smallest.min(px);
    }
    if smallest.is_finite() { (smallest, large) } else { (0.0, false) }
}

/// Fonts that are not installed, and characters the chosen font lacks.
fn check_fonts(engine: &mut TextEngine, layer: &Layer, t: &TextLayer, laid: &TextLayout, out: &mut Report) {
    let mut missing: Vec<String> = Vec::new();
    for run in t.char_runs() {
        if let Some(font) = crate::type_extra_cmds::missing_font_name(&mut engine.fonts, &run.style)
            && !missing.contains(&font)
        {
            missing.push(font);
        }
    }
    for font in missing {
        out.find(Severity::Medium, "type.missing-font", layer, format!("The font {font:?} is not installed, so another font is drawn"), json!({"font": font}));
    }
    let mut tried: HashSet<(usize, &str)> = HashSet::new();
    let (mut replaced, mut fonts, mut boxes) = (Vec::new(), BTreeSet::new(), Vec::new());
    for cluster in &laid.clusters {
        let Some(chars) = t.text.get(cluster.range.clone()).filter(|s| !draws_nothing(s)) else { continue };
        let run = laid.run_starts.partition_point(|start| *start <= cluster.range.start).saturating_sub(1);
        let Some(style) = laid.styles.get(run) else { continue };
        if tried.insert((run, chars))
            && let Some(font) = engine.fonts.typing_fallback(style, chars)
        {
            if !replaced.contains(&chars) {
                replaced.push(chars);
            }
            fonts.insert(font);
        }
    }
    // Glyph 0 is a font's box for a character it does not have.
    for (_, range) in laid.glyphs.iter().zip(&laid.glyph_ranges).filter(|(glyph, _)| glyph.id == 0) {
        if let Some(chars) = t.text.get(range.clone()).filter(|s| !draws_nothing(s))
            && !boxes.contains(&chars)
        {
            boxes.push(chars);
        }
    }
    let quote = |chars: &[&str]| {
        let more = if chars.len() > QUOTED { " and more" } else { "" };
        format!("{:?}{more}", chars.iter().take(QUOTED).copied().collect::<Vec<_>>().join(" "))
    };
    if !replaced.is_empty() {
        let used: Vec<String> = fonts.into_iter().collect();
        let message = format!("The layer's font lacks {}, drawn in {} instead", quote(&replaced), used.join(", "));
        out.find(Severity::Medium, "type.fallback-font", layer, message, json!({"characters": replaced.concat(), "fonts": used}));
    }
    if !boxes.is_empty() {
        let message = format!("No installed font has {}, so a box is drawn", quote(&boxes));
        out.find(Severity::High, "type.missing-glyph", layer, message, json!({"characters": boxes.concat()}));
    }
}

/// Text past an edge of the canvas or its artboard, or closer to one than `margin`.
fn check_edges(text: &Text, margin: i32, out: &mut Report) {
    let (layer, frame, ink) = (text.seen.layer, &text.seen.frame, text.ink);
    let numbers = |sides: Value| json!({"sides": sides, "bounds": xywh(ink), "inside": xywh(frame.rect)});
    let over = past(ink, frame.rect, EDGE_SLACK);
    if !over.is_empty() {
        let (said, by) = sides(&over);
        if ink.intersect(&frame.rect).is_empty() {
            out.find(
                Severity::High,
                "layout.text-outside",
                layer,
                format!("Text is wholly outside {}, so none of it shows: {said} edge", frame.label),
                numbers(by),
            );
        } else if text.decorative {
            let message = format!("One big word runs out of {}: {said} edge; fine as decoration, a mistake if it has to be read", frame.label);
            out.find(Severity::Low, "layout.text-outside", layer, message, numbers(by));
        } else {
            out.find(Severity::High, "layout.text-outside", layer, format!("Text runs out of {}: {said} edge", frame.label), numbers(by));
        }
        return;
    }
    let near = if margin > 0 { past(ink, frame.rect.inflate(-margin), 0) } else { Vec::new() };
    if !near.is_empty() {
        // Text may pass the edge itself by the slack: it is then at the edge, not past it.
        let said: Vec<String> = near.iter().map(|(side, by)| format!("{}px from the {side}", (i64::from(margin) - by).max(0))).collect();
        let message = format!("Text is closer than the {margin}px margin to the edge of {}: {} edge", frame.label, said.join(", "));
        out.find(Severity::Medium, "layout.margin", layer, message, numbers(sides(&near).1));
    }
}

struct Options {
    layers: Option<HashSet<LayerId>>,
    margin: i32,
    min_contrast: Option<f32>,
}

fn options(s: &Session, p: &Value) -> Result<Options> {
    let bad = |msg: &str| EngineError::BadParams { cmd: ID.into(), msg: msg.into() };
    let given = |key: &str| p.get(key).filter(|v| !v.is_null());
    let layers = match given("layers") {
        None => None,
        Some(list) => {
            let list = list.as_array().filter(|l| !l.is_empty()).ok_or_else(|| bad("`layers` must be a list of layer ids or names"))?;
            let mut ids = HashSet::new();
            for layer in list {
                let id = crate::commands::explicit_layer(s, &json!({"layer": layer}))?.ok_or_else(|| bad("`layers` must be a list of layer ids or names"))?;
                if s.active().is_none_or(|d| d.doc.layer(id).is_none()) {
                    return Err(EngineError::Other(format!("no layer with id {}", id.0)));
                }
                ids.insert(id);
            }
            Some(ids)
        }
    };
    let number = |key: &str, range: std::ops::RangeInclusive<f64>, message: &str| match given(key) {
        None => Ok(None),
        Some(v) => v.as_f64().filter(|v| range.contains(v)).map(Some).ok_or_else(|| bad(message)),
    };
    let margin = number("margin", 0.0..=100_000.0, "`margin` must be 0 to 100000 px")?.unwrap_or(0.0).round() as i32;
    let min_contrast = number("minContrast", 1.0..=21.0, "`minContrast` must be a ratio from 1 to 21")?.map(|v| v as f32);
    Ok(Options { layers, margin, min_contrast })
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let options = options(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    // Moved pixels that still float are checked where the canvas shows them.
    let shown = crate::float_cmds::displayed(st, (0, 0));
    let doc: &Document = shown.as_ref().unwrap_or(&st.doc);
    let (seen, unseen) = visible(doc, options.layers.as_ref());
    let mut out = Report::default();
    for (layer, reason) in unseen {
        out.skip(HIDDEN, layer, reason);
    }
    let mut texts = Vec::new();
    for seen in &seen {
        let layer = seen.layer;
        let LayerContent::Text(t) = &layer.content else {
            if seen.asked
                && !seen.reported
                && let Some(drawn) = wholly_outside(layer, &seen.frame)
            {
                let what = if layer.is_group() { "Group" } else { "Layer" };
                let (said, by) = sides(&past(drawn, seen.frame.rect, 0));
                let message = format!("{what} is wholly outside {}, so none of it shows: {said} edge", seen.frame.label);
                out.find(Severity::Medium, "layout.outside", layer, message, json!({"sides": by, "bounds": xywh(drawn), "inside": xywh(seen.frame.rect)}));
            }
            continue;
        };
        if draws_nothing(&t.text) {
            continue;
        }
        let laid = {
            let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
            let laid = engine.layout(t, doc.resolution_dpi);
            if seen.asked {
                check_fonts(&mut engine, layer, t, &laid, &mut out);
            }
            laid
        };
        if seen.asked
            && let Some((numbers, sentence)) = cut_text::cut(doc, layer.id, Some(&laid))
        {
            out.find(Severity::High, "layout.text-overflow", layer, sentence, numbers);
        }
        let Some(surface) = &t.cache else {
            if seen.asked {
                let margin = (options.margin > 0).then_some("layout.margin");
                for kind in ["layout.text-outside", "layout.text-overlap", "color.contrast"].into_iter().chain(margin) {
                    out.skip(kind, layer, "the file has no picture of this text; editing the layer draws it");
                }
            }
            continue;
        };
        let ink = photocraft_compose::bounds::content_bounds(surface);
        // Nothing drawn: its box cuts all of it, which is reported above.
        if ink.is_empty() {
            continue;
        }
        let (size, large) = type_size(t, &laid, doc.resolution_dpi);
        let short = f64::from(seen.frame.rect.width().min(seen.frame.rect.height()));
        let decorative =
            one_word(&t.text) && f64::from(ink.width().min(ink.height())) >= short * DECORATIVE_SHARE && !past(ink, seen.frame.rect, EDGE_SLACK).is_empty();
        texts.push(Text { seen, text: t, ink, size, large, decorative });
    }
    for text in texts.iter().filter(|t| t.seen.asked && !t.seen.reported) {
        check_edges(text, options.margin, &mut out);
    }
    overlap::check(doc, &texts, &mut out);
    // An automation session may not read the profile file Color Settings names: the mode's default stands in.
    let default_profile = s.authorize.is_some() && s.color().untagged_reads_file(doc);
    let profile = if default_profile { crate::color_cmds::composite_profile(doc) } else { s.color().composite_profile(doc) };
    if default_profile {
        for text in texts.iter().filter(|t| t.seen.asked && !t.decorative) {
            let reason = "measured in the mode's default profile: automation can't read the profile file that Color Settings names";
            out.skip("color.contrast", text.seen.layer, reason);
        }
    }
    contrast::check(doc, &profile, &texts, options.min_contrast, &mut out)?;

    out.findings.sort_by_key(|(severity, _)| *severity);
    let count = |severity| out.findings.iter().filter(|(s, _)| *s == severity).count();
    let counts = json!({"high": count(Severity::High), "medium": count(Severity::Medium), "low": count(Severity::Low)});
    let findings: Vec<Value> = out.findings.into_iter().map(|(_, row)| row).collect();
    let checked = json!({"layers": seen.iter().filter(|s| s.asked).count(), "texts": texts.iter().filter(|t| t.seen.asked).count()});
    Ok(json!({"counts": counts, "findings": findings, "checked": checked, "unchecked": out.unchecked}))
}

pub fn specs() -> Vec<CommandSpec> {
    vec![CommandSpec {
        id: ID,
        label: "Check Layout",
        menu: &[],
        shortcut: None,
        params: r##"{"layers":[id|name]? (default: all visible layers; a group stands for its layers),"margin":px=0 (text closer to an edge is reported),"minContrast":ratio? (for all text; default 4.5, and 3 for large text)} → {"counts":{"high","medium","low"},"findings":[{"kind","severity","layer","name","message",…numbers}],"checked":{"layers","texts"},"unchecked":[{"kind","layer","name","reason"}] (kind "all": a layer named in layers that does not show)}: what is wrong with the layout, changes nothing. Kinds: layout.text-overflow (cut by its box), layout.text-outside and layout.outside (off the canvas or artboard), layout.margin, layout.text-overlap, color.contrast (of the drawn pixels, worst area), type.missing-font, type.fallback-font, type.missing-glyph"##,
        enabled: |s| s.active().map(|_| ()).ok_or_else(|| "no document open".into()),
        journal: false,
        run,
    }]
}

#[cfg(test)]
mod tests;
