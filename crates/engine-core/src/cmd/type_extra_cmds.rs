//! The Type menu: anti-aliasing, orientation, point ⇄ paragraph conversion, Create Work Path,
//! Convert to Shape, Rasterize, Warp Text, the OpenType toggles (with the Numerals submenu and the 20
//! Stylistic Sets), Paste Lorem Ipsum, Update All Text Layers, missing-font replacement and the
//! default type styles.
//!
//! Everything edits the typed [`TextLayer`] model and re-renders through `type_cmds::refresh`,
//! so the PSD `TySh` data (and with it warp, anti-aliasing and the OpenType flags) is regenerated
//! and the layer saves as editable text.

use std::collections::HashMap;
use std::sync::Arc;

use photocraft_doc::text::{AntiAlias, FontFeature, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextShape, TextWarp};
use photocraft_doc::text_styles::{BASIC_PARAGRAPH, CharacterStyleDef, NO_CHARACTER_STYLE, ParagraphStyleDef};
use photocraft_doc::vector::{Knot, Path, PathOp, Subpath};
use photocraft_doc::{Affine, Document, Fill, Layer, LayerContent, LayerId, ShapeLayer, TextLayer, TextStyles};
use photocraft_geom::Point;
use photocraft_text::render::PathEl;
use serde_json::{Value, json};

use crate::commands::{CommandSpec, explicit_layer, layer_param};
use crate::preset_store::PresetStoreExt;
use crate::type_cmds::{
    apply_char_props, check_text_unlocked, format_targets, has_format_target, is_auto_named, is_restored_provisional, layer_name, refresh_at, replace_text,
    style_paragraphs, style_range, typed_name, with_text_targets,
};
use crate::type_restyle::{Refused, apply_styles_checked};
use crate::{EngineError, Result, Session};

/// One paragraph of Paste Lorem Ipsum filler.
pub const LOREM_IPSUM: &str = concat!(
    "Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore et dolore magna aliqua. ",
    "Ut enim ad minim veniam, quis nostrud exercitation ullamco laboris nisi ut aliquip ex ea commodo consequat. ",
    "Duis aute irure dolor in reprehenderit in voluptate velit esse cillum dolore eu fugiat nulla pariatur. ",
    "Excepteur sint occaecat cupidatat non proident, sunt in culpa qui officia deserunt mollit anim id est laborum. ",
    "Neque porro quisquam est qui dolorem ipsum quia dolor sit amet, consectetur, adipisci velit. ",
    "Dum verba in pagina disponuntur, lector ordinem litterarum et spatium inter lineas considerat. ",
    "Scriptor idem initium retinet et diversas sententias addit, ut forma paginae sine imagine clarius appareat. ",
    "Alia verba brevia sunt, alia longiora, et finis cuiusque lineae pro latitudine spatii mutatur. ",
    "Interdum pagina amplior plures litteras recipit, interdum angusta paucis verbis impletur. ",
    "Utraque forma exemplum praebet, dum verba suo ordine manent.",
);

#[cfg(test)]
#[path = "type_paste_lorem_length_tests.rs"]
mod paste_lorem_length_tests;

// ---------- predicates ----------

fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no document open".into())
}

pub(crate) fn active_text(s: &Session) -> std::result::Result<&TextLayer, String> {
    let d = s.active().ok_or("no document open")?;
    match d.active_layer.and_then(|id| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Text(t)) => Ok(t),
        _ => Err("the active layer is not a type layer".into()),
    }
}

fn has_text(s: &Session) -> std::result::Result<(), String> {
    active_text(s).map(|_| ())
}

/// Why a type layer of this shape cannot become paragraph text, if it cannot.
fn paragraph_refusal(shape: &TextShape) -> Option<&'static str> {
    match shape {
        TextShape::Point => None,
        TextShape::Box { .. } => Some("the type layer is already paragraph text"),
        TextShape::Path { .. } | TextShape::Area { .. } => Some("release the type layer from its path first"),
    }
}

/// Why a type layer of this shape cannot become point text, if it cannot.
fn point_refusal(shape: &TextShape) -> Option<&'static str> {
    match shape {
        TextShape::Box { .. } => None,
        TextShape::Point => Some("the type layer is already point text"),
        TextShape::Path { .. } => Some("the type layer is path text"),
        TextShape::Area { .. } => Some("the type layer is area type; release it from its path first"),
    }
}

/// The type layers a convert command changes (#27881): the one `"layer"` names, else every selected
/// type layer whose shape `refusal` lets through. Selected layers of other kinds are left alone.
fn convert_targets(s: &Session, p: &Value, refusal: impl Fn(&TextShape) -> Option<&'static str>) -> std::result::Result<Vec<LayerId>, String> {
    let d = s.active().ok_or("no document open")?;
    let named = explicit_layer(s, p).map_err(|e| e.to_string())?;
    if let Some(id) = named.filter(|id| d.doc.layer(*id).is_none()) {
        return Err(format!("no such layer {}", id.0));
    }
    let ids = named.map_or_else(|| d.selected_layers().to_vec(), |id| vec![id]);
    let mut why = if named.is_some() { "the named layer is not a type layer" } else { "no type layer is selected" };
    let mut targets = Vec::new();
    for id in ids {
        let Some(LayerContent::Text(t)) = d.doc.layer(id).map(|l| &l.content) else { continue };
        match refusal(&t.shape) {
            None => targets.push(id),
            Some(reason) => why = reason,
        }
    }
    if targets.is_empty() { Err(why.into()) } else { Ok(targets) }
}

/// Rasterize Type Layer refuses only the layer's own Lock All: inside a locked group it stays available, as in the
/// reference application (#27912).
fn check_rasterizable(doc: &Document, id: LayerId) -> Result<()> {
    if doc.layer(id).is_some_and(|l| l.locks.all) { check_text_unlocked(doc, id) } else { Ok(()) }
}

/// The [`convert_targets`] of a command that changes them: one that `check` finds locked refuses them all, as running
/// the command does (#27912).
fn unlocked_targets(
    s: &Session,
    p: &Value,
    refusal: impl Fn(&TextShape) -> Option<&'static str>,
    check: impl Fn(&Document, LayerId) -> Result<()>,
) -> std::result::Result<Vec<LayerId>, String> {
    let ids = convert_targets(s, p, refusal)?;
    let doc = &s.active().ok_or("no document open")?.doc;
    ids.iter().try_for_each(|id| check(doc, *id)).map_err(|e| e.to_string())?;
    Ok(ids)
}

/// Whether the convert command `command` can run now, with these params. `None` for other commands.
fn convert_enabled(s: &Session, command: &str, p: &Value) -> Option<std::result::Result<(), String>> {
    let targets = match command {
        "type.convertToShape" => unlocked_targets(s, p, |_| None, check_text_unlocked),
        "type.rasterizeTypeLayer" => unlocked_targets(s, p, |_| None, check_rasterizable),
        "type.convertToParagraphText" => unlocked_targets(s, p, paragraph_refusal, check_text_unlocked),
        "type.convertToPointText" => unlocked_targets(s, p, point_refusal, check_text_unlocked),
        "type.togglePointParagraph" => {
            toggles_to_paragraph(s, p).and_then(|to| unlocked_targets(s, p, if to { paragraph_refusal } else { point_refusal }, check_text_unlocked))
        }
        _ => return None,
    };
    Some(targets.map(|_| ()))
}

/// [`convert_enabled`] for the menu, which names no layer: the selected type layers decide.
fn selected_convert_enabled(s: &Session, command: &str) -> std::result::Result<(), String> {
    convert_enabled(s, command, &Value::Null).unwrap_or(Ok(()))
}

/// Create Work Path takes the outlines of one type layer: with several selected it is unavailable,
/// as in the reference application (#27881).
fn work_path_target(s: &Session, p: &Value) -> std::result::Result<LayerId, String> {
    match convert_targets(s, p, |_| None)?.as_slice() {
        [id] => Ok(*id),
        _ => Err("select only one type layer".into()),
    }
}

/// Whether Convert Point and Paragraph Text turns point text into paragraph text now (`Some(true)`)
/// or paragraph text into point text (`Some(false)`). The active layer decides; when it is neither,
/// the lowest selected layer that is. `None` with no such layer selected.
pub fn converts_to_paragraph(s: &Session) -> Option<bool> {
    toggles_to_paragraph(s, &Value::Null).ok()
}

fn toggles_to_paragraph(s: &Session, p: &Value) -> std::result::Result<bool, String> {
    let ids = convert_targets(s, p, |shape| point_refusal(shape).and(paragraph_refusal(shape)))?;
    let d = s.active().ok_or("no document open")?;
    let id = d.active_layer.filter(|id| ids.contains(id)).or_else(|| ids.first().copied());
    match id.and_then(|id| d.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Text(t)) => Ok(t.shape == TextShape::Point),
        _ => Err("no type layer is selected".into()),
    }
}

/// The paragraph layers `type.convertToPointText`, or `type.togglePointParagraph` when it goes that
/// way, turns into point text with these params.
pub fn point_text_targets(s: &Session, id: &str, p: &Value) -> Vec<LayerId> {
    if id == "type.togglePointParagraph" && toggles_to_paragraph(s, p) != Ok(false) {
        return Vec::new();
    }
    unlocked_targets(s, p, point_refusal, check_text_unlocked).unwrap_or_default()
}

/// The precondition of a convert command that names its `"layer"`: that layer alone decides, also
/// while it is one of several selected ones (#27881). Warp Text on the layers or the range a call names isn't greyed by
/// a lock on another selected layer (#32433): the run checks the locks of the layers it changes.
pub(crate) fn named_convert_enabled(id: &str, s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    if id == "type.warpText" {
        let named = ["layer", "layers", "range"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null()));
        return named.then(|| has_format_target(s));
    }
    p.get("layer").filter(|l| !l.is_null())?;
    match id {
        "type.createWorkPath" => Some(work_path_target(s, p).map(|_| ())),
        _ => convert_enabled(s, id, p),
    }
}

/// The precondition of Warp Text, which the menu reads: type layers are selected and none of them has Lock All of its own
/// (#32433). A lock that comes from a group is left to the run, which refuses it.
fn has_warp_target(s: &Session) -> std::result::Result<(), String> {
    let ids = format_targets(s, &Value::Null).map_err(|e| e.to_string())?;
    let doc = &s.active().ok_or("no document open")?.doc;
    let locked = ids.into_iter().find(|id| doc.layer(*id).is_some_and(|l| l.locks.all));
    locked.map_or(Ok(()), |id| check_text_unlocked(doc, id).map_err(|e| e.to_string()))
}

// ---------- helpers ----------

/// What decides whether a type layer's name follows an edit of its text.
struct Naming {
    typed: Option<String>,
    /// The Type tool's provisional "Layer N" stays until the commit names the layer (#12047).
    provisional: bool,
    given: Option<String>,
}

impl Naming {
    fn of(s: &Session, id: LayerId) -> Self {
        Self {
            typed: typed_name(s, id),
            provisional: s.active().is_some_and(|d| d.provisional_names.contains(&id)),
            given: s.active().and_then(|d| d.provisional_given.get(&id)).cloned(),
        }
    }
}

/// Edits one type layer inside a history step and re-renders it.
fn edit_text<R>(doc: &mut Document, id: LayerId, naming: &Naming, f: impl FnOnce(&mut TextLayer, f32) -> Result<R>) -> Result<R> {
    let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
    let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
    let typed = naming.typed.as_deref();
    let auto_named = !naming.provisional && (is_auto_named(l, typed) || is_restored_provisional(l, naming.given.as_deref(), typed));
    let LayerContent::Text(t) = &mut l.content else {
        return Err(EngineError::Other(format!("layer {} is {} {} layer, not a type layer", id.0, l.content.article(), l.content.kind_name())));
    };
    // Only a text change renames: a style or layout edit keeps a copy's "Title copy" (#9023).
    let old_text = auto_named.then(|| t.text.clone());
    let r = f(t, dpi)?;
    refresh_at(dpi, format, t);
    let name = old_text.is_some_and(|old| old != t.text).then(|| layer_name(&t.text));
    if let Some(n) = name {
        l.name = n;
    }
    Ok(r)
}

/// Edits a type layer as one history step and re-renders it. `f` gets the document's resolution
/// (dpi).
pub fn with_text<R>(s: &mut Session, p: &Value, label: &str, f: impl FnOnce(&mut TextLayer, f32) -> Result<R>) -> Result<R> {
    let id = layer_param(s, p)?;
    check_text_unlocked(&s.active().ok_or(EngineError::NoDocument)?.doc, id)?;
    let naming = Naming::of(s, id);
    s.edit(label, |doc, _| edit_text(doc, id, &naming, f))
}

/// [`with_text`] over several type layers as one history step: all of them change or none does.
fn with_texts<R>(s: &mut Session, ids: &[LayerId], label: &str, f: impl Fn(&mut TextLayer, f32) -> Result<R>) -> Result<Vec<R>> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    for id in ids {
        check_text_unlocked(doc, *id)?;
    }
    let naming: Vec<Naming> = ids.iter().map(|id| Naming::of(s, *id)).collect();
    s.edit(label, |doc, _| ids.iter().zip(&naming).map(|(id, naming)| edit_text(doc, *id, naming, &f)).collect())
}

/// The layer a convert result names first: the active one when it was converted, else the lowest.
fn lead_index(s: &Session, ids: &[LayerId]) -> usize {
    s.active().and_then(|d| d.active_layer).and_then(|active| ids.iter().position(|id| *id == active)).unwrap_or(0)
}

fn id_list(ids: &[LayerId]) -> Vec<u64> {
    ids.iter().map(|id| id.0).collect()
}

fn layout(doc: &Document, t: &TextLayer) -> photocraft_text::TextLayout {
    layout_at(doc.resolution_dpi, t)
}

fn layout_at(dpi: f32, t: &TextLayer) -> photocraft_text::TextLayout {
    photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner()).layout(t, dpi)
}

/// `m ∘ translate(tx, ty)`.
fn then_translate(m: &Affine, tx: f64, ty: f64) -> Affine {
    let [a, b, c, d, e, f] = m.m;
    Affine { m: [a, b, c, d, a * tx + c * ty + e, b * tx + d * ty + f] }
}

fn first_align(t: &TextLayer) -> TextAlign {
    t.paragraph_runs().first().map(|p| p.style.align).unwrap_or_default()
}

fn char_index(text: &str, byte: usize) -> usize {
    text[..byte.min(text.len())].chars().count()
}

fn byte_index(text: &str, ci: usize) -> usize {
    text.char_indices().nth(ci).map_or(text.len(), |(b, _)| b)
}

// ---------- anti-aliasing / orientation ----------

pub fn aa_name(a: AntiAlias) -> &'static str {
    match a {
        AntiAlias::None => "none",
        AntiAlias::Sharp => "sharp",
        AntiAlias::Crisp => "crisp",
        AntiAlias::Strong => "strong",
        AntiAlias::Smooth => "smooth",
        AntiAlias::Windows => "windows",
        AntiAlias::WindowsLcd => "windowsLcd",
    }
}

fn set_aa(s: &mut Session, p: &Value, aa: AntiAlias) -> Result<Value> {
    // The History state is named after the method, as in the reference application (#17959).
    let label = match aa {
        AntiAlias::None => "Anti Alias None",
        AntiAlias::Sharp => "Anti Alias Sharp",
        AntiAlias::Crisp => "Anti Alias Crisp",
        AntiAlias::Strong => "Anti Alias Strong",
        AntiAlias::Smooth => "Anti Alias Smooth",
        AntiAlias::WindowsLcd => "Anti Alias System",
        AntiAlias::Windows => "Anti Alias System Gray",
    };
    with_text_targets(s, p, label, |t, _| {
        t.antialias = aa;
        Ok(())
    })?;
    Ok(json!({"antialias": aa_name(aa)}))
}

fn set_orientation(s: &mut Session, p: &Value, o: Orientation) -> Result<Value> {
    // Named after the result, as in the reference (#12048).
    let label = if o == Orientation::Vertical { "Vertical Orientation" } else { "Horizontal Orientation" };
    with_text_targets(s, p, label, |t, _| {
        t.orientation = o;
        Ok(())
    })?;
    Ok(json!({"orientation": if o == Orientation::Vertical { "vertical" } else { "horizontal" }}))
}

/// The precondition of Type › Orientation: a selected type layer, which isn't a single one with Lock All of its own
/// (#32350). A locked layer among several (a pixel layer selected with it counts), and a Lock All that comes from a
/// group, stay enabled and are refused when the command is called ([`orientation_lock_refusal`] with a floating
/// selection, else the run).
fn has_orientation_target(s: &Session) -> std::result::Result<(), String> {
    let ids = format_targets(s, &Value::Null).map_err(|e| e.to_string())?;
    let st = s.active().ok_or("no document open")?;
    let doc = &st.doc;
    // The whole selection, not only its type layers: `format_targets` drops a pixel layer selected with them.
    match (ids.as_slice(), st.selected_layers()) {
        ([only], [selected]) if only == selected && doc.layer(*only).is_some_and(|l| l.locks.all) => check_text_unlocked(doc, *only).map_err(|e| e.to_string()),
        _ => Ok(()),
    }
}

