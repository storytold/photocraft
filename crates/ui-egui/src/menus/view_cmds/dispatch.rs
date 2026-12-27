use craft::imaging::ui::BlurKind;
use craft::ui::shell::ScreenMode;
use photocraft_doc::{ColorMode, SampleType};
use photocraft_engine::artboard_cmds::SHOW_NAMES_COMMAND;
use photocraft_engine::prefs::FontPreview;

use super::arrange::{arrange, command as arrange_command, layout_checked};
use super::dialogs::front;
use super::options::{pixel_aspect_ratio, show_slot, snap_slot};
use super::screen_mode_names;
use super::{GuideKinds, LANGUAGE, PhotocraftApp, SCREEN_MODES, Show, SnapTo, TILE_BOUNDS, Value, json};

/// The ids `panel_docking::command` runs for Window › panels and the Type menu's Character and Paragraph.
const PANEL_IDS: [&str; 27] = [
    "window.panel.layerComps",
    "window.panel.layers",
    "window.panel.history",
    "window.panel.navigator",
    "window.panel.properties",
    "window.panel.color",
    "window.panel.actions",
    "window.panel.channels",
    "window.panel.paths",
    "window.panel.character",
    "window.panel.paragraph",
    "window.panel.info",
    "window.panel.histogram",
    "window.panel.swatches",
    "window.panel.adjustments",
    "window.panel.gradients",
    "window.panel.patterns",
    "window.panel.styles",
    "window.panel.shapes",
    "window.panel.toolPresets",
    "window.panel.cloneSource",
    "window.panel.glyphs",
    "window.panel.characterStyles",
    "window.panel.paragraphStyles",
    "window.panel.timeline",
    "type.panels.character",
    "type.panels.paragraph",
];

/// The Window item and its shell command for the contextual task bar, which is a flag of the canvas tools, not a
/// dock panel.
fn is_context_task_bar(id: &str) -> bool {
    matches!(id, "window.panel.contextualTaskBar" | "window.toggle.contextualTaskBar")
}

/// The Window item and its shell command for the options bar, which is a bar of the window, not a dock panel
/// (#16795).
fn is_options_bar(id: &str) -> bool {
    matches!(id, "window.panel.options" | "window.toggle.options")
}

/// Ids handled here (live menu items).
pub fn handles(id: &str) -> bool {
    if let Some(k) = id.strip_prefix("view.show.") {
        return show_slot(&mut Show::default(), k).is_some() || k == "all" || k == "none" || id == TILE_BOUNDS;
    }
    if let Some(k) = id.strip_prefix("view.snapTo.") {
        return snap_slot(&mut SnapTo::default(), k).is_some() || k == "all" || k == "none";
    }
    if let Some(k) = id.strip_prefix("view.screenMode.") {
        return SCREEN_MODES.contains(&k) || matches!(k, "cycle" | "cycleBack");
    }
    if let Some(k) = id.strip_prefix("view.pixelAspectRatio.") {
        return super::is_factory_pixel_aspect(k);
    }
    if let Some(k) = id.strip_prefix("type.fontPreviewSize.") {
        return FontPreview::parse(k).is_some();
    }
    if let Some(k) = id.strip_prefix("type.languageOptions.") {
        return LANGUAGE.contains(&k) || k == "middleEasternAndSouthAsianComposer";
    }
    if let Some(k) = id.strip_prefix("window.arrange.") {
        return arrange_command(k).is_some();
    }
    PANEL_IDS.contains(&id)
        || is_context_task_bar(id)
        || is_options_bar(id)
        || matches!(
            id,
            "view.extras"
                | "view.flipHorizontal"
                | "view.pixelAspectRatioCorrection"
                | "view.patternPreview"
                | "view.pixelArtPreview"
                | "view.rotateView"
                | "view.actualSize"
        )
}

pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    is_enabled_with_engine(app, id, || app.session.is_enabled(id))
}

/// View items the reference application greys with no document open: Rulers, Flip Horizontal, Pattern Preview, Extras
/// and Pixel Aspect Ratio with its submenu (#19551). Show, Snap, Snap To and Guides keep their no-document state.
pub fn needs_document(id: &str) -> bool {
    matches!(
        id,
        "view.rulers"
            | "view.extras"
            | "view.flipHorizontal"
            | "view.patternPreview"
            | "view.pixelAspectRatioCorrection"
            | "view.pixelAspectRatio.custom"
            | "view.pixelAspectRatio.reset"
    ) || id.strip_prefix("view.pixelAspectRatio.").is_some_and(|k| super::is_factory_pixel_aspect(k) || k.starts_with("saved."))
}

/// `id` is Pixel Aspect Ratio Correction and the ratio in use has a factor of 1, so its row is greyed (#27926).
pub fn nothing_to_correct(app: &PhotocraftApp, id: &str) -> bool {
    id == "view.pixelAspectRatioCorrection" && pixel_aspect_ratio(&app.ui.view.pixel_aspect) == 1.0
}

/// The View › Show item `key` (the id after `view.show.`) has something to show (#18528). Without a
/// document only Show Extras Options… is. The pin warp and Field Blur grey what they hide; the other
/// blur filters with pins, Pixel Grid and Brush Preview weren't measured and stay enabled.
fn show_enabled(app: &PhotocraftApp, key: &str) -> bool {
    let Some(st) = app.session.active() else { return key == "showExtrasOptions" };
    let doc = &st.doc;
    let pin_warp = || app.distort.puppet.is_some();
    let session = || pin_warp() || blur_with_pins(app) == Some(BlurKind::Field);
    match key {
        "selectionEdges" => doc.selection.is_some() && !session(),
        "targetPath" => path_targeted(app, doc) && !session(),
        "guides" => GuideKinds::among(doc, &doc.guides).any(),
        "canvasGuides" => GuideKinds::among(doc, &doc.guides).canvas,
        "artboardGuides" => GuideKinds::among(doc, &doc.guides).artboard,
        "count" => doc.measurement.count_total() > 0,
        "notes" => !doc.notes.is_empty(),
        "mesh" => pin_warp(),
        "editPins" => blur_with_pins(app).is_some(),
        "all" => !all_on(app),
        // None is greyed when every Show item is already off (#18527).
        "none" => !show_all_off(app),
        "showExtrasOptions" => !session(),
        // The tile bounds outline the document among the Pattern Preview copies (#18315).
        "patternPreviewTileBounds" => app.ui.view.pattern_preview,
        _ => true,
    }
}

