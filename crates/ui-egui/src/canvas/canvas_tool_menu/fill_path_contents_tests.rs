//! #29204: the Fill Path dialog has a Contents list, greyed as in Edit › Fill, in the sections Contents, Blending and
//! Rendering. It starts on Foreground Color, then on the entry confirmed last (#29250), and Color… opens the Color Picker.

use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::pen_dialogs::FILL_CONTENTS;
use super::tests::{choose_open, dialog_open};
use crate::PhotocraftApp;
use crate::color_picker_ui::{parse_hex, testing as picker, title_for};
use crate::dialogs::testing::confirm;
use crate::state::Tool;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The canvas menu's Fill Path… dialog on an empty 40 x 40 layer, with a square Work Path from (10, 10) to (30, 30),
/// a red foreground and a blue background, after `setup`.
fn dialog(setup: &[(&str, Value)]) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 40, "background": "transparent"})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000", "background": "#0000ff"})).unwrap();
    let square = json!({"closed": true, "knots": [[10, 10], [30, 10], [30, 30], [10, 30]]});
    app.run("path.set", json!({"name": "work", "path": {"subpaths": [square]}})).unwrap();
    app.ui.tool = Tool::Pen;
    for (command, params) in setup {
        app.run(command, params.clone()).unwrap_or_else(|e| panic!("{command}: {e}"));
    }
    let ctx = app.ctx().clone();
    let draw = |ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui);
    let mut h = Harness::builder().with_size(egui::vec2(900.0, 900.0)).with_context(ctx).build_ui_state(draw, app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    open(&mut h);
    h
}

fn open(h: &mut H) {
    choose_open(h.state_mut(), "path.fill");
    assert!(dialog_open(h.state()), "Fill Path… opened its dialog");
    h.run_steps(4);
}

/// Picks `label` in the Contents list, as a click does.
fn choose(h: &mut H, label: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Contents").click();
    h.run_steps(2);
    h.get_by_label(label).click();
    h.run_steps(4);
}

fn click_ok(h: &mut H) {
    h.get_by_label("OK").click();
    h.run_steps(3);
}

/// The dialog's Contents value.
fn contents(h: &H) -> Option<String> {
    let dialogs = &h.state().framework.dialogs;
    let dialog = dialogs.stack().ids().find_map(|id| dialogs.get_by_id::<HostedParamDialog>(id)).expect("Fill Path is open");
    dialog.fields().text("contents").map(str::to_string)
}

/// Whether the open dialog accepts `key` in Contents, as its list does.
fn choosable(h: &mut H, key: &str) -> bool {
    let ctx = h.ctx.clone();
    let dialogs = &mut h.state_mut().framework.dialogs;
    let id = dialogs.stack().ids().find(|id| dialogs.get_by_id::<HostedParamDialog>(*id).is_some()).expect("Fill Path is open");
    dialogs.set_json_field(&ctx, id, "contents", json!(key)).is_ok()
}

/// The params `path.fill` was last run with, and the pixel in the middle of the path.
fn filled(h: &H) -> (Value, [u8; 4]) {
    let (id, params) = h.state().session.journal.last().cloned().unwrap();
    assert_eq!(id, "path.fill");
    let st = h.state().session.active().unwrap();
    let pixels = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    (params, pixels.rgba(20, 20).map(|v| (v * 255.0).round() as u8))
}

#[test]
fn the_sections_stand_in_order_and_ok_fills_with_the_foreground() {
    let mut h = dialog(&[]);
    let rows = ["Contents", "Blending", "Opacity", "Preserve Transparency", "Rendering", "Feather Radius (pixels)", "Anti-alias"];
    let tops = rows.map(|label| h.get_all_by_label(label).next().unwrap().rect().top());
    assert!(tops.is_sorted(), "{tops:?}");
    assert!(h.query_all_by_label("Color").next().is_none(), "no colour swatch row");
    assert_eq!(contents(&h).as_deref(), Some("foreground"));
    click_ok(&mut h);
    let (params, pixel) = filled(&h);
    assert_eq!((&params["contents"], params.get("color"), pixel), (&json!("foreground"), None, [255, 0, 0, 255]));
}

#[test]
fn each_entry_fills_with_its_colour_and_is_remembered() {
    let mut h = dialog(&[]);
    for (label, key, want) in [
        ("Background Color", "background", [0, 0, 255, 255]),
        ("Black", "black", [0, 0, 0, 255]),
        ("50% Gray", "gray", [128, 128, 128, 255]),
        ("White", "white", [255; 4]),
        ("History", "history", [0; 4]),
    ] {
        choose(&mut h, label);
        click_ok(&mut h);
        assert_eq!(filled(&h).1, want, "{label}");
        open(&mut h);
        assert_eq!(contents(&h).as_deref(), Some(key), "after {label}");
    }
}

#[test]
fn color_opens_the_picker_on_the_foreground_and_fills_with_the_picked_colour() {
    let mut h = dialog(&[]);
    choose(&mut h, "Color…");
    let id = crate::color_picker_ui::top(h.state()).expect("the Color Picker");
    assert!(h.query_all_by_label(&title_for("Fill Color")).next().is_some(), "its title");
    assert_eq!(Some(picker::current(h.state(), id).unwrap().color.to_rgb_array()), parse_hex("#ff0000"));
    picker::set_color(h.state_mut(), id, "#33cc66");
    confirm(h.state_mut(), id).unwrap();
    h.run_steps(3);
    click_ok(&mut h);
    let (params, pixel) = filled(&h);
    assert_eq!((&params["contents"], &params["color"], pixel), (&json!("color"), &json!("#33cc66"), [51, 204, 102, 255]));
}

/// The commands that set a document up, and the entries it greys.
type Case<'a> = (&'a [(&'a str, Value)], &'a [&'a str]);

/// The list greys an entry exactly when the command refuses it.
#[test]
fn the_list_greys_what_the_command_refuses() {
    let rasterized_since =
        [("layer.newFillLayer.solidColor", json!({"color": "#00ff00"})), ("layer.rasterize.layer", json!({})), ("history.setSource", json!({"state": 2}))];
    let inks_only = [("layer.flattenImage", json!({})), ("image.mode.multichannel", json!({})), ("history.setSource", json!({"state": 3}))];
    let cases: [Case; 7] = [
        (&inks_only, &["history"]),
        (&rasterized_since, &["history"]),
        (&[], &[]),
        (&[("image.mode.bits16", json!({}))], &["history"]),
        (&[("image.canvasSize", json!({"width": 50, "height": 40}))], &["history"]),
        (&[("image.mode.indexedColor", json!({}))], &["history"]),
        (&[("image.mode.grayscale", json!({})), ("image.mode.bitmap", json!({}))], &["history", "gray"]),
    ];
    for (setup, greyed) in cases {
        // Content-Aware needs a selection and Pattern is never greyed: `fill_path_synthesized_tests` and
        // `fill_path_pattern_tests` have them.
        for (key, _) in FILL_CONTENTS.into_iter().filter(|(key, _)| !matches!(*key, "contentAware" | "pattern")) {
            let mut h = dialog(setup);
            assert_eq!(choosable(&mut h, key), !greyed.contains(&key), "{key} after {setup:?}");
            let runs = h.state_mut().run("path.fill", json!({"contents": key})).is_ok();
            assert_eq!(runs, !greyed.contains(&key), "path.fill {key} after {setup:?}");
        }
    }
}
