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
use crate::canvas::compare_split::COMMAND as COMPARE;

/// The dialog preference of the Pattern Preview warning's "Don't show again" box.
pub(crate) const PATTERN_PREVIEW_PREF: &str = "patternPreviewWarning";

/// The ids `panel_docking::command` runs for Window › panels and Type › Panels.
const PANEL_IDS: [&str; 31] = [
    "window.panel.layerComps",
    "window.panel.libraries",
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
    "type.panels.glyphs",
    "type.panels.characterStyles",
    "type.panels.paragraphStyles",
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

/// Shows documents at the pixel aspect ratio `choice`, an entry of View › Pixel Aspect Ratio. In every view the
/// top-left corner of the image's bounds on the screen stays where it is (#32407), also out of sight, turned or
/// mirrored, so with Correction on another ratio and back shows the same place again. With Overscroll off the canvas
/// still keeps the image within its scroll limits and centres one that fits.
pub(crate) fn choose_pixel_aspect(app: &mut PhotocraftApp, choice: String) {
    let options = &mut app.ui.view;
    let before = options.display_aspect();
    options.pixel_aspect = choice;
    let after = options.display_aspect();
    if after == before {
        return;
    }
    let fronts = app.session.documents().iter().map(|st| app.ui.extra_views.front(st.doc.id));
    let keys: Vec<_> = fronts.chain(app.ui.extra_views.iter().map(|(key, _)| *key)).collect();
    for key in keys {
        let Some(size) = crate::canvas::zoom_all_windows::document_size(app, key) else { continue };
        let Some(view) = crate::canvas::document_windows::view_mut(app, key) else { continue };
        // Only distances on the screen count here, so any canvas rectangle and display scale do.
        let shown = |aspect| view.canvas_view(egui::Rect::ZERO, 1.0, view.flip_horizontal, aspect);
        let corner = |shown: &craft::behavior::CanvasView| {
            let corners = [(0.0, 0.0), (size.width, 0.0), (0.0, size.height), (size.width, size.height)];
            corners.into_iter().map(|corner| shown.to_screen(corner.into())).reduce(|a, b| a.min(b)).unwrap_or_default()
        };
        let stretched = shown(after);
        let moved = stretched.unmap_vec(corner(&stretched) - corner(&shown(before)));
        view.center[0] += moved.x as f32;
        view.center[1] += moved.y as f32;
    }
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
        return LANGUAGE.contains(&k) || crate::type_tool::language_options::handles(k);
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
                | COMPARE
        )
}

pub fn is_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    is_enabled_with_engine(app, id, || app.session.is_enabled(id))
}

/// View items the reference application greys with no document open: Rulers, Flip Horizontal, Pattern Preview, Extras
/// and Pixel Aspect Ratio with its submenu (#19551), and Snap (#32394). Show, Snap To and Guides keep their no-document
/// state.
pub fn needs_document(id: &str) -> bool {
    matches!(
        id,
        "view.rulers"
            | "view.snap"
            | "view.extras"
            | "view.flipHorizontal"
            | "view.patternPreview"
            | COMPARE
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
        "patternPreviewTileBounds" => super::pattern_preview_on(app),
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
    let tile_bounds_on = !super::pattern_preview_on(app) || active_tile_bounds_shown(app);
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
        COMPARE => crate::canvas::compare_split::on(app) || crate::canvas::compare_split::available(app),
        // The tile bounds outline the document among the Pattern Preview copies, so there is nothing to show without them.
        TILE_BOUNDS => doc && super::pattern_preview_on(app),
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
        i if i.starts_with("type.languageOptions.") => crate::type_tool::language_options::is_enabled(app, &i["type.languageOptions.".len()..]),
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
    let tile_bounds_off = !super::pattern_preview_on(app) || !active_tile_bounds_shown(app);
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
        return super::is_factory_pixel_aspect(k).then(|| crate::workspace_ui::factory_par_in_use(app) == Some(k));
    }
    if let Some(k) = id.strip_prefix("type.fontPreviewSize.") {
        return FontPreview::parse(k).map(|size| app.session.prefs().type_.font_preview == size);
    }
    if let Some(k) = id.strip_prefix("type.languageOptions.") {
        return if LANGUAGE.contains(&k) { Some(o.language_features == k) } else { crate::type_tool::language_options::checked(app, k) };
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
        "view.flipHorizontal" => flip_checked(app),
        "view.pixelAspectRatioCorrection" => o.pixel_aspect_correction,
        "view.patternPreview" => super::pattern_preview_on(app),
        COMPARE => crate::canvas::compare_split::on(app),
        "view.pixelArtPreview" => o.pixel_art_preview,
        _ => return None,
    })
}