/// The open Blur Gallery filter with pins on the canvas, also under a dialog opened above it.
fn blur_with_pins(app: &PhotocraftApp) -> Option<BlurKind> {
    app.framework.dialogs.open_dialogs().iter().rev().find_map(|d| crate::blur_pins::kind_of(d.key.as_deref()?))
}

/// Whether a path is targeted in the active document ([`path_targeted`]); `false` without one. The menu model's
/// facts read it, as View › Show › Target Path follows it.
pub fn active_path_targeted(app: &PhotocraftApp) -> bool {
    app.session.active().is_some_and(|st| path_targeted(app, &st.doc))
}

/// A path is targeted in the Paths panel: the work path or a saved path picked there, or the active
/// layer's vector mask, shape path or Type Path.
fn path_targeted(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> bool {
    let picked = match app.ui.selected_path.as_deref() {
        Some("work") => doc.work_path.is_some(),
        Some("layer") | None => false,
        Some(name) => doc.paths.iter().any(|p| p.name == name),
    };
    picked
        || crate::vector_ui::targeted_vector_mask(app).is_some()
        || crate::vector_ui::active_shape_path(app).is_some()
        || crate::vector_ui::active_type_path(app).is_some()
}

fn all_shown() -> Show {
    Show { layer_edges: true, mesh: true, ..Show::default() }
}

/// Whether everything Show › All turns on is already on: the Show flags, Extras, Grid and Guides, Artboard Names, and
/// the active document's tile bounds while Pattern Preview is on (with it off All cannot bring them back, and turning
/// it on checks them again).
fn all_on(app: &PhotocraftApp) -> bool {
    let o = &app.ui.view;
    let mut show = o.show;
    let per_doc = app.active_show();
    per_doc.apply_to_show(&mut show);
    let tile_bounds_on = !o.pattern_preview || active_tile_bounds_shown(app);
    show == all_shown() && o.extras && per_doc.grid && per_doc.guides && !app.session.prefs().artboard_names_hidden && tile_bounds_on
}

/// Whether the active document's Pattern Preview tile bounds are checked; `false` without a document.
fn active_tile_bounds_shown(app: &PhotocraftApp) -> bool {
    let active = app.session.active().and_then(|d| super::doc_instance(app, d.doc.id));
    active.is_some_and(|d| !app.ui.view.tile_bounds_hidden.contains(&d))
}

/// The Japanese OpenType rows while an inline edit is open: the menu writes that edit's layer and
/// selection, so the row is only enabled when the selection itself holds a Japanese run in a font
/// that has the row's feature (#18312). Outside an edit, and for a bare caret, the engine's
/// parameterless rule over the selected layers stands.
fn japanese_rows_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let tag = match id {
        "type.openType.kana" => photocraft_engine::type_extra_cmds::KANA_FEATURE_TAG,
        "type.openType.romanItalics" => photocraft_engine::type_extra_cmds::ROMAN_ITALIC_FEATURE_TAG,
        _ => return None,
    };
    let (_, range) = crate::type_tool::target(app)?;
    let [a, b] = range?;
    if a >= b {
        return None;
    }
    let t = crate::type_tool::target_text(app)?;
    Some(photocraft_engine::type_extra_cmds::japanese_run_offers(t, a, b, tag))
}

/// Keep picker enablement testable with the engine's native filesystem check disabled.
pub(super) fn is_enabled_with_engine(app: &PhotocraftApp, id: &str, engine_enabled: impl FnOnce() -> bool) -> Option<bool> {
    if let Some((style, tag)) = opentype_without_document(app, id) {
        return Some(new_type_offers(style, tag));
    }
    if let Some(on) = japanese_form_enabled(app, id) {
        return Some(on && engine_enabled());
    }
    if let Some(key) = id.strip_prefix("view.show.")
        && (handles(id) || matches!(key, "grid" | "guides" | "showExtrasOptions"))
    {
        return Some(show_enabled(app, key));
    }
    if let Some(on) = japanese_rows_enabled(app, id) {
        return Some(on);
    }
    if let Some(offered) = opentype_offered(app, id) {
        return Some(offered && engine_enabled());
    }
    if !handles(id) && !wraps(id) {
        return None;
    }
    if let Some(target) = id.strip_prefix("view.snapTo.")
        && target != "none"
    {
        let Some(active) = app.session.active() else { return Some(false) };
        if active.doc.mode != ColorMode::Rgb || active.doc.depth != SampleType::U8 || active.doc.has_artboards() {
            return Some(true);
        }
        let view = &app.ui.view;
        let snap = &view.snap_to;
        return Some(match target {
            "guides" => view.extras,
            "grid" => view.extras && app.ui.extras.grid,
            "slices" => view.extras && view.show.slices,
            "all" => !(snap.guides && snap.grid && snap.layers && snap.slices && snap.document_bounds),
            _ => true,
        });
    }
    let doc = app.session.active().is_some();
    Some(match id {
        // Full Screen Mode shows a document, so without one it is unavailable, as in Photoshop
        // (#9349), and so is the cycle through it: a full screen mode left without a document is
        // Standard again before the next pass (`leave_full_screen_without_document`).
        "view.screenMode.cycle" | "view.screenMode.cycleBack" => app.ui.text_edit.is_none() && doc,
        "view.screenMode.fullScreen" | "view.screenMode.fullScreenWithMenuBar" => doc,
        "view.rotateView" | "view.actualSize" => doc,
        // The tile bounds outline the document among the Pattern Preview copies, so there is nothing to show without them.
        TILE_BOUNDS => doc && app.ui.view.pattern_preview,
        // None has something to clear only while a Snap To target is checked (#19606).
        "view.snapTo.none" => {
            let s = app.ui.view.snap_to;
            s.guides || s.grid || s.layers || s.slices || s.document_bounds
        }
        // The entries count views, not documents: one document in two views (New Window, #16893) has two windows to
        // lay out, match or float.
        i if i.starts_with("window.arrange.") => arrange_command(&i["window.arrange.".len()..]).is_some_and(|command| {
            let windows = &app.ui.document_windows;
            // Every docked tab and every floating window's tab is a document window, a second window of a
            // document included: 4-up and 6-up count these (#19909).
            let floating: usize = windows.floating.iter().map(|(group, _)| group.documents.len()).sum();
            command.arrangement().enabled(crate::canvas::tabs::view_count(app), windows.docked.len(), floating)
        }),
        // Embedded placement reads the picker's bytes on every platform. Linked placement keeps
        // the engine's native filesystem guard because its source must remain reachable. Neither
        // places into Bitmap or Indexed Color (#30968); the engine's check covers Place Linked.
        "file.placeEmbedded" => {
            app.services.files.is_some() && app.session.active().is_some_and(|st| !matches!(st.doc.mode, ColorMode::Bitmap | ColorMode::Indexed))
        }
        // Batch's dialog is built from an Actions-panel action. Keep it disabled until one
        // exists instead of opening a menu item that can only report "record an action".
        "file.automate.batch" => crate::actions::selected_action(app).is_some() && engine_enabled(),
        #[cfg(target_arch = "wasm32")]
        "file.export.dataSetsAsFiles" => false,
        i if i.starts_with("type.fontPreviewSize.") => app.ui.text_edit.is_none(),
        i if wraps(i) => engine_enabled(),
        _ => true,
    })
}

