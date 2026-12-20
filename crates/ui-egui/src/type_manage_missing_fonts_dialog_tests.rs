//! #18322: Type › Manage Missing Fonts opens a dialog with one row per missing font (family and style, the style left
//! out when it is Regular), sorted by family name, each at Don't Replace, and a "Replace all missing fonts with the
//! default font" box that opens unticked. OK replaces what the rows chose (or, with the box ticked, every missing font
//! with the default font) as one history step; OK with nothing chosen, and Cancel, change nothing. With no missing
//! font the menu entry does nothing.

use craft::ui::dialog::{DialogId, StackDialog};
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::{LayerContent, LayerId};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::manage_missing_fonts::{ALL, KEEP, KEY, USE, row_key};
use crate::menus::menu_rows;

const MENU: &str = "type.resolveMissingFonts";
/// Missing families: `B_FONT` with a Regular and a Bold layer, `A_FONT` with one Regular layer. The rows sort by
/// family, then style: `A_FONT`, `B_FONT Bold`, `B_FONT`.
const A_FONT: &str = "NoFontA";
const B_FONT: &str = "NoFontB";
const INSTALLED: &str = "JetBrains Mono";

/// The rows' order: `(family, style)` sorted by family name.
const ROWS: [(&str, &str); 3] = [(A_FONT, "Regular"), (B_FONT, "Bold"), (B_FONT, "Regular")];

fn new_app() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
    app.sync_views();
    app
}

fn layer(app: &mut PhotocraftApp, text: &str, y: u32, font: &str, style: &str) -> LayerId {
    let made = app.run("type.create", json!({"text": text, "size": 24, "x": 40, "y": y, "font": font, "fontStyle": style})).unwrap();
    LayerId(made["layer"].as_u64().unwrap())
}

/// A document with the three missing faces of [`ROWS`] (`B_FONT` Bold on a hidden layer) and a layer in an
/// installed font; the layer ids `[A_FONT, B_FONT, B_FONT Bold, installed]`.
fn app() -> (Box<PhotocraftApp>, [LayerId; 4]) {
    let mut app = new_app();
    let b_bold = layer(&mut app, "Bold", 60, B_FONT, "Bold");
    let a = layer(&mut app, "First", 100, A_FONT, "Regular");
    let b = layer(&mut app, "Second", 140, B_FONT, "Regular");
    let installed = layer(&mut app, "Kept", 180, INSTALLED, "Regular");
    app.run("layer.setProps", json!({"layer": b_bold.0, "visible": false})).unwrap();
    for (id, (family, style)) in [a, b_bold, b].into_iter().zip(ROWS) {
        assert_eq!(face(&app, id), (family.to_owned(), style.to_owned()), "the test layers keep their missing face");
    }
    (app, [a, b, b_bold, installed])
}

/// The family and style of the first character of layer `id`.
fn face(app: &PhotocraftApp, id: LayerId) -> (String, String) {
    let LayerContent::Text(t) = &app.session.active().unwrap().doc.layer(id).unwrap().content else { panic!("not a type layer") };
    let style = t.char_runs().first().map(|r| r.style.clone()).unwrap();
    (style.font_family, style.font_style)
}

fn family(app: &PhotocraftApp, id: LayerId) -> String {
    face(app, id).0
}

fn history(app: &PhotocraftApp) -> Vec<String> {
    app.session.active().unwrap().history.entries()
}

/// Picks Type › Manage Missing Fonts as the menu does; the open dialog, if one opened.
fn pick(app: &mut PhotocraftApp) -> Option<DialogId> {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, MENU, json!({})).expect("the menu entry runs");
    let want = reply.get("dialog").and_then(Value::as_str)?.to_owned();
    let id = app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|d| d.value().to_string() == want).expect("the dialog is open");
    assert_eq!(app.framework.dialogs.get_by_id::<HostedParamDialog>(id).and_then(StackDialog::key), Some(KEY));
    Some(id)
}

fn manage_dialog(app: &PhotocraftApp) -> Option<DialogId> {
    let dialogs = &app.framework.dialogs;
    dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).and_then(StackDialog::key) == Some(KEY))
}

fn set(app: &mut PhotocraftApp, id: DialogId, field: &str, value: Value) -> Result<(), String> {
    crate::new_layer_ui::testing::set(app, id, field, value)
}

fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
    let ctx = app.ctx().clone();
    let (req, _rx) = ControlRequest::new(method, params);
    match handle(app, &ctx, &req) {
        Reply::Done(v) => v,
        _ => panic!("{method}: expected an immediate reply"),
    }
}