/// The lock refusal of a Type › Orientation run with `p`, for a check before a floating selection
/// drops: a call naming its layers, a locked layer among several and a group's Lock All pass the
/// precondition, so only the run would stop them. `Ok` for other commands.
pub(crate) fn orientation_lock_refusal(s: &Session, id: &str, p: &Value) -> Result<()> {
    if !matches!(id, "type.orientation.horizontal" | "type.orientation.vertical") {
        return Ok(());
    }
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    // A layer the document doesn't have is reported with the layers it does have, as a run reports it (#5058).
    let ids = format_targets(s, p).map_err(|e| match e {
        EngineError::NoLayer(id) => EngineError::UnknownLayer { id, known: crate::commands::layer_listing(doc) },
        e => e,
    })?;
    ids.iter().try_for_each(|layer| check_text_unlocked(doc, *layer))
}

// ---------- point ⇄ paragraph ----------

/// The widest full line advance plus the indents that the box layouter deducts from it.
fn widest_indented_line(l: &photocraft_text::TextLayout, text: &str, paragraphs: &[ParagraphRun]) -> f32 {
    let ranges = photocraft_text::layout::split_paragraphs(text);
    let run_starts: Vec<_> = paragraphs
        .iter()
        .scan(0usize, |end, run| {
            let start = *end;
            *end = end.saturating_add(run.len);
            Some(start)
        })
        .collect();
    let k = l.px_per_pt;
    // The layouter emits all runs of a line before advancing to the next line.
    l.clusters
        .chunk_by(|a, b| a.line == b.line)
        .filter_map(|clusters| {
            let index = clusters.first()?.line;
            let line = l.lines.get(index)?;
            // A style run can span more than one paragraph. Match the style by its byte offset.
            let paragraph_start = ranges.get(line.paragraph)?.start;
            let run = run_starts.partition_point(|&start| start <= paragraph_start).saturating_sub(1);
            let style = &paragraphs.get(run)?.style;
            let first = index.checked_sub(1).and_then(|prev| l.lines.get(prev)).is_none_or(|prev| prev.paragraph != line.paragraph);
            let first_indent = if first { style.first_line_indent_pt * k } else { 0.0 };
            let indents = (style.start_indent_pt * k + style.end_indent_pt * k + first_indent).max(0.0);
            let advance = clusters.iter().map(|c| c.advance).sum::<f32>();
            Some(advance + indents)
        })
        .fold(0.0, f32::max)
}

/// A style's horizontal scale; unset (negative or not finite) is 100 %.
fn horizontal_scale_of(style: &photocraft_doc::text::CharStyle) -> f32 {
    if style.horizontal_scale.is_finite() && style.horizontal_scale >= 0.0 { style.horizontal_scale } else { 1.0 }
}

/// The room the widest left-aligned list item of `t` needs to stay on its lines in a box, where its
/// text starts further from its marker than in point text (#31460): measured in a box too wide to
/// wrap it, with its text at the largest horizontal scale of its runs, which is the scale a box
/// breaks lines at. Only items whose lines hang there count, as layout decides them. 0 without
/// such an item.
fn widest_list_line(t: &TextLayer, paragraphs: &[ParagraphRun], dpi: f32) -> f32 {
    const UNBOUNDED_PX: f32 = 1.0e5;
    let run_ends: Vec<usize> = paragraphs
        .iter()
        .scan(0usize, |end, run| {
            *end = end.saturating_add(run.len);
            Some(*end)
        })
        .collect();
    let Some(last_run) = paragraphs.len().checked_sub(1) else { return 0.0 };
    let ranges = photocraft_text::layout::split_paragraphs(&t.text);
    let styles: Vec<&ParagraphStyle> = ranges.iter().map(|r| &paragraphs[run_ends.partition_point(|&end| end <= r.start).min(last_run)].style).collect();
    // The paragraphs of the layout, whose items number as they do there.
    let numbers = photocraft_doc::text::list_numbers(&styles);
    let hangs: Vec<bool> = ranges
        .iter()
        .zip(&styles)
        .zip(&numbers)
        .map(|((range, style), &number)| {
            let text = t.text.get(range.clone()).unwrap_or("").trim_end_matches(['\r', '\n']);
            style.list.as_ref().is_some_and(|list| photocraft_text::layout::list_item_hangs(style, &list.marker_text(number), text))
        })
        .collect();
    if !hangs.contains(&true) {
        return 0.0;
    }
    let mut wide = t.clone();
    // A Block without its box is no Block yet: in this one it would scale up to fill it.
    wide.dynamic = None;
    wide.shape = TextShape::Box { x: 0.0, y: 0.0, width: UNBOUNDED_PX, height: UNBOUNDED_PX };
    let l = layout_at(dpi, &wide);
    // A run drawn at no width still takes its shaped width where the lines break: its text as shaped,
    // from the same box with those runs at 100 %.
    let mut shaped = wide.clone();
    shaped.runs = shaped.char_runs();
    let mut has_zero_scale = false;
    for run in shaped.runs.iter_mut().filter(|run| horizontal_scale_of(&run.style) == 0.0) {
        run.style.horizontal_scale = 1.0;
        has_zero_scale = true;
    }
    let shaped = has_zero_scale.then(|| layout_at(dpi, &shaped));
    // The clusters of each line, in one pass: not the marker's, which have no text.
    fn by_line(layout: &photocraft_text::TextLayout) -> HashMap<usize, Vec<&photocraft_text::ClusterInfo>> {
        let mut lines: HashMap<usize, Vec<&photocraft_text::ClusterInfo>> = HashMap::new();
        for cluster in layout.clusters.iter().filter(|c| !c.range.is_empty()) {
            lines.entry(cluster.line).or_default().push(cluster);
        }
        lines
    }
    let clusters = by_line(&l);
    let shaped_clusters = shaped.as_ref().map(by_line);
    let scale_of = |c: &photocraft_text::ClusterInfo| {
        let run = l.run_starts.partition_point(|&start| start <= c.range.start).saturating_sub(1);
        l.styles.get(run).map_or(1.0, horizontal_scale_of)
    };
    l.lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| {
            if !hangs.get(line.paragraph).copied().unwrap_or(false) {
                return None;
            }
            let style = styles.get(line.paragraph)?;
            // The marker has no text of its own and keeps its width. The text is drawn at each run's
            // scale but broken at the largest (100 % when none is above 0): measure it the way it breaks.
            let text: &[&photocraft_text::ClusterInfo] = clusters.get(&index).map_or(&[], Vec::as_slice);
            let scales: Vec<f32> = text.iter().map(|c| scale_of(c)).collect();
            let widest = scales.iter().copied().fold(0.0, f32::max);
            let broken_at = if widest > 0.0 { widest } else { 1.0 };
            let shaped_line = shaped_clusters.as_ref().and_then(|lines| lines.get(&index));
            let growth: f32 = text
                .iter()
                .zip(&scales)
                .enumerate()
                .map(|(i, (cluster, &scale))| {
                    if scale > 0.0 {
                        return cluster.advance * (broken_at / scale - 1.0);
                    }
                    // The same cluster as shaped, at the scale lines break at.
                    shaped_line.and_then(|cs| cs.get(i)).filter(|c| c.range == cluster.range).map_or(0.0, |c| c.advance * broken_at)
                })
                .sum();
            Some(line.x1 + growth + style.end_indent_pt * l.px_per_pt)
        })
        .fold(0.0, f32::max)
}

/// Turns point text into paragraph text in a box that holds it as it stands; returns the box in the text space it had.
/// With `hang_lists`, the box has room for the text of list items, which a box sets further in.
pub(crate) fn point_to_box(t: &mut TextLayer, dpi: f32, hang_lists: bool) -> Value {
    let l = layout_at(dpi, t);
    let size_px = t.char_runs().iter().map(|r| r.style.size_pt).fold(t.size_pt, f32::max) * dpi / 72.0;
    let paragraphs = t.paragraph_runs();
    let ps = paragraphs.first().map(|p| p.style.clone()).unwrap_or_default();
    let indents = (ps.start_indent_pt + ps.end_indent_pt).max(0.0) * dpi / 72.0;
    if l.vertical {
        // Line space: u along the columns, v across them (first column centred on v = 0).
        let [u0, v0, u1, v1] = l.line_bounds().unwrap_or([0.0, -size_px / 2.0, size_px, size_px / 2.0]);
        let height = (u1 - u0).max(1.0) + indents + (size_px * 0.5).max(4.0);
        let width = (v1 - v0).max(1.0) + size_px * 0.5;
        let y = match ps.align {
            TextAlign::Center | TextAlign::JustifyCenter => -height / 2.0,
            TextAlign::Right | TextAlign::JustifyRight => -height,
            _ => 0.0,
        };
        // The box's right edge is the first column's right edge, so the columns stay put.
        let x = -v0 - width;
        t.shape = TextShape::Box { x: 0.0, y: 0.0, width, height };
        t.transform = then_translate(&t.transform, f64::from(x), f64::from(y));
        return json!([x, y, width, height]);
    }
    let [x0, y0, x1, y1] = l.bounds().unwrap_or([0.0, -t.size_pt, t.size_pt, 0.0]);
    // Alignment bounds trim trailing whitespace. Reserve its advance for later typing (#9945)
    // where widening the shared frame leaves each paragraph at its original horizontal anchor.
    let full_width = if matches!(ps.align, TextAlign::Left | TextAlign::Center | TextAlign::Right) && paragraphs.iter().all(|p| p.style.align == ps.align) {
        widest_indented_line(&l, &t.text, &paragraphs)
    } else {
        0.0
    };
    // Keep the existing width floor and some slack for typing.
    let listed = if hang_lists { widest_list_line(t, &paragraphs, dpi) } else { 0.0 };
    // A list item needs an em of room beside its marker to have its text there.
    let width = (((x1 - x0).max(1.0) + indents).max(full_width) + (size_px * 0.5).max(4.0)).max(if listed > 0.0 { listed + size_px } else { 0.0 });
    let text_height = (y1 - y0).max(1.0);
    let probe_height = text_height + size_px * 0.5;
    let x = match ps.align {
        TextAlign::Center | TextAlign::JustifyCenter => -width / 2.0,
        TextAlign::Right | TextAlign::JustifyRight => -width,
        _ => 0.0,
    };
    let mut probe = t.clone();
    probe.shape = TextShape::Box { x, y: y0, width, height: probe_height };
    // Box text puts the first baseline at the box top plus the ascender height: measure it and
    // shift the box so that baseline stays at the point-text anchor (y = 0).
    let boxed = layout_at(dpi, &probe);
    let b0 = boxed.lines.first().map_or(0.0, |ln| ln.baseline);
    let mut height = text_height;
    if t.text.is_empty() || l.lines.is_empty() {
        height = probe_height;
    } else if l.lines.len() == 1 {
        // A single line still gets its leading. Across multiple lines the bounds already
        // account for the laid-out baseline spacing.
        let leading = l
            .glyphs
            .iter()
            .map(|glyph| {
                let style = &l.styles[glyph.style as usize];
                style.leading_pt.map_or(ps.auto_leading * l.faces[glyph.face as usize].size_px, |points| points * l.px_per_pt)
            })
            .fold(0.0, f32::max);
        height = height.max(leading);
    }
    // The box uses ascender placement; keep every baseline that fit the original probe.
    height = height.max(boxed.lines.last().map_or(0.0, |ln| ln.baseline - y0));
    let y = y0 - b0;
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width, height };
    t.transform = then_translate(&t.transform, f64::from(x), f64::from(y));
    json!([x, y, width, height])
}

fn to_paragraph(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = convert_targets(s, p, paragraph_refusal).map_err(EngineError::Other)?;
    let boxes = with_texts(s, &ids, "Convert to Paragraph Text", |t, dpi| Ok(point_to_box(t, dpi, true)))?;
    Ok(json!({"box": boxes.get(lead_index(s, &ids)), "layers": id_list(&ids)}))
}

fn to_point(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = convert_targets(s, p, point_refusal).map_err(EngineError::Other)?;
    let counts = with_texts(s, &ids, "Convert to Point Text", |t, dpi| {
        let TextShape::Box { x, y, width, height } = t.shape else { return Err(EngineError::Other("already point text".into())) };
        // Dynamic Text ends with its box. The lines of a drawn block end with it too: only the breaks typed into the
        // text stay. A layout that is not drawn has the lines of ordinary type.
        let dynamic = photocraft_text::TextEngine::fits_block(t);
        if t.dynamic.is_some() {
            crate::type_dynamic_cmds::turn_off(t, dpi);
        }
        let l = layout_at(dpi, t);
        // Vertical type: columns run along the box height.
        let (x, width) = if l.vertical { (y, height) } else { (x, width) };
        let baseline = l.lines.first().map_or(0.0, |ln| ln.baseline);
        // A hard return at every soft wrap: when the wrap falls on a space, replace that space so
        // the text length is unchanged (#18340); otherwise insert a return (not measured for
        // mid-word / after-hyphen wraps keeps today's insert). Collected from this layout, before the hidden text is
        // dropped: every wrap sits before the first hidden byte, so the deletion moves none of them. Offsets are
        // moved back to a character boundary, since a shaped cluster (ß as SS) can end inside a character.
        let boundary = |text: &str, mut at: usize| {
            at = at.min(text.len());
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            at
        };
        let mut breaks: Vec<usize> =
            l.lines.windows(2).filter(|w| !dynamic && w[0].paragraph == w[1].paragraph).map(|w| boundary(&t.text, w[1].range.start)).collect();
        breaks.sort_unstable();
        breaks.dedup();
        // Lines the box hides are dropped (#18341); automation and OK follow this path. Vertical type was not
        // measured there and keeps every character, as before.
        let dropped = if !l.vertical && !dynamic && l.overflows(&t.text) {
            let end = boundary(&t.text, l.lines.last().map_or(0, |ln| ln.range.end));
            let gone = t.text[end..].chars().count();
            replace_text(t, end, t.text.len(), "");
            gone
        } else {
            0
        };
        let l = layout_at(dpi, t);
        for at in breaks.iter().rev() {
            if *at > 0 && t.text.as_bytes().get(*at - 1) == Some(&b' ') {
                replace_text(t, *at - 1, *at, "\n");
            } else {
                replace_text(t, *at, *at, "\n");
            }
        }
        let ax = match first_align(t) {
            TextAlign::Center | TextAlign::JustifyCenter => x + width / 2.0,
            TextAlign::Right | TextAlign::JustifyRight => x + width,
            _ => x,
        };
        t.shape = TextShape::Point;
        // `baseline` is in line space (it already includes the box edge).
        let (tx, ty) = l.to_text(ax, baseline);
        t.transform = then_translate(&t.transform, f64::from(tx), f64::from(ty));
        Ok((breaks.len(), dropped))
    })?;
    let (inserted, dropped) = counts.iter().fold((0, 0), |(a, b), (inserted, dropped)| (a + inserted, b + dropped));
    Ok(json!({"inserted": inserted, "dropped": dropped, "layers": id_list(&ids)}))
}

/// Point text to paragraph text and paragraph text to point text, so one key does both (#11645).
fn toggle_point_paragraph(s: &mut Session, p: &Value) -> Result<Value> {
    if toggles_to_paragraph(s, p).map_err(EngineError::Other)? { to_paragraph(s, p) } else { to_point(s, p) }
}

// ---------- outlines → paths ----------

fn signed_area(knots: &[Knot]) -> f64 {
    let n = knots.len();
    (0..n)
        .map(|i| {
            let (a, b) = (knots[i].anchor, knots[(i + 1) % n].anchor);
            a.x * b.y - b.x * a.y
        })
        .sum::<f64>()
        / 2.0
}

/// One glyph's outline elements as closed subpaths.
fn contours(els: &[PathEl]) -> Vec<Vec<Knot>> {
    let mut out: Vec<Vec<Knot>> = Vec::new();
    let mut cur: Vec<Knot> = Vec::new();
    let p = |v: [f64; 2]| Point::new(v[0], v[1]);
    let finish = |cur: &mut Vec<Knot>, out: &mut Vec<Vec<Knot>>| {
        if cur.len() >= 2 {
            // The closing point duplicates the first anchor: fold its incoming handle in.
            let (f, l) = (cur[0], cur[cur.len() - 1]);
            if (f.anchor.x - l.anchor.x).abs() < 1e-9 && (f.anchor.y - l.anchor.y).abs() < 1e-9 {
                cur[0].in_ctrl = l.in_ctrl;
                cur.pop();
            }
        }
        if cur.len() >= 2 {
            out.push(std::mem::take(cur));
        } else {
            cur.clear();
        }
    };
    for el in els {
        match *el {
            PathEl::MoveTo(a) => {
                finish(&mut cur, &mut out);
                cur.push(Knot::corner(a[0], a[1]));
            }
            PathEl::LineTo(a) => cur.push(Knot::corner(a[0], a[1])),
            PathEl::QuadTo(c, a) => {
                // Exact quadratic → cubic elevation.
                let Some(last) = cur.last_mut() else { continue };
                let s = last.anchor;
                last.out_ctrl = Point::new(s.x + 2.0 / 3.0 * (c[0] - s.x), s.y + 2.0 / 3.0 * (c[1] - s.y));
                let c2 = Point::new(a[0] + 2.0 / 3.0 * (c[0] - a[0]), a[1] + 2.0 / 3.0 * (c[1] - a[1]));
                cur.push(Knot { anchor: p(a), in_ctrl: c2, out_ctrl: p(a), smooth: false });
            }
            PathEl::CurveTo(c1, c2, a) => {
                let Some(last) = cur.last_mut() else { continue };
                last.out_ctrl = p(c1);
                cur.push(Knot { anchor: p(a), in_ctrl: p(c2), out_ctrl: p(a), smooth: false });
            }
            PathEl::Close => finish(&mut cur, &mut out),
        }
    }
    finish(&mut cur, &mut out);
    out
}

