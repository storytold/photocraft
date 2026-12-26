//! #13676: File › Automate › Conditional Mode Change… ticks any set of source modes, with All and
//! None, and names the modes in full. Drawn with the real dialog window; OK runs the command.

use craft::ui::dialog::DialogId;
use craft::ui::patterns::form_dialogs::HostedParamDialog;
use egui::accesskit::{Role, Toggled};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_color::ColorMode;
use serde_json::{Value, json};

use super::COMMAND;
use crate::PhotocraftApp;
use crate::warp_text_dialog_tests::harness;

pub(super) type H = Harness<'static, Box<PhotocraftApp>>;

/// The checkboxes as Photoshop's two columns show them, row by row.
pub(super) const LEFT: [&str; 4] = ["Bitmap", "Grayscale", "Duotone", "Indexed Color"];
pub(super) const RIGHT: [&str; 4] = ["RGB Color", "CMYK Color", "Lab Color", "Multichannel"];
const ALL_IDS: [&str; 8] = ["bitmap", "grayscale", "duotone", "indexed", "rgb", "cmyk", "lab", "multichannel"];

/// An RGB document with the dialog opened from the File menu.
fn opened() -> (H, DialogId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    open_in(app)
}

/// `app` drawn with the dialog opened from the File menu.
pub(super) fn open_in(mut app: Box<PhotocraftApp>) -> (H, DialogId) {
    let id = open_dialog(&mut app);
    (harness(app), id)
}

/// Opens the dialog from the File menu.
pub(super) fn open_dialog(app: &mut PhotocraftApp) -> DialogId {
    let ctx = app.ctx().clone();
    let reply = crate::menus::invoke(app, &ctx, COMMAND, json!({})).unwrap();
    let want = reply["dialog"].as_str().expect("the reply names a dialog").to_owned();
    app.framework.dialogs.open_dialogs().into_iter().map(|d| d.id).find(|id| id.value().to_string() == want).expect("the dialog is open")
}

pub(super) fn is_open(h: &H, id: DialogId) -> bool {
    h.state().framework.dialogs.open_dialogs().iter().any(|d| d.id == id)
}

pub(super) fn field(h: &H, id: DialogId, key: &str) -> Value {
    h.state()
        .framework
        .dialogs
        .get_by_id::<HostedParamDialog>(id)
        .and_then(|d| d.fields().get(key).and_then(|v| serde_json::to_value(v).ok()))
        .unwrap_or(Value::Null)
}

pub(super) fn checked(h: &H, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label).accesskit_node().toggled() == Some(Toggled::True)
}

pub(super) fn click(h: &mut H, role: Role, label: &str) {
    h.get_by_role_and_label(role, label).click();
    h.run_steps(3);
}

fn rect(h: &H, role: Role, label: &str) -> egui::Rect {
    h.get_by_role_and_label(role, label).rect()
}

pub(super) fn mode(h: &H) -> ColorMode {
    h.state().session.active().unwrap().doc.mode
}

pub(super) fn steps(h: &H) -> usize {
    h.state().session.active().unwrap().history.entries().len()
}

/// OK as the default button files it; the family runs the command in the passes after it.
pub(super) fn ok(h: &mut H, id: DialogId) {
    crate::dialogs::testing::confirm(h.state_mut(), id).expect("OK is accepted");
    h.run_steps(3);
}

pub(super) fn set(h: &mut H, id: DialogId, key: &str, value: Value) {
    let ctx = h.ctx.clone();
    h.state_mut().framework.dialogs.set_json_field(&ctx, id, key, value).unwrap_or_else(|e| panic!("{key}: {e}"));
    h.run_steps(3);
}

#[test]
fn source_mode_has_eight_checkboxes_in_two_columns_with_all_and_none_under_them() {
    let (h, _) = opened();
    for label in ["Source Mode", "Target Mode", "Mode"] {
        assert!(h.query_all_by_label(label).next().is_some(), "{label} in the dialog");
    }
    let mut above = f32::MIN;
    for (left, right) in LEFT.into_iter().zip(RIGHT) {
        let (l, r) = (rect(&h, Role::CheckBox, left), rect(&h, Role::CheckBox, right));
        assert!(l.right() < r.left() && (l.center().y - r.center().y).abs() < 1.0, "{left} and {right} share a row: {l:?} {r:?}");
        assert!(l.top() > above, "{left} is below the row above it");
        above = l.bottom();
    }
    let (all, none) = (rect(&h, Role::Button, "All"), rect(&h, Role::Button, "None"));
    assert!(
        all.top() > above && (all.center().y - none.center().y).abs() < 1.0 && all.right() < none.left(),
        "All, None under the checkboxes: {all:?} {none:?}"
    );
    assert!(
        h.query_all_by_label("Target Mode").map(|n| n.rect().top()).fold(f32::MAX, f32::min) > all.bottom(),
        "the Target Mode section is below the Source Mode one"
    );
    // The first open ticks RGB Color only (#13680), and none is greyed for an RGB document.
    assert!(LEFT.into_iter().chain(RIGHT).all(|l| checked(&h, l) == (l == "RGB Color")));
    assert!(LEFT.into_iter().chain(RIGHT).all(|l| !h.get_by_role_and_label(Role::CheckBox, l).accesskit_node().is_disabled()));
    for raw in ["Any", "From", "To"] {
        assert!(h.query_all_by_label(raw).next().is_none(), "no raw {raw} control");
    }
}