/// Whether every View › Show flag is off, including Tile Bounds while Pattern Preview is active.
fn show_all_off(app: &PhotocraftApp) -> bool {
    let mut show = app.ui.view.show;
    let show_off = [
        "layerEdges",
        "selectionEdges",
        "targetPath",
        "pixelGrid",
        "smartGuides",
        "brushPreview",
        "slices",
        "notes",
        "mesh",
        "editPins",
        "count",
        "canvasGuides",
        "artboardGuides",
    ]
    .iter()
    .all(|k| show_slot(&mut show, k).is_none_or(|b| !*b));
    let tile_bounds_off = !app.ui.view.pattern_preview || !active_tile_bounds_shown(app);
    show_off && !app.ui.extras.grid && !app.ui.extras.guides && app.session.prefs().artboard_names_hidden && tile_bounds_off
}

/// A full screen mode with no document left (the last one closed) goes back to Standard Screen
/// Mode, rather than showing the start screen on the full screen pasteboard (#9349). The shell
/// brings the window to the mode it binds.
pub fn leave_full_screen_without_document(app: &mut PhotocraftApp) {
    if app.ui.view.screen_mode != ScreenMode::Standard && app.session.documents().is_empty() {
        app.ui.view.screen_mode = ScreenMode::Standard;
    }
}

pub fn checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    if id == SHOW_NAMES_COMMAND {
        return Some(!app.session.prefs().artboard_names_hidden);
    }
    let o = &app.ui.view;
    // The flag of a kind the document lacks does not tick Guides while no guide shows (#18903).
    if id == "view.show.guides" {
        let (show, held) = (app.active_show(), super::held_guide_kinds(app));
        return Some(match (held.canvas, held.artboard) {
            (true, false) => show.canvas_guides,
            (false, true) => show.artboard_guides,
            _ => show.canvas_guides || show.artboard_guides,
        });
    }
    if id == TILE_BOUNDS {
        return Some(active_tile_bounds_shown(app));
    }
    if let Some(k) = id.strip_prefix("view.show.") {
        let mut s = o.show;
        app.active_show().apply_to_show(&mut s);
        let on = *show_slot(&mut s, k)?;
        // Greyed, these show no check; the flag is kept for when they have something to show again.
        let unmarked = matches!(k, "selectionEdges" | "count" | "notes") && app.session.active().is_some() && !show_enabled(app, k);
        // An off item stays a clear check item with Extras on or off (nothing drawn, still read as
        // "not checked"); an on item that Extras hides draws the dash, `show_dashed` (#18536).
        return Some(on && !unmarked);
    }
    if let Some(k) = id.strip_prefix("view.snapTo.") {
        let mut s = o.snap_to;
        return snap_slot(&mut s, k).map(|b| *b);
    }
    if let Some(k) = id.strip_prefix("view.screenMode.") {
        return SCREEN_MODES.contains(&k).then(|| screen_mode_names::name(o.screen_mode) == k);
    }
    if let Some(k) = id.strip_prefix("view.pixelAspectRatio.") {
        return super::is_factory_pixel_aspect(k).then(|| o.pixel_aspect == k);
    }
    if let Some(k) = id.strip_prefix("type.fontPreviewSize.") {
        return FontPreview::parse(k).map(|size| app.session.prefs().type_.font_preview == size);
    }
    if let Some(k) = id.strip_prefix("type.languageOptions.") {
        return if k == "middleEasternAndSouthAsianComposer" {
            Some(o.middle_eastern_composer)
        } else {
            LANGUAGE.contains(&k).then(|| o.language_features == k)
        };
    }
    if let Some(k) = id.strip_prefix("window.arrange.")
        && let Some(on) = layout_checked(app, k)
    {
        return Some(on);
    }
    if is_context_task_bar(id) {
        return Some(app.ui.panels.context_task_bar);
    }
    if is_options_bar(id) {
        return Some(app.ui.panels.options_bar);
    }
    if PANEL_IDS.contains(&id) {
        return Some(crate::panel_docking::toggle_panel(id).is_some_and(|panel| crate::panel_docking::window_menu_checked(app, panel)));
    }
    if let Some(c) = type_checked(app, id) {
        return Some(c);
    }
    Some(match id {
        "view.extras" => o.extras,
        "view.flipHorizontal" => o.flip_horizontal,
        "view.pixelAspectRatioCorrection" => o.pixel_aspect_correction,
        "view.patternPreview" => o.pattern_preview,
        "view.pixelArtPreview" => o.pixel_art_preview,
        _ => return None,
    })
}

/// Whether the View › Show item `id` shows the dash in place of its check (#18536): it is on, and
/// Extras being off hides it. Guides and Pattern Preview Tile Bounds, which Show Extras Options
/// does not list, keep their check: the reference keeps Tile Bounds' check with Extras off, and
/// Guides is not measured. Selection Edges keeps its check while a selection made with Extras off shows.
pub fn show_dashed(app: &PhotocraftApp, id: &str) -> bool {
    let shown_anyway = id == "view.show.selectionEdges" && app.active_show().selection_over_extras;
    id.starts_with("view.show.") && !matches!(id, "view.show.guides" | TILE_BOUNDS) && !app.ui.view.extras && !shown_anyway && checked(app, id) == Some(true)
}