/// The type layer's glyph outlines, then its underlines and strikethroughs, as a document-space
/// path. Within each glyph, contours wound like its largest contour combine and the others (counters
/// such as the hole in "o") subtract, which reproduces the nonzero fill under per-subpath path
/// operations.
pub fn text_path(doc: &Document, t: &TextLayer) -> Path {
    let l = layout(doc, t);
    let warp = photocraft_text::render::layout_deform(&l, t);
    let mut subpaths = Vec::new();
    let glyphs = photocraft_text::render::outlines(&l, &t.transform, warp.as_ref());
    // The lines come last, so no glyph's counter cuts a hole into them.
    let lines = photocraft_text::render::decoration_outlines(&l, &t.transform, warp.as_ref());
    for outline in glyphs.into_iter().chain(lines) {
        let cs = contours(&outline);
        let Some(outer) = cs.iter().map(|k| signed_area(k)).max_by(|a, b| a.abs().total_cmp(&b.abs())) else { continue };
        let (fills, holes): (Vec<_>, Vec<_>) = cs.into_iter().partition(|k| signed_area(k).signum() == outer.signum());
        subpaths.extend(fills.into_iter().map(|knots| Subpath { closed: true, knots, op: PathOp::Combine }));
        subpaths.extend(holes.into_iter().map(|knots| Subpath { closed: true, knots, op: PathOp::Subtract }));
    }
    Path::new(subpaths)
}

fn create_work_path(s: &mut Session, p: &Value) -> Result<Value> {
    let id = work_path_target(s, p).map_err(EngineError::Other)?;
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let Some(LayerContent::Text(t)) = d.doc.layer(id).map(|l| &l.content) else { return Err(EngineError::Other("not a type layer".into())) };
    let path = text_path(&d.doc, t);
    let n = path.subpaths.len();
    s.edit("Create Work Path", |doc, _| {
        doc.work_path = Some(path);
        // The reference application drops the selection with this command (#28144).
        doc.selection = None;
        Ok(())
    })?;
    Ok(json!({"subpaths": n}))
}

fn rasterize_type_layer(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = unlocked_targets(s, p, |_| None, check_rasterizable).map_err(EngineError::Other)?;
    crate::type_cmds::rasterize_type_layers(s, &ids)?;
    Ok(json!({"layer": ids.get(lead_index(s, &ids)).map(|id| id.0), "layers": id_list(&ids)}))
}

fn convert_to_shape(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = unlocked_targets(s, p, |_| None, check_text_unlocked).map_err(EngineError::Other)?;
    let names = crate::type_cmds::names_before_convert(s, &ids);
    let n = s.edit("Convert to Shape", |doc, _| {
        let snapshot = doc.clone();
        let mut n = 0;
        for &id in &ids {
            let l = doc.layer_mut(id).ok_or(EngineError::NoLayer(id))?;
            let LayerContent::Text(t) = &l.content else { return Err(EngineError::Other("not a type layer".into())) };
            let color = t.char_runs().first().map_or(t.color, |r| r.style.color);
            let mut sh = ShapeLayer { path: text_path(&snapshot, t), fill: Some(Fill::Solid(color)), ..Default::default() };
            crate::vector_cmds::refresh_shape(&snapshot, &mut sh);
            n += sh.path.subpaths.len();
            l.content = LayerContent::Shape(sh);
            l.psd_blocks.retain(|(k, _)| k != b"TySh");
        }
        for (id, name) in &names {
            doc.layer_mut(*id).ok_or(EngineError::NoLayer(*id))?.name.clone_from(name);
        }
        Ok(n)
    })?;
    crate::type_cmds::end_provisional_names(s, &names);
    Ok(json!({"layer": ids.get(lead_index(s, &ids)).map(|id| id.0), "layers": id_list(&ids), "subpaths": n}))
}

// ---------- type on a path ----------

/// Largest anchor count of a path that type can follow (a hostile document cannot make the
/// layout walk millions of segments).
const MAX_TYPE_PATH_KNOTS: usize = 100_000;

/// The path a type command follows or fills, in document space: the work path (default), a shape
/// layer's path (`"shape":id`) or a saved path from the Paths panel (`"path":name`).
pub fn type_path_source<'a>(doc: &'a Document, p: &Value, cmd: &str) -> Result<&'a Path> {
    let bad = |m: &str| EngineError::BadParams { cmd: cmd.into(), msg: m.into() };
    let shape = p.get("shape").filter(|v| !v.is_null());
    let saved = p.get("path").filter(|v| !v.is_null());
    match (shape, saved) {
        (Some(_), Some(_)) => Err(bad("pass \"shape\" or \"path\", not both")),
        (None, None) => doc.work_path.as_ref().ok_or_else(|| bad("the document has no work path; draw a path or pass \"shape\":layerId or \"path\":name")),
        (Some(v), None) => {
            let id = v.as_u64().ok_or_else(|| bad("\"shape\" must be a layer id"))?;
            match doc.layer(LayerId(id)).map(|l| &l.content) {
                Some(LayerContent::Shape(sh)) => Ok(&sh.path),
                Some(_) => Err(bad("\"shape\" is not a shape layer")),
                None => Err(EngineError::NoLayer(LayerId(id))),
            }
        }
        (None, Some(v)) => {
            let name = v.as_str().ok_or_else(|| bad("\"path\" must be a saved path's name"))?;
            doc.paths.iter().find(|n| n.name == name).map(|n| &n.path).ok_or_else(|| bad(&format!("no saved path named `{name}`")))
        }
    }
}

/// The subpath `type.attachToPath` follows: [`type_path_source`]'s path, subpath `"subpath"`
/// (default 0).
fn path_source(doc: &Document, p: &Value) -> Result<Subpath> {
    let bad = |m: &str| EngineError::BadParams { cmd: "type.attachToPath".into(), msg: m.into() };
    let path = type_path_source(doc, p, "type.attachToPath")?;
    let index = match p.get("subpath") {
        None | Some(Value::Null) => 0,
        Some(v) => v.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or_else(|| bad("\"subpath\" must be a non-negative index"))?,
    };
    let sub = path.subpaths.get(index).ok_or_else(|| bad("the path has no such subpath"))?;
    if sub.knots.len() < 2 {
        return Err(bad("the subpath needs at least two anchor points"));
    }
    if sub.knots.len() > MAX_TYPE_PATH_KNOTS {
        return Err(bad("the subpath has too many anchor points"));
    }
    Ok(sub.clone())
}

/// Attaches the active type layer to a target subpath with optional start offset and flip orientation.
fn attach_to_path(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |m: &str| EngineError::BadParams { cmd: "type.attachToPath".into(), msg: m.into() };
    let start = match p.get("start") {
        None | Some(Value::Null) => 0.0,
        Some(v) => v.as_f64().filter(|n| n.is_finite()).ok_or_else(|| bad("\"start\" must be a finite number of pixels"))? as f32,
    };
    let flip = match p.get("flip") {
        None | Some(Value::Null) => false,
        Some(v) => v.as_bool().ok_or_else(|| bad("\"flip\" must be true or false"))?,
    };
    // A document point: the type starts where the path passes nearest it (the Type tool's click).
    let at = match p.get("at") {
        None | Some(Value::Null) => None,
        Some(v) => {
            let xy = v.as_array().filter(|a| a.len() == 2).and_then(|a| Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?)));
            Some(xy.filter(|(x, y)| x.is_finite() && y.is_finite()).ok_or_else(|| bad("\"at\" must be [x, y] in document pixels"))?)
        }
    };
    if at.is_some() && p.get("start").is_some_and(|v| !v.is_null()) {
        return Err(bad("pass \"start\" or \"at\", not both"));
    }
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if doc.effective_locks(id).all {
        return Err(EngineError::Other("the type layer is locked".into()));
    }
    let sub = path_source(doc, p)?;
    let start = with_text(s, p, "Type on a Path", |t, _| {
        // The path lives in document space; the type layer keeps it in its own text space, so
        // the type lands on the path where it is drawn.
        let inv = t.transform.inverse().ok_or_else(|| EngineError::Other("the type layer's transform cannot be inverted".into()))?;
        let map = |q: Point| inv.apply(q);
        let knots = sub.knots.iter().map(|k| Knot { anchor: map(k.anchor), in_ctrl: map(k.in_ctrl), out_ctrl: map(k.out_ctrl), smooth: k.smooth }).collect();
        let path = Subpath { closed: sub.closed, knots, op: PathOp::Combine };
        if !path.knots.iter().all(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().all(|q| q.x.is_finite() && q.y.is_finite())) {
            return Err(EngineError::Other("the path cannot be mapped into the type layer".into()));
        }
        let start = match at {
            None => start,
            Some((x, y)) => {
                let q = map(Point::new(x, y));
                photocraft_text::warp::arc_length_at(&path, flip, q.x, q.y).ok_or_else(|| bad("the path has no length"))? as f32
            }
        };
        t.shape = TextShape::Path { path, start, end: None, flip, lower_half: false };
        Ok(start)
    })?;
    Ok(json!({"layer": id.0, "start": start, "flip": flip}))
}

/// The type layer's own path in document space: what the Direct Selection tool shows and edits, as
/// the reference application's Type Path. Type on a path follows it (#9114); area type wraps inside
/// it, every subpath with its operation (#12313). `None` for point and paragraph text.
pub fn type_path(t: &TextLayer) -> Option<Path> {
    let path = match &t.shape {
        TextShape::Path { path, .. } => path,
        TextShape::Area { path } => return Some(path.transform(&t.transform)),
        _ => return None,
    };
    let map = |q: Point| t.transform.apply(q);
    let knots = path.knots.iter().map(|k| Knot { anchor: map(k.anchor), in_ctrl: map(k.in_ctrl), out_ctrl: map(k.out_ctrl), smooth: k.smooth }).collect();
    Some(Path::new(vec![Subpath { closed: path.closed, knots, op: path.op }]))
}

/// Puts an edited [`type_path`] back into `t` (its text space). Type on a path keeps where the type
/// starts and which side it runs on, and must still be one subpath with two or more points; area
/// type must still enclose an area, and its text wraps again inside the edited path.
pub fn set_type_path(t: &mut TextLayer, edited: &Path) -> Result<()> {
    if matches!(t.shape, TextShape::Area { .. }) {
        return set_area_path(t, edited);
    }
    let TextShape::Path { start, end, flip, lower_half, .. } = &t.shape else { return Err(EngineError::Other("the type layer is not on a path".into())) };
    let (start, end, flip, lower_half) = (*start, *end, *flip, *lower_half);
    let [sub] = edited.subpaths.as_slice() else { return Err(EngineError::Other("type on a path follows one path".into())) };
    if sub.knots.len() < 2 {
        return Err(EngineError::Other("type on a path needs a path of two or more points".into()));
    }
    if sub.knots.len() > MAX_TYPE_PATH_KNOTS {
        return Err(EngineError::Other("the type path has too many anchor points".into()));
    }
    let inv = t.transform.inverse().ok_or_else(|| EngineError::Other("the type layer's transform cannot be inverted".into()))?;
    let map = |q: Point| inv.apply(q);
    let knots: Vec<Knot> =
        sub.knots.iter().map(|k| Knot { anchor: map(k.anchor), in_ctrl: map(k.in_ctrl), out_ctrl: map(k.out_ctrl), smooth: k.smooth }).collect();
    if !knots.iter().all(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().all(|q| q.x.is_finite() && q.y.is_finite())) {
        return Err(EngineError::Other("the path cannot be mapped into the type layer".into()));
    }
    t.shape = TextShape::Path { path: Subpath { closed: sub.closed, knots, op: sub.op }, start, end, flip, lower_half };
    Ok(())
}

/// [`set_type_path`] for area type (#12313): the edited path, mapped into text space, replaces the
/// one the text wraps inside, within the limits `type.fillPath` sets. An edit that leaves no area
/// (the path dragged flat, its last closed subpath opened) is refused, so the text never loses its
/// area.
fn set_area_path(t: &mut TextLayer, edited: &Path) -> Result<()> {
    let knots = edited.subpaths.iter().fold(0usize, |n, s| n.saturating_add(s.knots.len()));
    if knots > photocraft_text::area::MAX_AREA_KNOTS {
        return Err(EngineError::Other("the type path has too many anchor points".into()));
    }
    let inv = t.transform.inverse().ok_or_else(|| EngineError::Other("the type layer's transform cannot be inverted".into()))?;
    let path = edited.transform(&inv);
    if !path.subpaths.iter().flat_map(|s| s.knots.iter()).all(|k| [k.anchor, k.in_ctrl, k.out_ctrl].iter().all(|q| q.x.is_finite() && q.y.is_finite())) {
        return Err(EngineError::Other("the path cannot be mapped into the type layer".into()));
    }
    let area = photocraft_text::area::AreaShape::new(&path, t.orientation == Orientation::Vertical);
    if area.is_none() && path.subpaths.iter().any(|s| !s.knots.is_empty()) && photocraft_text::area::path_bounds(&path).is_none() {
        return Err(EngineError::Other("the type path has a point beyond the largest coordinate area type allows (10,000,000 px)".into()));
    }
    if !area.is_some_and(|a| a.encloses_area()) {
        return Err(EngineError::Other("area type needs a closed path that encloses an area".into()));
    }
    t.shape = TextShape::Area { path };
    Ok(())
}

fn is_path_text(s: &Session) -> std::result::Result<(), String> {
    match active_text(s)?.shape {
        TextShape::Path { .. } | TextShape::Area { .. } => Ok(()),
        _ => Err("the type layer is not on a path".into()),
    }
}

/// Validates that the active layer contains path text eligible for placement adjustments.
fn is_path_placement_text(s: &Session) -> std::result::Result<(), String> {
    match active_text(s)?.shape {
        TextShape::Path { .. } => Ok(()),
        _ => Err("the type layer is not on a path".into()),
    }
}

/// Updates the path text placement range (`start`, `end`) and `flip` orientation, validating boundaries against curve geometry.
fn set_path_placement(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |msg: &str| EngineError::BadParams { cmd: "type.setPathPlacement".into(), msg: msg.into() };
    if !p.is_object() {
        return Err(bad("params must be an object"));
    }
    let start = p
        .get("start")
        .map(|v| {
            let n = v.as_f64().ok_or_else(|| bad("start must be a finite number representable as f32"))?;
            let n = n as f32;
            if n.is_finite() { Ok(n) } else { Err(bad("start must be a finite number representable as f32")) }
        })
        .transpose()?;
    let end = p
        .get("end")
        .map(|v| {
            if v.is_null() {
                return Ok(None);
            }
            let n = v.as_f64().ok_or_else(|| bad("end must be null or a finite number representable as f32"))? as f32;
            if n.is_finite() { Ok(Some(n)) } else { Err(bad("end must be null or a finite number representable as f32")) }
        })
        .transpose()?;
    let flip = p.get("flip").map(|v| v.as_bool().ok_or_else(|| bad("flip must be a boolean"))).transpose()?;
    let lower_half = p.get("lowerHalf").map(|v| v.as_bool().ok_or_else(|| bad("lowerHalf must be a boolean"))).transpose()?;
    let id = layer_param(s, p)?;
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let locks = doc.effective_locks(id);
    if locks.position || locks.all {
        return Err(EngineError::Other("the type layer's position is locked".into()));
    }
    with_text(s, p, "Set Path Placement", |t, _| {
        let vertical = t.orientation == photocraft_doc::text::Orientation::Vertical;
        let TextShape::Path { path, start: current_start, end: current_end, flip: current_flip, lower_half: current_lower_half } = &mut t.shape else {
            return Err(EngineError::Other("the type layer is not path text".into()));
        };
        let mut new_end = end.unwrap_or(*current_end);
        let mut new_start = start.unwrap_or(*current_start);
        let validate_range = start.is_some() || end.is_some();
        if validate_range && new_end.is_some_and(|end| end < new_start) {
            return Err(bad("end must not be before start"));
        }
        if validate_range {
            if let Some(mut end_val) = new_end {
                if !new_start.is_finite() || !end_val.is_finite() {
                    return Err(bad("range must be finite"));
                }
                let geometry = photocraft_text::warp::PathGeometry::new(path, false)
                    .filter(|geometry| geometry.length().is_finite() && geometry.length() > 0.0)
                    .ok_or_else(|| bad("path must have a finite nonzero length"))?;
                if !path.closed {
                    let length = geometry.length();
                    let max_f32 = length as f32;
                    if new_start < 0.0 || new_start > max_f32 || end_val > max_f32 {
                        return Err(bad("range must lie on the path"));
                    }
                    let canonical_max = geometry.canonical_length_f32();
                    if end_val > canonical_max {
                        end_val = canonical_max;
                    }
                    if new_start > canonical_max {
                        new_start = canonical_max;
                    }
                    new_end = Some(end_val);
                }
                *current_start = new_start;
            } else if let Some(start_val) = start {
                if !path.closed {
                    let geometry = photocraft_text::warp::PathGeometry::new(path, false)
                        .filter(|geometry| geometry.length().is_finite() && geometry.length() > 0.0)
                        .ok_or_else(|| bad("path must have a finite nonzero length"))?;
                    let length = geometry.length();
                    let max_f32 = length as f32;
                    if start_val < 0.0 || start_val > max_f32 {
                        return Err(bad("range must lie on the path"));
                    }
                    let canonical_max = geometry.canonical_length_f32();
                    new_start = start_val.min(canonical_max);
                }
                *current_start = new_start;
            }
            *current_end = new_end;
        }
        if let Some(flip) = flip {
            *current_flip = flip;
        }
        if let Some(lower_half) = lower_half {
            *current_lower_half = lower_half;
        }
        let mut result = json!({"start": *current_start, "end": *current_end, "flip": *current_flip, "lowerHalf": *current_lower_half});
        // Kept in the layer, but the lines after the first stay on the first line's run until the type is horizontal
        // and the path closed.
        if *current_lower_half && vertical {
            result["note"] = json!("lowerHalf is saved but has no effect on vertical type");
        } else if *current_lower_half && !path.closed {
            result["note"] = json!("lowerHalf is saved but has no effect on an open path");
        }
        Ok(result)
    })
}

