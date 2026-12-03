//! Image › Rotate Panorama… (#15726): turns a latlong (2:1 equirectangular) image on its sphere by Yaw, Pitch and Roll,
//! to level a tilted horizon or set which way is the front. OK runs `image.rotatePanorama` on every pixel layer and
//! mask, as one History step. In View › 360° View the view previews the turn while the dialog is open and draws the
//! true horizon and the front direction, so the image's horizon can be lined up with them.

use craft::ui::contract::{Bind, Show as _};
use craft::ui::dialog::{DialogId, DialogResult, DialogStack, StackDialog, dialog_id};
use craft::ui::display::Text;
use craft::ui::patterns::form_dialogs::FormDialog;
use craft::ui::runtime::env::Label;
use craft::ui::text::NumberField;
use photocraft_engine::equirect::Rot;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::PhotocraftApp;

/// The command OK runs, and the menu item's id.
pub(crate) const COMMAND: &str = "image.rotatePanorama";

/// The turn, in degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Turn {
    yaw: Option<f64>,
    pitch: Option<f64>,
    roll: Option<f64>,
}

impl Turn {
    fn degrees(&self) -> [f64; 3] {
        [self.yaw, self.pitch, self.roll].map(|v| v.filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-360.0, 360.0))
    }

    fn params(&self) -> Value {
        let [yaw, pitch, roll] = self.degrees();
        json!({"yaw": yaw, "pitch": pitch, "roll": roll})
    }
}

/// The Rotate Panorama dialog.
pub(crate) struct RotatePanoramaDialog {
    turn: Turn,
    /// The document it was opened for: only it previews the turn, and OK turns it.
    doc: photocraft_doc::DocId,
}

impl StackDialog for RotatePanoramaDialog {
    type Result = Turn;

    fn id(&self) -> DialogId {
        dialog_id("photocraft.rotatePanorama")
    }

    fn show(&mut self, ui: &mut egui::Ui, _stack: &DialogStack) -> Option<DialogResult<Turn>> {
        let shown = FormDialog::new(Label::from(tl!("Rotate Panorama").to_string()), Bind::bound(&mut self.turn)).show(ui, |ui, _form, turn| {
            Text::new(Label::from(tl!("Yaw turns the image right, Pitch tilts it up and Roll turns it clockwise, in degrees.").to_string())).show(ui);
            for (name, value) in [(tl!("Yaw"), &mut turn.yaw), (tl!("Pitch"), &mut turn.pitch), (tl!("Roll"), &mut turn.roll)] {
                ui.horizontal(|ui| {
                    Text::new(Label::from(name.to_string())).show(ui);
                    NumberField::new(Label::from(name.to_string()), Bind::bound(value)).range(-360.0..=360.0).show(ui);
                });
            }
            true
        });
        match (shown.accepted, shown.closed) {
            (Some(_), _) => Some(DialogResult::Ok(self.turn)),
            (None, Some(_)) => Some(DialogResult::Cancel),
            (None, None) => None,
        }
    }

    fn confirm(&mut self, _ctx: &egui::Context) -> Option<Turn> {
        Some(self.turn)
    }

    fn json_fields(&self) -> Option<Value> {
        let [yaw, pitch, roll] = self.turn.degrees();
        Some(json!({"__command": COMMAND, "yaw": yaw, "pitch": pitch, "roll": roll}))
    }

    fn set_json_field(&mut self, ctx: &egui::Context, field: &str, value: Value) -> Result<(), String> {
        let v =
            value.as_f64().filter(|v| v.is_finite() && v.abs() <= 360.0).ok_or_else(|| format!("field `{field}` takes degrees, -360..=360, got {value}"))?;
        match field {
            "yaw" => self.turn.yaw = Some(v),
            "pitch" => self.turn.pitch = Some(v),
            "roll" => self.turn.roll = Some(v),
            _ => return Err(format!("the Rotate Panorama dialog has no field `{field}`")),
        }
        ctx.request_repaint();
        Ok(())
    }
}