/// Checkmarks of the Type menu's anti-aliasing, orientation and OpenType items, for the layer the
/// options bar and Properties show: the one being edited, else the active or a selected type layer.
/// With several selected, anti-aliasing reads the topmost type layer instead (#32316). With no document open the
/// OpenType items show the Type tool's settings ([`opentype_without_document`]).
/// Anti-aliasing and orientation stay check items (`Some(false)`) without a type layer: a native
/// menu can't change an item's kind in place.
fn type_checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let t = crate::type_tool::target_text(app);
    if let Some(k) = id.strip_prefix("type.antiAlias.") {
        // Selected layers come in bottom-to-top order.
        let topmost = crate::type_tool::formatting_targets(app).pop();
        return Some(topmost.is_some_and(|(t, _)| photocraft_engine::type_extra_cmds::aa_name(t.antialias) == k));
    }
    if let Some(k) = id.strip_prefix("type.orientation.") {
        return Some(t.is_some_and(|t| (t.orientation == photocraft_doc::text::Orientation::Vertical) == (k == "vertical")));
    }
    // The reference shows Justification Alternates unchecked in every state measured, also with
    // `jalt` on (#18313).
    if id == "type.openType.justificationAlternates" {
        return Some(false);
    }
    // Proportional Metrics reads checked in every state measured, with no document open too: the
    // text is always set proportionally, and the row is greyed (#18312).
    if id == photocraft_engine::type_extra_cmds::PROPORTIONAL_METRICS_COMMAND {
        return Some(true);
    }
    if let Some((style, tag)) = opentype_without_document(app, id) {
        return Some(new_type_shows(&style, tag));
    }
    let t = t?;
    // The style where the menu reads: the selection start while editing a range (as the Character
    // panel shows it), else the layer's first run.
    let start = crate::type_tool::target(app).and_then(|(_, range)| range).map_or(0, |r| r[0]);
    if let Some(key) = id.strip_prefix("type.openType.numerals.") {
        let want = photocraft_engine::type_extra_cmds::NumeralsStyle::from_id(key)?;
        return Some(photocraft_engine::type_extra_cmds::numerals_style_at(t, start) == Some(want));
    }
    if let Some(form) = id.strip_prefix("type.openType.").and_then(photocraft_engine::type_extra_cmds::JapaneseForm::from_id) {
        return Some(photocraft_engine::type_extra_cmds::japanese_form_at(t, start) == form);
    }
    let tag = opentype_tag(id.strip_prefix("type.openType.")?)?;
    // Kana and Roman Italics write only Japanese runs, and the command's direction reads the first
    // Japanese run of the range it writes. The row reads that same run, so a mixed-language
    // selection, or a bare caret on a layer whose first run is English, can't show a state the
    // click then contradicts (#18312 review). Outside an inline edit the click writes every selected
    // type layer, so the row asks the engine with the params the click sends: the first Japanese run
    // in target order, not only the active layer's.
    if matches!(id, "type.openType.kana" | "type.openType.romanItalics") {
        if app.ui.text_edit.is_none() {
            let params = crate::type_tool::formatting_params(app)?;
            return Some(photocraft_engine::type_extra_cmds::japanese_feature_current(&app.session, &params, tag).ok().flatten().unwrap_or(false));
        }
        let [a, b] = crate::type_tool::target(app).and_then(|(_, range)| range).unwrap_or([0, t.text.chars().count()]);
        return Some(photocraft_engine::type_extra_cmds::japanese_feature_state(t, a, b, tag).unwrap_or(false));
    }
    Some(photocraft_engine::type_extra_cmds::feature_on_at(t, start, tag))
}

/// With no document open, the Type › OpenType rows show and set the Type tool's own character style (#32346): that style
/// and the row's feature. `None` with a document open and for the other ids. Numerals and Stylistic Sets are not
/// measured there and stay greyed.
fn opentype_without_document(app: &PhotocraftApp, id: &str) -> Option<(photocraft_doc::text::CharStyle, &'static str)> {
    use photocraft_engine::type_extra_cmds::JapaneseForm;
    let key = id.strip_prefix("type.openType.").filter(|key| !key.starts_with("numerals.") && !key.starts_with("stylisticSets."))?;
    let tag = JapaneseForm::from_id(key).and_then(JapaneseForm::tag).or_else(|| opentype_tag(key))?;
    Some((crate::type_tool::style_without_document(app)?, tag))
}

/// The mark of the row for `tag` over new type in `style`: at most one Japanese form, and Kana and Roman Italics only with
/// Japanese as the language, as on a type layer.
fn new_type_shows(style: &photocraft_doc::text::CharStyle, tag: &str) -> bool {
    use photocraft_engine::type_extra_cmds::{
        JAPANESE_FORM_TAGS, KANA_FEATURE_TAG, ROMAN_ITALIC_FEATURE_TAG, feature_on, japanese_form_of, language_is_japanese,
    };
    if JAPANESE_FORM_TAGS.contains(&tag) {
        return japanese_form_of(style).tag() == Some(tag);
    }
    let japanese_only = matches!(tag, KANA_FEATURE_TAG | ROMAN_ITALIC_FEATURE_TAG);
    feature_on(style, tag) && (!japanese_only || language_is_japanese(style.language.as_deref()))
}

/// Whether the font of new type has the feature `tag`, whatever the script and language: there is no text yet. The
/// Japanese rows also need Japanese as the language, as on a type layer. While the answer is unknown (the font scan or
/// a background job holds the font engine, a missing font) the row stays enabled.
fn new_type_offers(mut style: photocraft_doc::text::CharStyle, tag: &str) -> bool {
    use photocraft_engine::type_extra_cmds::{JAPANESE_FORM_TAGS, KANA_FEATURE_TAG, ROMAN_ITALIC_FEATURE_TAG, language_is_japanese};
    let japanese_row = JAPANESE_FORM_TAGS.contains(&tag) || matches!(tag, KANA_FEATURE_TAG | ROMAN_ITALIC_FEATURE_TAG);
    if japanese_row && !language_is_japanese(style.language.as_deref()) {
        return false;
    }
    let Some(mut held) = free_font_engine() else { return true };
    name_new_type_face(&mut held.fonts, &mut style);
    style.language = None;
    let sample = photocraft_doc::TextLayer { runs: vec![photocraft_doc::text::TextRun { len: 0, style }], ..Default::default() };
    let offered = held.fonts.opentype_features_over(&sample, None);
    offered.is_none_or(|offered| offered.contains(tag) || (tag == "liga" && offered.contains("clig")))
}

