//! Dynamic Text on a type layer: the Block layout, which sizes every line to span the text box
//! (`photocraft_text` lays it out), its word and line spacing, and switching it off. The layer
//! keeps its text and its own type sizes throughout, until Release makes the fitted sizes its own.

use photocraft_doc::text::{CharStyle, DynamicLayout, DynamicText, Orientation, ParagraphStyle, TextRun, TextShape};
use photocraft_doc::{LayerContent, LayerId, TextLayer};
use photocraft_text::{TextEngine, TextLayout};
use serde_json::{Value, json};

use crate::commands::{CommandSpec, layer_param};
use crate::type_extra_cmds::{active_text, point_to_box, with_text};
use crate::{EngineError, Result, Session};

/// The precondition of the Dynamic Text command `id` for a call that names its layer: it is judged on
/// that layer, whatever is active or selected. `None` for other calls.
pub(crate) fn enabled_for_layer(s: &Session, id: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    p.get("layer").filter(|v| !v.is_null())?;
    let t = || editable_text(s, layer_param(s, p).map_err(|e| e.to_string())?);
    Some(match id {
        "type.dynamicText.block" => t().and_then(has_block_shape),
        "type.dynamicText.off" => t().and_then(is_dynamic_text),
        "type.dynamicText.release" => t().and_then(is_releasable_text),
        "type.dynamicText.set" => t().and_then(is_block_text),
        _ => return None,
    })
}

/// One type layer is selected and it can be edited.
fn one_text(s: &Session) -> std::result::Result<&TextLayer, String> {
    active_text(s)?;
    let d = s.active().ok_or("no document open")?;
    let several = d.selected_layers().iter().filter(|id| d.doc.layer(**id).is_some_and(|l| matches!(l.content, LayerContent::Text(_)))).count() > 1;
    if several {
        return Err("select one type layer".into());
    }
    editable_text(s, d.active_layer.ok_or("no layer is selected")?)
}

/// Layer `id` is type and it can be edited.
fn editable_text(s: &Session, id: LayerId) -> std::result::Result<&TextLayer, String> {
    let d = s.active().ok_or("no document open")?;
    let Some(LayerContent::Text(t)) = d.doc.layer(id).map(|l| &l.content) else { return Err("the layer is not a type layer".into()) };
    if d.doc.effective_locks(id).all {
        return Err("the layer is locked".into());
    }
    Ok(t)
}

fn can_be_block(s: &Session) -> std::result::Result<(), String> {
    has_block_shape(one_text(s)?)
}

fn has_block_shape(t: &TextLayer) -> std::result::Result<(), String> {
    match t.shape {
        TextShape::Path { .. } => Err("release the type layer from its path first".into()),
        _ => Ok(()),
    }
}

fn is_dynamic(s: &Session) -> std::result::Result<(), String> {
    is_dynamic_text(one_text(s)?)
}

fn is_dynamic_text(t: &TextLayer) -> std::result::Result<(), String> {
    t.dynamic.map(|_| ()).ok_or_else(|| "the type layer is not Dynamic Text".into())
}

fn is_block(s: &Session) -> std::result::Result<(), String> {
    is_block_text(one_text(s)?)
}

fn is_block_text(t: &TextLayer) -> std::result::Result<(), String> {
    block_of(t).map(|_| ()).ok_or_else(|| "the type layer is not Dynamic Text in the Block layout".into())
}

fn is_releasable(s: &Session) -> std::result::Result<(), String> {
    is_releasable_text(one_text(s)?)
}

/// Release is for horizontal Block type in a text box.
fn is_releasable_text(t: &TextLayer) -> std::result::Result<(), String> {
    is_block_text(t)?;
    if t.orientation == Orientation::Vertical {
        return Err("vertical Dynamic Text cannot be released".into());
    }
    match t.shape {
        TextShape::Box { .. } => Ok(()),
        TextShape::Point => Err("point Dynamic Text cannot be released".into()),
        TextShape::Area { .. } | TextShape::Path { .. } => Err("Dynamic Text in a shape or on a path cannot be released".into()),
    }
}

fn block_of(t: &TextLayer) -> Option<DynamicText> {
    t.dynamic.filter(|d| d.layout == DynamicLayout::Block)
}

