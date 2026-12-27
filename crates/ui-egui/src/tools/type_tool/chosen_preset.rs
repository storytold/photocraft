//! A type tool preset chosen while committed type layers are selected describes the next new text, not those layers
//! (#31404): the type controls show the tool's own settings and new text takes them, until the user selects a layer
//! again, formats the selected type or changes the tool's type settings.

use craft::behavior::EditEvent;
use photocraft_color::Color;
use photocraft_doc::text::{AntiAlias, ParagraphRun, TextRun};
use photocraft_doc::{Document, TextLayer};
use photocraft_engine::DocState;

use super::defaults::target;
use super::{LayerId, PhotocraftApp, text_layer};
use crate::state::{Tool, ToolOptions};

/// What was in hand when the preset was chosen. It stays in force only while all of it is unchanged.
#[derive(Clone, Debug, PartialEq)]
pub struct ChosenTypePreset {
    /// The open document ([`DocState::source`]).
    document: u64,
    /// [`photocraft_engine::Session::active_layer_changes`].
    layer_changes: u64,
    selected: Vec<LayerId>,
    formatting: Vec<Formatting>,
    settings: Settings,
    /// The session key of new text started with the preset: if no layer comes of it, the preset stays.
    new_text: Option<String>,
}

/// The formatting of a type layer. Moving or transforming the layer does not change it.
#[derive(Clone, Debug, PartialEq)]
struct Formatting {
    font_family: String,
    size_pt: f32,
    color: Color,
    runs: Vec<TextRun>,
    paragraphs: Vec<ParagraphRun>,
    antialias: AntiAlias,
}

impl Formatting {
    fn of(t: &TextLayer) -> Self {
        Self {
            font_family: t.font_family.clone(),
            size_pt: t.size_pt,
            color: t.color,
            runs: t.runs.clone(),
            paragraphs: t.paragraphs.clone(),
            antialias: t.antialias,
        }
    }
}

/// The tool options a type preset sets.
#[derive(Clone, Debug, PartialEq)]
struct Settings {
    font: String,
    style: String,
    size: f32,
    antialias: String,
    align: String,
    direction: String,
    style_defaults: serde_json::Map<String, serde_json::Value>,
}

impl Settings {
    fn of(o: &ToolOptions) -> Self {
        Self {
            font: o.type_font.clone(),
            style: o.type_style.clone(),
            size: o.type_size,
            antialias: o.type_aa.clone(),
            align: o.type_align.clone(),
            direction: o.type_direction.clone(),
            style_defaults: o.type_style_defaults.clone(),
        }
    }
}

/// The selected type layers, read from `doc`: the document of `st` or a preview of it.
fn selected_type<'a>(st: &'a DocState, doc: &'a Document) -> impl Iterator<Item = &'a TextLayer> {
    st.selected_layers().iter().filter_map(move |id| text_layer(doc, *id))
}

/// Does choosing a preset of `tool` (`None`: a preset that names no tool) with these stored options set type options?
pub(crate) fn sets_type_options(tool: Option<Tool>, stored: &serde_json::Value) -> bool {
    tool.is_none_or(Tool::is_type) && stored.as_object().is_some_and(|o| crate::tool_reset::option_keys(Tool::Type).iter().any(|key| o.contains_key(*key)))
}

/// A type tool preset was chosen and its options are the tool's now. With no type selected the controls show them
/// anyway, and while type is being edited they keep describing the edit.
pub(crate) fn remember(app: &mut PhotocraftApp) {
    app.ui.chosen_type_preset = None;
    if app.ui.text_edit.is_some() || target(app).is_none() {
        return;
    }
    let Some(st) = app.session.active_tracked() else { return };
    app.ui.chosen_type_preset = Some(ChosenTypePreset {
        document: st.source(),
        layer_changes: app.session.active_layer_changes(),
        selected: st.selected_layers().to_vec(),
        formatting: selected_type(st, &st.doc).map(Formatting::of).collect(),
        settings: Settings::of(&app.ui.tool_options),
        new_text: None,
    });
}

/// The type controls and new text follow the chosen preset instead of the selected type layers.
pub(crate) fn in_force(app: &PhotocraftApp) -> bool {
    in_force_in(app, None)
}

/// [`in_force`] as it would be with `preview`, a preview of the target's document, committed: a pending style that
/// changes the selected type ends the preset in the preview, as its OK does in the document (#28051).
pub(super) fn in_force_in(app: &PhotocraftApp, preview: Option<&Document>) -> bool {
    let Some(p) = app.ui.chosen_type_preset.as_ref() else { return false };
    if app.ui.text_edit.is_some() || p.layer_changes != app.session.active_layer_changes() || p.settings != Settings::of(&app.ui.tool_options) {
        return false;
    }
    app.session.active_tracked().is_some_and(|st| {
        let doc = preview.filter(|doc| doc.id == st.doc.id).unwrap_or(&st.doc);
        st.source() == p.document
            && st.selected_layers() == p.selected.as_slice()
            && selected_type(st, doc).map(Formatting::of).eq(p.formatting.iter().cloned())
    })
}

/// New text was started with the preset in force, in the type session `session`.
pub(super) fn new_text_started(app: &mut PhotocraftApp, session: &str) {
    if let Some(p) = app.ui.chosen_type_preset.as_mut() {
        p.new_text = Some(session.to_owned());
    }
}

/// The type session `session` ended without a type layer of its own (cancelled, empty, a Type Mask, or a commit that
/// became a selection or an ink print): the layer selected before it is again, which is no choice of the user's. `gone`:
/// the new layer is no more; a layer that stayed (a step of its own kept it) leaves the tool's method to what it shows.
pub(super) fn new_text_gone(app: &mut PhotocraftApp, session: &str, gone: bool) {
    if gone {
        super::defaults::keep_anti_alias(app);
    }
    let changes = app.session.active_layer_changes();
    if let Some(p) = app.ui.chosen_type_preset.as_mut().filter(|p| p.new_text.as_deref() == Some(session)) {
        p.layer_changes = changes;
        p.new_text = None;
    }
}

fn gesture_key(id: &craft::behavior::GestureId) -> egui::Id {
    egui::Id::unique("photocraft.type-gesture-under-preset").with(id)
}

/// Note the gestures that begin while the preset is in force: their controls show the preset's value, not the layer's.
pub(super) fn begin_gestures<T>(app: &PhotocraftApp, events: &[EditEvent<T>]) {
    for event in events {
        if let EditEvent::Begin { id, .. } = event
            && in_force(app)
        {
            app.ctx().data_mut(|data| data.insert_temp(gesture_key(id), true));
        }
    }
}

/// A cancelled gesture sets the value its control showed when it began. Under a preset that is not the layer's, so the
/// gesture's history step is taken back instead.
pub(super) fn finish_gestures<T>(app: &mut PhotocraftApp, events: &[EditEvent<T>]) {
    for event in events {
        if !matches!(event, EditEvent::Commit { .. } | EditEvent::Cancel { .. }) {
            continue;
        }
        let Some(id) = event.id() else { continue };
        let noted = app.ctx().data_mut(|data| data.remove_temp::<bool>(gesture_key(&id))).is_some();
        if noted && matches!(event, EditEvent::Cancel { .. }) {
            let key = crate::history_keys::coalesce("type", event);
            if key.is_some() && app.session.active().is_some_and(|st| st.coalesce == key) {
                app.session.rollback();
            }
        }
    }
}

#[cfg(test)]
#[path = "chosen_preset_tests.rs"]
mod chosen_preset_tests;
