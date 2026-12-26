//! #30877: Mezzotint's Type list has a separator after Coarse Dots and one after Long Lines, between the dots, the
//! lines and the strokes. The arrow keys skip the separators, with the list open and closed; the order, the labels
//! and the command's values stay as they were.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, ParamKind};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT, Queryable, by};
use serde_json::{Value, json};

use super::filter_dialog::{command_params, open, params};
use crate::PhotocraftApp;

const CMD: &str = "filter.pixelate.mezzotint";

type H = egui_kittest::Harness<'static, Box<PhotocraftApp>>;

const IDS: [&str; 10] =
    ["fineDots", "mediumDots", "grainyDots", "coarseDots", "shortLines", "mediumLines", "longLines", "shortStrokes", "mediumStrokes", "longStrokes"];
const LABELS: [&str; 10] =
    ["Fine Dots", "Medium Dots", "Grainy Dots", "Coarse Dots", "Short Lines", "Medium Lines", "Long Lines", "Short Strokes", "Medium Strokes", "Long Strokes"];

/// The Mezzotint dialog over a new document.
fn dialog() -> (H, DialogId) {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let mut h = H::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(900.0, 1000.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.state_mut().run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let id = open(h.state_mut(), CMD).unwrap();
    h.run_steps(3);
    (h, id)
}

fn open_list(h: &mut H) {
    h.get_by_role_and_label(Role::ComboBox, "Type").click();
    h.run_steps(3);
}

fn chosen(h: &H, id: DialogId) -> Value {
    let fields = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("open dialog").fields().clone();
    command_params(CMD, &fields)["type"].clone()
}

fn set(h: &mut H, id: DialogId, value: &str) {
    let ctx = h.ctx.clone();
    let (request, _reply) = crate::control::ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": "type", "value": value}));
    let crate::control::Reply::Done(reply) = crate::control::handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(3);
}

/// The open list's options by name, with `―` where a separator sits, in list order.
fn list_order(h: &H) -> Vec<String> {
    h.query_all(by().predicate(|n| n.role() == Role::ListBoxOption || (n.role() == Role::ListItem && n.is_hidden())))
        .map(|n| if n.accesskit_node().role() == Role::ListBoxOption { n.accesskit_node().label().unwrap_or_default() } else { "―".into() })
        .collect()
}

#[test]
fn the_list_has_a_separator_after_coarse_dots_and_after_long_lines() {
    let (mut h, _) = dialog();
    open_list(&mut h);
    let mut want: Vec<String> = LABELS.map(String::from).to_vec();
    want.insert(7, "―".into());
    want.insert(4, "―".into());
    assert_eq!(list_order(&h), want);
}

#[test]
fn the_ten_entries_keep_their_ids_labels_and_order() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48})).unwrap();
    let spec = photocraft_engine::commands::find(CMD).unwrap();
    let rows = params(&mut app, CMD, spec.params);
    let row = rows.into_iter().find(|p| p.key == "type").expect("a Type row");
    let ParamKind::Choice { options, default, .. } = row.kind else { panic!("Type is a menu") };
    let shown: Vec<(&str, &str)> = options.iter().map(|(id, label)| (id.as_str(), label.as_str())).collect();
    assert_eq!(shown, IDS.into_iter().zip(LABELS).collect::<Vec<_>>());
    // The spec names no default; the command falls back to Fine Dots, and the dialog opens on it.
    assert_eq!(default, None);
}

#[test]
fn choosing_an_entry_keeps_the_commands_value() {
    let (mut h, id) = dialog();
    assert_eq!(chosen(&h, id), json!("fineDots"));
    for value in IDS {
        set(&mut h, id, value);
        assert_eq!(chosen(&h, id), json!(value));
    }
}

#[test]
fn the_arrow_keys_skip_a_separator_with_the_list_closed() {
    let (mut h, id) = dialog();
    for (from, down, up) in [("coarseDots", "shortLines", "grainyDots"), ("longLines", "shortStrokes", "mediumLines")] {
        set(&mut h, id, from);
        h.get_by_role_and_label(Role::ComboBox, "Type").focus();
        h.run_steps(2);
        h.key_press(egui::Key::ArrowDown);
        h.run_steps(3);
        assert_eq!(chosen(&h, id), json!(down), "Arrow Down from {from}");
        h.key_press(egui::Key::ArrowUp);
        h.run_steps(3);
        assert_eq!(chosen(&h, id), json!(from), "Arrow Up back");
        h.key_press(egui::Key::ArrowUp);
        h.run_steps(3);
        assert_eq!(chosen(&h, id), json!(up), "Arrow Up from {from}");
    }
}

#[test]
fn the_arrow_keys_skip_a_separator_with_the_list_open() {
    let (mut h, id) = dialog();
    set(&mut h, id, "coarseDots");
    open_list(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(chosen(&h, id), json!("shortLines"), "Arrow Down in the open list steps over the separator");
    set(&mut h, id, "shortStrokes");
    open_list(&mut h);
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(chosen(&h, id), json!("longLines"), "Arrow Up in the open list steps over the separator");
}