/// Makes `t` ordinary type again. Its saved type record has to say so as well: a layer without a
/// layout takes the one its record holds (`restore_dynamic_text`).
pub(crate) fn turn_off(t: &mut TextLayer, dpi: f32) {
    t.dynamic = None;
    if t.psd_raw.is_some() {
        t.psd_raw = photocraft_text::psd::build_tysh(t, dpi, None).map(std::sync::Arc::new);
    }
}

fn state(t: &TextLayer) -> Value {
    match t.dynamic {
        // Percent, as the command takes them, without the binary noise of the stored fraction.
        Some(d) if d.layout == DynamicLayout::Block => {
            let percent = |v: f32| (f64::from(v) * 1e4).round() / 1e2;
            json!({"dynamicText": "block", "wordSpacing": percent(d.word_spacing), "lineSpacing": percent(d.line_spacing)})
        }
        Some(d) => json!({"dynamicText": format!("{:?}", d.layout).to_lowercase()}),
        None => json!({"dynamicText": "off"}),
    }
}

/// The type layer a command names.
fn text_param<'a>(s: &'a Session, p: &Value) -> Result<&'a TextLayer> {
    let id = layer_param(s, p)?;
    match s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Text(t)) => Ok(t),
        Some(_) => Err(EngineError::Other("the layer is not a type layer".into())),
        None => Err(EngineError::NoLayer(id)),
    }
}

fn block(s: &mut Session, p: &Value) -> Result<Value> {
    let t = text_param(s, p)?;
    if block_of(t).is_some() && matches!(t.shape, TextShape::Box { .. } | TextShape::Area { .. }) {
        // Already laid out so: nothing to undo. (A file can hold a Block layer without a box.)
        return Ok(state(t));
    }
    with_text(s, p, "Convert to Dynamic Text Block", |t, dpi| {
        match t.shape {
            TextShape::Path { .. } => return Err(EngineError::Other("release the type layer from its path first".into())),
            TextShape::Point => {
                point_to_box(t, dpi, false);
            }
            TextShape::Box { .. } | TextShape::Area { .. } => {}
        }
        // A Block layer a file holds without a box (point text) keeps the spacing it came with.
        t.dynamic = Some(block_of(t).unwrap_or_else(|| DynamicText::new(DynamicLayout::Block)));
        Ok(state(t))
    })
}

fn off(s: &mut Session, p: &Value) -> Result<Value> {
    let t = text_param(s, p)?;
    if t.dynamic.is_none() {
        return Ok(state(t));
    }
    with_text(s, p, "Turn Off Dynamic Text", |t, dpi| {
        turn_off(t, dpi);
        Ok(state(t))
    })
}

/// Makes a Block layer ordinary type that looks the same: the size each line is drawn at becomes its characters' own.
fn release(s: &mut Session, p: &Value) -> Result<Value> {
    is_releasable_text(text_param(s, p)?).map_err(EngineError::Other)?;
    with_text(s, p, "Release Dynamic Text", |t, dpi| {
        *t = released(t, dpi)?;
        turn_off(t, dpi);
        Ok(state(t))
    })
}

/// How far (text-space px) released glyphs may stand from where the Block layout drew them.
const DRIFT: f32 = 0.5;
/// Fitted lines span the box to a fraction of a pixel, and ordinary type breaks a line that is a hair too wide: how much
/// narrower (px) the released lines are tried.
const SLACK: [f32; 3] = [0.0, 0.1, 0.3];

/// A line of the Block layout, as ordinary type has to be set to draw it.
struct FittedLine {
    /// Its characters in the layer's text, with the spaces and the break that end it.
    start: usize,
    end: usize,
    /// Its width (px).
    width: f32,
    /// Fixed leading (pt); `None` (automatic) on the first line.
    leading: Option<f32>,
}

/// A word space the Block spacing makes wider or narrower: its bytes, and the tracking that does the same.
struct WordSpace {
    start: usize,
    end: usize,
    tracking: f32,
}