#[test]
fn the_type_menu_has_one_manage_missing_fonts_entry() {
    let (app, _) = app();
    let rows = menu_rows(&app);
    let type_rows: Vec<_> = rows.iter().filter(|r| r.path.first().map(String::as_str) == Some("Type") && r.label != "---").collect();
    let labels: Vec<&str> = type_rows.iter().map(|r| r.label.as_str()).collect();
    let at = labels.iter().position(|l| *l == "Manage Missing Fonts").expect("Type › Manage Missing Fonts");
    assert_eq!(labels[at - 1], "Update All Text Layers", "right after Update All Text Layers");
    assert!(!labels.iter().any(|l| l.contains("Replace All Missing Fonts") || l.contains("Resolve Missing Fonts")), "{labels:?}");
    // The replace-all command stays for automation and recorded actions.
    assert!(photocraft_engine::commands::find("type.replaceAllMissingFonts").is_some());
}

#[test]
fn the_dialog_lists_every_missing_face_sorted_at_dont_replace_with_the_box_unticked() {
    let (mut app, _) = app();
    let id = pick(&mut app).expect("missing fonts open the dialog");
    let fields = crate::new_layer_ui::testing::fields(&app, id);
    for (index, (family, style)) in ROWS.iter().enumerate() {
        assert_eq!(fields.text(&row_key(index)), Some(KEEP), "{family} {style} opens at Don't Replace");
    }
    assert_eq!(fields.text(&row_key(ROWS.len())), None, "one row per missing face, none for the installed font");
    assert_eq!(fields.bool(ALL), Some(false), "the box opens unticked");
    // The dropdowns offer the default font and installed families, never uninstalled ones.
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    assert!(set(&mut app, id, &row_key(0), json!(format!("{USE}{default}"))).is_ok());
    assert!(set(&mut app, id, &row_key(0), json!(format!("{USE}{INSTALLED}"))).is_ok());
    for missing in [A_FONT, B_FONT] {
        assert!(set(&mut app, id, &row_key(0), json!(format!("{USE}{missing}"))).is_err(), "{missing} is not offered");
    }
}

/// The rows' labels and the dialog's controls, as the accessibility tree names them; the dropdowns are greyed while the
/// box is ticked.
#[test]
fn the_rows_are_named_by_family_and_style_and_grey_while_the_box_is_ticked() {
    let (mut app, _) = app();
    let id = pick(&mut app).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1200.0, 900.0))
        .with_max_steps(64)
        .with_context(app.ctx().clone())
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(4);
    assert!(h.query_all_by_label("Manage Missing Fonts").next().is_some(), "the dialog's title");
    for label in ["NoFontA", "NoFontB", "NoFontB Bold"] {
        assert!(!h.get_by_role_and_label(Role::ComboBox, label).accesskit_node().is_disabled(), "{label}");
    }
    h.get_by_role_and_label(Role::CheckBox, "Replace all missing fonts with the default font");
    h.get_by_role_and_label(Role::Button, "OK");
    h.get_by_role_and_label(Role::Button, "Cancel");
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, ALL, json!(true)).unwrap();
    h.run_steps(4);
    assert!(h.get_by_role_and_label(Role::ComboBox, "NoFontB Bold").accesskit_node().is_disabled(), "greyed while the box is ticked");
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, ALL, json!(false)).unwrap();
    h.run_steps(4);
    assert!(!h.get_by_role_and_label(Role::ComboBox, "NoFontB Bold").accesskit_node().is_disabled(), "enabled again once unticked");
}

/// Each face has its own choice: Bold of a family can take another font than its Regular face.
#[test]
fn ok_replaces_each_face_as_its_row_chose_in_one_step() {
    let (mut app, [a, b, b_bold, installed]) = app();
    let id = pick(&mut app).unwrap();
    let before = history(&app);
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    set(&mut app, id, &row_key(1), json!(format!("{USE}{INSTALLED}"))).unwrap();
    set(&mut app, id, &row_key(2), json!(format!("{USE}{default}"))).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app).len(), before.len() + 1, "one history step");
    assert_eq!(family(&app, b_bold), INSTALLED, "NoFontB Bold took its own choice");
    assert_eq!(family(&app, b), default, "NoFontB Regular took its own choice");
    assert_eq!(family(&app, a), A_FONT, "a row left at Don't Replace keeps its font");
    assert_eq!(family(&app, installed), INSTALLED);
    assert!(!app.session.active().unwrap().doc.layer(b_bold).unwrap().visible, "the hidden layer is replaced and stays hidden");
    assert!(app.session.undo());
    assert_eq!([family(&app, b_bold), family(&app, b)], [B_FONT, B_FONT], "one undo restores everything");
}

