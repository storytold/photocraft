//! The Paint Bucket's members of the options bar, and the Mode list of the Paint Bucket and the stamp tools.

use craft::ui::choice::Checkbox;
use craft::ui::contract::{Bind, Entry, Props as _, Show as _, bind_tracked};
use craft::ui::patterns::blend_keys::{BlendKeyEntry, blend_entries};
use craft::ui::pickers::Select;
use photocraft_doc::BlendMode;

use super::labelled;
use super::paint::PaintMode;
use crate::PhotocraftApp;
use crate::state::Tool;
use crate::tools::option_cells::number;

/// The text of a Mode entry.
fn label_of(mode: PaintMode) -> String {
    match mode {
        PaintMode::Blend(blend) => tl!(blend.label()).to_owned(),
        PaintMode::Behind => tl!("Behind").to_owned(),
        PaintMode::Clear => tl!("Clear").to_owned(),
        PaintMode::HealingReplace => tl!("Replace").to_owned(),
    }
}

/// The Mode list of `tool` in Photoshop's order, with a rule above each blend group and none first. Behind (the Pattern
/// and Clone Stamps) is listed always and enabled by `behind_enabled` (it is greyed on the Background). `threshold`
/// names Normal "Threshold", as the reference does for the stamps in an Indexed Color document. Empty for a tool without
/// a blend mode control.
pub(crate) fn mode_entries(tool: Tool, behind_enabled: bool, threshold: bool) -> Vec<Entry<PaintMode>> {
    static CACHE: crate::i18n::LangCache<(Tool, bool, bool), Vec<Entry<PaintMode>>> = crate::i18n::LangCache::new();
    CACHE.get_or_build((tool, behind_enabled, threshold), || {
        if tool == Tool::Healing {
            // The Healing Brush's measured list (#12101): Normal, Replace, a rule, Multiply,
            // Screen, Darken, Lighten, a rule, Color, Luminosity. Not the blend-group rules: the
            // reference starts its groups elsewhere in this short list. Replace has no letter: the
            // ⇧⌥ keys and the ⇧+ / ⇧− cycle keep the seven blend modes.
            let blend = |b: BlendMode| Entry::new(PaintMode::Blend(b), label_of(PaintMode::Blend(b))).icon(crate::panels::blend_glyph(b));
            return vec![
                blend(BlendMode::Normal),
                Entry::new(PaintMode::HealingReplace, label_of(PaintMode::HealingReplace)).icon(crate::panels::blend_glyph(BlendMode::Normal)),
                Entry::separator(),
                blend(BlendMode::Multiply),
                blend(BlendMode::Screen),
                blend(BlendMode::Darken),
                blend(BlendMode::Lighten),
                Entry::separator(),
                blend(BlendMode::Color),
                blend(BlendMode::Luminosity),
            ];
        }
        let keyed: Vec<BlendKeyEntry<PaintMode>> = if matches!(tool, Tool::PatternStamp | Tool::CloneStamp | Tool::PaintBucket) {
            let choices =
                if matches!(tool, Tool::PatternStamp | Tool::CloneStamp) { crate::brush_mode_menu::stamp_choices() } else { crate::brush_mode_menu::choices() };
            choices
                .into_iter()
                .filter_map(|((mode, behind), _)| match (mode, behind) {
                    (Some(blend), false) => Some(crate::panels::blend_entry(PaintMode::Blend(blend), blend)),
                    (None, true) => Some(crate::panels::painting_mode_entry(PaintMode::Behind, true)),
                    (None, false) => Some(crate::panels::painting_mode_entry(PaintMode::Clear, false)),
                    _ => None,
                })
                .collect()
        } else {
            crate::blend_keys::tool_modes(tool)
                .unwrap_or_default()
                .into_iter()
                .map(|mode| match mode {
                    Some(blend) => crate::panels::blend_entry(PaintMode::Blend(blend), blend),
                    None => crate::panels::painting_mode_entry(PaintMode::Clear, false),
                })
                .collect()
        };
        blend_entries(&keyed, |entry| match entry.key {
            PaintMode::Blend(BlendMode::Normal) if threshold => tl!("Threshold").to_owned().into(),
            key => label_of(key).into(),
        })
        .into_iter()
        .map(|entry| if matches!(entry.value(), Some(&PaintMode::Behind) | Some(&PaintMode::Clear)) { entry.enabled(behind_enabled) } else { entry })
        .collect()
    })
}

