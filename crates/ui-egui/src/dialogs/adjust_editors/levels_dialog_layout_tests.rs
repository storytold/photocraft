//! BUG-LEVELS-DIALOG-LAYOUT (#25727): the Levels dialog has its buttons, Auto, the point pickers and Preview in a
//! column at the right, and the levels in a group box under the Channel select with their two captions.

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, adjust_dialog, dialogs};

const LEVELS: &str = "image.adjustments.levels";
const PICKERS: [&str; 3] = ["Set Black Point", "Set Neutral Gray Point", "Set White Point"];

/// The Levels dialog over a mid-gray document of `mode`: its histogram has samples and none at either end, so Auto
/// has input ends to move.
fn open(mode: &str) -> Harness<'static, Box<PhotocraftApp>> {
    let mut session = photocraft_engine::Session::new();
    session.execute("file.new", json!({"width": 24, "height": 24, "mode": mode})).unwrap();
    session.execute("edit.fill", json!({"color": "#404040"})).unwrap();
    let mut app = PhotocraftApp::new(session, Default::default());
    app.use_en_us_number_region_in_raw_ui();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 800.0)).build_ui_state(|ui, app| dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    adjust_dialog::open(h.state_mut(), LEVELS).unwrap();
    h.run_steps(5);
    h
}

fn click(h: &mut Harness<'static, Box<PhotocraftApp>>, pos: Pos2) {
    h.event(Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(4);
}

fn button(h: &Harness<'static, Box<PhotocraftApp>>, label: &str) -> Rect {
    h.get_by_role_and_label(Role::Button, label).rect()
}

/// The painted text that starts with `starts`.
fn caption(h: &Harness<'static, Box<PhotocraftApp>>, starts: &str) -> Option<Rect> {
    h.query_all_by_role(Role::Label).find(|node| node.accesskit_node().value().is_some_and(|text| text.starts_with(starts))).map(|node| node.rect())
}

/// The dialog's automation fields.
fn fields(h: &Harness<'static, Box<PhotocraftApp>>) -> serde_json::Value {
    use craft::ui::dialog::StackDialog as _;
    let id = adjust_dialog::open_value(h.state()).expect("the Levels dialog is open").id;
    adjust_dialog::hosted(h.state(), id).and_then(|dialog| dialog.json_fields()).expect("the dialog lists its fields")
}

#[test]
fn levels_stands_its_buttons_auto_pickers_and_preview_in_a_right_column() {
    let h = open("rgb");
    let editor = h.get_by_role_and_label(Role::SpinButton, "Input white").rect();
    let column = [
        ("OK", button(&h, "OK")),
        ("Cancel", button(&h, "Cancel")),
        ("Auto", button(&h, "Auto")),
        ("Options…", button(&h, "Options…")),
        (PICKERS[0], h.get_by_label(PICKERS[0]).rect()),
        ("Preview", h.get_by_role_and_label(Role::CheckBox, "Preview").rect()),
    ];
    for pair in column.windows(2) {
        let ((above, upper), (below, lower)) = (pair[0], pair[1]);
        assert!(upper.bottom() <= lower.top(), "{above} {upper:?} stands above {below} {lower:?}");
    }
    for (label, rect) in column {
        assert!(rect.left() >= editor.right(), "{label} {rect:?} stands right of the levels fields {editor:?}");
    }
    let pickers = PICKERS.map(|label| h.get_by_label(label).rect());
    assert!(
        pickers.windows(2).all(|pair| pair[0].right() <= pair[1].left() && (pair[0].center().y - pair[1].center().y).abs() < 1.0),
        "the three pickers stand in one row, black, gray, white: {pickers:?}"
    );
    assert!(caption(&h, "Eyedroppers").is_none(), "the column's pickers have no caption");
    assert_eq!(h.query_all_by_role_and_label(Role::Button, "Auto").count(), 1, "Auto left the Channel row");
}

#[test]
fn levels_captions_its_input_and_output_inside_a_group_box_below_channel() {
    let h = open("rgb");
    let channel = h.get_by_role_and_label(Role::ComboBox, "Channel").rect();
    let input = caption(&h, "Input Levels").expect("the Input Levels caption");
    let output = caption(&h, "Output Levels").expect("the Output Levels caption");
    let in_field = h.get_by_role_and_label(Role::SpinButton, "Input black").rect();
    let out_field = h.get_by_role_and_label(Role::SpinButton, "Output black").rect();
    assert!(channel.bottom() <= input.top(), "Channel {channel:?} stands over Input Levels {input:?}");
    assert!(input.bottom() <= in_field.top(), "Input Levels {input:?} stands over the histogram and its fields {in_field:?}");
    assert!(in_field.bottom() <= output.top(), "Output Levels {output:?} stands under the input fields {in_field:?}");
    assert!(output.bottom() <= out_field.top(), "Output Levels {output:?} stands over the output fields {out_field:?}");
    // The group box insets what it holds: the captions start right of the Channel row's start.
    let row = caption(&h, "Channel").expect("the Channel caption");
    assert!(input.left() > row.left() && output.left() > row.left(), "the box insets {input:?} and {output:?} from {row:?}");
}

#[test]
fn the_columns_auto_and_pickers_act_on_the_dialog_under_their_field_names() {
    let mut h = open("rgb");
    let opened = fields(&h);
    for name in ["channel", "picker", "preview", "clipping"] {
        assert!(opened.get(name).is_some(), "the dialog keeps its {name} field: {opened}");
    }
    assert_eq!(opened["picker"], json!(null));
    let before = adjust_dialog::open_params(h.state()).unwrap();

    let auto = button(&h, "Auto").center();
    click(&mut h, auto);
    let after = adjust_dialog::open_params(h.state()).expect("Auto keeps the dialog open");
    assert_ne!(after, before, "Auto set the levels from the histogram");
    let names = |fields: &serde_json::Value| fields.as_object().map(|map| map.keys().cloned().collect::<Vec<_>>());
    assert_eq!(names(&fields(&h)), names(&opened), "Auto adds and drops no field");

    let black = h.get_by_label(PICKERS[0]).rect().center();
    click(&mut h, black);
    assert_eq!(fields(&h)["picker"], json!("black"), "the column's picker arms the dialog's picker");
    click(&mut h, black);
    assert_eq!(fields(&h)["picker"], json!(null), "a second click disarms it");
}

#[test]
fn a_gray_document_has_no_neutral_gray_point_in_the_column() {
    let h = open("grayscale");
    let disabled = |label: &str| h.get_by_label(label).accesskit_node().is_disabled();
    assert!(disabled(PICKERS[1]), "a gray document has no Neutral Gray point");
    assert!(!disabled(PICKERS[0]) && !disabled(PICKERS[2]), "its black and white points still set");
}