fn detach_from_path(s: &mut Session, p: &Value) -> Result<Value> {
    let id = layer_param(s, p)?;
    with_text(s, p, "Release Type from Path", |t, _| {
        match &t.shape {
            TextShape::Path { .. } => {
                // Point text starts where the type started on the path.
                let origin = photocraft_text::warp::Warp::on_path(&t.shape).map_or((0.0, 0.0), |w| w.apply(0.0, 0.0));
                t.shape = TextShape::Point;
                t.transform = then_translate(&t.transform, origin.0, origin.1);
            }
            // Area type keeps wrapping, in a text box over the path's bounds.
            TextShape::Area { path } => {
                let (x0, y0, x1, y1) = photocraft_text::area::path_bounds(path)
                    .ok_or_else(|| EngineError::Other("the area type's path is empty or has coordinates that aren't finite".into()))?;
                t.shape = TextShape::Box { x: x0 as f32, y: y0 as f32, width: ((x1 - x0) as f32).max(1.0), height: ((y1 - y0) as f32).max(1.0) };
            }
            _ => return Err(EngineError::Other("the type layer is not on a path".into())),
        }
        Ok(())
    })?;
    Ok(json!({"layer": id.0}))
}

// ---------- warp ----------

/// Why Warp Text refuses the layers `p` targets: one of them has its position locked (#32434). The dialog's alert and
/// the command say the same. A position lock held by an enclosing group and a warp of the text being edited aren't
/// measured and pass. Lock All alone passes too: the run refuses it on its own.
pub fn warp_text_refusal(s: &Session, p: &Value) -> Option<&'static str> {
    let ids = format_targets(s, p).ok()?;
    let doc = &s.active()?.doc;
    if !ids.iter().any(|id| Some(*id) != s.edited_text_layer && doc.layer(*id).is_some_and(|l| l.locks.position)) {
        return None;
    }
    Some(if ids.len() > 1 { WARP_TEXT_ONE_LOCKED } else { WARP_TEXT_LOCKED })
}

/// [`warp_text_refusal`] for a single layer.
pub const WARP_TEXT_LOCKED: &str = "Warp Text can't change this layer because the layer is locked.";

/// [`warp_text_refusal`] for several layers.
pub const WARP_TEXT_ONE_LOCKED: &str = "Warp Text can't change these layers because one of the layers is locked.";

fn warp_text(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "type.warpText";
    let style = p.get("style").and_then(Value::as_str).unwrap_or("arc");
    // Warp Text can't make a Cylinder, only keep the one Edit > Transform > Warp gave the layer (#28577).
    if photocraft_geom::warp::WarpStyle::parse(style) == Some(photocraft_geom::warp::WarpStyle::Cylinder) {
        // Nothing is edited, so every target stays as it is, saved pixels and PSD record included.
        let targets = crate::type_cmds::format_targets(s, p)?;
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        let warp_of = |id: &photocraft_doc::LayerId| match doc.layer(*id).map(|l| &l.content) {
            Some(LayerContent::Text(t)) => t.warp.as_ref().filter(|w| photocraft_text::warp::is_cylinder(w)),
            _ => None,
        };
        let Some(kept) = targets.iter().find_map(warp_of) else {
            let msg = "no selected type layer has a cylinder to keep: edit.transform.warp gives type a cylinder".into();
            return Err(EngineError::BadParams { cmd: cmd.into(), msg });
        };
        return Ok(json!({"warp": kept, "changed": false}));
    }
    let psd =
        photocraft_text::warp::psd_style(style).ok_or_else(|| EngineError::BadParams { cmd: cmd.into(), msg: format!("unknown warp style \"{style}\"") })?;
    let f = |k: &str, d: f64| p.get(k).and_then(Value::as_f64).unwrap_or(d).clamp(-100.0, 100.0) as f32;
    let warp = (psd != "warpNone").then(|| TextWarp {
        style: psd.into(),
        value: f("bend", 50.0),
        horizontal_distortion: f("horizontalDistortion", 0.0),
        vertical_distortion: f("verticalDistortion", 0.0),
        horizontal: p.get("orientation").and_then(Value::as_str) != Some("vertical"),
        ..Default::default()
    });
    let out = json!({"warp": warp});
    if let Some(message) = warp_text_refusal(s, p) {
        return Err(EngineError::Other(message.into()));
    }
    with_text_targets(s, p, "Warp Text", |t, _| {
        t.warp = warp.clone();
        Ok(())
    })?;
    Ok(out)
}

// ---------- OpenType toggles ----------

/// The OpenType tags of Type › OpenType › Stylistic Sets: `STYLISTIC_SET_TAGS[n - 1]` is Set n.
pub const STYLISTIC_SET_TAGS: [&str; 20] = [
    "ss01", "ss02", "ss03", "ss04", "ss05", "ss06", "ss07", "ss08", "ss09", "ss10", "ss11", "ss12", "ss13", "ss14", "ss15", "ss16", "ss17", "ss18", "ss19",
    "ss20",
];

/// OpenType figure tags Type › OpenType › Numerals clears or sets (`lnum`/`onum`/`pnum`/`tnum`).
pub const NUMERAL_FEATURE_TAGS: [&str; 4] = ["lnum", "onum", "pnum", "tnum"];

/// One item of Type › OpenType › Numerals (Adobe figure-style radio set).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumeralsStyle {
    Default,
    Lining,
    Oldstyle,
    Proportional,
    Tabular,
    ProportionalLining,
    TabularLining,
    ProportionalOldstyle,
    TabularOldstyle,
}

impl NumeralsStyle {
    /// Command-id suffix after `type.openType.numerals.`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Lining => "lining",
            Self::Oldstyle => "oldstyle",
            Self::Proportional => "proportional",
            Self::Tabular => "tabular",
            Self::ProportionalLining => "proportionalLining",
            Self::TabularLining => "tabularLining",
            Self::ProportionalOldstyle => "proportionalOldstyle",
            Self::TabularOldstyle => "tabularOldstyle",
        }
    }

    /// Menu label for this numerals style.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Lining => "Lining",
            Self::Oldstyle => "Oldstyle",
            Self::Proportional => "Proportional",
            Self::Tabular => "Tabular",
            Self::ProportionalLining => "Proportional Lining",
            Self::TabularLining => "Tabular Lining",
            Self::ProportionalOldstyle => "Proportional Oldstyle",
            Self::TabularOldstyle => "Tabular Oldstyle",
        }
    }

    /// Parse a `type.openType.numerals.*` suffix.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|style| style.id() == id)
    }

    /// Every Numerals menu item, in menu order.
    pub const ALL: [Self; 9] = [
        Self::Default,
        Self::Lining,
        Self::Oldstyle,
        Self::Proportional,
        Self::Tabular,
        Self::ProportionalLining,
        Self::TabularLining,
        Self::ProportionalOldstyle,
        Self::TabularOldstyle,
    ];

    /// OpenType tags this style turns on (the other [`NUMERAL_FEATURE_TAGS`] are cleared).
    pub const fn tags(self) -> &'static [&'static str] {
        match self {
            Self::Default => &[],
            Self::Lining => &["lnum"],
            Self::Oldstyle => &["onum"],
            Self::Proportional => &["pnum"],
            Self::Tabular => &["tnum"],
            Self::ProportionalLining => &["pnum", "lnum"],
            Self::TabularLining => &["tnum", "lnum"],
            Self::ProportionalOldstyle => &["pnum", "onum"],
            Self::TabularOldstyle => &["tnum", "onum"],
        }
    }
}

/// OpenType tags of the Position list (Properties › Type Options): each position turns its own tags on and the others off.
/// Subscript/Inferior asks for the font's subscripts (`subs`) and, for a font that has only those, its scientific inferiors
/// (`sinf`); a glyph the first replaced is not replaced again.
pub const POSITION_FEATURE_TAGS: [&str; 5] = ["sups", "subs", "sinf", "numr", "dnom"];

/// One entry of the Position list: the default position or one of the font's own raised, lowered or fraction forms. The
/// scaled superscript and subscript of the Character panel (`FontBaseline`) are a separate setting and stay as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpenTypePosition {
    Default,
    Superior,
    Inferior,
    Numerator,
    Denominator,
}

impl OpenTypePosition {
    /// Every entry, in the list's order.
    pub const ALL: [Self; 5] = [Self::Default, Self::Superior, Self::Inferior, Self::Numerator, Self::Denominator];

    /// Command-id suffix after `type.openType.position.`.
    pub const fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Superior => "superior",
            Self::Inferior => "inferior",
            Self::Numerator => "numerator",
            Self::Denominator => "denominator",
        }
    }

    /// The entry's label.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Default => "Default Position",
            Self::Superior => "Superscript/Superior",
            Self::Inferior => "Subscript/Inferior",
            Self::Numerator => "Numerator",
            Self::Denominator => "Denominator",
        }
    }

    /// Parse a `type.openType.position.*` suffix.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|position| position.id() == id)
    }

    /// OpenType tags this position turns on (the other [`POSITION_FEATURE_TAGS`] are cleared).
    pub const fn tags(self) -> &'static [&'static str] {
        match self {
            Self::Default => &[],
            Self::Superior => &["sups"],
            Self::Inferior => &["subs", "sinf"],
            Self::Numerator => &["numr"],
            Self::Denominator => &["dnom"],
        }
    }
}

/// OpenType tags of Type › OpenType's Japanese glyph forms (`jp78`, `expt`, `trad`): at most one
/// is on per run.
pub const JAPANESE_FORM_TAGS: [&str; 3] = ["jp78", "expt", "trad"];

/// The Japanese glyph form of a run: the default form or one of the three Type › OpenType rows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JapaneseForm {
    Default,
    Jp78,
    Expert,
    Traditional,
}

impl JapaneseForm {
    /// The three menu rows, in menu order.
    pub const ROWS: [Self; 3] = [Self::Jp78, Self::Expert, Self::Traditional];

    /// Command-id suffix after `type.openType.` (`default` is not a row).
    pub const fn id(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Jp78 => "japanese78",
            Self::Expert => "japaneseExpert",
            Self::Traditional => "japaneseTraditional",
        }
    }

    /// The OpenType tag this form turns on; `None` for the default form.
    pub const fn tag(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Jp78 => Some("jp78"),
            Self::Expert => Some("expt"),
            Self::Traditional => Some("trad"),
        }
    }

    /// The row for a `type.openType.*` suffix (`japanese78`, `japaneseExpert`, `japaneseTraditional`).
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ROWS.into_iter().find(|f| f.id() == id)
    }
}

/// The Japanese glyph form of a character style: the first of [`JAPANESE_FORM_TAGS`] that is on.
pub fn japanese_form_of(st: &photocraft_doc::text::CharStyle) -> JapaneseForm {
    JapaneseForm::ROWS.into_iter().find(|f| f.tag().is_some_and(|tag| feature_on(st, tag))).unwrap_or(JapaneseForm::Default)
}

/// Japanese glyph form at character `ci` of `t` (same run pick as [`feature_on_at`]).
pub fn japanese_form_at(t: &TextLayer, ci: usize) -> JapaneseForm {
    style_at(t, ci).map_or(JapaneseForm::Default, |st| japanese_form_of(&st))
}

/// Whether a Japanese glyph-form row is available for `st`: the run's language is Japanese and its
/// font has the form's feature (`has_feature(style, tag)`, a font lookup). As measured, a Latin
/// font with Japanese as the language and a Japanese font with another language both grey it.
pub fn japanese_form_available(
    st: &photocraft_doc::text::CharStyle,
    form: JapaneseForm,
    has_feature: impl FnOnce(&photocraft_doc::text::CharStyle, &str) -> bool,
) -> bool {
    let japanese = photocraft_text::cjk::locale_script(st.language.as_deref()) == Some(photocraft_text::cjk::CjkScript::Japanese);
    japanese && form.tag().is_some_and(|tag| has_feature(st, tag))
}

/// Is the OpenType toggle `tag` on for a character style? (`liga`/`dlig` have dedicated fields.)
/// The toggle is the style's first entry for the tag, on at 1; a character's own alternate follows it.
/// The shaper applies `calt` without an entry and at any value but 0, so Contextual Alternates reads as on then (#32338).
pub fn feature_on(st: &photocraft_doc::text::CharStyle, tag: &str) -> bool {
    match tag {
        "liga" => st.ligatures,
        "dlig" => st.discretionary_ligatures,
        _ => st.features.iter().find(|f| f.tag == tag).map_or(tag == "calt", |f| f.value == 1 || (tag == "calt" && f.value > 0)),
    }
}

/// The character style at character `ci` of `t`: its run's, or past the end the last run's.
pub fn style_at(t: &TextLayer, ci: usize) -> Option<photocraft_doc::text::CharStyle> {
    let at = byte_index(&t.text, ci);
    let mut end = 0usize;
    let mut last = None;
    for run in t.char_runs() {
        end = end.saturating_add(run.len);
        if at < end {
            return Some(run.style);
        }
        last = Some(run.style);
    }
    last
}

/// Is the OpenType toggle `tag` on at character `ci` of `t`? Past the end it reads the last run.
pub fn feature_on_at(t: &TextLayer, ci: usize, tag: &str) -> bool {
    style_at(t, ci).is_some_and(|st| feature_on(&st, tag))
}

/// Which Numerals menu item matches `st`'s figure tags? `None` when the mix is not a menu item.
pub fn numerals_style_of(st: &photocraft_doc::text::CharStyle) -> Option<NumeralsStyle> {
    NumeralsStyle::ALL.into_iter().find(|style| NUMERAL_FEATURE_TAGS.iter().all(|tag| feature_on(st, tag) == style.tags().contains(tag)))
}

/// Numerals style at character `ci` of `t` (same run pick as [`feature_on_at`]).
pub fn numerals_style_at(t: &TextLayer, ci: usize) -> Option<NumeralsStyle> {
    style_at(t, ci).and_then(|st| numerals_style_of(&st))
}

fn set_feature(st: &mut photocraft_doc::text::CharStyle, tag: &str, on: bool) {
    match tag {
        "liga" => st.ligatures = on,
        "dlig" => st.discretionary_ligatures = on,
        _ => {
            // A character's own alternate from a PSD follows the flag (`feature_on`) as a later
            // entry; Photoshop keeps it apart from the flag, so only the flag changes.
            let first = st.features.iter().position(|f| f.tag == tag);
            if let Some(i) = first.filter(|&i| st.features[i + 1..].iter().any(|f| f.tag == tag)) {
                st.features[i].value = u16::from(on);
                return;
            }
            st.features.retain(|f| f.tag != tag);
            // Contextual Alternates is on without an entry, so its "off" is stored.
            if on || tag == "calt" {
                st.features.push(FontFeature { tag: tag.into(), value: u16::from(on) });
            }
        }
    }
}

fn apply_numerals(st: &mut photocraft_doc::text::CharStyle, style: NumeralsStyle) {
    let on = style.tags();
    for tag in NUMERAL_FEATURE_TAGS {
        set_feature(st, tag, on.contains(&tag));
    }
}

/// Changes the OpenType features of the targets as one history step with the reference application's name (#27153): Set
/// Character Style, or Edit Type Layer inside a text edit. The type editor sends its layer with its typing session's
/// key, `type-` and a number.
fn with_opentype_targets(s: &mut Session, p: &Value, f: impl FnMut(&mut TextLayer, (usize, usize)) -> Result<()>) -> Result<()> {
    const EDIT: &str = "Edit Type Layer";
    let key = p.get("coalesce").and_then(Value::as_str).filter(|key| p.get("layer").is_some() && key.starts_with("type-"));
    with_text_targets(s, p, if key.is_some() { EDIT } else { "Set Character Style" }, f)?;
    // A size or colour chosen before it in the same edit opened the edit's state under `type.setStyle`'s name.
    if let Some(st) = s.active_mut()
        && key.is_some()
        && st.coalesce.as_deref() == key
        && matches!(st.history.current_label(), "Set Character Style" | "Set Paragraph Style" | "Set Type Style")
    {
        st.history.set_current_label(EDIT);
    }
    Ok(())
}

fn set_numerals(s: &mut Session, p: &Value, style: NumeralsStyle) -> Result<Value> {
    with_opentype_targets(s, p, |t, (a, b)| {
        style_range(t, a.min(b), a.max(b), &|st| apply_numerals(st, style));
        Ok(())
    })?;
    Ok(json!({"numerals": style.id()}))
}

/// Which Position entry matches `st`'s position tags? `None` when the mix is not an entry (tags set another way).
pub fn position_of(st: &photocraft_doc::text::CharStyle) -> Option<OpenTypePosition> {
    OpenTypePosition::ALL.into_iter().find(|position| POSITION_FEATURE_TAGS.iter().all(|tag| feature_on(st, tag) == position.tags().contains(tag)))
}

/// Position at character `ci` of `t` (same run pick as [`feature_on_at`]).
pub fn position_at(t: &TextLayer, ci: usize) -> Option<OpenTypePosition> {
    style_at(t, ci).and_then(|st| position_of(&st))
}

