//! A modal color transaction for a named text style; the canvas preview never edits the session. A character style's
//! picker stands on its options dialog and sets the pending colour there; a paragraph style's sets the style.
use std::sync::Arc;

use craft::color_ui::ui::{ColorPickerDialog, ColorPickerResult};
use craft::theme::Srgba;
use craft::ui::dialog::{DialogId, DialogResult, StackDialog as _};
use photocraft_doc::text_styles::StyleAttrs;
use photocraft_doc::{Color, DocId, Document};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::options_dialog::{self, CharacterStyleOptions};
use crate::color_picker_ui::{self, PickerDomain};
use crate::{PhotocraftApp, panel_docking};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Kind {
    Character,
    Paragraph,
}

impl Kind {
    fn paragraph(self) -> bool {
        self == Self::Paragraph
    }

    fn name(self) -> &'static str {
        if self.paragraph() { "paragraph" } else { "character" }
    }

    /// The panel that shows the style's list, and a paragraph style's Style Options.
    pub(crate) fn panel(self) -> &'static str {
        if self.paragraph() { "paragraphStyles" } else { "characterStyles" }
    }
}

/// What the open picker is bound to: the document and revision it opened on, the style, the style's colour and the
/// picker's dialog.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    document: DocId,
    revision: u64,
    pub(crate) kind: Kind,
    id: u32,
    color: Srgba,
    domain: PickerDomain,
    dialog: DialogId,
}

impl Target {
    fn color_params(&self, color: Srgba) -> Value {
        let [r, g, b] = color.to_rgb_array();
        let value = match self.domain {
            PickerDomain::Legacy => json!(color_picker_ui::hex([r, g, b])),
            PickerDomain::Float32 | PickerDomain::BoundedFloat32 => json!(Color::rgba(r, g, b, self.color.a)),
        };
        json!({"id": self.id, "attrs": {"color": value}})
    }
}

pub(crate) struct Preview {
    key: u64,
    shown: Result<Arc<Document>, String>,
}

fn color(doc: &Document, kind: Kind, id: u32) -> Result<Color, String> {
    if kind.paragraph() {
        color_of(&doc.text_styles.para_style(id).ok_or("no such paragraph style")?.char_attrs)
    } else {
        character_color(&doc.text_styles.char_style(id).ok_or("no such character style")?.attrs)
    }
}

fn color_of(attrs: &StyleAttrs) -> Result<Color, String> {
    serde_json::from_value(attrs.get("color").cloned().ok_or("enable the style's Color attribute first")?).map_err(|_| "invalid text style color".into())
}

/// The colour the picker of a character style starts from: white for a style that sets none (#28095).
fn character_color(attrs: &StyleAttrs) -> Result<Color, String> {
    if attrs.contains_key("color") { color_of(attrs) } else { Ok(Color::WHITE) }
}

/// The open options dialog of character style `id` of the document `document`.
fn options_of(app: &PhotocraftApp, document: DocId, id: u32) -> Option<&CharacterStyleOptions> {
    options_dialog::current(app).filter(|open| open.document() == document && open.style() == id)
}

/// Whether the target still names what it was opened on: the same document and revision, the same style open in
/// Style Options (a paragraph style's on the front tab of its panel), and a paragraph style still has a colour.
fn valid(app: &PhotocraftApp, t: &Target) -> bool {
    let Some(st) = app.session.active() else { return false };
    st.doc.id == t.document
        && st.revision == t.revision
        && if t.kind.paragraph() {
            app.ui.type_panels.options == Some((true, t.id)) && panel_docking::is_front(app, t.kind.panel()) && color(&st.doc, t.kind, t.id).is_ok()
        } else {
            options_of(app, t.document, t.id).is_some_and(|open| character_color(open.attrs()).is_ok())
        }
}