/// The History Brush has the same rows as the Pattern Stamp (Normal, Dissolve, Behind, then the blend groups; #12849),
/// Behind enabled (the options bar greys it on the Background). In Indexed and Bitmap documents Normal reads Threshold
/// and only its own modes are enabled.
pub(super) fn history_brush_mode_entries(doc_mode: Option<photocraft_doc::ColorMode>) -> Vec<Entry<PaintMode>> {
    let Some(mode) = doc_mode else { return mode_entries(Tool::PatternStamp, false, false) };
    let greyed = photocraft_engine::retouch_cmds::history_brush_greyed_modes(mode);
    if greyed.is_empty() {
        return mode_entries(Tool::PatternStamp, true, false);
    }
    static CACHE: crate::i18n::LangCache<photocraft_doc::ColorMode, Vec<Entry<PaintMode>>> = crate::i18n::LangCache::new();
    CACHE.get_or_build(mode, || {
        mode_entries(Tool::PatternStamp, false, true)
            .into_iter()
            .map(|entry| match entry.value() {
                Some(PaintMode::Blend(blend)) if greyed.contains(blend) => entry.enabled(false),
                _ => entry,
            })
            .collect()
    })
}

/// The Mode select over `entries` (from [`mode_entries`]) and the bound `mode`.
pub(crate) fn mode_select<'a>(mode: Bind<'a, PaintMode>, entries: &'a [Entry<PaintMode>]) -> Select<'a, PaintMode> {
    Select::new(tl!("Mode").to_owned(), mode, entries)
}

/// The reference's alert for a Paint Bucket Opacity typed past 1..100 % (#12533). The framework's
/// whole-number alert would write "1 %" with a space; the reference writes "1%".
pub(crate) const PAINT_BUCKET_OPACITY_ALERT: &str = "An integer between 1% and 100% is required. Closest value inserted.";

/// The reference's alert for a Paint Bucket Tolerance typed past 0..255 or as a fraction (#12533),
/// the framework's wording of a whole-number range without a unit.
pub(crate) const PAINT_BUCKET_TOLERANCE_ALERT: &str = "An integer between 0 and 255 is required. Closest value inserted.";

/// A stored Clear or Behind is shown and applied as Normal on the measured RGB/8 Background.
/// Other modes, depths and painting targets keep their previous behavior (#17738).
pub(crate) fn bucket_background_normal(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| bucket_background_normal_for_document(app, st))
}

/// A resumed close qualifies its live origin, even if a prompt activated another document.
pub(crate) fn bucket_background_normal_for_document(app: &PhotocraftApp, st: &photocraft_engine::DocState) -> bool {
    (app.ui.tool_options.bucket_clear || app.ui.tool_options.bucket_behind)
        && crate::canvas::paint_target_for_document(app, st) == serde_json::json!("pixels")
        && st.doc.mode == photocraft_doc::ColorMode::Rgb
        && st.doc.depth == photocraft_doc::SampleType::U8
        && st.active_layer.is_some_and(|id| {
            let locks = st.doc.effective_locks(id);
            st.doc.background().is_some_and(|layer| layer.id == id && layer.visible) && !locks.pixels && !locks.all
        })
}

/// Commit the shown mode only when leaving the selected bucket tool, not while viewing a layer.
pub(crate) fn commit_bucket_mode(app: &mut PhotocraftApp) {
    if app.ui.tool == Tool::PaintBucket && bucket_background_normal(app) {
        app.ui.tool_options.set_bucket_normal();
    }
}