/// Gives `style`, which has the Type tool's font and style only by name, the face new text gets from them: a font kept
/// by its PostScript name, then the weight and slant of the named style (the engine's `font` and `fontStyle`
/// parameters resolve them the same way, but wait for the font engine).
fn name_new_type_face(fonts: &mut photocraft_text::FontDb, style: &mut photocraft_doc::text::CharStyle) {
    if !fonts.has_family(&style.font_family) {
        let resolved = fonts.resolve_postscript(&style.font_family);
        if resolved.exact {
            style.postscript_name = Some(std::mem::replace(&mut style.font_family, resolved.family));
            (style.weight, style.italic) = (resolved.weight, resolved.italic);
        }
    }
    if style.font_style.is_empty() {
        return;
    }
    if let Some(face) = fonts.named_face(&style.font_family, &style.font_style) {
        (style.weight, style.italic, style.postscript_name) = (face.weight.round() as u16, face.italic, face.postscript_name);
        return;
    }
    let name = style.font_style.to_lowercase();
    let italic = name.contains("italic") || name.contains("oblique");
    style.postscript_name = None;
    if let Some(instance) = fonts.named_style_instance(&style.font_family, &style.font_style, italic) {
        (style.weight, style.italic) = (instance.weight, instance.italic);
        // Its width and slant can select another face than the weight alone; the Type tool's own values win.
        for (axis, value) in [("wdth", instance.width), ("slnt", instance.slant)] {
            if let Some(value) = value.filter(|_| !style.variations.iter().any(|v| v.axis == axis)) {
                style.variations.push(photocraft_doc::text::FontVariation { axis: axis.into(), value });
            }
        }
    } else {
        let guess = photocraft_text::fonts::guess_from_postscript(&format!("X-{}", style.font_style.replace(' ', "")));
        (style.weight, style.italic) = (guess.weight, italic);
    }
}

/// What choosing the Type › OpenType row `id` gives with no document open, as the engine's reply on a type layer reads:
/// `remember_opentype_result` stores it in the Type tool's settings (#32346). No command runs, so an earlier failure in
/// the status bar is cleared here, as a command's success does. `None` when the engine is to answer.
pub(crate) fn opentype_choice_without_document(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Value> {
    use photocraft_engine::type_extra_cmds::{JapaneseForm, japanese_form_of};
    let (style, tag) = opentype_without_document(app, id)?;
    // Only a switch may be given: the engine refuses any other call without a document.
    let switch = match params {
        Value::Null => None,
        Value::Object(params) if params.iter().all(|(key, value)| key == "on" && value.is_boolean()) => params.get("on").and_then(Value::as_bool),
        _ => return None,
    };
    if is_enabled(app, id) != Some(true) {
        return None;
    }
    if app.ui.status_error {
        app.ui.status.clear();
        app.ui.status_error = false;
    }
    let was_on = new_type_shows(&style, tag);
    let on = switch.unwrap_or(!was_on);
    let Some(form) = JapaneseForm::ROWS.into_iter().find(|form| form.tag() == Some(tag)) else {
        return Some(json!({"feature": tag, "on": on}));
    };
    // Switching a form off leaves another one that is on.
    let form = if on {
        form
    } else if was_on {
        JapaneseForm::Default
    } else {
        japanese_form_of(&style)
    };
    Some(json!({"japaneseForm": form.id(), "on": on}))
}

/// The OpenType tag a Type › OpenType toggle row (the part of its id after `type.openType.`) turns on.
fn opentype_tag(key: &str) -> Option<&'static str> {
    Some(match key {
        "standardLigatures" => "liga",
        "contextualAlternates" => "calt",
        "discretionaryLigatures" => "dlig",
        "swash" => "swsh",
        "oldstyle" => "onum",
        "stylisticAlternates" => "salt",
        "titlingAlternates" => "titl",
        "ornaments" => "ornm",
        "ordinals" => "ordn",
        "fractions" => "frac",
        "kana" => photocraft_engine::type_extra_cmds::KANA_FEATURE_TAG,
        "romanItalics" => photocraft_engine::type_extra_cmds::ROMAN_ITALIC_FEATURE_TAG,
        set => stylistic_set_tag(set.strip_prefix("stylisticSets.set")?)?,
    })
}

/// The tags of the Type › OpenType toggle rows besides the Numerals, Stylistic Sets and Japanese form ones, with
/// `clig`, which Standard Ligatures also stands for.
const OPENTYPE_ROW_TAGS: [&str; 13] = [
    "liga",
    "clig",
    "calt",
    "dlig",
    "swsh",
    "onum",
    "salt",
    "titl",
    "ornm",
    "ordn",
    "frac",
    photocraft_engine::type_extra_cmds::KANA_FEATURE_TAG,
    photocraft_engine::type_extra_cmds::ROMAN_ITALIC_FEATURE_TAG,
];

/// Odd while a Type › OpenType row left to the engine waits for the font engine a background job holds, even once the
/// engine has been free again. The menu facts include it: it holds still however often the rows are read meanwhile, so
/// the held menu is not built on every pass, and moves once the engine is free, so it is built again then (#18314).
static OPENTYPE_DEFERRAL: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How often a row was left to the engine, so a test can tell that a read of the rows was one of those.
#[cfg(test)]
static OPENTYPE_DEFERRED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cfg(test)]
pub(super) fn opentype_deferred() -> u64 {
    OPENTYPE_DEFERRED.load(std::sync::atomic::Ordering::Relaxed)
}

/// [`OPENTYPE_DEFERRAL`], for the menu facts. Ends a pending deferral once the font engine is free.
pub(crate) fn opentype_deferral() -> u64 {
    use std::sync::atomic::Ordering::Relaxed;
    let deferral = OPENTYPE_DEFERRAL.load(Relaxed);
    if deferral.is_multiple_of(2) || !photocraft_text::try_shared().is_some_and(|engine| !matches!(engine.try_lock(), Err(std::sync::TryLockError::WouldBlock)))
    {
        return deferral;
    }
    // A failed exchange means another reader ended it first.
    let _ = OPENTYPE_DEFERRAL.compare_exchange(deferral, deferral.wrapping_add(1), Relaxed, Relaxed);
    OPENTYPE_DEFERRAL.load(Relaxed)
}