/// Opens the picker of a style's colour: a character style's over its options dialog, which opens first when it is not
/// open yet. Validate before changing either the panel state or the dialog stack. Also used by automation.
pub(crate) fn open(app: &mut PhotocraftApp, kind: Kind, id: u32) -> Result<DialogId, String> {
    let st = app.session.active().ok_or("no active document")?;
    let options = options_of(app, st.doc.id, id).filter(|open| !kind.paragraph() && app.framework.dialogs.stack().top() == Some(open.id()));
    if options.is_none() && app.dialog_open() {
        return Err("close the current dialog before opening a text style color picker".into());
    }
    let original = options.map_or_else(|| color(&st.doc, kind, id), |open| character_color(open.attrs()))?;
    let rgb = original.to_rgb();
    if !rgb.iter().all(|v| v.is_finite()) {
        return Err("invalid text style color".into());
    }
    let (document, revision) = (st.doc.id, st.revision);
    // Style colors use encoded RGB, just like the existing compact style picker.
    let domain = PickerDomain::for_document(&st.doc);
    let mut color = Srgba::from_rgb_array(rgb);
    if domain == PickerDomain::Float32 {
        color.a = original.alpha;
    }
    let parent = if kind.paragraph() {
        panel_docking::show_panel(app, kind.panel(), Some(true))?;
        app.ui.type_panels.options = Some((true, id));
        None
    } else {
        Some(options_dialog::open(app, id)?)
    };
    // The instance keeps two style pickers apart: the host replaces a dialog only by one of the same instance. No
    // screen eyedropper button, as in the reference application (#17017).
    let mut picker = ColorPickerDialog::new(format!("textStyle.{}.{id}", kind.name()), tl!("Color Picker (Text Color)"), color)
        .eyedropper(false)
        .instance((kind.name(), id));
    // In a Lab document every Color Picker opens on `L:` and keeps the Lab values it shows (#19716, #19720).
    if crate::color_picker_ui::lab_document(app) {
        picker = picker.focus_lab_lightness().lab_values_as_shown();
    }
    let dialog = crate::dialogs::system_color_picker::open(app, domain.configure(picker), parent);
    app.ui.type_panels.color_target = Some(Target { document, revision, kind, id, color, domain, dialog });
    Ok(dialog)
}

/// Once per pass before the host runs: cancels the picker when its target no longer holds.
pub(crate) fn check(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(t) = app.ui.type_panels.color_target.clone() else { return };
    if !valid(app, &t) {
        app.framework.dialogs.cancel_by_id(ctx, t.dialog);
        app.ui.type_panels.color_target = None;
        app.text_style_preview = None;
    }
}

/// The picker finished: OK with a colour other than the style's changes the options dialog's pending colour, or runs one
/// undo step for a paragraph style; every result ends the target.
pub(crate) fn answered(app: &mut PhotocraftApp, result: DialogResult<ColorPickerResult>) {
    let target = app.ui.type_panels.color_target.take();
    app.text_style_preview = None;
    let (DialogResult::Ok(answer), Some(t)) = (result, target) else { return };
    // A no-op OK runs no command, so a precise imported colour is not quantised.
    if !valid(app, &t) || t.domain.same_rgb(answer.picked.color, t.color) {
        return;
    }
    let params = t.color_params(answer.picked.color);
    let done = if t.kind.paragraph() {
        app.run("type.paragraphStyle.set", params).map(|_| ())
    } else {
        app.framework.dialogs.get_mut::<CharacterStyleOptions>().map_or(Ok(()), |open| open.set_color(params))
    };
    if let Err(error) = done {
        options_dialog::show_error(app, error);
    }
}

/// Takes the open picker's result and files it with [`answered`]; a picker that is gone without one ends the target.
/// A taker of `dialogs::take_results`, so a confirm or cancel from the dialog's buttons or from automation both end here.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let Some(dialog) = app.ui.type_panels.color_target.as_ref().map(|t| t.dialog) else { return };
    if let Some(result) = app.framework.dialogs.take_by_id::<ColorPickerDialog>(dialog) {
        answered(app, result);
    } else if app.framework.dialogs.get_by_id::<ColorPickerDialog>(dialog).is_none() {
        app.ui.type_panels.color_target = None;
        app.text_style_preview = None;
    }
}