/// Block layer `t` as ordinary type of the fitted sizes: every line spans the box, so the box makes the same lines. An
/// error when ordinary type cannot look the same (such as a list, whose lines hang from their markers).
fn released(t: &TextLayer, dpi: f32) -> Result<TextLayer> {
    let plain = TextLayer { dynamic: None, ..t.clone() };
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let fitted = engine.layout(t, dpi);
    if !TextEngine::fits_block(t) {
        // Drawn as ordinary type already, but without the limits of justification, which apply once Dynamic Text is off.
        let laid = engine.layout(&plain, dpi);
        return if looks_the_same(&fitted, &laid, &t.text) {
            Ok(plain)
        } else {
            Err(EngineError::Other("ordinary type cannot keep the look of this Dynamic Text".into()))
        };
    }
    // The same characters at the layer's own sizes; without a box none of them is hidden.
    let own = engine.layout(&TextLayer { shape: TextShape::Point, ..plain.clone() }, dpi);
    let lines = fitted_lines(t, &fitted);
    let spaces = word_spaces(t, &fitted, &own);
    for slack in SLACK {
        let mut out = TextLayer { runs: released_runs(t, &fitted, &own, &lines, &spaces, slack), ..plain.clone() };
        out.sync_summary();
        let mut laid = engine.layout(&out, dpi);
        // The Block layout makes room for raised and stretched letters above its first line, a text box does not.
        let drop = fitted.lines.first().zip(laid.lines.first()).map_or(0.0, |(a, b)| a.baseline - b.baseline);
        if drop.abs() > DRIFT
            && let TextShape::Box { y, height, .. } = &mut out.shape
        {
            *y += drop;
            *height = (*height - drop).max(1.0);
            laid = engine.layout(&out, dpi);
        }
        if looks_the_same(&fitted, &laid, &t.text) {
            return Ok(out);
        }
    }
    Err(EngineError::Other("ordinary type cannot keep the look of this Dynamic Text".into()))
}

fn fitted_lines(t: &TextLayer, fitted: &TextLayout) -> Vec<FittedLine> {
    let paragraphs = t.paragraph_runs();
    let paragraph = |at: usize| {
        let mut end = 0;
        let holds_at = |r: &&photocraft_doc::text::ParagraphRun| {
            end += r.len;
            at < end
        };
        paragraphs.iter().find(holds_at).or(paragraphs.last()).map(|r| r.style.clone()).unwrap_or_else(ParagraphStyle::default)
    };
    let mut lines: Vec<FittedLine> = Vec::with_capacity(fitted.lines.len());
    for (i, line) in fitted.lines.iter().enumerate() {
        let start = line.range.start;
        let above = i.checked_sub(1).and_then(|i| fitted.lines.get(i));
        let leading = above.map(|above| {
            // Ordinary type adds the space around paragraphs to the leading.
            let apart = above.paragraph != line.paragraph;
            let space = if apart { paragraph(above.range.start).space_after_pt + paragraph(start).space_before_pt } else { 0.0 };
            (line.baseline - above.baseline) / fitted.px_per_pt - space
        });
        lines.push(FittedLine { start, end: fitted.lines.get(i + 1).map_or(t.text.len(), |next| next.range.start), width: line.x1 - line.x0, leading });
    }
    lines
}

/// The style `l` draws the character at byte `at` with.
fn style_at(l: &TextLayout, at: usize) -> Option<&CharStyle> {
    l.styles.get(l.run_starts.partition_point(|s| *s <= at).saturating_sub(1))
}

/// What the Block layout multiplied the size of the character at `at` by. Not the same all along a line: the layout
/// takes sizes outside its range as the nearest one in it.
fn growth(fitted: &TextLayout, own: &TextLayout, at: usize) -> f32 {
    let sizes = style_at(fitted, at).zip(style_at(own, at));
    sizes.map(|(fitted, own)| fitted.size_pt / own.size_pt).filter(|g| g.is_finite()).unwrap_or(1.0)
}

/// The line of `lines` that has byte `at`.
fn line_at(lines: &[FittedLine], at: usize) -> Option<&FittedLine> {
    lines.get(lines.partition_point(|l| l.start <= at).saturating_sub(1))
}