fn apply_position(st: &mut photocraft_doc::text::CharStyle, position: OpenTypePosition) {
    let on = position.tags();
    for tag in POSITION_FEATURE_TAGS {
        set_feature(st, tag, on.contains(&tag));
    }
}

/// The Position list's entries: one either-or value per run, set on every target as one history step.
fn set_position(s: &mut Session, p: &Value, position: OpenTypePosition) -> Result<Value> {
    with_opentype_targets(s, p, |t, (a, b)| {
        style_range(t, a.min(b), a.max(b), &|st| apply_position(st, position));
        Ok(())
    })?;
    Ok(json!({"position": position.id()}))
}

/// The type layer and character a toggle's default direction reads: the active layer among the
/// targets (else the first one) at the range start on a single layer, else at the first character.
fn representative_start<'s>(s: &'s Session, p: &Value) -> Result<(Option<&'s TextLayer>, usize)> {
    let ids = format_targets(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let representative = st.active_layer.filter(|id| ids.contains(id)).or_else(|| ids.first().copied());
    let start_char = if p.get("layers").is_none() || p.get("layer").is_some() {
        p.get("range").and_then(Value::as_array).filter(|r| r.len() == 2).map_or(0, |r| {
            let a = r.first().and_then(Value::as_u64).unwrap_or(0);
            let b = r.get(1).and_then(Value::as_u64).unwrap_or(a);
            usize::try_from(a.min(b)).unwrap_or(usize::MAX)
        })
    } else {
        0
    };
    let text = representative.and_then(|id| st.doc.layer(id)).and_then(|l| match &l.content {
        LayerContent::Text(t) => Some(t),
        _ => None,
    });
    Ok((text, start_char))
}

fn apply_japanese_form(st: &mut photocraft_doc::text::CharStyle, form: JapaneseForm) {
    for tag in JAPANESE_FORM_TAGS {
        set_feature(st, tag, form.tag() == Some(tag));
    }
}

/// Type › OpenType › Japanese 78 / Expert / Traditional: one either-or value per run. Choosing the
/// form the edit starts on goes back to the default form; `"on": false` clears the form only where
/// it is set.
fn set_japanese_form(s: &mut Session, p: &Value, form: JapaneseForm) -> Result<Value> {
    let (t, start_char) = representative_start(s, p)?;
    let cur = t.is_some_and(|t| japanese_form_at(t, start_char) == form);
    let on = p.get("on").and_then(Value::as_bool).unwrap_or(!cur);
    with_opentype_targets(s, p, |t, (a, b)| {
        style_range(t, a.min(b), a.max(b), &|st| {
            if on {
                apply_japanese_form(st, form);
            } else if japanese_form_of(st) == form {
                apply_japanese_form(st, JapaneseForm::Default);
            }
        });
        Ok(())
    })?;
    Ok(json!({"japaneseForm": if on { form.id() } else { JapaneseForm::Default.id() }, "on": on}))
}

fn toggle_opentype(s: &mut Session, p: &Value, tag: &'static str) -> Result<Value> {
    let on = if let Some(on) = p.get("on").and_then(Value::as_bool) {
        on
    } else if matches!(tag, "liga" | "calt" | "dlig" | "swsh" | "onum" | "salt" | "titl" | "ornm" | "ordn" | "frac")
        && (p.get("range").is_none() || (p.get("layers").is_some() && p.get("layer").is_none()))
    {
        // A mixed layer selection turns on. Each whole layer votes with its first character.
        let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
        format_targets(s, p)?.into_iter().any(|id| matches!(doc.layer(id).map(|l| &l.content), Some(LayerContent::Text(t)) if !feature_on_at(t, 0, tag)))
    } else {
        let (t, start_char) = representative_start(s, p)?;
        !t.is_some_and(|t| feature_on_at(t, start_char, tag))
    };
    with_opentype_targets(s, p, |t, (a, b)| {
        style_range(t, a.min(b), a.max(b), &|st| set_feature(st, tag, on));
        Ok(())
    })?;
    Ok(json!({"feature": tag, "on": on}))
}

/// The tag of the Kana row: the font's horizontal kana alternates (#18312).
pub const KANA_FEATURE_TAG: &str = "hkna";

/// The tag of the Roman Italics row: the font's own italic forms for the Latin letters (#18312).
pub const ROMAN_ITALIC_FEATURE_TAG: &str = "ital";

/// The Proportional Metrics row: shown greyed and checked, as measured (#18312).
pub const PROPORTIONAL_METRICS_COMMAND: &str = "type.openType.proportionalMetrics";

/// Does a run's text language read as Japanese? The Character panel's language tags are BCP 47, so
/// plain `ja` and every region subtag (`ja-JP`) count; other languages, and a run with no language
/// set, do not.
pub fn language_is_japanese(language: Option<&str>) -> bool {
    language.is_some_and(|tag| tag.split(['-', '_']).next().is_some_and(|primary| primary.eq_ignore_ascii_case("ja")))
}

/// The first run of `t` overlapping bytes `a..b` whose text language is Japanese (#18312).
fn japanese_run(t: &TextLayer, a: usize, b: usize) -> Option<photocraft_doc::text::CharStyle> {
    let (a, b) = (a.min(b), a.max(b));
    let mut at = 0usize;
    for run in t.char_runs() {
        let (rs, re) = (at, at + run.len);
        at = re;
        if rs < b && re > a && language_is_japanese(run.style.language.as_deref()) {
            return Some(run.style);
        }
    }
    None
}

/// Does the face `style` selects have the OpenType feature `tag`?
fn face_has_feature(style: &photocraft_doc::text::CharStyle, tag: &str) -> bool {
    photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).fonts.style_has_feature(style, tag)
}

/// Does a run of `t` over bytes `a..b` offer the Japanese OpenType toggle `tag`: its text language is
/// Japanese and its font has the feature, the rule of the reference application's Japanese rows (#18312)?
fn japanese_run_offers_bytes(t: &TextLayer, a: usize, b: usize, tag: &str) -> bool {
    let (a, b) = (a.min(b), a.max(b));
    let mut at = 0usize;
    t.char_runs().into_iter().any(|run| {
        let (rs, re) = (at, at + run.len);
        at = re;
        rs < b && re > a && language_is_japanese(run.style.language.as_deref()) && face_has_feature(&run.style, tag)
    })
}

/// Does a run of `t` over characters `a..b` offer the Japanese OpenType toggle `tag` (Japanese text
/// in a font that has the feature)? The Type menu uses this for an inline edit's selection (#18312).
pub fn japanese_run_offers(t: &TextLayer, a: usize, b: usize, tag: &str) -> bool {
    let (a, b) = (a.min(b), a.max(b));
    japanese_run_offers_bytes(t, byte_index(&t.text, a), byte_index(&t.text, b), tag)
}

/// Is the Japanese OpenType toggle `tag` on in the first Japanese run over characters `a..b` of
/// `t` — the same run `toggle_japanese_feature` reads for its direction and writes? `None` when
/// that range holds no Japanese run. The menu's Kana and Roman Italics checkmarks use this so the
/// row and the command agree on a mixed-language selection (#18312 review).
pub fn japanese_feature_state(t: &TextLayer, a: usize, b: usize, tag: &str) -> Option<bool> {
    let (a, b) = (a.min(b), a.max(b));
    japanese_run(t, byte_index(&t.text, a), byte_index(&t.text, b)).map(|style| feature_on(&style, tag))
}

/// Kana and Roman Italics need a Japanese run in a font that has the row's feature, like the
/// Japanese form rows of the reference application (#18312). This is the parameterless rule the
/// menus and `command.list` show: it holds as soon as any layer the command would target has such
/// a run, because the write itself only touches the Japanese runs of that target set.
fn has_japanese_format_target(s: &Session, tag: &str) -> std::result::Result<(), String> {
    japanese_format_target(s, tag, &Value::Null)
}

/// The precondition of Kana and Roman Italics for a call that lists its `"layers"`: judged on those
/// layers, which are the ones the command writes, not on the selection (#18312 review). A call
/// naming one `"layer"` is judged with that layer active (`explicit_layer_enabled`). An orientation
/// call that names its layers is judged on the layers it names, not on the selection, and is not greyed by
/// a lock (#32350): the run checks the locks of the layers it names, and `orientation_lock_refusal` checks them
/// before a floating selection drops. A named layer the document doesn't have passes, so the run (or that check) reports
/// it with the document's layers instead of a disabled command. `None` for other commands and calls.
pub(crate) fn japanese_feature_enabled_with(id: &str, s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    if matches!(id, "type.orientation.horizontal" | "type.orientation.vertical") {
        let named = ["layer", "layers"].iter().any(|key| p.get(key).is_some_and(|v| !v.is_null()));
        return named.then(|| match format_targets(s, p) {
            Err(EngineError::NoLayer(_)) => Ok(()),
            r => r.map(|_| ()).map_err(|e| e.to_string()),
        });
    }
    let tag = match id {
        "type.openType.kana" => KANA_FEATURE_TAG,
        "type.openType.romanItalics" => ROMAN_ITALIC_FEATURE_TAG,
        _ => return None,
    };
    (p.get("layers").is_some() && p.get("layer").is_none()).then(|| japanese_format_target(s, tag, p))
}

/// [`has_japanese_format_target`] over the layers `p` targets, each over its whole text.
fn japanese_format_target(s: &Session, tag: &str, p: &Value) -> std::result::Result<(), String> {
    let ids = format_targets(s, p).map_err(|e| e.to_string())?;
    let st = s.active().ok_or("no document open".to_string())?;
    let texts = || ids.iter().filter_map(|id| st.doc.layer(*id)).filter_map(|l| if let LayerContent::Text(t) = &l.content { Some(t) } else { None });
    if texts().any(|t| japanese_run_offers_bytes(t, 0, t.text.len(), tag)) {
        Ok(())
    } else if texts().any(|t| japanese_run(t, 0, t.text.len()).is_some()) {
        Err(format!("the font of the targeted Japanese text has no {tag} feature"))
    } else {
        Err("no targeted run has Japanese as its text language".into())
    }
}

/// The byte range [`with_text_targets`] styles for these parameters.
fn feature_byte_range(t: &TextLayer, p: &Value) -> (usize, usize) {
    if p.get("layers").is_some() && p.get("layer").is_none() {
        return (0, t.text.len());
    }
    match p.get("range").and_then(Value::as_array).filter(|r| r.len() == 2) {
        Some(r) => {
            let a = r.first().and_then(Value::as_u64).unwrap_or(0) as usize;
            let b = r.get(1).and_then(Value::as_u64).unwrap_or(a as u64) as usize;
            let (a, b) = (a.min(b), a.max(b));
            (byte_index(&t.text, a), byte_index(&t.text, b))
        }
        None => (0, t.text.len()),
    }
}

/// Is the Japanese OpenType toggle `tag` on in the run a Kana / Roman Italics call with params `p`
/// reads for its direction: the first Japanese run, in target order, of the range each target is
/// written over? `None` when the targets hold no Japanese run there. The Type menu's checkmark
/// reads this with the params its click sends, so the row shows what the click turns off (#18312).
pub fn japanese_feature_current(s: &Session, p: &Value, tag: &str) -> Result<Option<bool>> {
    let ids = format_targets(s, p)?;
    let st = s.active().ok_or(EngineError::NoDocument)?;
    Ok(ids.iter().find_map(|id| {
        st.doc.layer(*id).and_then(|l| match &l.content {
            LayerContent::Text(t) => {
                let (a, b) = feature_byte_range(t, p);
                japanese_run(t, a, b).map(|style| feature_on(&style, tag))
            }
            _ => None,
        })
    }))
}

/// The Japanese toggles: `hkna` / `ital` go on the Japanese runs of the target only, so a layer or
/// selection that also holds another language keeps its own forms (#18312). The toggle direction
/// reads the first Japanese run the write would touch.
fn toggle_japanese_feature(s: &mut Session, p: &Value, tag: &'static str) -> Result<Value> {
    let cur = japanese_feature_current(s, p, tag)?;
    let on = p.get("on").and_then(Value::as_bool).unwrap_or_else(|| !cur.unwrap_or(false));
    with_opentype_targets(s, p, |t, (a, b)| {
        style_range(t, a.min(b), a.max(b), &|style| {
            if language_is_japanese(style.language.as_deref()) {
                set_feature(style, tag, on);
            }
        });
        Ok(())
    })?;
    Ok(json!({"feature": tag, "on": on}))
}

/// Proportional Metrics is greyed in every state the issue measured, including a Japanese OpenType
/// font that has `palt`; when it ever becomes enabled was not measured, so it never is (#18312).
/// The text itself is always set proportionally, which is why the row also reads checked.
fn proportional_metrics_enabled(_s: &Session) -> std::result::Result<(), String> {
    Err("proportional metrics is always on".into())
}

fn proportional_metrics(_s: &mut Session, _p: &Value) -> Result<Value> {
    Err(EngineError::Other("proportional metrics is always on: the row is greyed".into()))
}

// ---------- lorem ipsum / update / fonts / defaults ----------

fn paste_lorem(s: &mut Session, p: &Value) -> Result<Value> {
    // Into the layer `with_text` edits: an explicit "layer" (an error unless it is a type layer),
    // else the active layer when it is a type layer.
    let new = p.get("new").and_then(Value::as_bool) == Some(true);
    if !new && (explicit_layer(s, p)?.is_some() || has_text(s).is_ok()) {
        let range_end = p.get("end").and_then(Value::as_u64);
        // The editor sends a range and its typing session's coalesce key. A new layer keeps its
        // existing creation step; the first edit of an existing layer gets the type-edit label.
        let label = if range_end.is_some() && p.get("coalesce").and_then(Value::as_str).is_some() { "Edit Type Layer" } else { "Paste Lorem Ipsum" };
        let caret = with_text(s, p, label, |t, _| {
            let to_byte = |c| byte_index(&t.text, usize::try_from(c).unwrap_or(usize::MAX));
            let at = p.get("at").and_then(Value::as_u64).map_or(t.text.len(), to_byte);
            let end = range_end.map_or(at, to_byte);
            let start = at.min(end);
            replace_text(t, start, at.max(end), LOREM_IPSUM);
            Ok(char_index(&t.text, start + LOREM_IPSUM.len()))
        })?;
        return Ok(json!({"caret": caret}));
    }
    // No type layer active: a paragraph text box over most of the canvas.
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let (w, h) = (d.doc.size.width as f64, d.doc.size.height as f64);
    let size = p.get("size").and_then(Value::as_f64).unwrap_or((h / 20.0 * 72.0 / f64::from(d.doc.resolution_dpi)).clamp(6.0, 72.0));
    let r = s.execute("type.create", json!({"box": [w * 0.1, h * 0.1, w * 0.8, h * 0.8], "text": LOREM_IPSUM, "size": size}))?;
    Ok(json!({"layer": r["layer"]}))
}

fn update_all(s: &mut Session) -> Result<Value> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let mut texts = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Text(text) => Some((l.id, text)),
            _ => None,
        })
        .peekable();
    if texts.peek().is_none() {
        return Ok(json!({"updated": 0}));
    }
    let generation = photocraft_raster::spill::read_error_generation();
    doc.scratch_health().map_err(EngineError::Other)?;
    let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
    let mut count = 0;
    let mut changes = Vec::new();
    for (id, text) in texts {
        let mut refreshed = text.clone();
        refresh_at(dpi, format, &mut refreshed);
        // An identical render keeps its existing PSD block, including imported metadata.
        // A missing block can still be restored even if its pixels were already current.
        if text.cache != refreshed.cache || (text.psd_raw.is_none() && refreshed.psd_raw.is_some()) {
            changes.push((id, refreshed.cache, refreshed.cache_from_file, refreshed.psd_raw));
        }
        count += 1;
    }
    photocraft_raster::spill::check_since(generation).and_then(|()| doc.scratch_health()).map_err(EngineError::Other)?;
    if !changes.is_empty() {
        s.edit("Update All Text Layers", |doc, _| {
            for (id, cache, cache_from_file, psd_raw) in changes {
                if let Some(Layer { content: LayerContent::Text(text), .. }) = doc.layer_mut(id) {
                    text.cache = cache;
                    text.cache_from_file = cache_from_file;
                    text.psd_raw = psd_raw;
                }
            }
            Ok(())
        })?;
    }
    Ok(json!({"updated": count}))
}

/// Whether the font database cannot supply `style`'s font: the rule of the missing-font warnings,
/// which the type controls' bracketed font names follow too.
pub fn style_font_missing(fonts: &mut photocraft_text::FontDb, style: &photocraft_doc::text::CharStyle) -> bool {
    missing_font_name(fonts, style).is_some()
}

/// The name the missing-font reports give `style`'s font, or `None` when the font database
/// supplies it ([`style_font_missing`]): its family, or its family and face when the family is
/// installed without the face the file stored (#10142), as the reference application lists a
/// missing face by its full name.
pub fn missing_font_name(fonts: &mut photocraft_text::FontDb, style: &photocraft_doc::text::CharStyle) -> Option<String> {
    if style.font_family.is_empty() {
        return None;
    }
    if fonts.has_family(&style.font_family) {
        if !face_missing(fonts, style) {
            return None;
        }
        // Not `font_style`: that label is informational and can name a face that is installed.
        let face = photocraft_text::fonts::fallback_style(f32::from(style.weight), style.italic);
        return Some(format!("{} {face}", style.font_family));
    }
    // Match layout's choice: an exact PostScript face wins over the import-time family guess;
    // a heuristic family is usable only when the stored family is unavailable.
    if let Some(ps) = &style.postscript_name {
        let resolved = fonts.resolve_postscript(ps);
        if resolved.exact || fonts.has_family(&resolved.family) {
            return None;
        }
    }
    Some(style.font_family.clone())
}

