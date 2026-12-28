use super::defaults::{target, target_doc};
use super::{LayerId, PhotocraftApp, byte_of, fonts, insertion_style, json, text_layer, values};
use craft::behavior::EditEvent;
use craft::behavior::IconId;
use craft::text::ui::type_bar::TypeBar;

/// Photoshop's Type options bar: the members of the type tool, shown inside the host's options `Bar`, which adds
/// the commit and cancel buttons while a type session is open.
pub fn options_bar(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let mut character = values::bar_character_values(app);
    if let Some(size) = new_type_size(app) {
        character.size = Some(size);
    }
    let paragraph = values::bar_paragraph_values(app);
    let families = fonts::families_unless_scanning();
    let styles = values::style_names(app, &character);
    let methods = values::anti_alias_methods();
    let mut font_state = fonts::font_state(app);
    let mut bar = TypeBar::new(&character, &paragraph, &families, &styles)
        .unit(values::doc_unit(app))
        .orientation(values::orientation(app))
        .anti_alias_methods(&methods)
        // The toggle converts the text layer in hand, so it is offered only when one is: the edit's layer, or a
        // selected type layer (`defaults::target`). A locked text layer keeps it clickable, as the command itself
        // answers a locked target.
        .can_orient(target(app).is_some())
        // The vertical target gets PhotoCraft's own glyph, so the button shows which way the text runs; a
        // horizontal target keeps the suite's caret.
        .vertical_orientation_icon(IconId::new(crate::icons::TYPE_ORIENTATION_VERTICAL))
        .can_warp(crate::menus::is_enabled(app, "type.warpText"));
    let mut source = font_state.source();
    // Escape in the family field gives the keys back to the canvas, so the next Q toggles Quick Mask (#19861).
    source.escape_leaves = true;
    bar = bar.font_picker(source).mixed_mark(craft::ui::primitives::MixedMark::QuestionOnWhite);
    // For ordinary multi-layer selections, show the bottommost layer method.
    if let Some(method) = values::anti_alias(app) {
        bar = bar.anti_alias(method);
    }
    // A Type Mask edit has no text colour: the well shows "?" instead of one (#12081).
    if !colour_applies(app) {
        bar = bar.color_placeholder(IconId::new(NO_COLOUR_GLYPH));
    }
    let mut out = bar.show(ui);
    fonts::finish_font_state(app, font_state);
    super::dynamic_text::toggle(app, ui);
    values::apply_bar_events(app, &out.edits);
    values::follow_family(app, crate::type_font_preview::PreviewOwner::OptionsBar, std::mem::take(&mut out.preview_family), out.rested_family.as_deref());
    if let Some(request) = out.requests.take_color() {
        // The "?" well still opens the Color Picker (Text Color); its OK changes nothing (`open_color_picker`, #12081).
        values::pick_color(app, request.color.map(|c| [c.r, c.g, c.b]));
    }
    if let Some(entry) = out.size_invalid_entry.take() {
        // The size typed with the other decimal mark (#19767): the field kept the number in front of it.
        crate::tools::option_cells::invalid_entry_alert(app, ui, &entry);
    }
    // A size typed outside the field's range was kept as the nearest limit; the reference says so in a modal
    // alert, once, closed by OK (#12053). The measured case is the bar showing points; the same field with its
    // Type unit in pixels or millimetres keeps today's silent clamp (*not measured*).
    if let Some(alert) = out.size_out_of_range.take()
        && values::doc_unit(app).kind == craft::ui::runtime::env::UnitKind::Points
    {
        crate::tools::option_cells::range_alert(app, ui, &alert);
    }
    let ctx = ui.ctx().clone();
    for (pressed, command) in [(out.warp, "type.warpText"), (out.panels, "window.panel.character")] {
        if pressed && let Err(e) = crate::menus::invoke(app, &ctx, command, json!({})) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

/// The measured new horizontal type default, in whole points. Device-pixel zoom is independent of UI scale.
fn automatic_size(zoom: f32, dpi: f32) -> f32 {
    let zoom = if zoom.is_finite() && zoom > 0.0 { f64::from(zoom) } else { 1.0 };
    let dpi = if dpi.is_finite() && dpi > 0.0 { f64::from(dpi) } else { 72.0 };
    // The view can make the result exceed the engine's accepted type-size range. Keep creation valid at its ends.
    (50.0 / zoom * 72.0 / dpi).round().clamp(1.0, photocraft_engine::type_cmds::TYPE_SIZE_MAX_PT) as f32
}

/// A display fallback that leaves a selected/existing type layer's properties authoritative, unless a preset chosen
/// since then describes the next text (#31404).
pub(crate) fn new_type_size(app: &PhotocraftApp) -> Option<f32> {
    if target(app).is_some() && !super::chosen_preset::in_force(app) {
        return None;
    }
    creation_size(app)
}

/// A new horizontal layer's size, independent of the existing layer whose properties the bar shows.
/// Point-click inheritance still takes precedence in create_params; a new paragraph box does not inherit.
pub(super) fn creation_size(app: &PhotocraftApp) -> Option<f32> {
    creation_size_at_zoom(app, app.current_zoom())
}

pub(super) fn creation_size_at_zoom(app: &PhotocraftApp, zoom: f32) -> Option<f32> {
    if app.ui.tool != crate::state::Tool::Type || !app.session.prefs().type_.set_default_font_size_automatically {
        return None;
    }
    let document = app.session.active_tracked()?;
    Some(app.ui.type_size_overrides.get(&document.source()).copied().unwrap_or_else(|| automatic_size(zoom, document.doc.resolution_dpi)))
}

/// Record a real size choice from the common controls/defaults path, never from merely showing a computed value.
pub(crate) fn remember_size_choice(app: &mut PhotocraftApp, size: f32) {
    if photocraft_engine::type_cmds::check_size_tracking(&json!({"size": size})).is_err() {
        return;
    }
    if let Some(document) = app.session.active_tracked().map(|st| st.source()) {
        app.ui.type_size_overrides.insert(document, size);
        app.ui.type_size_default_choice = Some((document, size));
    } else {
        app.ui.type_size_default_choice = None;
    }
}

#[derive(Clone, Copy, Default)]
struct SizeGesture {
    document: u64,
    previous: Option<f32>,
    stored_size: f32,
    previous_default_choice: Option<(u64, f32)>,
}

fn size_gesture_key(id: &craft::behavior::GestureId) -> egui::Id {
    egui::Id::unique("photocraft.auto-type-size-before").with(id)
}

/// The Type tool's kept character settings as a gesture began, so a cancelled gesture puts them
/// back after the cancel itself re-applied the layer's original value as a style step (#12463).
#[derive(Clone, Default)]
struct StyleDefaultsGesture(serde_json::Map<String, serde_json::Value>);

fn style_defaults_key(id: &craft::behavior::GestureId) -> egui::Id {
    egui::Id::unique("photocraft.type-style-defaults-before").with(id)
}

/// A gesture belongs to its original document even if another tab becomes active.
pub(super) fn gesture_matches_document<T>(app: &PhotocraftApp, event: &EditEvent<T>) -> bool {
    event
        .id()
        .and_then(|id| app.ctx().data(|data| data.get_temp::<SizeGesture>(size_gesture_key(&id))))
        .is_none_or(|saved| app.session.active_tracked().is_some_and(|document| document.source() == saved.document))
}

/// Remember automatic-vs-explicit state before either the Character panel or bar applies a gesture.
/// Keep this separate from its default writeback: Cancel restores the document state after that writeback.
pub(super) fn begin_size_gestures<T>(app: &mut PhotocraftApp, events: &[EditEvent<T>]) {
    for event in events {
        if let EditEvent::Begin { id, .. } = event {
            let saved = StyleDefaultsGesture(app.ui.tool_options.type_style_defaults.clone());
            app.ctx().data_mut(|data| data.insert_temp(style_defaults_key(id), saved));
        }
    }
    let Some(document) = app.session.active_tracked().map(|st| st.source()) else { return };
    for event in events {
        if let EditEvent::Begin { id, .. } = event {
            let saved = SizeGesture {
                document,
                previous: app.ui.type_size_overrides.get(&document).copied(),
                stored_size: app.ui.tool_options.type_size,
                previous_default_choice: app.ui.type_size_default_choice,
            };
            app.ctx().data_mut(|data| data.insert_temp(size_gesture_key(id), saved));
        }
    }
}

pub(super) fn finish_size_gestures<T>(app: &mut PhotocraftApp, events: &[EditEvent<T>]) {
    for event in events {
        let Some(id) = event.id() else { continue };
        let draft = size_gesture_key(&id);
        let defaults = style_defaults_key(&id);
        match event {
            EditEvent::Commit { .. } => {
                app.ctx().data_mut(|data| {
                    data.remove_temp::<SizeGesture>(draft);
                    data.remove_temp::<StyleDefaultsGesture>(defaults);
                });
            }
            EditEvent::Cancel { .. } => {
                if let Some(StyleDefaultsGesture(saved)) = app.ctx().data_mut(|data| data.remove_temp::<StyleDefaultsGesture>(defaults)) {
                    app.ui.tool_options.type_style_defaults = saved;
                }
                if let Some(saved) = app.ctx().data_mut(|data| data.remove_temp::<SizeGesture>(draft)) {
                    // A different active tab does not itself replace the shared default.
                    // A later choice (even the same numeric size) or a reset does.
                    if app.ui.type_size_default_choice.is_some_and(|(owner, size)| owner == saved.document && app.ui.tool_options.type_size == size) {
                        app.ui.tool_options.type_size = saved.stored_size;
                        app.ui.type_size_default_choice = saved.previous_default_choice;
                    }
                    match saved.previous {
                        Some(size) => {
                            app.ui.type_size_overrides.insert(saved.document, size);
                        }
                        None => {
                            app.ui.type_size_overrides.remove(&saved.document);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

/// The suite's glyph a colour well shows while no text colour applies (#12081).
pub(crate) const NO_COLOUR_GLYPH: &str = "question_mark";

/// Does a text colour apply to what the bar has in hand? A Type Mask session lays out a selection instead of glyphs,
/// so while one is being edited the well has no colour to show and a colour picked changes nothing (#12081). Every other
/// case applies one: the bar idle with either mask tool, a Type tool edit, and a mask click that edits an existing
/// text layer, which holds a plain text session with `mask` false (#12075).
pub(crate) fn colour_applies(app: &PhotocraftApp) -> bool {
    !app.ui.text_edit.as_ref().is_some_and(|ed| ed.mask)
}

/// Character and paragraph style at the selection, caret, or first run of selected layers.
/// The paragraph at a collapsed caret is the caret's, as the options bar and Paragraph panel show it.
pub(crate) fn styles_at(app: &PhotocraftApp) -> Option<(photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle)> {
    let (mut c, p) = styles_at_in(&target_doc(app)?.doc, app)?;
    insertion_style::shown(app, &mut c);
    Some((c, p))
}

/// The styles of the runs at the selection or caret, read from `doc`, the target's document or a preview of it. The
/// caret's pending typing style ([`styles_at`]) is not in them.
pub(super) fn styles_at_in(
    doc: &photocraft_doc::Document,
    app: &PhotocraftApp,
) -> Option<(photocraft_doc::text::CharStyle, photocraft_doc::text::ParagraphStyle)> {
    let (layer, range) = target(app)?;
    let t = text_layer(doc, LayerId(layer))?;
    let at = range.map_or_else(|| app.ui.text_edit.as_ref().map_or(0, |ed| byte_of(&t.text, ed.caret.saturating_sub(1))), |r| byte_of(&t.text, r[0]));
    let para_at = match (range, &app.ui.text_edit) {
        (None, Some(ed)) => byte_of(&t.text, ed.caret),
        _ => at,
    };
    let pick_at = |at: usize, lens: Vec<usize>| -> usize {
        let mut acc = 0;
        for (i, len) in lens.iter().enumerate() {
            acc += len;
            if at < acc {
                return i;
            }
        }
        lens.len().saturating_sub(1)
    };
    let runs = t.char_runs();
    let paras = t.paragraph_runs();
    let c = runs.get(pick_at(at, runs.iter().map(|r| r.len).collect())).map(|r| r.style.clone())?;
    let p = paras.get(pick_at(para_at, paras.iter().map(|r| r.len).collect())).map(|r| r.style.clone()).unwrap_or_default();
    Some((c, p))
}

/// Kerning shown for the target: at a collapsed caret, the pair before it (Photoshop's
/// Character panel); else the style at the selection. The layer is read from `doc`, the target's document or a preview
/// of it.
pub(super) fn kerning_at(app: &PhotocraftApp, doc: &photocraft_doc::Document) -> Option<(photocraft_doc::text::Kerning, f32)> {
    let ed = app.ui.text_edit.as_ref().filter(|e| e.caret == e.anchor && e.caret > 0)?;
    let t = text_layer(doc, LayerId(ed.layer))?;
    let at = byte_of(&t.text, ed.caret - 1);
    let mut end = 0;
    t.char_runs()
        .into_iter()
        .find(|r| {
            end += r.len;
            at < end
        })
        .map(|r| (r.style.kerning, r.style.kern))
}

#[cfg(test)]
#[path = "mask_color_swatch_tests.rs"]
mod mask_color_swatch_tests;

#[cfg(test)]
#[path = "orientation_toggle_state_tests.rs"]
mod orientation_toggle_state_tests;

#[cfg(test)]
#[path = "vertical_mask_align_buttons_tests.rs"]
mod vertical_mask_align_buttons_tests;

#[cfg(test)]
#[path = "options_bar_mixed_alignment_tests.rs"]
pub(super) mod options_bar_mixed_alignment_tests;

#[cfg(test)]
#[path = "auto_font_size_tests.rs"]
mod auto_font_size_tests;

#[cfg(test)]
#[path = "size_range_tests.rs"]
mod size_range_tests;
