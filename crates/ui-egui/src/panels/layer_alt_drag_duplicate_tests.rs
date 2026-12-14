//! #14614: a row Alt-dragged onto the Layers panel's New Layer button opens the Duplicate Layer dialog, with the
//! defaults of Layer › Duplicate Layer…, as in the reference application. A plain drag still duplicates at once.

use craft::ui::dialog::StackDialog;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Modifiers;
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable;
use photocraft_engine::Session;
use serde_json::json;

use crate::layers_panel_nodes::{H, drag, harness, layer_id, name_point};
use crate::new_layer_ui::testing::{fields, top};

/// A Background with "Bottom" and "Top" above it, "Top" active.
fn two() -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Bottom"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Top"})).unwrap();
    s
}

fn names(h: &H) -> Vec<String> {
    h.state().session.active().unwrap().doc.walk().into_iter().map(|(_, _, l)| l.name.clone()).collect()
}

fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.past_len()
}

/// Drags the row of `name` onto New Layer with `mods` held.
fn drop_on_new_layer(h: &mut H, name: &str, mods: Modifiers) {
    let at = name_point(h, name);
    let to = h.get_by_role_and_label(Role::Button, "Create a new layer").rect().center();
    drag(h, at, to, mods);
}

/// The Duplicate Layer dialog's (`name`, `document`) fields, when it is the open dialog.
fn duplicate_dialog(h: &H) -> Option<(Option<String>, Option<String>)> {
    let app = h.state();
    let id = app.framework.dialogs.stack().top()?;
    let ours = app.framework.dialogs.get_by_id::<HostedParamDialog>(id).is_some_and(|d| StackDialog::key(d).is_some_and(crate::duplicate_layer_ui::owns));
    ours.then(|| {
        let f = fields(app, top(app));
        (f.text("name").map(str::to_string), f.text("document").map(str::to_string))
    })
}

#[test]
fn alt_drop_on_new_layer_opens_the_duplicate_layer_dialog() {
    let mut h = harness(two());
    let (before, n) = (names(&h), steps(&h));
    let source = h.state().session.active().unwrap().doc.id.0.to_string();
    drop_on_new_layer(&mut h, "Top", Modifiers::ALT);
    let (name, document) = duplicate_dialog(&h).expect("the Duplicate Layer dialog opens");
    assert_eq!(name.as_deref(), Some("Top copy"), "the menu item's default name");
    assert_eq!(document, Some(source), "the source document is the destination");
    assert_eq!((names(&h), steps(&h)), (before, n), "nothing is duplicated before OK");
}

#[test]
fn alt_drop_of_a_row_outside_the_selection_asks_for_that_row() {
    let mut h = harness(two());
    drop_on_new_layer(&mut h, "Bottom", Modifiers::ALT);
    let (name, _) = duplicate_dialog(&h).expect("the Duplicate Layer dialog opens");
    assert_eq!(name.as_deref(), Some("Bottom copy"), "for the dropped row, not the active one");
}

#[test]
fn alt_drop_of_a_selected_row_asks_for_the_whole_selection() {
    let mut s = two();
    let bottom = s.active().unwrap().doc.walk().into_iter().find(|(_, _, l)| l.name == "Bottom").unwrap().2.id.0;
    s.execute("layer.select", json!({"layer": bottom, "mode": "add"})).unwrap();
    let mut h = harness(s);
    drop_on_new_layer(&mut h, "Top", Modifiers::ALT);
    let (name, _) = duplicate_dialog(&h).expect("the Duplicate Layers dialog opens");
    assert_eq!(name, None, "several layers keep their names: no As: field");
    assert_eq!(h.state().session.active().unwrap().selected_layers().len(), 2, "the selection stays");
}

#[test]
fn a_plain_drop_still_duplicates_at_once() {
    let mut h = harness(two());
    let n = steps(&h);
    drop_on_new_layer(&mut h, "Top", Modifiers::NONE);
    assert!(duplicate_dialog(&h).is_none() && !h.state().dialog_open(), "no dialog");
    let _ = layer_id(h.state(), "Top copy");
    assert_eq!(steps(&h), n + 1, "in one step");
    assert_eq!(h.state().session.active().unwrap().history.undo_label(), Some("Duplicate Layer"));
}