#[test]
fn none_clears_and_all_ticks_every_source() {
    let (mut h, id) = opened();
    click(&mut h, Role::Button, "None");
    assert!(LEFT.into_iter().chain(RIGHT).all(|l| !checked(&h, l)), "None clears all eight");
    assert_eq!(field(&h, id, "from"), json!([]));
    click(&mut h, Role::Button, "All");
    assert!(LEFT.into_iter().chain(RIGHT).all(|l| checked(&h, l)), "All ticks all eight");
    assert_eq!(field(&h, id, "from"), json!(ALL_IDS));
    // Until #13681 adds its alert, OK with nothing ticked converts nothing and closes.
    let before = steps(&h);
    click(&mut h, Role::Button, "None");
    ok(&mut h, id);
    assert!(!is_open(&h, id));
    assert_eq!((mode(&h), steps(&h)), (ColorMode::Rgb, before));
}

#[test]
fn the_mode_list_names_the_targets_in_full() {
    let app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    let rows = super::rows(&app);
    let to = rows.iter().find(|p| p.key == "to").expect("a Mode list");
    let craft::ui::patterns::form_dialogs::ParamKind::Choice { options, default, .. } = &to.kind else { panic!("Mode is a list") };
    let names: Vec<&str> = options.iter().map(|(_, label)| label.as_str()).collect();
    assert_eq!(names, ["Grayscale", "RGB Color", "CMYK Color", "Lab Color"]);
    assert_eq!(default.as_deref(), Some("grayscale"));
    assert_eq!(to.label.as_str(), "Mode");
}

#[test]
fn ticked_sources_go_to_the_command_in_the_list_order_and_convert() {
    let (mut h, id) = opened();
    click(&mut h, Role::Button, "None");
    for label in ["Lab Color", "RGB Color", "Grayscale"] {
        click(&mut h, Role::CheckBox, label);
    }
    assert_eq!(field(&h, id, "from"), json!(["grayscale", "rgb", "lab"]));
    set(&mut h, id, "to", json!("lab"));
    ok(&mut h, id);
    assert!(!is_open(&h, id));
    assert_eq!(mode(&h), ColorMode::Lab);
}

#[test]
fn ok_leaves_a_document_whose_mode_is_not_ticked() {
    let (mut h, id) = opened();
    let before = steps(&h);
    click(&mut h, Role::CheckBox, "RGB Color");
    set(&mut h, id, "to", json!("grayscale"));
    ok(&mut h, id);
    assert!(!is_open(&h, id));
    assert_eq!((mode(&h), steps(&h)), (ColorMode::Rgb, before), "RGB Color unticked: nothing converts");
}

/// `ui.dialog.set` can still give `from` as "any", in a list or as one mode: the boxes show it, and OK passes it on
/// unchanged.
#[test]
fn values_set_over_the_control_channel_show_and_reach_the_command() {
    let every: Vec<&str> = LEFT.into_iter().chain(RIGHT).collect();
    for (from, ticked, to, converted) in [
        (json!("any"), every.as_slice(), "grayscale", ColorMode::Grayscale),
        (json!(["any"]), every.as_slice(), "rgb", ColorMode::Rgb),
        (json!(["lab", "ANY"]), every.as_slice(), "cmyk", ColorMode::Cmyk),
        (json!("gray"), &["Grayscale"][..], "cmyk", ColorMode::Rgb),
        (json!("rgb"), &["RGB Color"][..], "lab", ColorMode::Lab),
    ] {
        let (mut h, id) = opened();
        set(&mut h, id, "from", from.clone());
        set(&mut h, id, "to", json!(to));
        for l in &every {
            assert_eq!(checked(&h, l), ticked.contains(l), "{from}: {l}");
        }
        assert_eq!(field(&h, id, "from"), from, "drawing keeps the value");
        ok(&mut h, id);
        assert!(!is_open(&h, id));
        assert_eq!(mode(&h), converted, "{from} to {to}");
    }
}

/// #29064: To Grayscale with one channel active discards the layers and the other channels, so OK asks first; Cancel
/// keeps everything. A target that keeps them is not asked about.
#[test]
fn to_grayscale_with_one_channel_active_asks_before_discarding() {
    use crate::dialogs::grayscale_mode_prompt::open_question;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 40, "height": 20})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1"})).unwrap();
    let kept = |h: &H| {
        let doc = &h.state().session.active().unwrap().doc;
        (doc.layer_count(), doc.channels.len())
    };
    let (mut h, id) = open_in(app);
    let before = steps(&h);
    ok(&mut h, id);
    let (question, flatten) = open_question(h.state()).expect("the flatten question");
    assert!(flatten);
    set(&mut h, question, "choice", json!("cancel"));
    ok(&mut h, question);
    assert_eq!((mode(&h), kept(&h), steps(&h)), (ColorMode::Rgb, (2, 1), before));

    let id = open_dialog(h.state_mut());
    h.run_steps(3);
    ok(&mut h, id);
    for flatten in [true, false] {
        let (question, first) = open_question(h.state()).expect("a question");
        assert_eq!(first, flatten);
        set(&mut h, question, "choice", json!("proceed"));
        ok(&mut h, question);
    }
    assert_eq!((mode(&h), kept(&h), steps(&h)), (ColorMode::Grayscale, (1, 0), before + 1));

    h.state_mut().run("edit.undo", json!({})).unwrap();
    h.state_mut().run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    let id = open_dialog(h.state_mut());
    h.run_steps(3);
    set(&mut h, id, "to", json!("lab"));
    ok(&mut h, id);
    assert!(open_question(h.state()).is_none());
    assert_eq!((mode(&h), kept(&h)), (ColorMode::Lab, (2, 1)));
}