/// Whether `style`'s installed family lacks the face its PostScript name stores, so layout draws
/// the text in another face of the family (an imported "Montserrat-Black" where only Montserrat
/// Regular is installed). Only a PostScript name of the stored family counts: a name that
/// belongs to another family, or a style without one, keeps the family's own face.
fn face_missing(fonts: &mut photocraft_text::FontDb, style: &photocraft_doc::text::CharStyle) -> bool {
    let Some(ps) = style.postscript_name.as_deref() else {
        return false;
    };
    let key = |s: &str| s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_lowercase();
    let guessed = key(&photocraft_text::fonts::guess_from_postscript(ps).family);
    let family = key(&style.font_family);
    // The guess drops a vendor tag that ends the name's family part ("GillSansMT-Bold" gives
    // "Gill Sans"), while the installed family keeps it ("Gill Sans MT").
    let of_family =
        guessed == family || (["mt", "ps", "psmt"].iter().any(|tag| family.strip_prefix(guessed.as_str()) == Some(*tag)) && key(ps).starts_with(&family));
    of_family && !fonts.family_draws_face(&style.font_family, ps, style.weight, style.italic) && !fonts.resolve_postscript(ps).exact
}

/// The document's type layers, inside groups too.
fn type_layers(doc: &Document) -> Vec<&TextLayer> {
    doc.walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Text(t) => Some(t),
            _ => None,
        })
        .collect()
}

/// Whether `doc` has a type layer. Only then does checking its fonts need the shared text engine,
/// whose first use waits for the installed-font scan started at launch: minutes on some machines
/// (#7332).
pub fn has_type_layers(doc: &Document) -> bool {
    doc.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Text(_)))
}

/// Fonts used by type layers that the font database cannot supply ([`missing_font_name`]). A document without
/// type returns at once, without touching the shared text engine: the shell asks this on the UI
/// thread for every file it opens, and waiting there for the font scan froze the window on the
/// first open after launch (#7332).
pub fn missing_fonts(doc: &Document) -> Vec<String> {
    let layers = type_layers(doc);
    if layers.is_empty() {
        return Vec::new();
    }
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<String> = Vec::new();
    // Families listed so far, so a document of many distinct missing families does not rescan
    // the list per run while holding the shared engine.
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for t in layers {
        for r in t.char_runs() {
            if let Some(name) = missing_font_name(&mut engine.fonts, &r.style)
                && seen.insert(name.clone())
            {
                out.push(name);
            }
        }
    }
    out
}

/// The missing faces of `doc`'s type layers as `(family, style)`, sorted by family and then style, without repeats:
/// the rows of Manage Missing Fonts (#18322). The style is the run's style name, empty when the run has none.
pub fn missing_faces(doc: &Document) -> Vec<(String, String)> {
    let layers = type_layers(doc);
    if layers.is_empty() {
        return Vec::new();
    }
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<(String, String)> = Vec::new();
    for t in layers {
        for r in t.char_runs() {
            if style_font_missing(&mut engine.fonts, &r.style) {
                out.push((r.style.font_family, r.style.font_style));
            }
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Fonts used by a type layer that the font database cannot supply ([`missing_font_name`]).
pub fn missing_fonts_in_layer(t: &TextLayer) -> Vec<String> {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out: Vec<String> = Vec::new();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for r in t.char_runs() {
        if let Some(name) = missing_font_name(&mut engine.fonts, &r.style)
            && seen.insert(name.clone())
        {
            out.push(name);
        }
    }
    out
}

/// The runs of `t` whose font the font database cannot supply, as `(start, end)` character offsets (the unit
/// `type.edit`'s `runs` take), in text order. Empty text with a missing font gives `(0, 0)`.
pub fn missing_font_ranges(t: &TextLayer) -> Vec<(usize, usize)> {
    let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    // A run's `len` counts bytes: its character offset follows from the characters of the runs before it.
    let (mut byte, mut chars) = (0usize, 0usize);
    for r in t.char_runs() {
        let count = t.text.get(byte..byte + r.len).map_or(0, |run| run.chars().count());
        // Empty text still has one zero-length run carrying the family: it is the layer's missing font, and
        // `type.edit` restyles it with the range `(0, 0)`.
        if (count > 0 || t.text.is_empty()) && style_font_missing(&mut engine.fonts, &r.style) {
            out.push((chars, chars + count));
        }
        byte += r.len;
        chars += count;
    }
    out
}

/// The type layers of `doc`, inside groups too, that use a font (a family, or a face of an
/// installed family) the font database cannot supply; `None` while the installed-font scan still runs. Unlike [`missing_fonts`] it never waits
/// for that scan, so the UI can ask on its own thread (#18326).
pub fn try_layers_with_missing_fonts(doc: &Document) -> Option<Vec<LayerId>> {
    let layers: Vec<(LayerId, &TextLayer)> = doc
        .walk()
        .into_iter()
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Text(t) => Some((l.id, t)),
            _ => None,
        })
        .collect();
    if layers.is_empty() {
        return Some(Vec::new());
    }
    let mut engine = photocraft_text::try_shared()?.lock().unwrap_or_else(|e| e.into_inner());
    Some(layers.into_iter().filter(|(_, t)| t.char_runs().into_iter().any(|r| style_font_missing(&mut engine.fonts, &r.style))).map(|(id, _)| id).collect())
}

/// Warnings for missing fonts (families, or faces of installed families) in `doc`.
pub fn missing_font_warnings(doc: &Document) -> Vec<String> {
    fonts_to_warnings(missing_fonts(doc))
}

/// Warnings for missing fonts (families, or faces of installed families) in `layer`.
pub fn missing_font_warnings_for_layer(t: &TextLayer) -> Vec<String> {
    fonts_to_warnings(missing_fonts_in_layer(t))
}

fn fonts_to_warnings(fonts: Vec<String>) -> Vec<String> {
    fonts.into_iter().map(|font| format!("font '{font}' is not installed; text may render using a fallback face")).collect()
}

/// One face's choice of `type.resolveMissingFonts`'s `faces`: the runs set in `family` with the style `style` take
/// the family `to` (#18322).
struct FaceChoice {
    family: String,
    style: String,
    to: String,
}

/// The `faces` list of `type.resolveMissingFonts`: `[{"family", "style"?, "to"}]`; entries without a family or a
/// target are left out.
fn face_choices(p: &Value) -> Vec<FaceChoice> {
    let Some(list) = p.get("faces").and_then(Value::as_array) else { return Vec::new() };
    list.iter()
        .filter_map(|face| {
            let text = |key: &str| face.get(key).and_then(Value::as_str).map(str::to_owned);
            Some(FaceChoice { family: text("family")?, style: text("style").unwrap_or_default(), to: text("to").filter(|to| !to.is_empty())? })
        })
        .collect()
}

/// Replace missing fonts per `faces` (a missing face, by family and style → an installed family), then per `map` (the
/// name [`missing_font_name`] reports → an installed family); with `all`, the ones left → the default family.
fn replace_fonts(s: &mut Session, map: &serde_json::Map<String, Value>, faces: &[FaceChoice], all: bool) -> Result<Value> {
    let d = s.active().ok_or(EngineError::NoDocument)?;
    let missing = missing_fonts(&d.doc);
    // `name` is the run's missing font as [`missing_font_name`] reports it: its family, or its family and face.
    let pick_face = |name: &str, family: &str, style: &str| -> Option<String> {
        if !missing.iter().any(|m| m == name) {
            return None;
        }
        faces
            .iter()
            .find(|c| c.family == family && c.style == style)
            .map(|c| c.to.clone())
            .or_else(|| map.get(name).and_then(Value::as_str).map(str::to_string))
            .or_else(|| all.then(|| photocraft_text::fonts::DEFAULT_FAMILY.to_string()))
    };
    let ids: Vec<LayerId> = d.doc.walk().into_iter().filter(|(_, _, l)| matches!(l.content, LayerContent::Text(_))).map(|(_, _, l)| l.id).collect();
    if missing.is_empty() {
        return Ok(json!({"missing": [], "replaced": 0}));
    }
    // A map that names none of the missing families replaces nothing, and that adds no History state (#18324); so do
    // face choices that name no missing face (#18322).
    let picks_any = {
        let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
        type_layers(&d.doc)
            .into_iter()
            .flat_map(|t| t.char_runs())
            .any(|r| missing_font_name(&mut engine.fonts, &r.style).is_some_and(|name| pick_face(&name, &r.style.font_family, &r.style.font_style).is_some()))
    };
    if !picks_any {
        return Ok(json!({"missing": missing, "replaced": 0}));
    }
    // The state is named after what ran: the fonts of a map, or all of them (#18324).
    let name = if all { "Replace All Missing Fonts" } else { "Replace Fonts" };
    // Choosing a face clears the old weight axis. Clear the italic and slant axes too so
    // they cannot override the replacement's upright face.
    let regular = json!({"fontStyle": "Regular", "variations": {"ital": null, "slnt": null}});
    let mut n = 0;
    s.edit(name, |doc, _| {
        let (dpi, format) = (doc.resolution_dpi, doc.pixel_format());
        for id in &ids {
            if let Some(Layer { content: LayerContent::Text(t), .. }) = doc.layer_mut(*id) {
                let mut changed = false;
                let runs = t.char_runs();
                let mut at = 0;
                for r in runs {
                    let missing_run = {
                        let mut engine = photocraft_text::shared().lock().unwrap_or_else(|e| e.into_inner());
                        missing_font_name(&mut engine.fonts, &r.style)
                    };
                    if let Some(font) = missing_run
                        && let Some(to) = pick_face(&font, &r.style.font_family, &r.style.font_style)
                    {
                        let mut style = r.style;
                        style.font_family = to;
                        apply_char_props(&mut style, &regular);
                        style_range(t, at, at + r.len, &|st| st.clone_from(&style));
                        changed = true;
                    }
                    at += r.len;
                }
                if changed {
                    refresh_at(dpi, format, t);
                    n += 1;
                }
            }
        }
        Ok(())
    })?;
    Ok(json!({"missing": missing, "replaced": n}))
}

fn resolve_missing(s: &mut Session, p: &Value) -> Result<Value> {
    let download = match p.get("download") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(EngineError::Other("\"download\" is true or false".into())),
    };
    if download {
        if p.get("map").is_some_and(|m| !m.is_null()) || p.get("faces").is_some_and(|f| !f.is_null()) {
            return Err(EngineError::Other("\"download\" does not go with \"map\" or \"faces\"".into()));
        }
        return font_download::download_missing(s, p);
    }
    if p.get("families").is_some_and(|f| !f.is_null()) {
        return Err(EngineError::Other("\"families\" goes with \"download\": true".into()));
    }
    let faces = face_choices(p);
    match p.get("map").and_then(Value::as_object) {
        Some(m) => replace_fonts(s, &m.clone(), &faces, false),
        None if p.get("faces").is_some() => replace_fonts(s, &serde_json::Map::new(), &faces, false),
        None => {
            let missing = missing_fonts(&s.active().ok_or(EngineError::NoDocument)?.doc);
            // The query form never replaces, so the reply always carries `replaced: 0` and its shape
            // does not depend on the document contents (#18323).
            Ok(json!({"missing": missing, "replaced": 0}))
        }
    }
}

/// Type › Save Default Type Styles (#27923): the document's named character and paragraph styles become the set
/// Load adds, replacing the earlier one. The active layer and its own formatting play no part, and a document
/// without named styles leaves an empty set. The set goes to the preset store at once (#28284); a session without
/// one keeps it in memory and replies `written: false`. A failed write leaves the earlier set.
fn save_defaults(s: &mut Session) -> Result<Value> {
    let styles = &s.active().ok_or(EngineError::NoDocument)?.doc.text_styles;
    let saved = TextStyles { character: styles.character.clone(), paragraph: styles.paragraph.clone(), ..Default::default() };
    let store = s.preset_store();
    let out = json!({"saved": true, "written": store.is_some(), "characterStyles": saved.character.len(), "paragraphStyles": saved.paragraph.len()});
    s.default_type_styles = match store {
        Some(store) => {
            store.write_type_styles(&saved).map_err(|e| EngineError::Other(format!("couldn't save the default type styles: {e}")))?;
            None
        }
        None => Some(saved),
    };
    Ok(out)
}

const LOAD_DEFAULTS: &str = "type.loadDefaultTypeStyles";

/// What Load Default Type Styles does with a kind of style (character or paragraph) when the document has styles of
/// the saved names (#28285).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Clash {
    /// The document's styles take the saved attributes; the new ones are added.
    Replace,
    /// The document's styles stay; the new ones are added.
    Skip,
    /// Nothing of the kind is loaded.
    Cancel,
}

fn clash_choice(p: &Value, key: &str) -> Result<Option<Clash>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_str() {
            Some("replace") => Ok(Some(Clash::Replace)),
            Some("skip") => Ok(Some(Clash::Skip)),
            Some("cancel") => Ok(Some(Clash::Cancel)),
            _ => Err(EngineError::BadParams { cmd: LOAD_DEFAULTS.into(), msg: format!("`{key}` is \"replace\", \"skip\" or \"cancel\"") }),
        },
    }
}

/// The saved default type styles: the file as it is now, not as this session last saw it (#28284).
fn saved_default_styles(s: &Session) -> Result<TextStyles> {
    match (&s.default_type_styles, s.preset_store()) {
        (Some(unwritten), _) => Ok(unwritten.clone()),
        (None, Some(store)) => store.read_type_styles().map_err(|e| EngineError::Other(format!("couldn't read the default type styles: {e}"))),
        (None, None) => Ok(TextStyles::default()),
    }
}

/// How many saved styles of one kind the document lacks, and how many it has by name.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StyleCounts {
    pub new: usize,
    pub existing: usize,
}

impl StyleCounts {
    /// `implicit` is the entry every list has (None, Basic Paragraph), also when the document does not store it: its
    /// name never counts.
    fn of<'a>(saved: impl Iterator<Item = &'a str>, has: impl Fn(&str) -> bool, implicit: &str) -> Self {
        saved.filter(|name| *name != implicit).fold(Self::default(), |mut n, name| {
            *(if has(name) { &mut n.existing } else { &mut n.new }) += 1;
            n
        })
    }
}

/// What Load Default Type Styles finds in the active document: the counts per kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DefaultStyleCounts {
    pub paragraph: StyleCounts,
    pub character: StyleCounts,
}

/// The counts Load Default Type Styles would ask about; all 0 when it would load nothing whatever the answer.
pub fn default_style_counts(s: &Session) -> Result<DefaultStyleCounts> {
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    if !takes_styles(s, doc) {
        return Ok(DefaultStyleCounts::default());
    }
    Ok(count_styles(&saved_default_styles(s)?, &doc.text_styles))
}

/// Whether Load Default Type Styles with the parameters `p` replaces styles of the active document, and so records
/// history. A load that is refused (a missing answer, text it would make too large to draw, a type layer under Lock All
/// that it would change, no free style id, a job
/// running on the document), or whose Replace meets no existing name, does not.
pub fn default_styles_load_replaces(s: &Session, p: &Value) -> bool {
    // The load's own refusals (`plan_load`) and a job running on the document, which refuses it at admission.
    s.job_conflict_reason(LOAD_DEFAULTS).is_none() && matches!(plan_load(s, p), Ok(Planned::Load(plan)) if plan.replace_paragraph || plan.replace_character)
}

/// Whether Load Default Type Styles with the parameters `p` adds or replaces any style; an error when it is refused.
pub(crate) fn default_styles_load_changes(s: &Session, p: &Value) -> Result<bool> {
    Ok(match plan_load(s, p)? {
        Planned::Nothing(_) => false,
        Planned::Load(plan) => plan.replace_paragraph || plan.replace_character || !plan.accepted.character.is_empty() || !plan.accepted.paragraph.is_empty(),
    })
}

/// Why Load Default Type Styles with the parameters `p` is refused for what it would do to the active document: a
/// missing answer, text the saved styles make too large to draw, a type layer under Lock All whose text a Replace would
/// change, or no free style id. The session checks it before a
/// floating selection drops, so a refused load leaves the piece floating.
pub(crate) fn load_defaults_refusal(s: &Session, p: &Value) -> Result<()> {
    plan_load(s, p).map(|_| ())
}

/// Replaces on a copy of `doc`: an error when text would get too large to draw or a locked layer would change.
fn try_replace(doc: &Document, saved: &TextStyles, paragraph: bool, character: bool) -> Result<()> {
    let mut tried = Document::clone(doc);
    if paragraph {
        replace_paragraph_styles(&mut tried, saved)?;
    }
    if character {
        replace_character_styles(&mut tried, saved)?;
    }
    Ok(())
}

fn count_styles(saved: &TextStyles, own: &TextStyles) -> DefaultStyleCounts {
    DefaultStyleCounts {
        paragraph: StyleCounts::of(saved.paragraph.iter().map(|d| d.name.as_str()), |n| own.paragraph.iter().any(|o| o.name == n), BASIC_PARAGRAPH),
        character: StyleCounts::of(saved.character.iter().map(|d| d.name.as_str()), |n| own.character.iter().any(|o| o.name == n), NO_CHARACTER_STYLE),
    }
}