/// Whether the active document is in Indexed Color mode, where the Paint Bucket's bar reads Threshold and greys
/// Anti-alias (#17748).
fn bucket_indexed(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| st.doc.mode == photocraft_doc::ColorMode::Indexed)
}

/// The Paint Bucket's Mode list. In an Indexed Color document Normal reads "Threshold" and only Threshold and
/// Dissolve are enabled, Behind and Clear greyed too, as the reference shows it; the stored mode is unchanged
/// (#17748). Other modes keep the list as it was.
pub(crate) fn bucket_mode_entries(app: &PhotocraftApp) -> Vec<Entry<PaintMode>> {
    bucket_mode_entries_with(app, crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind))
}

/// The Outline Fill's Mode list: the Paint Bucket's, with Behind open on the Background too when New Layer paints a new
/// layer there, as the engine paints that layer and not the Background.
fn outline_fill_mode_entries(app: &PhotocraftApp) -> Vec<Entry<PaintMode>> {
    let behind = app.ui.tool_options.outline_fill_makes_layer() || crate::brush_mode_menu::enabled(app, crate::brush_mode_menu::Item::Behind);
    bucket_mode_entries_with(app, behind)
}

/// [`bucket_mode_entries`] with Behind enabled as `behind` says. Indexed Color still greys everything but Normal and
/// Dissolve.
fn bucket_mode_entries_with(app: &PhotocraftApp, behind: bool) -> Vec<Entry<PaintMode>> {
    let indexed = bucket_indexed(app);
    let entries = mode_entries(Tool::PaintBucket, behind, indexed);
    if !indexed {
        return entries;
    }
    entries
        .into_iter()
        .map(|entry| match entry.value() {
            Some(PaintMode::Blend(BlendMode::Normal | BlendMode::Dissolve)) | None => entry,
            Some(_) => entry.enabled(false),
        })
        .collect()
}

/// The swatch's tooltip: the pattern's name, size and, when known, the mode of the document it was defined from.
pub(crate) fn pattern_tip(p: &photocraft_doc::Pattern) -> String {
    let (w, h) = (p.width.to_string(), p.height.to_string());
    match p.source_mode {
        Some(mode) => {
            let mode = tl!(crate::canvas::mode_name(mode));
            // The name goes last: a placeholder written in it must not be filled in as one.
            crate::i18n::fmt(tl!("{name} ({w} by {h} pixels, {mode} mode)"), &[("w", &w), ("h", &h), ("mode", mode), ("name", p.display_name())])
        }
        None => crate::i18n::fmt(tl!("{name} ({w} by {h} pixels)"), &[("w", &w), ("h", &h), ("name", p.display_name())]),
    }
}

/// The pattern a tool uses whose own pick is `own` (#31097): that one while the library has it, else the library's
/// current one, or its first while none is chosen.
pub(crate) fn tool_pattern<'a>(app: &'a PhotocraftApp, own: Option<&str>) -> Option<&'a photocraft_doc::Pattern> {
    let items = &app.session.patterns.items;
    own.and_then(|id| items.iter().find(|pattern| pattern.id == id)).or_else(|| photocraft_engine::presets::patterns::current(&app.session)).or(items.first())
}

/// The pattern a Pattern fill of the Paint Bucket uses.
pub(crate) fn bucket_pattern(app: &PhotocraftApp) -> Option<&photocraft_doc::Pattern> {
    tool_pattern(app, app.ui.tool_options.bucket_pattern.as_deref())
}