fn word_spaces(t: &TextLayer, fitted: &TextLayout, own: &TextLayout) -> Vec<WordSpace> {
    if t.dynamic.is_none_or(|d| d.normalized().word_spacing == 1.0) {
        return Vec::new();
    }
    let natural: std::collections::HashMap<usize, f32> = own.clusters.iter().map(|c| (c.range.start, c.advance)).collect();
    let spaces = fitted.clusters.iter().filter(|c| matches!(t.text.get(c.range.clone()), Some(" " | "\u{a0}")));
    let mut spaces: Vec<WordSpace> = spaces
        .filter_map(|c| {
            let added = c.advance - natural.get(&c.range.start)? * growth(fitted, own, c.range.start);
            let style = style_at(fitted, c.range.start)?;
            let em = style.size_pt * fitted.px_per_pt * style.horizontal_scale;
            let tracking = added / em * 1000.0;
            (tracking.is_finite() && tracking.abs() > 0.01).then_some(WordSpace { start: c.range.start, end: c.range.end, tracking })
        })
        .collect();
    spaces.sort_by_key(|s| s.start);
    spaces
}

/// The character runs of `t` cut at the lines, each at the size its line is drawn at.
fn released_runs(t: &TextLayer, fitted: &TextLayout, own: &TextLayout, lines: &[FittedLine], spaces: &[WordSpace], slack: f32) -> Vec<TextRun> {
    let mut out: Vec<TextRun> = Vec::new();
    let mut at = 0;
    for run in t.char_runs() {
        let run_end = at + run.len;
        while at < run_end {
            let mut end = run_end;
            let mut style = run.style.clone();
            if let Some(line) = line_at(lines, at) {
                end = end.min(line.end.max(at + 1));
                let narrower = if line.width > slack { 1.0 - slack / line.width } else { 1.0 };
                let growth = growth(fitted, own, at);
                if let Some((fitted, own)) = style_at(fitted, at).zip(style_at(own, at)) {
                    // Without the shift of superscript and subscript, which the new size brings along.
                    let script = (own.baseline_shift_pt - style.baseline_shift_pt) * growth;
                    style.baseline_shift_pt = (fitted.baseline_shift_pt - script) * narrower;
                }
                style.size_pt *= growth * narrower;
                style.leading_pt = line.leading;
            }
            if let Some(space) = spaces.get(spaces.partition_point(|s| s.end <= at)) {
                if space.start <= at {
                    end = end.min(space.end);
                    style.tracking += space.tracking;
                } else {
                    end = end.min(space.start);
                }
            }
            match out.last_mut() {
                Some(last) if last.style == style => last.len += end - at,
                _ => out.push(TextRun { len: end - at, style }),
            }
            at = end;
        }
    }
    out
}

/// Whether two layouts of `text` draw the same characters at the same sizes in the same places.
fn looks_the_same(a: &TextLayout, b: &TextLayout, text: &str) -> bool {
    let drawn = |l: &TextLayout| -> Vec<(u32, [f32; 4])> {
        // Without the invisible glyphs: spaces, breaks and the direction marks a line can start with.
        let inked = |r: &std::ops::Range<usize>| text.get(r.clone()).is_some_and(|t| t.contains(|c: char| !c.is_whitespace() && !c.is_control()));
        let glyphs = l.glyphs.iter().zip(&l.glyph_ranges).filter(|(_, r)| inked(r));
        glyphs
            .map(|(g, _)| {
                let (size, shift) = l.styles.get(g.style as usize).map_or((0.0, 0.0), |s| (s.size_pt * l.px_per_pt, s.baseline_shift_pt * l.px_per_pt));
                // Justified lines can stretch their letters.
                (g.id, [g.x, g.y - shift, size, size * g.x_scale])
            })
            .collect()
    };
    let (a, b) = (drawn(a), drawn(b));
    a.len() == b.len() && a.iter().zip(&b).all(|(a, b)| a.0 == b.0 && a.1.iter().zip(&b.1).all(|(a, b)| (a - b).abs() <= DRIFT))
}

/// `key` as a percentage in `range`, as the fraction the layer stores; `None` when it is absent.
fn percent(p: &Value, key: &str, range: [f32; 2]) -> Result<Option<f32>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let [min, max] = range.map(|v| f64::from(v) * 100.0);
    match v.as_f64() {
        Some(n) if (min..=max).contains(&n) => Ok(Some((n / 100.0) as f32)),
        _ => Err(EngineError::BadParams { cmd: "type.dynamicText.set".into(), msg: format!("{key} must be a number from {min} to {max} (percent)") }),
    }
}