/// As in the reference application, a document without type takes no styles. The hidden layer an open Type Mask
/// works on is no type layer of the document.
fn takes_styles(s: &Session, doc: &Document) -> bool {
    doc.walk().iter().any(|(_, _, l)| matches!(l.content, LayerContent::Text(_)) && Some(l.id) != s.type_mask_layer)
}

/// Type › Load Default Type Styles (#27923): adds the saved styles to the document's two style lists. Adding changes
/// no layer and is no history state. The added styles also go into every stored state (history, an open text edit's
/// steps, the boundary of a playing action), except into a state that has a style of that name: it keeps its own,
/// which its text may use.
///
/// For the names the document already has, `paragraph` and `character` say what happens ([`Clash`], #28285). Without
/// the answer for a kind that needs one, the load is refused with the counts and changes nothing (a step of a playing
/// action, recorded before the answers or where no name clashed, or read from an ATN file, keeps the document's styles as Skip does); so it is for text a
/// Replace makes too large to draw, for a type layer under Lock All (its own or a group's) whose text a Replace would
/// change, and for a stored state with no free style id (`plan_load`, which the session also
/// asks before a floating selection drops). Replace is one history state per kind; names left alone are listed under
/// `skipped`. When nothing is loaded, `reason` says why.
fn load_defaults(s: &mut Session, p: &Value) -> Result<Value> {
    let nothing = |reason: &str| {
        let none = json!({"character": [], "paragraph": []});
        json!({"loaded": false, "characterStyles": 0, "paragraphStyles": 0, "replaced": none, "skipped": none, "reason": reason})
    };
    let plan = match plan_load(s, p)? {
        Planned::Nothing(reason) => return Ok(nothing(reason)),
        Planned::Load(plan) => *plan,
    };
    let Plan { saved, paragraph, character, accepted, replace_paragraph, replace_character } = plan;
    let own = &s.active().ok_or(EngineError::NoDocument)?.doc.text_styles;
    // The implicit entries are never asked about, so the reply does not list them either.
    let chars_had: Vec<&str> =
        saved.character.iter().map(|d| d.name.as_str()).filter(|n| *n != NO_CHARACTER_STYLE && own.character.iter().any(|o| o.name == *n)).collect();
    let paras_had: Vec<&str> =
        saved.paragraph.iter().map(|d| d.name.as_str()).filter(|n| *n != BASIC_PARAGRAPH && own.paragraph.iter().any(|o| o.name == *n)).collect();
    let (char_new, char_kept): (Vec<&str>, Vec<&str>) = chars_had.iter().partition(|_| character == Some(Clash::Replace));
    let (para_new, para_kept): (Vec<&str>, Vec<&str>) = paras_had.iter().partition(|_| paragraph == Some(Clash::Replace));
    let adds = !accepted.character.is_empty() || !accepted.paragraph.is_empty();
    let loaded = adds || !char_new.is_empty() || !para_new.is_empty();
    let mut out = json!({
        "loaded": loaded,
        "characterStyles": accepted.character.len(),
        "paragraphStyles": accepted.paragraph.len(),
        "replaced": {"character": char_new, "paragraph": para_new},
        "skipped": {"character": char_kept, "paragraph": para_kept},
    });
    if !loaded {
        let cancelled = [paragraph, character].contains(&Some(Clash::Cancel));
        out["reason"] = json!(if cancelled { "cancelled" } else { "allNamesExist" });
    }
    if replace_paragraph || replace_character {
        // Each kind is a history state of its own, whatever key the caller gave the command.
        s.coalesce_request = None;
    }
    if adds {
        add_styles_outside_history(s, "Load Default Type Styles", &accepted)?;
    }
    if replace_paragraph {
        s.edit("Modify named Paragraph Style", |doc, _| replace_paragraph_styles(doc, &saved))?;
    }
    if replace_character {
        s.edit("Modify named Character Style", |doc, _| replace_character_styles(doc, &saved))?;
    }
    Ok(out)
}

/// What a load does, worked out from the answers and the active document.
struct Plan {
    saved: TextStyles,
    /// The answers, each only for a kind that has existing names.
    paragraph: Option<Clash>,
    character: Option<Clash>,
    /// The saved styles the load adds: those whose names the document lacks.
    accepted: TextStyles,
    replace_paragraph: bool,
    replace_character: bool,
}

enum Planned {
    /// Nothing to load, and why (`reason`).
    Nothing(&'static str),
    Load(Box<Plan>),
}

/// Works out what Load Default Type Styles does with the parameters `p` and refuses what it cannot do, changing
/// nothing: a wrong or missing answer (an action step without one skips), text the saved styles make too large to draw, a locked type layer
/// a Replace would change, and no free style id for the
/// styles to add (in the document or in a stored state). Every refusal of the load is here, so a caller that must know
/// before the load runs (the session, before a floating selection drops; the editor, before an empty Type Mask ends)
/// asks the same code.
fn plan_load(s: &Session, p: &Value) -> Result<Planned> {
    // A step of a playing action with no answer was recorded before the answers existed or on a document where no name
    // clashed, or was read from an ATN file: it keeps the document's styles and adds the new ones (Skip).
    let unanswered = if s.recording.playing > 0 { Some(Clash::Skip) } else { None };
    let paragraph = clash_choice(p, "paragraph")?.or(unanswered);
    let character = clash_choice(p, "character")?.or(unanswered);
    let doc = &s.active().ok_or(EngineError::NoDocument)?.doc;
    let saved = saved_default_styles(s)?;
    if saved.character.is_empty() && saved.paragraph.is_empty() {
        return Ok(Planned::Nothing("noSavedStyles"));
    }
    if !takes_styles(s, doc) {
        return Ok(Planned::Nothing("noTypeLayer"));
    }
    let own = &doc.text_styles;
    let counts = count_styles(&saved, own);
    let open: Vec<(&str, StyleCounts)> = [("paragraph", paragraph, counts.paragraph), ("character", character, counts.character)]
        .into_iter()
        .filter_map(|(kind, choice, n)| (n.existing > 0 && choice.is_none()).then_some((kind, n)))
        .collect();
    if !open.is_empty() {
        let found: Vec<String> =
            open.iter().map(|(kind, n)| format!("{kind} styles to load: {} whose names the document already has, {} new", n.existing, n.new)).collect();
        let keys: Vec<String> = open.iter().map(|(kind, _)| format!("`{kind}`")).collect();
        let msg = format!("{}; set {} to \"replace\", \"skip\" or \"cancel\"", found.join("; "), keys.join(" and "));
        return Err(EngineError::BadParams { cmd: LOAD_DEFAULTS.into(), msg });
    }
    // Replace and Skip answer the question about existing names, so they count only for a kind that has some. Cancel
    // loads nothing of its kind, so it holds on any document, also where a recorded step meets no clash.
    let choice = |choice: Option<Clash>, n: StyleCounts| choice.filter(|c| *c == Clash::Cancel || n.existing > 0);
    let (paragraph, character) = (choice(paragraph, counts.paragraph), choice(character, counts.character));

    // What the load adds is the saved styles whose names the document lacks. Every stored state gets exactly these, not
    // the whole saved set: a style the load skipped must not turn up in a state that lacks it.
    let accepted = TextStyles {
        character: saved.character.iter().filter(|d| character != Some(Clash::Cancel) && own.character.iter().all(|o| o.name != d.name)).cloned().collect(),
        paragraph: saved.paragraph.iter().filter(|d| paragraph != Some(Clash::Cancel) && own.paragraph.iter().all(|o| o.name != d.name)).cloned().collect(),
        ..Default::default()
    };
    let (replace_paragraph, replace_character) = (paragraph == Some(Clash::Replace), character == Some(Clash::Replace));
    if replace_paragraph || replace_character {
        // Tried first: text the saved styles make too large to draw, or a layer under Lock All they would change, refuses the
        // load before anything changes.
        try_replace(doc, &saved, replace_paragraph, replace_character)?;
    }
    if !accepted.character.is_empty() || !accepted.paragraph.is_empty() {
        // Likewise a style id that is not free in some state the added styles go into.
        check_ids_free(s, &accepted)?;
    }
    Ok(Planned::Load(Box::new(Plan { saved, paragraph, character, accepted, replace_paragraph, replace_character })))
}

/// Whether the styles of `accepted` can be added to the active document and to every stored state
/// [`add_styles_outside_history`] changes: an error when one of them has no free style id.
pub fn check_ids_free(s: &Session, accepted: &TextStyles) -> Result<()> {
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let stored = st.history.documents().chain(st.type_steps.documents()).chain(crate::action_history::documents(s, st.doc.id));
    for styles in std::iter::once(&st.doc.text_styles).chain(stored.map(|doc| &doc.text_styles)) {
        add_new_styles(&mut styles.clone(), accepted)?;
    }
    Ok(())
}

/// Gives the paragraph styles of `doc` the attributes `saved` has under their names, and the text that uses them.
fn replace_paragraph_styles(doc: &mut Document, saved: &TextStyles) -> Result<()> {
    let mut new = doc.text_styles.clone();
    for def in new.paragraph.iter_mut().filter(|d| d.name != BASIC_PARAGRAPH) {
        if let Some(from) = saved.paragraph.iter().find(|d| d.name == def.name) {
            def.para_attrs.clone_from(&from.para_attrs);
            def.char_attrs.clone_from(&from.char_attrs);
        }
    }
    apply_replaced(doc, &new)
}

/// [`replace_paragraph_styles`] for the character styles.
fn replace_character_styles(doc: &mut Document, saved: &TextStyles) -> Result<()> {
    let mut new = doc.text_styles.clone();
    for def in new.character.iter_mut().filter(|d| d.name != NO_CHARACTER_STYLE) {
        if let Some(from) = saved.character.iter().find(|d| d.name == def.name) {
            def.attrs.clone_from(&from.attrs);
        }
    }
    apply_replaced(doc, &new)
}

fn apply_replaced(doc: &mut Document, new: &TextStyles) -> Result<()> {
    apply_styles_checked(doc, new).map(|_| ()).map_err(|(id, why)| {
        let name = doc.layer(id).map_or("", |l| l.name.as_str());
        match why {
            Refused::TooLarge(ink) => {
                let (w, h) = (ink.width(), ink.height());
                EngineError::Other(format!("the saved styles make the text of layer \"{name}\" too large to draw ({w} x {h} px); no type styles were loaded"))
            }
            Refused::Locked => {
                EngineError::Other(format!("Could not complete your request because the layer \"{name}\" is locked; no type styles were loaded"))
            }
        }
    })
}

/// Adds the styles of `accepted` whose names the active document lacks, at the end of its lists and under fresh ids,
/// without a history state: what loading styles does (`label` names the change).
pub fn add_styles_outside_history(s: &mut Session, label: &str, accepted: &TextStyles) -> Result<()> {
    // An unrecorded edit ends a run of coalesced steps; a text edit in progress goes on as one state.
    let st = s.active().ok_or(EngineError::NoDocument)?;
    let (id, run) = (st.doc.id, st.coalesce.clone());
    let before = st.doc.clone();
    // The load has no step of its own, so no step may take it back: every state Undo, Redo and a cancelled text edit
    // can return to gets the styles too, and so does the boundary an action's one state takes back to. They are all
    // made before anything changes, so an error leaves no half load. A state that has a style of an added name
    // keeps its own, which text in that state may use. States that share a document go on sharing it.
    let mut with_styles: HashMap<*const Document, Arc<Document>> = HashMap::new();
    for doc in st.history.documents().chain(st.type_steps.documents()).chain(crate::action_history::documents(s, id)) {
        if !Arc::ptr_eq(doc, &before) && !with_styles.contains_key(&Arc::as_ptr(doc)) {
            let mut new = Document::clone(doc);
            add_new_styles(&mut new.text_styles, accepted)?;
            with_styles.insert(Arc::as_ptr(doc), Arc::new(new));
        }
    }
    s.edit_with(label, false, |doc, _| add_new_styles(&mut doc.text_styles, accepted))?;
    if let Some(st) = s.active_mut() {
        st.coalesce = run;
        with_styles.insert(Arc::as_ptr(&before), st.doc.clone());
        st.history.replace_documents(|doc| with_styles.get(&Arc::as_ptr(doc)).cloned());
        st.type_steps.replace_documents(|doc| with_styles.get(&Arc::as_ptr(doc)).cloned());
    }
    crate::action_history::replace_documents(s, id, |doc| with_styles.get(&Arc::as_ptr(doc)).cloned());
    Ok(())
}

/// Adds the styles of `from` whose names `to` lacks, under fresh ids.
fn add_new_styles(to: &mut TextStyles, from: &TextStyles) -> Result<()> {
    let full = || EngineError::Other("no free text style id".into());
    let had = to.character.len();
    for def in &from.character {
        if to.character.iter().take(had).all(|o| o.name != def.name) {
            let id = to.next_char_id().ok_or_else(full)?;
            to.character.push(CharacterStyleDef { id, ..def.clone() });
        }
    }
    let had = to.paragraph.len();
    for def in &from.paragraph {
        if to.paragraph.iter().take(had).all(|o| o.name != def.name) {
            let id = to.next_para_id().ok_or_else(full)?;
            to.paragraph.push(ParagraphStyleDef { id, ..def.clone() });
        }
    }
    Ok(())
}

// ---------- Reset Character ----------

/// Character panel menu › Reset Character (#17954): every character setting of the targeted type
/// layers back to its default, at `size` (the Type tool's size option, which the UI passes). The
/// default family, Regular, every toggle off, tracking and kerning 0 with Metrics kerning, scales
/// 100 %, baseline shift 0, Auto leading, black, then Sharp anti-aliasing as a state of its own
/// when that changes. The language and Fractional Widths stay as they are.
fn reset_character(s: &mut Session, p: &Value) -> Result<Value> {
    let bad = |m: String| EngineError::BadParams { cmd: "type.resetCharacter".into(), msg: m };
    let size = match p.get("size") {
        None | Some(Value::Null) => photocraft_doc::text::CharStyle::default().size_pt,
        Some(v) => match v.as_f64() {
            Some(pt) if crate::type_cmds::type_size_in_range(pt) => pt as f32,
            _ => return Err(bad(format!("size must be between {} and {} pt", crate::type_cmds::TYPE_SIZE_MIN_PT, crate::type_cmds::TYPE_SIZE_MAX_PT))),
        },
    };
    let as_shown = p.get("metricsAsShown").and_then(Value::as_bool) == Some(true);
    let ids = with_text_targets(s, p, "Set Type Style", |t, _| {
        // A shown size at the field's floor, on a layer scaled up, converts below it: keep the floor (#12053).
        let size = if as_shown { (size / t.shown_scale()).max(crate::type_cmds::TYPE_SIZE_MIN_PT as f32) } else { size };
        if !(size.is_finite() && (crate::type_cmds::TYPE_SIZE_MIN_PT as f32..=crate::type_cmds::TYPE_SIZE_MAX_PT as f32).contains(&size)) {
            return Err(bad(format!(
                "the shown size converts to {size} pt on a scaled layer, outside {} to {} pt",
                crate::type_cmds::TYPE_SIZE_MIN_PT,
                crate::type_cmds::TYPE_SIZE_MAX_PT
            )));
        }
        let n = t.text.len();
        style_range(t, 0, n, &|st| {
            *st = photocraft_doc::text::CharStyle { size_pt: size, language: st.language.clone(), ..Default::default() };
        });
        Ok(())
    })?;
    let aliased = s
        .active()
        .is_some_and(|st| ids.iter().any(|id| matches!(st.doc.layer(*id).map(|l| &l.content), Some(LayerContent::Text(t)) if t.antialias != AntiAlias::Sharp)));
    if aliased {
        let layers: Vec<u64> = ids.iter().map(|id| id.0).collect();
        with_text_targets(s, &json!({"layers": layers}), "Anti-Alias", |t, _| {
            t.antialias = AntiAlias::Sharp;
            Ok(())
        })?;
    }
    Ok(json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>(), "size": size, "antialias": aa_name(AntiAlias::Sharp)}))
}

// ---------- Reset Paragraph ----------

/// Reset Paragraph (#31471): every paragraph setting of the targeted type layers back to its
/// default, or of the paragraphs `range` touches. Character settings stay. The applied paragraph
/// style and the auto leading percentage stay too: the reference application was not measured there.
fn reset_paragraph(s: &mut Session, p: &Value) -> Result<Value> {
    let ids = with_text_targets(s, p, "Clear Paragraph Overrides", |t, (a, b)| {
        style_paragraphs(t, a, b, &|st| {
            *st = ParagraphStyle { auto_leading: st.auto_leading, style_sheet: st.style_sheet, ..Default::default() };
        });
        Ok(())
    })?;
    Ok(json!({"layers": ids.iter().map(|id| id.0).collect::<Vec<_>>()}))
}

/// The precondition of Reset Paragraph for a call that lists its `"layers"`: judged on those layers, which are the
/// ones the command writes, not on the selection. A call naming one `"layer"` is judged with that layer active
/// (`explicit_layer_enabled`). `None` for other commands and calls.
pub(crate) fn reset_paragraph_enabled_with(id: &str, s: &Session, p: &Value) -> Option<std::result::Result<(), String>> {
    (id == "type.resetParagraph" && p.get("layers").is_some_and(|l| !l.is_null()) && p.get("layer").is_none())
        .then(|| format_targets(s, p).map(|_| ()).map_err(|e| e.to_string()))
}

// ---------- registry ----------

