//! The New Layer Comp dialog (#30474): the Layer Comps panel's Create new layer comp button opens it to ask for
//! the comp's name, what it records (Apply To Layers) and a comment. OK runs `layerComp.new` with those values, so
//! an action records them and replays them without the dialog; Cancel and Escape run nothing.
//!
//! The Apply To Layers boxes start at Visibility only. After an OK the next dialog, and an Alt+click on the button
//! (which makes the comp without the dialog), use the boxes of that OK; a cancelled dialog leaves them alone. The
//! boxes are kept for this app run only, so a restart starts at Visibility only again.

use craft::ui::contract::Bind;
use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{DialogFields, Param, ParamDialog, ParamKind, ParamResult};
use craft::ui::runtime::env::Label;
use photocraft_doc::DocId;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::dialogs::params;

/// The dialog's key.
pub const KIND: &str = "layerCompNew";

/// The engine command OK runs.
pub const COMMAND: &str = "layerComp.new";

/// Whether the hosted dialog with `key` is the New Layer Comp dialog.
pub(crate) fn owns(key: &str) -> bool {
    key == KIND
}

/// What a new comp records: Visibility, Position and Appearance (Layer Style).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recorded {
    pub visibility: bool,
    pub position: bool,
    pub appearance: bool,
}

impl Default for Recorded {
    /// The first dialog's boxes: Visibility only.
    fn default() -> Self {
        Recorded { visibility: true, position: false, appearance: false }
    }
}

fn memory_id() -> egui::Id {
    egui::Id::unique("photocraft.layerCompNew.recorded")
}

/// The boxes of the last OK in this app run, else the first dialog's.
pub fn recorded(ctx: &egui::Context) -> Recorded {
    ctx.data(|d| d.get_temp::<Recorded>(memory_id())).unwrap_or_default()
}

fn remember(ctx: &egui::Context, recorded: Recorded) {
    ctx.data_mut(|d| d.insert_temp(memory_id(), recorded));
}

/// Opens the dialog on the active document, with the next default comp name and the remembered boxes. `None`
/// without a document.
pub fn open(app: &mut PhotocraftApp) -> Option<DialogId> {
    let name = photocraft_engine::comps_cmds::default_name(&app.session)?;
    let doc = app.session.active()?.doc.id;
    let boxes = recorded(app.ctx());
    // The document it opened on: OK makes the comp there or nowhere.
    let captured = json!({"document": doc.0});
    Some(params::open_param_unsaved(app, KIND, DialogFields::new(), captured, move |fields: &mut DialogFields| {
        let rows = vec![
            // No length limit (a single-line field keeps 1024 characters by default), as New Layer.
            Param::new("name", tl!("Name:"), ParamKind::text(name.clone())).max_chars(usize::MAX),
            Param::section(tl!("Apply To Layers:")),
            Param::new("visibility", tl!("Visibility"), ParamKind::bool(boxes.visibility)),
            Param::new("position", tl!("Position"), ParamKind::bool(boxes.position)),
            Param::new("appearance", tl!("Appearance (Layer Style)"), ParamKind::bool(boxes.appearance)),
            Param::section_end("section-end:comment"),
            Param::new("comment", tl!("Comment:"), ParamKind::text("")).multiline(4),
        ];
        ParamDialog::command(KIND, tl!("New Layer Comp"), rows).values(Bind::bound(fields))
    }))
}

/// The Layer Comps panel's Create new layer comp button: the dialog, or with Alt the comp at once, with the default
/// name and the remembered boxes.
pub fn create(app: &mut PhotocraftApp, alt: bool) -> Result<(), String> {
    if !alt {
        return open(app).map(|_| ()).ok_or_else(|| tl!("There is no open document.").to_owned());
    }
    let boxes = recorded(app.ctx());
    let result = app.run(COMMAND, json!({"visibility": boxes.visibility, "position": boxes.position, "appearance": boxes.appearance}))?;
    select_new(app, &result);
    Ok(())
}

/// The document a dialog is about: it closes with the document.
pub(crate) fn document(captured: &Value) -> Option<DocId> {
    captured.get("document").and_then(Value::as_u64).map(DocId)
}

/// Refuses OK while another document than the one the dialog opened on is active. A job or a smart-object update
/// that visits another document and puts this one back doesn't refuse it.
pub(crate) fn check(app: &mut PhotocraftApp, result: &ParamResult) -> Result<(), Label> {
    same_document(app, &params::captured(app, &result.key))
}

fn same_document(app: &PhotocraftApp, captured: &Value) -> Result<(), Label> {
    if document(captured).is_none() || document(captured) != app.session.active().map(|st| st.doc.id) {
        return Err(Label::from(tl!("The document changed. Open New Layer Comp again.")));
    }
    Ok(())
}

/// The command OK runs and the boxes it records.
pub(crate) fn command(fields: &DialogFields) -> (Value, Recorded) {
    let first = Recorded::default();
    let boxes = Recorded {
        visibility: fields.bool("visibility").unwrap_or(first.visibility),
        position: fields.bool("position").unwrap_or(first.position),
        appearance: fields.bool("appearance").unwrap_or(first.appearance),
    };
    let params = json!({
        "name": fields.text("name").unwrap_or_default(),
        "comment": fields.text("comment").unwrap_or_default(),
        "visibility": boxes.visibility,
        "position": boxes.position,
        "appearance": boxes.appearance,
    });
    (params, boxes)
}

fn select_new(app: &mut PhotocraftApp, result: &Value) {
    let comp = result.get("comp").and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok());
    crate::panels::comps_ui::select(app, comp);
}

/// OK: makes the comp, selects it and keeps the boxes for the next dialog; an engine refusal goes to the status
/// line and keeps nothing.
pub(crate) fn run(app: &mut PhotocraftApp, ctx: &egui::Context, result: ParamResult) {
    // Checked again right before the edit, so OK never makes the comp in another document.
    if let Err(e) = same_document(app, &params::captured(app, &result.key)) {
        crate::dialogs::alerts::report_error(app, e.as_str());
        return;
    }
    let (params, boxes) = command(&result.fields);
    match app.run(COMMAND, params) {
        Ok(done) => {
            remember(ctx, boxes);
            select_new(app, &done);
        }
        Err(e) => crate::dialogs::alerts::report_error(app, e),
    }
}