#[test]
fn a_font_not_yet_used_in_the_document_can_replace_every_matching_layer() {
    let mut app = new_app();
    let first = layer(&mut app, "First", 60, A_FONT, "Regular");
    let second = layer(&mut app, "Second", 100, A_FONT, "Regular");
    let other = layer(&mut app, "Other", 140, B_FONT, "Regular");
    app.run("layer.setProps", json!({"layer": second.0, "visible": false})).unwrap();
    let before = history(&app);
    let id = pick(&mut app).expect("missing fonts open the dialog");
    set(&mut app, id, &row_key(0), json!(format!("{USE}{INSTALLED}"))).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!([family(&app, first), family(&app, second)], [INSTALLED, INSTALLED]);
    assert_eq!(family(&app, other), B_FONT);
    assert!(!app.session.active().unwrap().doc.layer(second).unwrap().visible);
    assert_eq!(history(&app).len(), before.len() + 1);
    assert!(app.session.undo());
    assert_eq!([family(&app, first), family(&app, second)], [A_FONT, A_FONT]);
}

#[test]
fn ok_with_nothing_chosen_changes_nothing_and_the_box_replaces_everything() {
    let (mut app, [a, b, b_bold, _]) = app();
    let before = history(&app);
    let id = pick(&mut app).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert!(manage_dialog(&app).is_none(), "OK closes the dialog");
    assert_eq!(history(&app), before, "every row at Don't Replace: no history step");
    assert_eq!(family(&app, a), A_FONT);

    // The box replaces every missing font with the default font, whatever the rows show.
    let id = pick(&mut app).unwrap();
    set(&mut app, id, &row_key(0), json!(format!("{USE}{INSTALLED}"))).unwrap();
    set(&mut app, id, ALL, json!(true)).unwrap();
    crate::dialogs::testing::confirm(&mut app, id).unwrap();
    assert_eq!(history(&app).len(), before.len() + 1, "one history step");
    let default = photocraft_text::fonts::DEFAULT_FAMILY;
    for id in [a, b, b_bold] {
        assert_eq!(family(&app, id), default, "every missing font takes the default font");
    }
}

#[test]
fn the_box_is_unticked_again_on_the_next_open_after_ok_or_cancel() {
    let (mut app, [a, ..]) = app();
    let before = history(&app);
    let id = pick(&mut app).unwrap();
    set(&mut app, id, &row_key(0), json!(format!("{USE}{INSTALLED}"))).unwrap();
    set(&mut app, id, ALL, json!(true)).unwrap();
    assert!(set(&mut app, id, &row_key(0), json!(KEEP)).is_err(), "the rows take no input while the box is ticked");
    crate::dialogs::testing::cancel(&mut app, id).unwrap();
    assert!(manage_dialog(&app).is_none(), "Escape closes the dialog");
    assert_eq!(history(&app), before, "Cancel: no history step");
    assert_eq!(family(&app, a), A_FONT, "Cancel: no change");
    let id = pick(&mut app).unwrap();
    let fields = crate::new_layer_ui::testing::fields(&app, id);
    assert_eq!((fields.bool(ALL), fields.text(&row_key(0))), (Some(false), Some(KEEP)), "nothing is remembered");
}

#[test]
fn with_no_missing_font_the_entry_does_nothing() {
    let mut app = new_app();
    layer(&mut app, "Kept", 100, INSTALLED, "Regular");
    let before = history(&app);
    assert_eq!(pick(&mut app), None, "no dialog");
    assert!(manage_dialog(&app).is_none());
    assert_eq!(history(&app), before, "no history step");
}

#[test]
fn the_dialog_is_read_set_and_confirmed_over_the_control_channel() {
    let (mut app, [a, ..]) = app();
    let id = pick(&mut app).unwrap().value().to_string();
    let inspect = call(&mut app, "ui.inspect", json!({}));
    let listed = inspect["result"]["dialogs"].as_array().unwrap().iter().find(|d| d["id"].as_str() == Some(id.as_str())).cloned().expect("listed");
    assert_eq!(listed["fields"][row_key(0)], KEEP, "{listed}");
    assert_eq!(listed["fields"][ALL], false, "{listed}");
    let r = call(&mut app, "ui.dialog.set", json!({"dialog": id, "field": row_key(0), "value": format!("{USE}{INSTALLED}")}));
    assert_eq!(r["ok"], true, "{r}");
    let r = call(&mut app, "ui.dialog.confirm", json!({"dialog": id}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(family(&app, a), INSTALLED);
}