/// Marks a row as left to the engine for a busy font engine.
fn defer_opentype() {
    use std::sync::atomic::Ordering::Relaxed;
    #[cfg(test)]
    OPENTYPE_DEFERRED.fetch_add(1, Relaxed);
    let deferral = OPENTYPE_DEFERRAL.load(Relaxed);
    if deferral.is_multiple_of(2) {
        // A failed exchange means another row marked it first.
        let _ = OPENTYPE_DEFERRAL.compare_exchange(deferral, deferral.wrapping_add(1), Relaxed, Relaxed);
    }
}

/// The shared font engine, unless the font scan still runs or a job holds it (the menu is built again once it is free).
/// Never waits for it on the UI thread: a job that lays out type holds it for seconds.
fn free_font_engine() -> Option<std::sync::MutexGuard<'static, photocraft_text::TextEngine>> {
    match photocraft_text::try_shared()?.try_lock() {
        Ok(held) => Some(held),
        Err(std::sync::TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => {
            defer_opentype();
            None
        }
    }
}

/// Whether a Type › OpenType row is available for the text the command behind it formats (the characters selected
/// while editing a range, else every run of the layer; every selected type layer otherwise: the scope of
/// `formatting_params`), when all of those runs have a language: the face of any run must offer the row's feature for
/// the script of its text and its language (#18314). A selection that mixes languages keeps a row that any of its
/// runs has the feature for, as the command formats all of them. A face that offers no feature any row sets for those
/// languages greys every row, and with them the submenu (`opentype_submenu_availability` in the menu model); Numerals ›
/// Default stays available otherwise. `None` leaves the row to the engine: other ids, Kana and Roman Italics, no type
/// layer, a run with no language (the engine's lock is not taken for it), a missing font, while the font scan still
/// runs, or while a background job holds the font engine (the menu is built again once it is free, see
/// [`opentype_deferral`]).
fn opentype_offered(app: &PhotocraftApp, id: &str) -> Option<bool> {
    use photocraft_engine::type_extra_cmds::{JAPANESE_FORM_TAGS, NUMERAL_FEATURE_TAGS, NumeralsStyle, STYLISTIC_SET_TAGS};
    let key = id.strip_prefix("type.openType.")?;
    // Kana and Roman Italics write only Japanese runs and keep their own rule over the selected layers (#18312).
    if matches!(key, "kana" | "romanItalics") {
        return None;
    }
    // `Some(None)`: a toggle row; `None`: not a row of the OpenType submenu.
    let numerals = match key.strip_prefix("numerals.") {
        Some(style) => NumeralsStyle::from_id(style).map(Some),
        None => opentype_tag(key).map(|_| None),
    }?;
    let targets = crate::type_tool::formatting_targets(app);
    // A run with no language keeps today's rows: the font-only result is not looked at, so the engine is not asked.
    if targets.is_empty() || !targets.iter().all(|(layer, range)| photocraft_text::opentype_features::runs_have_language(layer, *range)) {
        return None;
    }
    let mut held = free_font_engine()?;
    let mut offered: Option<photocraft_text::opentype_features::AvailableFeatures> = None;
    for (layer, range) in targets {
        let found = held.fonts.opentype_features_over(layer, range)?;
        match &mut offered {
            Some(all) => all.merge(&found),
            None => offered = Some(found),
        }
    }
    drop(held);
    let offered = offered?;
    let any_row = OPENTYPE_ROW_TAGS.iter().chain(&NUMERAL_FEATURE_TAGS).chain(&STYLISTIC_SET_TAGS).chain(&JAPANESE_FORM_TAGS).any(|tag| offered.contains(tag));
    let row = match (numerals, key) {
        (Some(style), _) => style.tags().iter().all(|tag| offered.contains(tag)),
        (None, "standardLigatures") => offered.contains("liga") || offered.contains("clig"),
        (None, key) => opentype_tag(key).is_some_and(|tag| offered.contains(tag)),
    };
    Some(any_row && row)
}

/// Type › OpenType's Japanese 78 / Expert / Traditional rows: enabled only when the font where the
/// menu reads (the selection start while editing a range, else the layer's first run) has the
/// form's feature and that run's language is Japanese, as in the reference application. `None` for
/// other ids.
fn japanese_form_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let form = id.strip_prefix("type.openType.").and_then(photocraft_engine::type_extra_cmds::JapaneseForm::from_id)?;
    let Some(t) = crate::type_tool::target_text(app) else { return Some(false) };
    let start = crate::type_tool::target(app).and_then(|(_, range)| range).map_or(0, |r| r[0]);
    let Some(st) = photocraft_engine::type_extra_cmds::style_at(t, start) else { return Some(false) };
    Some(photocraft_engine::type_extra_cmds::japanese_form_available(&st, form, |st, tag| {
        photocraft_text::shared().lock().unwrap_or_else(std::sync::PoisonError::into_inner).fonts.style_has_feature(st, tag)
    }))
}

/// `ss01`..`ss20` for the digits of a Stylistic Sets item id (`1`..`20`, no leading zeros).
fn stylistic_set_tag(n: &str) -> Option<&'static str> {
    if n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    photocraft_engine::type_extra_cmds::STYLISTIC_SET_TAGS.get(n.parse::<usize>().ok()?.checked_sub(1)?).copied()
}

/// Engine commands that get a dialog or file picker here when invoked without parameters.
fn wraps(id: &str) -> bool {
    matches!(
        id,
        "file.openAs"
            | "file.openAsSmartObject"
            | "file.openExrParts"
            | "file.saveACopy"
            | "file.placeEmbedded"
            | "file.placeLinked"
            | "layer.smartObjects.replaceContents"
            | "layer.smartObjects.exportContents"
            | "layer.smartObjects.relinkToFile"
            | "layer.smartObjects.convertToLinked"
            | "file.closeAll"
            | "file.closeOthers"
            | "file.fileInfo"
            | "file.automate.fitImage"
            | "file.automate.conditionalModeChange"
            | "file.automate.batch"
            | "file.scripts.imageProcessor"
            | "file.scripts.loadFilesIntoStack"
            | "file.automate.photomerge"
            | "file.automate.mergeToHdrPro"
            | "file.automate.lensCorrection"
            | "file.export.layersToFiles"
            | "file.export.layerCompsToFiles"
            | "file.export.artboardsToFiles"
            | "file.export.artboardsToPdf"
            | "file.export.dataSetsAsFiles"
            | "layer.new.artboard"
            | "file.export.colorLookupTables"
            | "view.newGuideLayout"
            | "type.warpText"
            | "type.pasteLoremIpsum"
            | "image.applyImage"
            | "image.calculations"
            | "select.saveSelection"
            | "select.loadSelection"
            | "layer.videoLayers.newVideoLayerFromFile"
            | "layer.videoLayers.replaceFootage"
            | "layer.videoLayers.interpretFootage"
    )
}

