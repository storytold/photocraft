//! #30134: Filter › Blur › Radial Blur shows Method and Quality as two titled groups of radio buttons, "Blur Method"
//! over "Quality", so all five choices show at once. The `method` and `quality` values, their defaults and what the
//! command and the preview get stay as they were with the two dropdowns.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::{HostedParamDialog, Param, ParamKind};
use egui::accesskit::{Role, Toggled};
use egui::{Key, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::control::{ControlRequest, Reply, handle};
use crate::dialogs::filter_dialog::{command_params, open, params};

type H = Harness<'static, Box<PhotocraftApp>>;

const COMMAND: &str = "filter.blur.radialBlur";
/// The buttons from the top: the two of Blur Method, then the three of Quality.
const LABELS: [&str; 5] = ["Spin", "Zoom", "Draft", "Good", "Best"];

/// A 48 × 32 document with a red square, so that Spin and Zoom give different pixels. The qualities differ only in how
/// finely long paths are sampled, which a picture this small does not show.
fn session() -> photocraft_engine::Session {
    let mut s = photocraft_engine::Session::new();
    s.execute("file.new", json!({"width": 48, "height": 32, "background": "white"})).unwrap();
    s.edit("square", |doc, active| {
        let fmt = doc.pixel_format();
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        surf.fill_rect(photocraft_geom::Rect::new(30, 4, 40, 14), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        Ok(())
    })
    .unwrap();
    s
}

/// The dialogs alone over that document, so no tool or menu shares a name with a button.
fn app() -> H {
    let mut app = PhotocraftApp::new(session(), crate::Services::default());
    app.background_jobs = false;
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(vec2(1000.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, Default::default());
    h.run_steps(2);
    h
}

fn open_dialog(h: &mut H) -> DialogId {
    let id = open(h.state_mut(), COMMAND).expect("the dialog opens");
    h.run_steps(4);
    id
}

/// Sets a field of the open dialog with a `ui.dialog.set` request.
fn set(h: &mut H, id: DialogId, field: &str, value: &str) {
    let ctx = h.ctx.clone();
    let (request, _reply) = ControlRequest::new("ui.dialog.set", json!({"dialog": id, "field": field, "value": value}));
    let Reply::Done(reply) = handle(h.state_mut(), &ctx, &request) else { panic!("ui.dialog.set answers at once") };
    assert_eq!(reply["ok"], true, "{reply}");
    h.run_steps(3);
}

/// The selected buttons, from the top.
fn selected(h: &H) -> Vec<&'static str> {
    LABELS.into_iter().filter(|label| h.get_by_role_and_label(Role::RadioButton, label).accesskit_node().toggled() == Some(Toggled::True)).collect()
}

/// The radio button that has the keyboard focus, if one of the five has it.
fn focused(h: &H) -> Option<&'static str> {
    LABELS.into_iter().find(|label| h.get_by_role_and_label(Role::RadioButton, label).is_focused())
}

/// The parameters OK would run the command with.
fn sent(h: &H, id: DialogId) -> Value {
    let dialog = h.state().framework.dialogs.get_by_id::<HostedParamDialog>(id).expect("the dialog is open");
    command_params(COMMAND, dialog.fields())
}

/// The method and quality in `params`.
fn pair(params: &Value) -> (Option<&str>, Option<&str>) {
    (params["method"].as_str(), params["quality"].as_str())
}

/// What the canvas shows while the dialog is open.
fn preview(h: &mut H) -> Vec<[f32; 4]> {
    let ctx = h.ctx.clone();
    crate::canvas::ensure_filter_preview(h.state_mut(), 0, &ctx).expect("a preview");
    let result = h.state().filter_preview.as_ref().and_then(|preview| preview.result.clone()).expect("the filter ran");
    photocraft_compose::flatten(&result).into_px()
}

/// The document after the command with `params`.
fn blurred(params: Value) -> Vec<[f32; 4]> {
    let mut s = session();
    s.execute(COMMAND, params).unwrap();
    photocraft_compose::flatten(&s.active().unwrap().doc).into_px()
}

/// The values of the choice or radio row `key`, in the order shown.
fn choices(rows: &[Param], key: &str) -> Vec<String> {
    match rows.iter().find(|row| row.key == key).map(|row| &row.kind) {
        Some(ParamKind::Choice { options, .. } | ParamKind::Radio { options, .. }) => options.iter().map(|(id, _)| id.clone()).collect(),
        _ => panic!("{key} is neither a choice nor a radio row"),
    }
}

/// Moves the focus one button down with Arrow Down, to `label`, which selects nothing, then presses Space.
fn arrow_down_then_space(h: &mut H, label: &'static str) {
    let before = selected(h);
    h.key_press(Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(focused(h), Some(label), "Arrow Down moves the focus to {label}");
    assert_eq!(selected(h), before, "Arrow Down selects nothing");
    h.key_press(Key::Space);
    h.run_steps(3);
}

#[test]
fn method_and_quality_are_two_titled_radio_groups_opening_on_spin_and_good() {
    let mut h = app();
    let id = open_dialog(&mut h);
    let tops = LABELS.map(|label| h.get_by_role_and_label(Role::RadioButton, label).rect().top());
    assert!(tops.windows(2).all(|pair| pair[0] < pair[1]), "Spin, Zoom, Draft, Good, Best, one below the other: {tops:?}");
    let [spin, zoom, draft, ..] = tops;
    for (title, buttons, below, over) in [("Blur Method", &LABELS[..2], f32::NEG_INFINITY, spin), ("Quality", &LABELS[2..], zoom, draft)] {
        let group = h.get_by_role_and_label(Role::RadioGroup, title);
        for button in buttons {
            group.get_by_role_and_label(Role::RadioButton, button);
        }
        let heading = h.get_by_role_and_label(Role::Heading, title).rect().top();
        assert!(below < heading && heading < over, "{title} stands over its buttons: {heading} among {tops:?}");
    }
    assert!(h.query_by_role(Role::ComboBox).is_none(), "no dropdown remains");
    assert_eq!(selected(&h), ["Spin", "Good"], "nothing remembered");
    assert_eq!(pair(&sent(&h, id)), (Some("spin"), Some("good")));
}

/// A choice the command gains, renames or reorders shows here until the groups follow.
#[test]
fn the_groups_offer_the_commands_own_choices() {
    let spec = photocraft_engine::commands::find(COMMAND).expect("the command").params;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let shown = params(&mut app, COMMAND, spec);
    let own = Param::parse_list(spec);
    for key in ["method", "quality"] {
        assert_eq!(choices(&shown, key), choices(&own, key), "{key}");
    }
}

#[test]
fn a_click_chooses_and_the_command_and_the_preview_follow() {
    let mut h = app();
    let id = open_dialog(&mut h);
    let spin = preview(&mut h);
    for label in ["Zoom", "Best"] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_steps(3);
    }
    assert_eq!(selected(&h), ["Zoom", "Best"]);
    let run = sent(&h, id);
    assert_eq!(pair(&run), (Some("zoom"), Some("best")));
    let zoom = preview(&mut h);
    assert!(zoom != spin, "the preview changes with the method");
    assert!(zoom == blurred(json!({"method": "zoom", "quality": "best", "amount": run["amount"]})), "the preview is the command's Zoom at Best");
}

#[test]
fn ui_dialog_set_takes_the_commands_values_and_ok_remembers_them() {
    let mut h = app();
    let id = open_dialog(&mut h);
    set(&mut h, id, "method", "zoom");
    set(&mut h, id, "quality", "draft");
    assert_eq!(selected(&h), ["Zoom", "Draft"]);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(4);

    open_dialog(&mut h);
    assert_eq!(selected(&h), ["Zoom", "Draft"], "remembered after OK");
}

/// Each group is one Tab stop, entered at its selected button; the arrow keys move the focus inside it and Space
/// chooses the focused button.
#[test]
fn the_keyboard_alone_reaches_both_groups_and_chooses_in_each() {
    let mut h = app();
    open_dialog(&mut h);
    assert_eq!(focused(&h), None, "the dialog opens with the focus on no radio button");
    for _ in 0..20 {
        h.key_press(Key::Tab);
        h.run_steps(2);
        if focused(&h).is_some() {
            break;
        }
    }
    assert_eq!(focused(&h), Some("Spin"), "Tab reaches Blur Method");
    arrow_down_then_space(&mut h, "Zoom");
    assert_eq!(selected(&h), ["Zoom", "Good"], "Space chooses the focused method");

    h.key_press(Key::Tab);
    h.run_steps(2);
    assert_eq!(focused(&h), Some("Good"), "one more Tab leaves Blur Method for Quality's selected button");
    arrow_down_then_space(&mut h, "Best");
    assert_eq!(selected(&h), ["Zoom", "Best"], "Space chooses the focused quality");
}
