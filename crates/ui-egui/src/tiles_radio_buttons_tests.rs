//! #32170: Filter > Stylize > Tiles shows its four fill options as stacked radio buttons in the measured order, updates
//! the preview and accessibility state as the choice changes, and keeps the command's `fill` values.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::Key;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_doc::LayerContent;
use serde_json::{Value, json};

use crate::PhotocraftApp;

type App = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.stylize.tiles";
const EXPECTED: [(&str, &str); 4] =
    [("Background Color", "background"), ("Foreground Color", "foreground"), ("Inverse Image", "inverse"), ("Unaltered Image", "unaltered")];

fn app(smart: bool) -> App {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.background_jobs = false;
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("filter.render.clouds", json!({"seed": 3})).unwrap();
    if smart {
        app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    }
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1000.0, 700.0))
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open(h: &mut App) -> DialogId {
    let id = crate::filter_dialog::open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

fn edit(h: &mut App) -> DialogId {
    let ctx = h.ctx.clone();
    let (layer_id, smart) = {
        let st = h.state().session.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        let LayerContent::Smart(smart) = &layer.content else { panic!("expected a smart object") };
        (layer.id.0, smart.clone())
    };
    crate::smart_ui::open_editor(h.state_mut(), &ctx, layer_id, &smart, 0);
    h.run_steps(4);
    h.state().framework.dialogs.stack().top().expect("the smart filter's dialog opens")
}

fn fields(h: &App, id: DialogId) -> serde_json::Map<String, Value> {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    serde_json::to_value(dialog.fields()).unwrap().as_object().cloned().unwrap_or_default()
}

fn preview(h: &mut App) -> Vec<[f32; 4]> {
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).expect("preview starts");
    let result = h.state().filter_preview.as_ref().and_then(|p| p.result.clone()).expect("filter preview renders");
    photocraft_compose::flatten(&result).into_px()
}

fn radio_buttons(h: &App) -> Vec<(String, f32, Option<Toggled>)> {
    let mut buttons: Vec<_> = h
        .get_all_by_role(Role::RadioButton)
        .filter_map(|node| {
            let ak = node.accesskit_node();
            let rect = node.rect();
            ak.label().map(|label| (label, rect.center().y, ak.toggled()))
        })
        .collect();
    buttons.sort_by(|a, b| a.1.total_cmp(&b.1));
    buttons
}

fn assert_selected(h: &App, id: DialogId, expected_label: &str, expected_value: &str) {
    assert_eq!(fields(h, id).get("fill").and_then(Value::as_str), Some(expected_value));
    let buttons = radio_buttons(h);
    let actual_labels: Vec<&str> = buttons.iter().map(|(l, _, _)| l.as_str()).collect();
    let wanted_labels: Vec<&str> = EXPECTED.iter().map(|(l, _)| *l).collect();
    assert_eq!(actual_labels, wanted_labels, "radio button order/labels");
    for window in buttons.windows(2) {
        assert!(window[0].1 < window[1].1, "radio buttons must be stacked one per row: {buttons:?}");
    }
    for (label, _, toggled) in &buttons {
        let want = if label == expected_label { Toggled::True } else { Toggled::False };
        assert_eq!(*toggled, Some(want), "selection state for {label}");
    }
}

#[test]
fn fill_is_a_radio_group_in_order_keyboard_and_ok_cancel() {
    let mut h = app(false);
    let id = open(&mut h);

    assert!(h.query_by_role_and_label(Role::RadioGroup, "Fill Empty Area With").is_some(), "accessible radio group");
    assert!(h.query_by_role(Role::ComboBox).is_none(), "no fill dropdown remains");
    assert_selected(&h, id, "Background Color", "background");
    let bg_preview = preview(&mut h);

    // Reach the radio group by Tab alone, then change selection with ArrowDown + Space.
    let mut reached = false;
    for _ in 0..20 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        if h.get_by_role_and_label(Role::RadioButton, "Background Color").is_focused() {
            reached = true;
            break;
        }
    }
    assert!(reached, "radio group reachable via Tab");

    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    h.key_press(Key::Space);
    h.run_steps(3);
    assert_selected(&h, id, "Foreground Color", "foreground");
    let fg_preview = preview(&mut h);
    assert!(fg_preview != bg_preview, "keyboard change updates preview");

    // Click another option, confirm with OK, and verify persistence on reopen.
    h.get_by_role_and_label(Role::RadioButton, "Inverse Image").click();
    h.run_steps(3);
    assert_selected(&h, id, "Inverse Image", "inverse");
    let inv_preview = preview(&mut h);
    assert!(inv_preview != fg_preview, "click updates preview");

    h.get_by_label("OK").click();
    h.run_steps(4);

    let id = open(&mut h);
    assert_selected(&h, id, "Inverse Image", "inverse");

    // Change then Cancel: the unconfirmed choice must be discarded.
    h.get_by_role_and_label(Role::RadioButton, "Unaltered Image").click();
    h.run_steps(3);
    assert_selected(&h, id, "Unaltered Image", "unaltered");

    h.get_by_label("Cancel").click();
    h.run_steps(4);

    let id = open(&mut h);
    assert_selected(&h, id, "Inverse Image", "inverse");
}

#[test]
fn smart_filter_opens_with_its_own_fill_selected() {
    let mut h = app(true);
    let smart_layer = h.state().session.active().unwrap().active_layer.unwrap().0;
    h.state_mut().run(COMMAND, json!({"fill": "unaltered", "seed": 1})).unwrap();
    h.run_steps(2);

    // A run on another layer makes the last-used fill differ from the one the smart filter recorded.
    h.state_mut().run("layer.select", json!({"layer": {"background": true}})).unwrap();
    h.state_mut().run(COMMAND, json!({"fill": "inverse", "seed": 1})).unwrap();
    h.run_steps(2);
    let last_used = open(&mut h);
    assert_selected(&h, last_used, "Inverse Image", "inverse");
    h.get_by_label("Cancel").click();
    h.run_steps(4);
    h.state_mut().run("layer.select", json!({"layer": smart_layer})).unwrap();
    h.run_steps(2);

    let id = edit(&mut h);
    assert_selected(&h, id, "Unaltered Image", "unaltered");
}