/// The `set` parameters whose look the canvas shows, with the document and whether they are a paragraph style's: the
/// pending style of the options dialog and the open picker's colour. `None` while both are the document's own. A dialog
/// or picker whose target no longer holds shows nothing: it is cancelled only after the panels and canvas are drawn.
fn shown(app: &PhotocraftApp) -> Option<(DocId, bool, Value)> {
    let target = app.ui.type_panels.color_target.as_ref().filter(|t| valid(app, t));
    let picked = target.and_then(|t| {
        let color = app.framework.dialogs.get_by_id::<ColorPickerDialog>(t.dialog)?.current()?.color;
        // With Preview off the canvas has the document's colour, not the pending one the picker opened on.
        let hidden = options_dialog::current(app).is_some_and(|open| !open.previews());
        let under = if hidden { app.session.active().and_then(|st| self::color(&st.doc, t.kind, t.id).ok()) } else { None };
        let same = if hidden { under.is_some_and(|c| t.domain.same_rgb(color, Srgba::from_rgb_array(c.to_rgb()))) } else { t.domain.same_rgb(color, t.color) };
        (!same).then(|| (t, t.color_params(color)))
    });
    let pending = options_dialog::current(app)
        .filter(|open| options_dialog::holds(app, open.document(), open.style()))
        .and_then(|open| Some((open.document(), false, open.shown_params()?)));
    match (pending, picked) {
        (Some((document, paragraph, mut params)), Some((_, picked))) => {
            params["attrs"]["color"] = picked["attrs"]["color"].clone();
            // The command clears after it sets, so a colour the pending style dropped would hide the picked one.
            if let Some(clear) = params["clear"].as_array_mut() {
                clear.retain(|key| key != "color");
            }
            Some((document, paragraph, params))
        }
        (None, Some((t, params))) => Some((t.document, t.kind.paragraph(), params)),
        (pending, None) => pending,
    }
}

/// What the canvas shows of the preview, for its version (`region_versions::canvas`).
pub(crate) fn canvas_key(app: &PhotocraftApp) -> Option<String> {
    shown(app).map(|(_, _, params)| params.to_string())
}

/// What the Properties panel shows of [`pending_doc`], for its version (`region_versions::panel`).
pub(crate) fn pending_key(app: &PhotocraftApp) -> Option<String> {
    options_dialog::current(app).filter(|open| open.previews()).and_then(|_| canvas_key(app))
}

/// The active document as the canvas shows it while the options dialog of a character style previews its pending style,
/// for the Properties panel.
pub(crate) fn pending_doc(app: &mut PhotocraftApp) -> Option<Arc<Document>> {
    options_dialog::current(app).filter(|open| open.previews())?;
    let active = app.session.active_index()?;
    display_doc(app, active).map(|(doc, _)| doc)
}

/// CPU and GPU canvases use the same isolated document, a Duotone one through its inks; unchanged frames reuse its Arc.
pub(crate) fn display_doc(app: &mut PhotocraftApp, idx: usize) -> Option<(Arc<Document>, u64)> {
    let Some((document, paragraph, params)) = shown(app) else {
        app.text_style_preview = None;
        return None;
    };
    let st = app.session.documents().get(idx).filter(|st| st.doc.id == document)?;
    let key = (egui::Id::unique((document.0, st.revision, paragraph, params.to_string())).value() & ((1 << 60) - 1)) | (1 << 60);
    if app.text_style_preview.as_ref().map(|p| p.key) != Some(key) {
        let shown = photocraft_engine::type_styles_cmds::preview_options(&st.doc, &params, paragraph)
            .map(|doc| Arc::new(photocraft_engine::mode_cmds::display_document(&doc).unwrap_or(doc)))
            .map_err(|e| e.to_string());
        if let Err(error) = &shown {
            app.ui.status = error.clone();
            app.ui.status_error = true;
        }
        app.text_style_preview = Some(Preview { key, shown });
    }
    app.text_style_preview.as_ref()?.shown.as_ref().ok().map(|doc| (doc.clone(), key))
}

#[cfg(test)]
mod tests;