/// The swatch of the pattern a Pattern fill uses, with its picker. Greyed while the Source is Foreground. A pick is
/// the tool's own (#31097), and the fill takes it (#12532).
fn pattern_swatch(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let held = bucket_pattern(app);
    let id = held.map(|p| p.id.clone()).unwrap_or_default();
    let tip = held.map(pattern_tip);
    let on = app.ui.tool_options.bucket_fill_pattern;
    let picked = ui.add_enabled_ui(on, |ui| crate::panels::preset_browser::pattern_picker_with_tip(app, ui, &id, tip)).inner;
    if let Some(pattern) = picked {
        select_bucket_pattern(app, &pattern);
    }
}

/// Makes `pattern` (an id, or a name) the one the Paint Bucket fills with. No other tool's pattern changes, nor
/// does the document: this picks a source for the next fill.
pub(crate) fn select_bucket_pattern(app: &mut PhotocraftApp, pattern: &str) {
    let id = photocraft_engine::pattern_cmds::resolve_id(&app.session, pattern).unwrap_or_else(|| pattern.to_owned());
    app.ui.tool_options.bucket_pattern = Some(id);
}

/// The Paint Bucket's members: Fill source, Mode, Opacity, Tolerance, Anti-alias, Contiguous and All Layers. Opacity
/// takes whole percents 1..100 and Tolerance whole numbers 0..255; a value typed past either range becomes the
/// closest one with the reference's alert, as does a fraction typed in Tolerance; a fraction typed in Opacity rounds
/// without one (#12533).
pub(super) fn members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    if tool != Tool::PaintBucket {
        return;
    }
    let indexed = bucket_indexed(app);
    let entries = bucket_mode_entries(app);
    let sources = [Entry::new(false, tl!("Foreground").to_owned()), Entry::new(true, tl!("Pattern").to_owned())];
    // The Source dropdown stands alone, without a caption, as in the reference.
    Select::new(tl!("Source").to_owned(), bind_tracked!(app.ui.tool_options => bucket_fill_pattern), &sources)
        .tooltip(tl!("Set source for fill area").to_owned())
        .show(ui);
    pattern_swatch(app, ui);
    let o = &app.ui.tool_options;
    let shown = if bucket_background_normal(app) {
        PaintMode::Blend(BlendMode::Normal)
    } else if o.bucket_clear {
        PaintMode::Clear
    } else if o.bucket_behind {
        PaintMode::Behind
    } else {
        PaintMode::Blend(o.bucket_blend_mode)
    };
    let mut mode = shown;
    labelled(ui, tl!("Mode"), |ui| mode_select(Bind::bound(&mut mode), &entries).tooltip(tl!("Fill Mode").to_owned()).show(ui));
    if mode != shown {
        let o = &mut app.ui.tool_options;
        match mode {
            PaintMode::Clear => {
                o.bucket_clear = true;
                o.bucket_behind = false;
            }
            PaintMode::Blend(blend) => {
                o.bucket_clear = false;
                o.bucket_behind = false;
                o.bucket_blend_mode = blend;
            }
            PaintMode::Behind => {
                o.bucket_clear = false;
                o.bucket_behind = true;
                // Behind names no blend: the stored mode reads Normal while it is chosen (#12531).
                o.bucket_blend_mode = BlendMode::Normal;
            }
            // Replace belongs to the Healing Brush's list, never the Paint Bucket's.
            PaintMode::HealingReplace => {}
        }
    }
    let opacity = number(tl!("Opacity"), bind_tracked!(app.ui.tool_options => fill_opacity), 1.0..=100.0)
        .leading_plus_absolute()
        .whole()
        .unit("%")
        .popup_slider()
        .tooltip(tl!("Set opacity for fill"))
        .show(ui)
        .out_of_range;
    let tolerance = number(tl!("Tolerance"), bind_tracked!(app.ui.tool_options => bucket_tolerance), 0.0..=255.0)
        .whole_alerting_fractions()
        .tooltip(tl!("Range of colors to fill"))
        .show(ui);
    let (anti_alias, contiguous, all_layers) = bind_tracked!(app.ui.tool_options => bucket_anti_alias, bucket_contiguous, sample_all.paint_bucket);
    // An Indexed Color document greys Anti-alias and keeps its checked state (#17748).
    Checkbox::new(anti_alias).label(tl!("Anti-alias").to_owned()).tooltip(tl!("Smoothes edge transition").to_owned()).enabled(!indexed).show(ui);
    Checkbox::new(contiguous).label(tl!("Contiguous").to_owned()).tooltip(tl!("Fill only contiguous pixels").to_owned()).show(ui);
    Checkbox::new(all_layers).label(tl!("All Layers").to_owned()).tooltip(tl!("Fill composite image").to_owned()).show(ui);
    if opacity.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(PAINT_BUCKET_OPACITY_ALERT));
    } else if let Some(alert) = tolerance.out_of_range {
        // The framework words a whole-number field without a unit as the reference does:
        // "An integer between 0 and 255 is required. Closest value inserted."
        crate::tools::option_cells::range_alert(app, ui, &alert);
    } else if tolerance.rounded {
        let _ = crate::dialogs::alerts::alert(app, tl!(PAINT_BUCKET_TOLERANCE_ALERT));
    }
}