/// Whether the View › Show item `id` shows the dash in place of its check (#18536): it is on, and
/// Extras being off hides it. Pattern Preview Tile Bounds keeps its check, as the reference does,
/// and so does Selection Edges while a selection made with Extras off shows. Guides draws the dash
/// while the document has a guide to hide (#31972); without one the reference is not measured, and
/// it keeps its check.
pub fn show_dashed(app: &PhotocraftApp, id: &str) -> bool {
    if app.ui.view.extras || !id.starts_with("view.show.") || checked(app, id) != Some(true) {
        return false;
    }
    match id {
        TILE_BOUNDS => false,
        "view.show.selectionEdges" => !app.active_show().selection_over_extras,
        "view.show.guides" => {
            let held = super::held_guide_kinds(app);
            held.canvas || held.artboard
        }
        _ => true,
    }
}

/// Checkmarks of the Type menu's anti-aliasing, orientation and OpenType items, for the layer the
/// options bar and Properties show: the one being edited, else the active or a selected type layer.
/// With several selected, anti-aliasing and orientation read the topmost type layer instead (#32316, #32349).
/// Anti-aliasing and orientation stay check items (`Some(false)`) without a type layer: a native
/// menu can't change an item's kind in place.
fn type_checked(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let t = crate::type_tool::target_text(app);
    if id == "type.warpText" {
        let single = app.ui.text_edit.is_none() && app.session.active().is_some_and(|state| state.selected_layers().len() == 1);
        return Some(single && t.and_then(|text| text.warp.as_ref()).is_some_and(|warp| warp.style != "warpNone"));
    }
    // Selected layers come in bottom-to-top order.
    let topmost = || crate::type_tool::formatting_targets(app).pop().map(|(t, _)| t);
    if let Some(k) = id.strip_prefix("type.antiAlias.") {
        return Some(topmost().is_some_and(|t| photocraft_engine::type_extra_cmds::aa_name(t.antialias) == k));
    }
    if let Some(k) = id.strip_prefix("type.orientation.") {
        return Some(topmost().is_some_and(|t| (t.orientation == photocraft_doc::text::Orientation::Vertical) == (k == "vertical")));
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

/// Whether the Type › OpenType item `id` shows the dash in place of its check (#32341): it is on in only some of the
/// type layers a click would format, each read at its first character. An inline edit formats one layer, so it never
/// dashes. The Japanese entries, Numerals and Stylistic Sets keep the mark `type_checked` gives: they are not measured.
pub fn opentype_dashed(app: &PhotocraftApp, id: &str) -> bool {
    let key = id.strip_prefix("type.openType.").filter(|k| !matches!(*k, "kana" | "romanItalics") && !k.starts_with("stylisticSets."));
    let Some(tag) = key.and_then(opentype_tag) else { return false };
    let mut on = crate::type_tool::formatting_targets(app).into_iter().map(|(t, _)| photocraft_engine::type_extra_cmds::feature_on_at(t, 0, tag));
    on.next().is_some_and(|first| on.any(|other| other != first))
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

/// Whether a Type › OpenType row is available for the text the command behind it formats (the characters selected
/// while editing a range, else every run of the layer; every selected type layer otherwise: the scope of
/// `formatting_params`, except that with several layers selected only the one selected first is asked (see
/// [`first_selected_type_layer`]), though the command formats all of them (#32342)): the face of any run must offer
/// the row's feature for the script of its text and its language (#18314), or list it at all for a run with no
/// language, as in an opened PSD (#32343). A selection that mixes languages keeps a row that any of its runs has the
/// feature for, as the command formats all of them. A face that offers no feature any row sets for those runs greys
/// every row, and with them the submenu (`opentype_submenu_availability` in the menu model); Numerals › Default stays
/// available otherwise. `None` leaves the row to the engine: other ids, Kana and Roman Italics, no type layer, a
/// missing font, text a fallback font draws, while the font scan still runs, or while a background job holds the font
/// engine (the menu is built again once it is free, see [`opentype_deferral`]).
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
    let targets = match first_selected_type_layer(app) {
        Some(first) => vec![(first, None)],
        None => crate::type_tool::formatting_targets(app),
    };
    if targets.is_empty() {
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

/// The layer that was selected first, when it is a type layer. `None` while text is edited, and for a range (Shift-click
/// or the keyboard), which has no click order: its anchor is another layer than the active one.
fn first_selected_type_layer(app: &PhotocraftApp) -> Option<&photocraft_doc::TextLayer> {
    if app.ui.text_edit.is_some() {
        return None;
    }
    let st = app.session.active()?;
    let active = st.active_layer?;
    if st.layer_anchor.is_some_and(|anchor| anchor != active) || !st.selection().contains(&active) {
        return None;
    }
    match &st.doc.layer(*st.selection().first()?)?.content {
        photocraft_doc::LayerContent::Text(t) => Some(t),
        _ => None,
    }
}

/// A pixel layer selected beside the type layers greys every row of Type › OpenType, and with them the submenu, as in
/// the reference application (#32344). The Background, a video layer and other kinds of layers beside a type layer were
/// not measured and keep the rows, as does an open text edit, whose layer the rows format whatever is selected. Only
/// the menu, its shortcuts and clicks on it follow this: the Character panel's buttons and requests that name their
/// layers do not.
pub(crate) fn opentype_greyed_by_pixel_layer(app: &PhotocraftApp, id: &str) -> bool {
    id.starts_with("type.openType.")
        && app.ui.text_edit.is_none()
        && app.session.active().is_some_and(|st| {
            let pixels = |layer: &photocraft_doc::Layer| {
                matches!(layer.content, photocraft_doc::LayerContent::Raster(_)) && layer.video.is_none() && !st.doc.is_background(layer.id)
            };
            st.selected_layers().iter().filter_map(|id| st.doc.layer(*id)).any(pixels)
        })
}

/// Type › OpenType's Japanese 78 / Expert / Traditional rows: enabled only when the font where the
/// menu reads (the selection start while editing a range, else the first run of the layer selected first, or of the
/// layer the Type controls show where [`first_selected_type_layer`] has none) has the
/// form's feature and that run's language is Japanese, as in the reference application. `None` leaves
/// the row to the engine: other ids, and a Japanese run while the font scan still runs or a background
/// job holds the font engine (the menu is built again once it is free, see [`opentype_deferral`]).
fn japanese_form_enabled(app: &PhotocraftApp, id: &str) -> Option<bool> {
    let form = id.strip_prefix("type.openType.").and_then(photocraft_engine::type_extra_cmds::JapaneseForm::from_id)?;
    let Some(t) = first_selected_type_layer(app).or_else(|| crate::type_tool::target_text(app)) else { return Some(false) };
    let start = crate::type_tool::target(app).and_then(|(_, range)| range).map_or(0, |r| r[0]);
    let Some(st) = photocraft_engine::type_extra_cmds::style_at(t, start) else { return Some(false) };
    let mut unknown = false;
    let available = photocraft_engine::type_extra_cmds::japanese_form_available(&st, form, |st, tag| {
        let has = free_font_engine().map(|mut held| held.fonts.style_has_feature(st, tag));
        unknown = has.is_none();
        has.unwrap_or(false)
    });
    (!unknown).then_some(available)
}

/// The shared font engine, never waited for on the UI thread: a job that lays out type holds it for seconds. `None`
/// while the font scan still runs, or while another holds the engine, which marks the menu to be built again.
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

/// Camera centre after toggling `flip` that keeps the document's centre at the same screen coordinates.
pub(super) fn mirror_center_for_flip(view: &crate::state::View, size: [u32; 2], flip: bool, aspect: f32) -> [f32; 2] {
    if size[0] == 0 || size[1] == 0 || !view.center[0].is_finite() || !view.center[1].is_finite() {
        return view.center;
    }
    let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
    let unit = crate::state::View { zoom: 1.0, ..view.clone() };
    let image_center = craft::behavior::kurbo::Point::new(f64::from(size[0]) * 0.5, f64::from(size[1]) * 0.5);
    let before = unit.canvas_view(rect, 1.0, !flip, aspect);
    let after = unit.canvas_view(rect, 1.0, flip, aspect);
    let delta = after.unmap_vec(after.to_screen(image_center) - before.to_screen(image_center));
    [view.center[0] + delta.x as f32, view.center[1] + delta.y as f32]
}

fn mirror_view_for_flip(view: &mut crate::state::View, size: [u32; 2], flip: bool, aspect: f32) {
    view.center = mirror_center_for_flip(view, size, flip, aspect);
    if let Some((zoom, from_center)) = view.zoom_from {
        let from_view = crate::state::View { center: from_center, zoom, ..view.clone() };
        view.zoom_from = Some((zoom, mirror_center_for_flip(&from_view, size, flip, aspect)));
    }
}

/// Toggle the horizontal mirror without moving open documents' centres on screen.
fn flip_horizontal(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let current = app.ui.view.flip_horizontal;
    let next = flag_param(p, current);
    if next == current {
        return Ok(json!(next));
    }
    app.ui.view.flip_horizontal = next;
    let aspect = app.ui.view.display_aspect();
    let sizes: Vec<[u32; 2]> = app.session.documents().iter().map(|st| [st.doc.size.width, st.doc.size.height]).collect();
    for (view, size) in app.ui.views.iter_mut().zip(sizes.iter().copied()) {
        mirror_view_for_flip(view, size, next, aspect);
    }
    let doc_size_by_id: std::collections::HashMap<photocraft_doc::DocId, [u32; 2]> =
        app.session.documents().iter().map(|st| (st.doc.id, [st.doc.size.width, st.doc.size.height])).collect();
    let window_doc_sizes: std::collections::HashMap<u64, [u32; 2]> = app
        .ui
        .document_windows
        .floating
        .iter()
        .filter_map(|(group, _)| {
            let doc_id = group.shown.or_else(|| group.documents.first().copied())?;
            doc_size_by_id.get(&doc_id).copied().map(|size| (group.id, size))
        })
        .collect();
    for (&window_id, view) in &mut app.ui.window_views {
        let size = window_doc_sizes.get(&window_id).copied().unwrap_or(view.doc_size);
        mirror_view_for_flip(view, size, next, aspect);
    }
    Ok(json!(next))
}

fn run(app: &mut PhotocraftApp, id: &str, p: &Value) -> Result<Value, String> {
    if id == "view.rotateView" {
        return rotate_command(app, p);
    }
    if id == "view.flipHorizontal" {
        return flip_command(app, p);
    }
    if id == COMPARE {
        return crate::canvas::compare_split::command(app, p);
    }
    if id == "view.flipHorizontal" {
        return flip_horizontal(app, p);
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
        let pattern_preview = super::pattern_preview_on(app);
        let o = &mut app.ui.view;
        if !pattern_preview {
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
        choose_pixel_aspect(app, k.to_string());
        return Ok(json!({"pixelAspectRatio": pixel_aspect_ratio(k)}));
    }
    if let Some(k) = id.strip_prefix("type.languageOptions.") {
        if crate::type_tool::language_options::handles(k) {
            return crate::type_tool::language_options::run(app, k, p);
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
        "view.pixelAspectRatioCorrection" => {
            let was = o.pixel_aspect_correction;
            let on = flag_param(p, was);
            o.pixel_aspect_correction = on;
            if on && !was {
                crate::view_pixel_aspect_correction_note::turned_on(app);
            }
            Ok(json!(on))
        }
        "view.patternPreview" => {
            let active = app.session.active().and_then(|st| Some((st.doc.id, app.session.tracked(st.doc.id)?.source())));
            let was = o.pattern_preview;
            let on = flag_param(p, was);
            if on && !was && app.session.active().is_some_and(|st| st.doc.has_artboards()) {
                return Err("Pattern Preview is not available in a document with artboards".into());
            }
            o.pattern_preview = on;
            if o.pattern_preview && !was {
                // Turning Pattern Preview on checks the document's Pattern Preview Tile Bounds again.
                o.tile_bounds_hidden.retain(|d| Some(*d) != active);
                // A command can run before the first app frame, with no window to dismiss a modal.
                if app.frame > 0 && !app.control_invoked && !app.automation_input && !app.programmatic_playback {
                    let _ = crate::dialogs::alerts::warning_once(
                        app,
                        tl!("Transforming pixel layers in Pattern Preview can give unexpected results. For best results, use Smart Objects."),
                        PATTERN_PREVIEW_PREF,
                    );
                }
            }
            Ok(json!(on))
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

/// Whether the active view is mirrored: View › Flip Horizontal's check mark.
pub(crate) fn flip_checked(app: &PhotocraftApp) -> bool {
    app.session.active_index().and_then(|i| app.ui.views.get(i)).is_some_and(|v| v.flip_horizontal)
}

/// `view.flipHorizontal`: mirror the active view, or turn it back. The document's other views keep their own.
fn flip_command(app: &mut PhotocraftApp, p: &Value) -> Result<Value, String> {
    let i = app.session.active_index().ok_or("no document open")?;
    let v = app.ui.views.get_mut(i).ok_or("no document open")?;
    v.flip_horizontal = flag_param(p, v.flip_horizontal);
    Ok(json!(v.flip_horizontal))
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
#[path = "../warp_text_check_tests.rs"]
mod warp_text_check_tests;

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

#[cfg(test)]
#[path = "../type_orientation_check_tests.rs"]
mod type_orientation_check_tests;
#[cfg(test)]
#[path = "../view_pattern_preview_note_tests.rs"]
mod view_pattern_preview_note_tests;