/// Opens the dialog for the active document.
pub(crate) fn open(app: &mut PhotocraftApp) -> Result<Value, String> {
    let doc = app.session.active().ok_or_else(|| tl!("No document is open.").to_string())?.doc.id;
    app.framework.dialogs.open(RotatePanoramaDialog { turn: Turn::default(), doc });
    Ok(json!({"dialog": "photocraft.rotatePanorama"}))
}

/// The dialog's result pump (a `TAKERS` row): OK applies the turn.
pub(crate) fn take(app: &mut PhotocraftApp, _ctx: &egui::Context) {
    let doc = app.framework.dialogs.get::<RotatePanoramaDialog>().map(|d| d.doc);
    let Some(result) = app.framework.dialogs.take::<RotatePanoramaDialog>() else { return };
    if let (DialogResult::Ok(turn), Some(doc)) = (result, doc) {
        apply(app, doc, turn);
    }
}

/// Turns document `doc`, the one the dialog was opened for even if another was picked while it was up. A document
/// closed meanwhile is reported, not replaced by whichever is active now.
fn apply(app: &mut PhotocraftApp, doc: photocraft_doc::DocId, turn: Turn) {
    if turn.degrees() == [0.0; 3] {
        return;
    }
    let Some(i) = app.session.documents().iter().position(|st| st.doc.id == doc) else {
        app.ui.status = tl!("The document was closed, so nothing was rotated.").to_string();
        app.ui.status_error = true;
        return;
    };
    app.session.set_active(i);
    if let Err(e) = app.run(COMMAND, turn.params()) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// While the dialog is open, its document and turn: the canvas version follows it.
pub(crate) fn key(app: &PhotocraftApp) -> Option<(u64, [u64; 3])> {
    let d = app.framework.dialogs.get::<RotatePanoramaDialog>()?;
    Some((d.doc.0, d.turn.degrees().map(f64::to_bits)))
}

/// While the dialog is open for document `doc`, the rotation it would apply, for that document's 360° View preview.
pub(crate) fn preview(app: &PhotocraftApp, doc: photocraft_doc::DocId) -> Option<Rot> {
    let d = app.framework.dialogs.get::<RotatePanoramaDialog>().filter(|d| d.doc == doc)?;
    let [yaw, pitch, roll] = d.turn.degrees();
    Some(photocraft_engine::projected_transform::panorama_rotation(yaw, pitch, roll))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{COMMAND, RotatePanoramaDialog};
    use crate::PhotocraftApp;
    use crate::panels::region_versions;

    /// A turn set in the dialog moves the document area's version, so the 360° View redraws its preview of it rather
    /// than replaying the last frame.
    #[test]
    fn a_turn_in_the_dialog_moves_the_canvas_version() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let before = region_versions::canvas(&app);
        app.framework.dialogs.get_mut::<RotatePanoramaDialog>().expect("the dialog is open").turn.yaw = Some(30.0);
        assert_ne!(region_versions::canvas(&app), before);
    }

    /// The turn previews only in the document the dialog was opened for, and OK turns that one even if another
    /// document was picked while it was up.
    #[test]
    fn the_turn_belongs_to_the_document_it_was_opened_for() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        let ctx = app.ctx().clone();
        crate::menus::invoke(&mut app, &ctx, COMMAND, json!({})).unwrap();
        let first = app.session.documents()[0].doc.id;
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        let second = app.session.active().unwrap().doc.id;
        app.framework.dialogs.get_mut::<RotatePanoramaDialog>().expect("the dialog is open").turn.yaw = Some(30.0);
        assert!(super::preview(&app, first).is_some() && super::preview(&app, second).is_none());
    }

    /// OK on a dialog whose document was closed in the meantime rotates nothing, rather than the document that is
    /// active now.
    #[test]
    fn a_closed_document_is_not_replaced_by_the_active_one() {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        let closed = app.session.documents()[0].doc.id;
        app.run("file.new", json!({"width": 800, "height": 400})).unwrap();
        let steps = app.session.documents()[1].history.past_len();
        app.run("file.close", json!({"document": 0, "force": true})).unwrap();
        super::apply(&mut app, closed, super::Turn { yaw: Some(30.0), ..super::Turn::default() });
        assert_eq!(app.session.documents()[0].history.past_len(), steps, "the open document was left alone");
        assert!(app.ui.status_error);
    }
}