/// The Outline Fill tool's members: Shape, Style, and the stroke's Width and Position (greyed unless the outline is
/// stroked), Fill (Foreground or Average), Mode (the Paint Bucket's list), Opacity, Feather, Anti-alias, All Layers
/// (what Average reads; greyed for Foreground) and New Layer (greyed for Clear). Its options are its own, so changing
/// them leaves the Paint Bucket as it was; Anti-alias is the shared one, as on every selection-shaped tool.
pub(super) fn outline_fill_members(app: &mut PhotocraftApp, ui: &mut egui::Ui, tool: Tool) {
    // The shown tool, not the selected one: while Fill samples a colour the bar is the Eyedropper's (`shown_tool`).
    if tool != Tool::OutlineFill {
        return;
    }
    let entries = outline_fill_mode_entries(app);
    let shapes = [
        Entry::new("freehand".to_owned(), tl!("Freehand").to_owned()),
        Entry::new("rectangle".to_owned(), tl!("Rectangle").to_owned()),
        Entry::new("ellipse".to_owned(), tl!("Ellipse").to_owned()),
    ];
    labelled(ui, tl!("Shape"), |ui| {
        Select::new(tl!("Shape").to_owned(), bind_tracked!(app.ui.tool_options => outline_fill_shape), &shapes)
            .tooltip(tl!("Draw the outline freehand, or drag a rectangle or an ellipse").to_owned())
            .show(ui)
    });
    let styles = [
        Entry::new("fill".to_owned(), tl!("Fill").to_owned()),
        Entry::new("stroke".to_owned(), tl!("Stroke").to_owned()),
        Entry::new("fillStroke".to_owned(), tl!("Fill & Stroke").to_owned()),
    ];
    labelled(ui, tl!("Style"), |ui| {
        Select::new(tl!("Style").to_owned(), bind_tracked!(app.ui.tool_options => outline_fill_style), &styles)
            .tooltip(tl!("Fill the outline, stroke it, or both (Fill & Stroke strokes in the background color)").to_owned())
            .show(ui)
    });
    let stroked = app.ui.tool_options.outline_fill_style != "fill";
    let _ = number(tl!("Width"), bind_tracked!(app.ui.tool_options => outline_fill_stroke_width), 1.0..=250.0)
        .whole()
        .unit("px")
        .tooltip(tl!("Stroke width"))
        .enabled(stroked)
        .show(ui);
    let positions = [
        Entry::new("inside".to_owned(), tl!("Inside").to_owned()),
        Entry::new("center".to_owned(), tl!("Center").to_owned()),
        Entry::new("outside".to_owned(), tl!("Outside").to_owned()),
    ];
    labelled(ui, tl!("Position"), |ui| {
        Select::new(tl!("Position").to_owned(), bind_tracked!(app.ui.tool_options => outline_fill_stroke_location), &positions)
            .tooltip(tl!("Stroke inside, centered on or outside the outline").to_owned())
            .enabled(stroked)
            .show(ui)
    });
    let sources = [Entry::new(false, tl!("Foreground").to_owned()), Entry::new(true, tl!("Average").to_owned())];
    labelled(ui, tl!("Fill"), |ui| {
        Select::new(tl!("Fill").to_owned(), bind_tracked!(app.ui.tool_options => outline_fill_average), &sources)
            .tooltip(tl!("Fill with the foreground color, or with the average color inside the outline").to_owned())
            .show(ui)
    });
    let o = &app.ui.tool_options;
    let shown = if o.outline_fill_clear {
        PaintMode::Clear
    } else if o.outline_fill_behind {
        PaintMode::Behind
    } else {
        PaintMode::Blend(o.outline_fill_blend_mode)
    };
    let mut mode = shown;
    labelled(ui, tl!("Mode"), |ui| mode_select(Bind::bound(&mut mode), &entries).tooltip(tl!("Fill Mode").to_owned()).show(ui));
    if mode != shown {
        let o = &mut app.ui.tool_options;
        match mode {
            PaintMode::Clear => {
                o.outline_fill_clear = true;
                o.outline_fill_behind = false;
            }
            PaintMode::Blend(blend) => {
                o.outline_fill_clear = false;
                o.outline_fill_behind = false;
                o.outline_fill_blend_mode = blend;
            }
            PaintMode::Behind => {
                o.outline_fill_clear = false;
                o.outline_fill_behind = true;
                o.outline_fill_blend_mode = BlendMode::Normal;
            }
            PaintMode::HealingReplace => {}
        }
    }
    let opacity = number(tl!("Opacity"), bind_tracked!(app.ui.tool_options => outline_fill_opacity), 1.0..=100.0)
        .whole()
        .unit("%")
        .popup_slider()
        .tooltip(tl!("Set opacity for fill"))
        .show(ui)
        .out_of_range;
    let _ = number(tl!("Feather"), bind_tracked!(app.ui.tool_options => outline_fill_feather), 0.0..=250.0)
        .unit("px")
        .tooltip(tl!("Soften the edge of the fill and the stroke"))
        .show(ui);
    let indexed = bucket_indexed(app);
    let average = app.ui.tool_options.outline_fill_average;
    let clear = app.ui.tool_options.outline_fill_clear;
    let (anti_alias, all_layers, new_layer) = bind_tracked!(app.ui.tool_options => anti_alias, outline_fill_all_layers, outline_fill_new_layer);
    Checkbox::new(anti_alias).label(tl!("Anti-alias").to_owned()).tooltip(tl!("Smoothes edge transition").to_owned()).enabled(!indexed).show(ui);
    Checkbox::new(all_layers)
        .label(tl!("All Layers").to_owned())
        .tooltip(tl!("Average the colors of all visible layers, not just this one").to_owned())
        .enabled(average)
        .show(ui);
    Checkbox::new(new_layer)
        .label(tl!("New Layer").to_owned())
        .tooltip(tl!("Paint each outline on a new layer above this one").to_owned())
        .enabled(!clear)
        .show(ui);
    if opacity.is_some() {
        let _ = crate::dialogs::alerts::alert(app, tl!(PAINT_BUCKET_OPACITY_ALERT));
    }
}

#[cfg(test)]
#[path = "clone_stamp_behind_bar_tests.rs"]
mod clone_stamp_behind_bar_tests;

#[cfg(test)]
#[path = "fill_bucket_clear_background_tests.rs"]
mod bucket_clear_background_tests;

#[cfg(test)]
#[path = "paint_bucket_indexed_bar_tests.rs"]
mod paint_bucket_indexed_bar_tests;

#[cfg(test)]
#[path = "fill_opacity_slider_tests.rs"]
mod fill_opacity_slider_tests;