pub(super) fn no_params(p: &Value) -> bool {
    p.as_object().is_none_or(|o| o.is_empty())
}

/// Run a View/Window/Type shell command, or front an engine command with its dialog. `None` when
/// `id` isn't ours.
pub fn invoke(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if id == "view.actualSize" {
        return Some(super::actual_size::invoke(app, ctx, params));
    }
    if let Some(result) = crate::panel_docking::command(app, id, params) {
        return Some(result);
    }
    if wraps(id) {
        return front(app, ctx, id, params);
    }
    if !handles(id) {
        return None;
    }
    if crate::shortcut_dispatch::is_screen_mode(id) {
        return Some(screen_mode(app, ctx, id));
    }
    Some(run(app, id, params))
}

/// A View › Screen Mode command from a menu, the toolbar's list or automation: fired to the window's shell, as its
/// key fires it, which applies it in its next pass. Refused where the menu greys it: Full Screen Mode shows a
/// document (#9349).
fn screen_mode(app: &mut PhotocraftApp, ctx: &egui::Context, id: &str) -> Result<Value, String> {
    if is_enabled(app, id) == Some(false) {
        return Err(if app.session.documents().is_empty() { "Full Screen Mode needs an open document".into() } else { format!("{id} is not available now") });
    }
    if id == "view.screenMode.fullScreen" && !crate::dialogs::alerts::dismissed(app, crate::dialogs::full_screen_notice::PREF) {
        let dialog = crate::dialogs::full_screen_notice::ask(app).map_err(|_| "Another prompt is already open".to_string())?;
        return Ok(json!({"dialog": dialog.value().to_string()}));
    }
    match crate::shortcut_dispatch::fire_bridged(ctx, id) {
        Some(true) => Ok(Value::Null),
        _ => Err(format!("{id} is unavailable: no window shell runs it")),
    }
}

fn flag_param(p: &Value, cur: bool) -> bool {
    p.get("on").and_then(Value::as_bool).unwrap_or(!cur)
}

fn run(app: &mut PhotocraftApp, id: &str, p: &Value) -> Result<Value, String> {
    if id == "view.rotateView" {
        return rotate_command(app, p);
    }
    // One store: the font picker reads the same preference.
    if let Some(k) = id.strip_prefix("type.fontPreviewSize.") {
        app.run("prefs.set", json!({"values": {"type.fontPreview": k}}))?;
        return Ok(json!(k));
    }
    if is_context_task_bar(id) {
        let bar = &mut app.ui.panels.context_task_bar;
        *bar = flag_param(p, *bar);
        return Ok(json!(*bar));
    }
    if is_options_bar(id) {
        let show = match p.get("show").or_else(|| p.get("on")) {
            None | Some(Value::Null) => !app.ui.panels.options_bar,
            Some(value) => value.as_bool().ok_or("show must be a boolean")?,
        };
        app.ui.panels.options_bar = show;
        return Ok(json!(show));
    }
    if id == TILE_BOUNDS {
        let doc = app.session.active().and_then(|d| super::doc_instance(app, d.doc.id)).ok_or("no document open")?;
        let o = &mut app.ui.view;
        if !o.pattern_preview {
            return Err("Pattern Preview Tile Bounds needs View › Pattern Preview on".into());
        }
        let on = flag_param(p, !o.tile_bounds_hidden.contains(&doc));
        o.tile_bounds_hidden.retain(|d| *d != doc);
        if on {
            // Showing an item turns Extras back on, as for the other Show items.
            o.extras = true;
        } else {
            o.tile_bounds_hidden.push(doc);
        }
        return Ok(json!(on));
    }
    if let Some(k) = id.strip_prefix("view.show.") {
        app.sync_document_show();
        if k == "all" {
            let active = app.session.active().and_then(|d| super::doc_instance(app, d.doc.id));
            app.ui.view.tile_bounds_hidden.retain(|d| Some(*d) != active);
            app.ui.view.show = all_shown();
            app.ui.view.extras = true;
            app.ui.extras.grid = true;
            app.ui.extras.guides = true;
            app.ui.document_show.defaults.grid = true;
            app.ui.document_show.defaults.smart_guides = true;
            app.ui.document_show.defaults.canvas_guides = true;
            app.ui.document_show.defaults.artboard_guides = true;
            app.session.prefs.edit(|prefs| prefs.artboard_names_hidden = false);
            return Ok(json!(true));
        }
        if k == "none" {
            // Every Show item off; rulers stay. Extras master switch is not measured (#18527).
            if let Some(doc) = app.session.active().and_then(|d| super::doc_instance(app, d.doc.id))
                && !app.ui.view.tile_bounds_hidden.contains(&doc)
            {
                app.ui.view.tile_bounds_hidden.push(doc);
            }
            app.ui.view.show = Show {
                layer_edges: false,
                selection_edges: false,
                target_path: false,
                pixel_grid: false,
                smart_guides: false,
                brush_preview: false,
                slices: false,
                notes: false,
                mesh: false,
                edit_pins: false,
                count: false,
                canvas_guides: false,
                artboard_guides: false,
            };
            app.ui.extras.grid = false;
            app.ui.extras.guides = false;
            app.ui.document_show.defaults.grid = false;
            app.ui.document_show.defaults.smart_guides = false;
            app.ui.document_show.defaults.canvas_guides = false;
            app.ui.document_show.defaults.artboard_guides = false;
            app.session.prefs.edit(|prefs| prefs.artboard_names_hidden = true);
            return Ok(json!(true));
        }
        let slot = show_slot(&mut app.ui.view.show, k).ok_or("unknown Show item")?;
        *slot = flag_param(p, *slot);
        let v = *slot;
        if v {
            // Showing an item turns Extras back on, as in Photoshop.
            app.ui.view.extras = true;
        }
        match k {
            "smartGuides" => app.ui.document_show.defaults.smart_guides = v,
            "canvasGuides" => {
                app.ui.document_show.defaults.canvas_guides = v;
                // Guides follows its two kinds, so guide selection and snapping agree with what is drawn (#18533).
                app.ui.extras.guides = app.ui.view.show.canvas_guides || app.ui.view.show.artboard_guides;
            }
            "artboardGuides" => {
                app.ui.document_show.defaults.artboard_guides = v;
                app.ui.extras.guides = app.ui.view.show.canvas_guides || app.ui.view.show.artboard_guides;
            }
            _ => {}
        }
        return Ok(json!(v));
    }
    let o = &mut app.ui.view;
    if let Some(k) = id.strip_prefix("view.snapTo.") {
        if k == "all" || k == "none" {
            let on = k == "all";
            app.ui.view.snap_to = SnapTo { guides: on, grid: on, layers: on, slices: on, document_bounds: on };
            if on {
                app.set_snap(true);
            }
            return Ok(json!(on));
        }
        // A menu toggle while the master is off chooses just this target. Explicit
        // setters still change only their own flag, even while snapping is off.
        let choose_only = !app.active_snap() && p.get("on").is_none();
        let mut targets =
            if choose_only { SnapTo { guides: false, grid: false, layers: false, slices: false, document_bounds: false } } else { app.ui.view.snap_to };
        let slot = snap_slot(&mut targets, k).ok_or("unknown Snap To item")?;
        let on = choose_only || flag_param(p, *slot);
        *slot = on;
        app.ui.view.snap_to = targets;
        if choose_only {
            app.set_snap(true);
        }
        return Ok(json!(on));
    }
    if let Some(k) = id.strip_prefix("view.pixelAspectRatio.") {
        // A factory entry the user deleted is not in the submenu any more (`workspace_ui`).
        if app.ui.shell.deleted_pars.iter().any(|deleted| deleted == k) {
            return Err(format!("no pixel aspect ratio \"{k}\""));
        }
        o.pixel_aspect = k.to_string();
        return Ok(json!({"pixelAspectRatio": pixel_aspect_ratio(k)}));
    }
    if let Some(k) = id.strip_prefix("type.languageOptions.") {
        if k == "middleEasternAndSouthAsianComposer" {
            o.middle_eastern_composer = flag_param(p, o.middle_eastern_composer);
            return Ok(json!(o.middle_eastern_composer));
        }
        o.language_features = k.to_string();
        return Ok(json!(k));
    }
    if let Some(k) = id.strip_prefix("window.arrange.") {
        return arrange(app, k, p);
    }
    match id {
        "view.extras" => {
            let was = o.extras;
            let on = flag_param(p, was);
            o.extras = on;
            if was && !on {
                app.ui.document_show.extras_turned_off();
            } else if !on {
                // Set off while off already: it hides an outline shown since, as it did when that turned Extras on.
                app.ui.document_show.hide_selections_over_extras();
            }
            if !on {
                app.ui.analysis.samplers_over_extras.clear();
            }
            Ok(json!(on))
        }
        "view.flipHorizontal" => {
            o.flip_horizontal = flag_param(p, o.flip_horizontal);
            Ok(json!(o.flip_horizontal))
        }
        "view.pixelAspectRatioCorrection" => {
            o.pixel_aspect_correction = flag_param(p, o.pixel_aspect_correction);
            Ok(json!(o.pixel_aspect_correction))
        }
        "view.patternPreview" => {
            let was = o.pattern_preview;
            let on = flag_param(p, was);
            if on && !was && app.session.active().is_some_and(|st| st.doc.has_artboards()) {
                return Err("Pattern Preview is not available in a document with artboards".into());
            }
            o.pattern_preview = on;
            if o.pattern_preview && !was {
                // Turning Pattern Preview on checks Pattern Preview Tile Bounds again, also where it was unchecked.
                o.tile_bounds_hidden.clear();
            }
            Ok(json!(o.pattern_preview))
        }
        "view.pixelArtPreview" => {
            o.pixel_art_preview = flag_param(p, o.pixel_art_preview);
            Ok(json!(o.pixel_art_preview))
        }
        _ => Err(format!("unhandled {id}")),
    }
}