/// Registers extra type commands including path attachment, detachment, rasterization, and path placement.
pub fn specs() -> Vec<CommandSpec> {
    macro_rules! spec {
        ($id:expr, $label:expr, $menu:expr, $params:expr, $enabled:expr, $run:expr) => {
            CommandSpec { id: $id, label: $label, menu: $menu, shortcut: None, params: $params, enabled: $enabled, journal: true, run: $run }
        };
    }
    const LP: &str = r##"{"layer":id?}"##;
    const CP: &str = r##"{"layer":id?} (no layer: every selected type layer it applies to)"##;
    const FP: &str = r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (an inline edit's selection; the setting applies to the whole layer)}"##;
    const NP: &str = r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (single layer; default all)}"##;
    const OT: &str = r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"on":bool? (default: toggle representative),"range":[startChar,endChar]? (single layer; default all)}"##;
    const PM: &str = "{} (no parameters; the row is greyed and its metrics are fixed)";
    const JP: &str = r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"on":bool? (default: this form unless the representative already has it, then the default form; one Japanese form per run),"range":[startChar,endChar]? (single layer; default all)}"##;
    // One toggle per stylistic set; a run fn can't capture, so each indexes the tag table itself.
    macro_rules! stylistic_sets {
        ($($n:literal),* $(,)?) => {
            [$(spec!(concat!("type.openType.stylisticSets.set", $n), concat!("Set ", $n), &["Type", "OpenType", "Stylistic Sets"], OT, has_format_target, |s, p| toggle_opentype(s, p, STYLISTIC_SET_TAGS[$n - 1]))),*]
        };
    }
    let sets = stylistic_sets![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20];
    let mut all = vec![
        spec!("type.antiAlias.none", "None", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::None)),
        spec!("type.antiAlias.sharp", "Sharp", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::Sharp)),
        spec!("type.antiAlias.crisp", "Crisp", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::Crisp)),
        spec!("type.antiAlias.strong", "Strong", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::Strong)),
        spec!("type.antiAlias.smooth", "Smooth", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::Smooth)),
        spec!("type.antiAlias.windowsLcd", "Windows LCD", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::WindowsLcd)),
        spec!("type.antiAlias.windows", "Windows", &["Type", "Anti-Alias"], FP, has_format_target, |s, p| set_aa(s, p, AntiAlias::Windows)),
        spec!("type.orientation.horizontal", "Horizontal", &["Type", "Orientation"], FP, has_orientation_target, |s, p| set_orientation(
            s,
            p,
            Orientation::Horizontal
        )),
        spec!("type.orientation.vertical", "Vertical", &["Type", "Orientation"], FP, has_orientation_target, |s, p| set_orientation(
            s,
            p,
            Orientation::Vertical
        )),
        spec!("type.openType.standardLigatures", "Standard Ligatures", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "liga")),
        spec!("type.openType.contextualAlternates", "Contextual Alternates", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(
            s, p, "calt"
        )),
        spec!("type.openType.discretionaryLigatures", "Discretionary Ligatures", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(
            s, p, "dlig"
        )),
        spec!("type.openType.swash", "Swash", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "swsh")),
        spec!("type.openType.oldstyle", "Oldstyle", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "onum")),
        spec!("type.openType.stylisticAlternates", "Stylistic Alternates", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "salt")),
        spec!("type.openType.titlingAlternates", "Titling Alternates", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "titl")),
        spec!("type.openType.ornaments", "Ornaments", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "ornm")),
        spec!("type.openType.ordinals", "Ordinals", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "ordn")),
        spec!("type.openType.fractions", "Fractions", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(s, p, "frac")),
        spec!("type.openType.justificationAlternates", "Justification Alternates", &["Type", "OpenType"], OT, has_format_target, |s, p| toggle_opentype(
            s, p, "jalt"
        )),
        spec!("type.openType.proportionalMetrics", "Proportional Metrics", &["Type", "OpenType"], PM, proportional_metrics_enabled, proportional_metrics),
        spec!("type.openType.kana", "Kana", &["Type", "OpenType"], OT, |s| has_japanese_format_target(s, KANA_FEATURE_TAG), |s, p| toggle_japanese_feature(
            s,
            p,
            KANA_FEATURE_TAG
        )),
        spec!("type.openType.romanItalics", "Roman Italics", &["Type", "OpenType"], OT, |s| has_japanese_format_target(s, ROMAN_ITALIC_FEATURE_TAG), |s, p| {
            toggle_japanese_feature(s, p, ROMAN_ITALIC_FEATURE_TAG)
        }),
        spec!("type.openType.japanese78", "Japanese 78", &["Type", "OpenType"], JP, has_format_target, |s, p| set_japanese_form(s, p, JapaneseForm::Jp78)),
        spec!("type.openType.japaneseExpert", "Japanese Expert", &["Type", "OpenType"], JP, has_format_target, |s, p| set_japanese_form(
            s,
            p,
            JapaneseForm::Expert
        )),
        spec!("type.openType.japaneseTraditional", "Japanese Traditional", &["Type", "OpenType"], JP, has_format_target, |s, p| set_japanese_form(
            s,
            p,
            JapaneseForm::Traditional
        )),
        spec!("type.openType.numerals.default", "Default", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| set_numerals(
            s,
            p,
            NumeralsStyle::Default
        )),
        spec!("type.openType.numerals.lining", "Lining", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| {
            set_numerals(s, p, NumeralsStyle::Lining)
        }),
        spec!("type.openType.numerals.oldstyle", "Oldstyle", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| {
            set_numerals(s, p, NumeralsStyle::Oldstyle)
        }),
        spec!("type.openType.numerals.proportional", "Proportional", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| set_numerals(
            s,
            p,
            NumeralsStyle::Proportional
        )),
        spec!("type.openType.numerals.tabular", "Tabular", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| {
            set_numerals(s, p, NumeralsStyle::Tabular)
        }),
        spec!("type.openType.numerals.proportionalLining", "Proportional Lining", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| {
            set_numerals(s, p, NumeralsStyle::ProportionalLining)
        }),
        spec!("type.openType.numerals.tabularLining", "Tabular Lining", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| set_numerals(
            s,
            p,
            NumeralsStyle::TabularLining
        )),
        spec!("type.openType.numerals.proportionalOldstyle", "Proportional Oldstyle", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| {
            set_numerals(s, p, NumeralsStyle::ProportionalOldstyle)
        }),
        spec!("type.openType.numerals.tabularOldstyle", "Tabular Oldstyle", &["Type", "OpenType", "Numerals"], NP, has_format_target, |s, p| set_numerals(
            s,
            p,
            NumeralsStyle::TabularOldstyle
        )),
        spec!("type.openType.position.default", "Default Position", &[], NP, has_format_target, |s, p| set_position(s, p, OpenTypePosition::Default)),
        spec!("type.openType.position.superior", "Superscript/Superior", &[], NP, has_format_target, |s, p| set_position(s, p, OpenTypePosition::Superior)),
        spec!("type.openType.position.inferior", "Subscript/Inferior", &[], NP, has_format_target, |s, p| set_position(s, p, OpenTypePosition::Inferior)),
        spec!("type.openType.position.numerator", "Numerator", &[], NP, has_format_target, |s, p| set_position(s, p, OpenTypePosition::Numerator)),
        spec!("type.openType.position.denominator", "Denominator", &[], NP, has_format_target, |s, p| set_position(s, p, OpenTypePosition::Denominator)),
        spec!("type.createWorkPath", "Create Work Path", &["Type"], LP, |s| work_path_target(s, &Value::Null).map(|_| ()), create_work_path),
        spec!("type.convertToShape", "Convert to Shape", &["Type"], CP, |s| selected_convert_enabled(s, "type.convertToShape"), convert_to_shape),
        spec!(
            "type.rasterizeTypeLayer",
            "Rasterize Type Layer",
            &["Type"],
            CP,
            |s| selected_convert_enabled(s, "type.rasterizeTypeLayer"),
            rasterize_type_layer
        ),
        spec!(
            "type.convertToParagraphText",
            "Convert to Paragraph Text",
            &["Type"],
            CP,
            |s| selected_convert_enabled(s, "type.convertToParagraphText"),
            to_paragraph
        ),
        spec!("type.convertToPointText", "Convert to Point Text", &["Type"], CP, |s| selected_convert_enabled(s, "type.convertToPointText"), to_point),
        spec!(
            "type.togglePointParagraph",
            "Toggle Point/Paragraph Text",
            &[],
            CP,
            |s| selected_convert_enabled(s, "type.togglePointParagraph"),
            toggle_point_paragraph
        ),
        spec!(
            "type.warpText",
            "Warp Text…",
            &["Type"],
            r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (an inline edit's selection; the warp applies to the whole layer),"style":"none|arc|arcLower|arcUpper|arch|bulge|shellLower|shellUpper|flag|wave|fish|rise|fisheye|inflate|squeeze|twist"="arc","orientation":"horizontal|vertical"="horizontal","bend":-100..100=50,"horizontalDistortion":-100..100=0,"verticalDistortion":-100..100=0} — the style cylinder is taken too, and only keeps the one a layer has (edit.transform.warp makes one), so orientation, bend and the distortions are not used with it; it is refused when no target has one"##,
            has_warp_target,
            warp_text
        ),
        spec!(
            "type.attachToPath",
            "Type on a Path",
            &[],
            r##"{"layer":id? (default active Type layer),"shape":layerId? (a shape layer; default the work path),"path":name? (a saved path in the Paths panel, instead of "shape"),"subpath":index=0,"start":px=0 (offset along the path),"at":[x,y]? (instead of "start": begin where the path passes nearest this document point, as a Type tool click does),"flip":bool=false (run along the path the other way, on its other side)}"##,
            has_text,
            attach_to_path
        ),
        spec!(
            "type.setPathPlacement",
            "Set Path Placement",
            &[],
            r##"{"layer":id? (default active Type layer),"start":finite f32 arc-length pixels?,"end":finite f32 arc-length pixels|null?,"flip":bool?,"lowerHalf":bool? (on a closed path of horizontal type, the lines after the first run upright along the half opposite the start; the result carries a note when it is set on vertical type or an open path, where it has no effect)}. Updates existing path text; omitted values are preserved. Offsets are text-space pixels in the current travel direction. end:null clears the limit and restores legacy placement; an explicit end must be at least start. Position-locked and fully locked layers are rejected."##,
            is_path_placement_text,
            set_path_placement
        ),
        spec!("type.detachFromPath", "Release Type from Path", &[], LP, is_path_text, detach_from_path),
        spec!("type.updateAllTextLayers", "Update All Text Layers", &["Type"], "{}", has_doc, |s, _| update_all(s)),
        // Kept for automation and recorded actions; the Type menu reaches it through Manage Missing Fonts (#18322).
        spec!("type.replaceAllMissingFonts", "Replace All Missing Fonts", &[], "{} (with the default family)", has_doc, |s, _| replace_fonts(
            s,
            &serde_json::Map::new(),
            &[],
            true
        )),
        spec!(
            "type.resolveMissingFonts",
            "Manage Missing Fonts",
            &["Type"],
            r##"{"map":{"Missing Font":"Installed Family"}?,"faces":[{"family":str,"style":str?,"to":str}…]? (a missing face, by family and style, to an installed family; wins over map),"download":bool=false (install the missing families the suite's font store lists, redraw the type layers that use them and say what it left out; fails when font downloads are off, which the user turns on and this never does; not with map or faces),"families":[name,…]? (only with download: true, else an error; installs only these of the missing families, ignoring case)} (no map, faces or download: list the missing fonts, each a family or a family and face; map keys are the listed names)"##,
            has_doc,
            resolve_missing
        ),
        spec!(
            "type.pasteLoremIpsum",
            "Paste Lorem Ipsum",
            &["Type"],
            r##"{"layer":id?,"at":char? (default end),"end":char? (replace the range between at and end; omit to insert),"new":bool=false (new paragraph text layer)}"##,
            has_doc,
            paste_lorem
        ),
        spec!(
            "type.saveDefaultTypeStyles",
            "Save Default Type Styles",
            &["Type"],
            "{} (every named character and paragraph style of the document; replaces the set saved before; `written` is false when the session has no settings store and only keeps the set in memory)",
            has_doc,
            |s, _| save_defaults(s)
        ),
        spec!(
            "type.loadDefaultTypeStyles",
            "Load Default Type Styles",
            &["Type"],
            r##"{"paragraph":"replace"|"skip"|"cancel"?,"character":"replace"|"skip"|"cancel"?} (adds the saved styles to the document's style lists, which changes no layer and no history state. Each parameter is for the saved styles of its kind whose names the document has, and is needed only when there are some: replace gives the document's styles the saved attributes, as one history state per kind; skip keeps them; cancel loads nothing of the kind, also when the document has no such name. Without it the load is refused with the counts, except in a step of a playing action, which skips). A replace that would change the text of a type layer under Lock All, its own or a group's, or make text too large to draw, and a style to add that finds no free id, refuse the whole load"##,
            has_doc,
            load_defaults
        ),
        spec!(
            "type.resetCharacter",
            "Reset Character",
            &[],
            r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"size":pt? (0.01..=1296, the Type tool's size option; default 12),"metricsAsShown":bool=false (size is as shown, after each layer's transform scale)} (every character setting back to its default; Sharp anti-aliasing as a second state when it changes)"##,
            has_format_target,
            reset_character
        ),
        spec!(
            "type.resetParagraph",
            "Reset Paragraph",
            &[],
            r##"{"layer":id? or "layers":[id,…]? (default selected Type layers),"range":[startChar,endChar]? (single layer; the paragraphs it touches, an empty range the caret's; default all)} (alignment, indents, spaces, direction, hyphenation and list back to their defaults; the paragraph style, the auto leading percentage and every character setting stay)"##,
            has_format_target,
            reset_paragraph
        ),
    ];
    all.extend(sets);
    all
}

#[cfg(test)]
#[path = "type_work_path_selection_tests.rs"]
mod type_work_path_selection_tests;

#[cfg(test)]
#[path = "type_convert_paragraph_box_tests.rs"]
mod type_convert_paragraph_box_tests;

#[cfg(test)]
#[path = "type_convert_locked_layer_tests.rs"]
mod type_convert_locked_layer_tests;

#[cfg(test)]
#[path = "warp_text_position_lock_tests.rs"]
mod warp_text_position_lock_tests;

#[cfg(test)]
#[path = "type_convert_selected_layers_tests.rs"]
mod type_convert_selected_layers_tests;

#[cfg(test)]
#[path = "type_convert_point_wrap_tests.rs"]
mod type_convert_point_wrap_tests;

#[cfg(test)]
#[path = "type_convert_point_overflow_tests.rs"]
mod type_convert_point_overflow_tests;

#[cfg(test)]
#[path = "warp_text_locked_tests.rs"]
mod warp_text_locked_tests;

#[cfg(test)]
#[path = "type_extra_cmds/tests.rs"]
mod tests;

#[cfg(test)]
#[path = "type_extra_cmds/saved_path_tests.rs"]
mod saved_path_tests;

#[cfg(test)]
#[path = "type_convert_decoration_tests.rs"]
mod type_convert_decoration_tests;

#[cfg(test)]
#[path = "type_reset_character_tests.rs"]
mod type_reset_character_tests;

#[cfg(test)]
#[path = "type_reset_paragraph_tests.rs"]
mod type_reset_paragraph_tests;

#[cfg(test)]
#[path = "type_opentype_justification_alternates_tests.rs"]
mod type_opentype_justification_alternates_tests;

#[cfg(test)]
#[path = "type_opentype_contextual_tests.rs"]
mod type_opentype_contextual_tests;

#[cfg(test)]
#[path = "type_update_all_layers_tests.rs"]
mod update_all_layers_tests;

#[cfg(test)]
#[path = "type_anti_alias_history_tests.rs"]
mod anti_alias_history_tests;

#[cfg(test)]
#[path = "type_missing_fonts_history_tests.rs"]
mod missing_fonts_history_tests;

#[cfg(test)]
#[path = "type_missing_fonts_style_tests.rs"]
mod missing_fonts_style_tests;

#[cfg(test)]
#[path = "type_missing_face_tests.rs"]
mod missing_face_tests;

#[cfg(test)]
#[path = "type_paste_lorem_selection_tests.rs"]
mod type_paste_lorem_selection_tests;

#[cfg(test)]
#[path = "type_opentype_kana_italics_tests.rs"]
mod type_opentype_kana_italics_tests;

#[cfg(test)]
#[path = "type_opentype_japanese_forms_tests.rs"]
mod type_opentype_japanese_forms_tests;

#[cfg(test)]
#[path = "type_default_styles_duplicates_tests.rs"]
mod default_styles_duplicates_tests;

#[cfg(test)]
#[path = "type_default_styles_enabled_tests.rs"]
mod default_styles_enabled_tests;

#[cfg(test)]
#[path = "type_default_styles_named_tests.rs"]
mod default_styles_named_tests;

#[cfg(test)]
#[path = "type_default_styles_persist_tests.rs"]
mod default_styles_persist_tests;

#[cfg(test)]
#[path = "type_missing_fonts_enabled_tests.rs"]
mod missing_fonts_enabled_tests;

#[path = "type_font_download.rs"]
mod font_download;

#[cfg(test)]
#[path = "type_missing_fonts_download_tests.rs"]
mod missing_fonts_download_tests;

#[cfg(test)]
#[path = "type_orientation_lock_tests.rs"]
mod type_orientation_lock_tests;

#[cfg(test)]
#[path = "type_opentype_mixed_toggle_tests.rs"]
mod type_opentype_mixed_toggle_tests;
