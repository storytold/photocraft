//! The Curves Input and Output in a 16-bit document's own levels (#4657): Image › Adjustments › Curves and a Curves
//! layer's Properties show and take 0..=32768 over the curve's 0..=255 in a 16-bit document, and keep 0..=255 in 8-bit
//! and 32-bit documents. The scaling itself is the framework's (`CurvesPanel::field_levels`, craft-libs
//! `curve_field_levels`); these check that PhotoCraft turns it on for 16-bit documents only, in both places.

use egui::{Key, Modifiers, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use photocraft_doc::LayerContent;

use crate::PhotocraftApp;

/// The top of a 16-bit document's values.
const DEEP: f64 = 32768.0;

/// The whole app over one `depth`-bit RGB document; `curves_layer` gives it a Curves adjustment layer with points at
/// 0, 64 and 255, shown in Properties.
fn app(depth: u32, curves_layer: bool) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 96, "height": 64, "mode": "rgb", "depth": depth})).unwrap();
        if curves_layer {
            s.execute("layer.newAdjustmentLayer.curves", json!({"points": [[0, 0], [64, 64], [255, 255]]})).unwrap();
        }
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), s, crate::Services::default());
        // Room for the whole Curves editor in Properties without scrolling.
        crate::panel_docking::apply(&mut app, vec![craft::behavior::dock::Action::resize_group("properties".to_owned(), Some(560.0))]).unwrap();
        app
    });
    let ctx = h.ctx.clone();
    let (request, _) = crate::control::ControlRequest::new("ui.set", json!({"dock": {"collapsed": ["color"]}}));
    crate::control::handle(h.state_mut(), &ctx, &request);
    h.run_steps(8);
    h
}

/// Clicks the graph's point `name` ("Point 2 of 3"), which selects it.
fn click_point(h: &mut Harness<'_, Box<PhotocraftApp>>, name: &str) {
    let at = h.get_by_label(name).rect().center();
    h.hover_at(at);
    h.run_steps(1);
    h.drag_at(at);
    h.run_steps(1);
    h.drop_at(at);
    h.run_steps(3);
}

/// The number the enabled field `label` shows, whatever digit groups it carries.
fn field(h: &Harness<'_, Box<PhotocraftApp>>, label: &str) -> f64 {
    let text = h
        .query_by_label(label)
        .filter(|n| !n.accesskit_node().is_disabled())
        .and_then(|n| n.accesskit_node().value())
        .unwrap_or_else(|| panic!("the {label} field"));
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    digits.parse().unwrap_or_else(|_| panic!("a number in {text:?}"))
}

/// The Curves dialog over points at 0, 64 and 255, with the middle point selected.
fn dialog_with_middle_selected(depth: u32) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = app(depth, false);
    let points = json!({"points": [[0, 0], [64, 64], [255, 255]]});
    crate::dialogs::adjust_dialog::open_with_params(h.state_mut(), "image.adjustments.curves", &points).expect("the Curves dialog opens");
    h.run_steps(4);
    click_point(&mut h, "Point 2 of 3");
    h
}

/// Image › Adjustments › Curves: level 64 reads 64 in an 8-bit and a 32-bit document, and 64 / 255 of 32768 in a
/// 16-bit one.
#[test]
fn the_dialog_reads_the_fields_in_16_bit_values_only_in_a_16_bit_document() {
    for depth in [8, 32] {
        let h = dialog_with_middle_selected(depth);
        for label in ["Input", "Output"] {
            assert_eq!(field(&h, label), 64.0, "{depth}-bit {label} reads the level");
        }
    }
    let h = dialog_with_middle_selected(16);
    for label in ["Input", "Output"] {
        let shown = field(&h, label);
        assert!((shown - 64.0 * DEEP / 255.0).abs() <= 0.5, "16-bit {label}: level 64 reads {shown}");
    }
}

/// The dialog follows the document's depth while it is open: a depth change from the control channel or automation,
/// with the target layer unchanged, switches the fields' scale without reopening the dialog.
#[test]
fn the_dialog_follows_a_depth_change_while_it_is_open() {
    let mut h = dialog_with_middle_selected(8);
    assert_eq!(field(&h, "Input"), 64.0, "8-bit Input reads the level");
    h.state_mut().session.execute("image.mode.bits16", json!({})).expect("the document turns 16-bit");
    h.run_steps(4);
    let shown = field(&h, "Input");
    assert!((shown - 64.0 * DEEP / 255.0).abs() <= 0.5, "after the move to 16-bit, level 64 reads {shown}");
}

/// A Curves layer's Properties in a 16-bit document: the field reads 16-bit values, and a typed 16-bit value moves the
/// layer's point to the nearest level of its curve.
#[test]
fn properties_read_and_take_16_bit_values_in_a_16_bit_document() {
    let mut h = app(16, true);
    click_point(&mut h, "Point 2 of 3");
    let shown = field(&h, "Input");
    assert!((shown - 64.0 * DEEP / 255.0).abs() <= 0.5, "Properties Input: level 64 reads {shown}");

    let input = h.get_by_label("Input").rect().center();
    h.hover_at(input);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: input, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("24576".into()));
    h.run_steps(2);
    h.key_press(Key::Tab);
    h.run_steps(6);

    let st = h.state().session.active().unwrap();
    let params = match st.active_layer.and_then(|id| st.doc.layer(id)).map(|l| &l.content) {
        Some(LayerContent::Adjustment(adj)) => photocraft_engine::adjust_params::to_params(adj),
        other => panic!("the Curves layer, not {other:?}"),
    };
    let middle = params["points"][1][0].as_f64().unwrap_or_else(|| panic!("a middle point in {params}"));
    assert!((middle - 24576.0 * 255.0 / DEEP).abs() <= 0.5, "Input 24576 is three quarters of the way: {middle} in {params}");
}