/// `view.rotateView`: set or add degrees on the active document's camera.
fn rotate_command(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let i = app.session.active_index().ok_or("no document open")?;
    let current = app.ui.views.get(i).map(|v| v.rotation).ok_or("no document open")?;
    let rotation = apply_params(current, p)?;
    let v = app.ui.views.get_mut(i).ok_or("no document open")?;
    v.rotation = rotation;
    Ok(json!({"rotation": v.rotation}))
}

fn finite_number(p: &Value, key: &str) -> Result<Option<f32>, String> {
    match p.get(key) {
        None => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|n| n.is_finite() && n.abs() <= f64::from(f32::MAX))
            .map(|n| Some(n as f32))
            .ok_or_else(|| format!("{key} must be a finite number representable as f32")),
    }
}

/// Apply `view.rotateView` params to `current`. An angle in -180..=180 is kept as it is (-180 stays -180); one
/// outside wraps into (-180, 180]. Empty params, a non-object, or a missing `angle`/`delta`/`reset` are errors (never
/// a silent no-op).
fn apply_params(current: f32, p: &Value) -> Result<f32, String> {
    let obj = p.as_object().ok_or("params must be an object")?;
    for k in obj.keys() {
        if !matches!(k.as_str(), "angle" | "delta" | "reset") {
            return Err(format!("unknown field `{k}`"));
        }
    }
    let reset = match obj.get("reset") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| "reset must be a boolean".to_string())?,
    };
    let angle = finite_number(p, "angle")?;
    let delta = finite_number(p, "delta")?;
    if !reset && angle.is_none() && delta.is_none() {
        return Err("expected angle, delta, or reset".into());
    }
    if reset {
        return Ok(0.0);
    }
    let mut r = angle.unwrap_or(current);
    if let Some(d) = delta {
        r += d;
        if !r.is_finite() {
            return Err("delta overflowed the angle".into());
        }
    }
    Ok(crate::canvas::document_display::kept_angle(f64::from(r)) as f32)
}

#[cfg(test)]
#[path = "../window_menu_preset_panels_tests.rs"]
mod window_menu_preset_panels_tests;

#[cfg(test)]
#[path = "../view_snap_to_snap_off_tests.rs"]
mod snap_off_tests;

#[cfg(test)]
#[path = "../view_snap_to_none_tests.rs"]
mod snap_to_none_tests;

#[cfg(test)]
#[path = "../view_show_enabled_states_tests.rs"]
mod view_show_enabled_states_tests;