/// The spacings `type.dynamicText.set` is given (as fractions) and the History label for them.
fn spacing_params(p: &Value) -> Result<(Option<f32>, Option<f32>, &'static str)> {
    let word = percent(p, "wordSpacing", [DynamicText::WORD_SPACING_MIN, DynamicText::WORD_SPACING_MAX])?;
    let line = percent(p, "lineSpacing", [DynamicText::LINE_SPACING_MIN, DynamicText::LINE_SPACING_MAX])?;
    let label = match (word, line) {
        (Some(_), None) => "Set Dynamic Text Word Spacing",
        (None, Some(_)) => "Set Dynamic Text Line Spacing",
        (Some(_), Some(_)) => "Set Dynamic Text Spacing",
        (None, None) => return Err(EngineError::BadParams { cmd: "type.dynamicText.set".into(), msg: "give wordSpacing or lineSpacing".into() }),
    };
    Ok((word, line, label))
}

/// Validates spacing before dispatch can change the document.
pub(crate) fn check_params(_: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "type.dynamicText.set" {
        spacing_params(p)?;
    }
    Ok(())
}

/// After admission, check whether Release can keep the fitted look before a caller ends a text edit or drops a floating selection.
pub(crate) fn check_release(s: &Session, id: &str, p: &Value) -> Result<()> {
    if id == "type.dynamicText.release" {
        let dpi = s.active().ok_or(EngineError::NoDocument)?.doc.resolution_dpi;
        released(text_param(s, p)?, dpi)?;
    }
    Ok(())
}

/// Changes the spacing of a Block layer. The lines keep their words and span the box; the box
/// becomes as tall (vertical type: as wide) as they need, and the result says `boxResized`. Type
/// in a shape keeps the shape and is fitted into it again.
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let (word, line, label) = spacing_params(p)?;
    let t = text_param(s, p)?;
    let Some(now) = block_of(t) else { return Err(EngineError::Other("the type layer is not Dynamic Text in the Block layout".into())) };
    let next = DynamicText { word_spacing: word.unwrap_or(now.word_spacing), line_spacing: line.unwrap_or(now.line_spacing), ..now };
    let result = |t: &TextLayer, resized: bool| {
        let mut r = state(t);
        r["boxResized"] = json!(resized);
        r
    };
    if next == now {
        return Ok(result(t, false));
    }
    with_text(s, p, label, |t, dpi| {
        let boxed = matches!(t.shape, TextShape::Box { .. });
        let measure = || photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).block_extent(t, next, dpi);
        let extent = boxed.then(measure).flatten().filter(|e| e.is_finite());
        let mut resized = false;
        if let (Some(extent), TextShape::Box { x, width, height, .. }) = (extent, &mut t.shape) {
            let extent = extent.max(1.0);
            let size = if t.orientation == Orientation::Vertical { *width } else { *height };
            resized = (size - extent).abs() > 0.01;
            if !resized {
                // The box fits already and stays as it is stored.
            } else if t.orientation == Orientation::Vertical {
                // The first column stays at the box's right edge.
                *x += *width - extent;
                *width = extent;
            } else {
                *height = extent;
            }
        }
        t.dynamic = Some(next);
        Ok(result(t, resized))
    })
}

pub fn specs() -> Vec<CommandSpec> {
    const LP: &str = r##"{"layer":id?}"##;
    let spec = |id, label, menu, params, enabled, run| CommandSpec { id, label, menu, shortcut: None, params, enabled, run, journal: true };
    vec![
        spec("type.dynamicText.block", "Block", &["Type", "Convert to Dynamic Text"], LP, can_be_block, block),
        spec("type.dynamicText.off", "Turn Off Dynamic Text", &[], LP, is_dynamic, off),
        spec(
            "type.dynamicText.release",
            "Release Dynamic Text",
            &[],
            r##"{"layer":id?} (Block layout of horizontal type in a text box only; the type looks the same, each line's fitted size becomes its characters' own)"##,
            is_releasable,
            release,
        ),
        spec(
            "type.dynamicText.set",
            "Dynamic Text Spacing",
            &[],
            r##"{"layer":id?,"wordSpacing":0..300? (percent; 100 is the font's own word space),"lineSpacing":0..200? (percent of the line above; 25 on a new conversion)} (Block layout only; a text box becomes as tall as the block needs, and boxResized in the result says so; type in a shape is fitted into the shape again)"##,
            is_block,
            set,
        ),
    ]
}
