//! #27648: the Color panel's K row reads a colour through the gray profile that counts: a tagged Grayscale document's
//! own profile; with no document, and in CMYK and Lab documents, the Gray working space. An RGB document (and an
//! untagged Grayscale document, not measured) keeps the weighted sum. A typed K goes back through the same profile.

use craft::color_ui::ui::ColorPanelMode;
use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

/// An app with working gray `working`, one document from `doc` (`file.new` params over 40 x 30 px, white) if any, and
/// the panel on Grayscale Slider.
fn app(working: &str, doc: Option<serde_json::Value>) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("edit.colorSettings", json!({"workingGray": working})).unwrap();
    if let Some(mut params) = doc {
        params["width"] = json!(40);
        params["height"] = json!(30);
        params["background"] = json!("white");
        app.run("file.new", params).unwrap();
    }
    app.ui.color_panel.panel.mode = ColorPanelMode::GrayscaleSlider;
    app
}

fn gray_doc(profile: &str) -> Option<serde_json::Value> {
    Some(json!({"mode": "grayscale", "profile": profile}))
}

/// The Color tab for `app` in a 300 x 200 pt group.
fn color_tab(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(vec2(300.0, 200.0)).with_step_dt(1.0 / 60.0).build_ui_state(
        |ui, app: &mut Box<PhotocraftApp>| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::color::panel(app, ui);
            }
        },
        app,
    );
    crate::PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::studio());
    h.run_steps(3);
    h
}

/// The K the panel shows for foreground `rgb`: the accessible value of the K row ("Gray").
fn k_of(h: &mut Harness<'_, Box<PhotocraftApp>>, rgb: [u8; 3]) -> f64 {
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    h.state_mut().session.tools.foreground = [r, g, b, 1.0];
    h.run_steps(3);
    h.query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l == "Gray"))
        .expect("the K row")
        .accesskit_node()
        .numeric_value()
        .expect("the K value")
}

fn assert_k(h: &mut Harness<'_, Box<PhotocraftApp>>, rgb: [u8; 3], want: f64, what: &str) {
    let k = k_of(h, rgb);
    assert!((k - want).abs() <= 1.0, "{what}: {rgb:?} reads K {k}, want {want} (within 1)");
}

/// The measured table: foreground, K in an RGB document, K in a Grayscale document tagged Dot Gain 20 %.
const TABLE: [([u8; 3], f64, f64); 10] = [
    ([255, 0, 0], 70.0, 58.0),
    ([0, 255, 0], 41.0, 17.0),
    ([0, 0, 255], 89.0, 80.0),
    ([255, 255, 0], 11.0, 4.0),
    ([220, 30, 30], 66.0, 64.0),
    ([200, 200, 200], 22.0, 27.0),
    ([128, 128, 128], 50.0, 59.0),
    ([64, 64, 64], 75.0, 82.0),
    ([255, 255, 255], 0.0, 0.0),
    ([0, 0, 0], 100.0, 100.0),
];

#[test]
fn k_in_a_dot_gain_20_grayscale_document_matches_the_table() {
    let mut h = color_tab(app("gray-gamma-2.2", gray_doc("dot-gain-20-compat")));
    for (rgb, _, want) in TABLE {
        assert_k(&mut h, rgb, want, "Dot Gain 20 % document");
    }
}

#[test]
fn a_gamma_22_grayscale_document_reads_red_as_50_with_either_working_gray() {
    for working in ["gray-gamma-2.2", "dot-gain-20-compat"] {
        let mut h = color_tab(app(working, gray_doc("gray-gamma-2.2")));
        assert_k(&mut h, [255, 0, 0], 50.0, &format!("Gray Gamma 2.2 document, working {working}"));
    }
}

#[test]
fn without_a_document_k_follows_the_working_gray() {
    let mut h = color_tab(app("dot-gain-20-compat", None));
    assert_k(&mut h, [255, 0, 0], 58.0, "no document, Dot Gain 20 %");
    h.state_mut().run("edit.colorSettings", json!({"workingGray": "gray-gamma-2.2"})).unwrap();
    h.run_steps(3);
    assert_k(&mut h, [255, 0, 0], 50.0, "no document, then Gray Gamma 2.2");
    h.state_mut().run("edit.colorSettings", json!({"workingGray": "dot-gain-20-compat"})).unwrap();
    h.run_steps(3);
    assert_k(&mut h, [255, 0, 0], 58.0, "no document, back to Dot Gain 20 %");
}

#[test]
fn cmyk_and_lab_documents_read_red_as_58() {
    for mode in ["cmyk", "lab"] {
        let mut h = color_tab(app("dot-gain-20-compat", Some(json!({"mode": mode}))));
        assert_k(&mut h, [255, 0, 0], 58.0, mode);
    }
    // A colour that keeps the inks it was typed with in CMYK Sliders reads the same K.
    let mut app = app("dot-gain-20-compat", Some(json!({"mode": "cmyk"})));
    app.run("tools.setColors", json!({"foreground": [1.0, 0.0, 0.0], "foregroundCmyk": [0.0, 1.0, 1.0, 0.0]})).unwrap();
    assert!(app.session.tools.picked_role_cmyk(0).is_some(), "the foreground keeps its inks");
    let h = color_tab(app);
    let k = h
        .query_all_by_role(Role::Slider)
        .find(|n| n.accesskit_node().label().is_some_and(|l| l == "Gray"))
        .and_then(|n| n.accesskit_node().numeric_value())
        .expect("the K value");
    assert!((k - 58.0).abs() <= 1.0, "CMYK document, red with inks: K {k}, want 58");
}

/// Pins behaviour the change must keep: an RGB document reads the weighted sum.
#[test]
fn an_rgb_document_keeps_the_weighted_sum() {
    let mut h = color_tab(app("dot-gain-20-compat", Some(json!({"mode": "rgb"}))));
    for (rgb, want, _) in TABLE {
        assert_k(&mut h, rgb, want, "RGB document");
    }
}

/// Pins behaviour the change must keep: an untagged Grayscale document was not measured and keeps the weighted sum.
#[test]
fn an_untagged_grayscale_document_keeps_the_weighted_sum() {
    let mut h = color_tab(app("dot-gain-20-compat", gray_doc("none")));
    let doc = &h.state().session.active().unwrap().doc;
    assert!(photocraft_engine::color_cmds::embedded_profile(doc).is_none(), "an untagged document");
    assert_k(&mut h, [255, 0, 0], 70.0, "untagged Grayscale document");
}

#[test]
fn white_and_black_read_0_and_100_everywhere() {
    let cases = [
        ("Dot Gain 20 % document", app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"))),
        ("Gray Gamma 2.2 document", app("dot-gain-20-compat", gray_doc("gray-gamma-2.2"))),
        ("no document", app("dot-gain-20-compat", None)),
        ("no document, Gray Gamma 2.2", app("gray-gamma-2.2", None)),
        ("CMYK document", app("dot-gain-20-compat", Some(json!({"mode": "cmyk"})))),
        ("Lab document", app("dot-gain-20-compat", Some(json!({"mode": "lab"})))),
        ("RGB document", app("dot-gain-20-compat", Some(json!({"mode": "rgb"})))),
    ];
    for (name, app) in cases {
        let mut h = color_tab(app);
        assert!(k_of(&mut h, [255, 255, 255]).abs() < 0.5, "{name}: white reads 0");
        assert!((k_of(&mut h, [0, 0, 0]) - 100.0).abs() < 0.5, "{name}: black reads 100");
    }
}

/// Types `text` into the K field and commits it with Enter.
fn type_k(h: &mut Harness<'_, Box<PhotocraftApp>>, text: &str) {
    h.query_all_by_role(Role::SpinButton).next().expect("the K field").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
}

/// The K field's accessible value.
fn k_field(h: &Harness<'_, Box<PhotocraftApp>>) -> f64 {
    h.query_all_by_role(Role::SpinButton).next().expect("the K field").accesskit_node().numeric_value().expect("the K field's value")
}

fn foreground_bytes(h: &Harness<'_, Box<PhotocraftApp>>) -> [u8; 3] {
    let [r, g, b, _] = h.state().session.tools.foreground;
    [r, g, b].map(|v| (v * 255.0).round() as u8)
}

#[test]
fn a_typed_k_stays_and_gives_the_documents_grey() {
    // (document, K 50's foreground)
    let cases = [
        ("Dot Gain 20 % document", gray_doc("dot-gain-20-compat"), 149),
        ("Gray Gamma 2.2 document", gray_doc("gray-gamma-2.2"), 129),
        ("RGB document", Some(json!({"mode": "rgb"})), 128),
    ];
    for (name, doc, grey) in cases {
        let mut h = color_tab(app("dot-gain-20-compat", doc));
        type_k(&mut h, "50");
        assert_eq!(foreground_bytes(&h), [grey; 3], "{name}: K 50's grey");
        assert!((k_field(&h) - 50.0).abs() < 0.5, "{name}: the field still reads 50, got {}", k_field(&h));
        for typed in [0u8, 1, 37, 99, 100] {
            type_k(&mut h, &typed.to_string());
            let k = k_field(&h);
            assert!((k - f64::from(typed)).abs() < 0.5, "{name}: typed {typed}, the field reads {k}");
        }
    }
}

/// Pins behaviour the change must keep: a K edit given up with Escape in the field leaves a stored colour that is no grey
/// as it was. (A slider drag has no Escape.)
#[test]
fn escape_on_a_k_edit_keeps_the_stored_colour() {
    let red = [0.9, 0.1, 0.1, 1.0];
    let mut h = color_tab(app("dot-gain-20-compat", gray_doc("dot-gain-20-compat")));
    h.state_mut().session.tools.foreground = red;
    h.run_steps(3);

    h.query_all_by_role(Role::SpinButton).next().expect("the K field").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text("30".into()));
    h.run_steps(1);
    let field = h.query_all_by_role(Role::SpinButton).next().expect("the K field");
    assert!(
        field.accesskit_node().value().is_some_and(|v| v.contains("30")) || field.accesskit_node().numeric_value() == Some(30.0),
        "the typed 30 is in the field"
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let [r, g, _, _] = h.state().session.tools.foreground;
    assert!(r - g > 0.5, "the field: still red, no grey");
}

/// Not measured, so as today: Quick Mask (its row active) in a Grayscale or a CMYK document, a targeted layer mask, a
/// 32-bit Grayscale document and a CMYK document under another working gray read the weighted sum.
#[test]
fn unmeasured_cases_keep_the_weighted_sum() {
    for (what, doc) in [("Quick Mask, Grayscale", gray_doc("dot-gain-20-compat")), ("Quick Mask, CMYK", Some(json!({"mode": "cmyk"})))] {
        let mut app = app("dot-gain-20-compat", doc);
        app.run(crate::panels::toolbar::QUICK_MASK, json!({})).unwrap();
        assert!(app.session.tools.quick_mask_on, "{what}: Quick Mask is on");
        let mut h = color_tab(app);
        assert_k(&mut h, [255, 0, 0], 70.0, what);
    }
    let mut masked = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    masked.run("layer.new.layer", json!({})).unwrap();
    masked.run("layer.layerMask.revealAll", json!({})).unwrap();
    masked.ui.mask_target = true;
    assert!(masked.layer_mask_targeted());
    assert_k(&mut color_tab(masked), [255, 0, 0], 70.0, "layer mask, Grayscale");
    let mut filtered = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    filtered.run("layer.newFillLayer.solidColor", json!({"color": "#ff0000"})).unwrap();
    filtered.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    filtered.run("filter.blur.gaussianBlur", json!({"radius": 2})).unwrap();
    let ctx = filtered.ctx().clone();
    crate::menus::invoke(&mut filtered, &ctx, "layer.smartFilter.deleteFilterMask", json!({})).unwrap();
    crate::menus::invoke(&mut filtered, &ctx, "layer.smartFilter.addFilterMask", json!({})).unwrap();
    assert!(filtered.filter_mask_targeted());
    assert_k(&mut color_tab(filtered), [255, 0, 0], 70.0, "filter mask, Grayscale");
    let mut h = color_tab(app("dot-gain-20-compat", Some(json!({"mode": "grayscale", "profile": "dot-gain-20-compat", "depth": 32}))));
    assert_k(&mut h, [255, 0, 0], 70.0, "32-bit Grayscale");
    let mut h = color_tab(app("gray-gamma-2.2", Some(json!({"mode": "cmyk"}))));
    assert_k(&mut h, [255, 0, 0], 70.0, "CMYK under Gray Gamma 2.2");
}

/// What is only selected is no target: an adjustment layer with its mask, and a hidden colour channel, leave the
/// measured K of a Grayscale document.
#[test]
fn a_selected_adjustment_layer_is_not_a_mask_target() {
    let mut app = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    app.run("layer.newAdjustmentLayer.levels", json!({})).unwrap();
    // A new adjustment layer makes its mask the target; clicking its layer row later names none.
    app.ui.mask_target = false;
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Composite;
    assert!(app.layer_mask_targeted(), "the fallback alone counts it as targeted");
    assert!(!app.layer_mask_targeted_explicitly());
    assert_k(&mut color_tab(app), [255, 0, 0], 58.0, "adjustment layer selected");
}

/// A spot channel, and a layer mask targeted while Quick Mask is on beside it, were not measured either.
#[test]
fn a_spot_channel_and_a_layer_mask_beside_quick_mask_keep_the_weighted_sum() {
    let mut spot = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    spot.run("channel.newSpot", json!({"color": "#ff00ff", "solidity": 100})).unwrap();
    assert_k(&mut color_tab(spot), [255, 0, 0], 70.0, "spot channel targeted");

    let mut masked = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    masked.run("layer.new.layer", json!({})).unwrap();
    masked.run("layer.layerMask.revealAll", json!({})).unwrap();
    masked.run(crate::panels::toolbar::QUICK_MASK, json!({})).unwrap();
    masked.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::LayerMask;
    assert_k(&mut color_tab(masked), [255, 0, 0], 70.0, "layer mask targeted with Quick Mask on");
}

/// With Quick Mask on but the composite clicked, the image is what paints: the measured K.
#[test]
fn quick_mask_on_with_the_composite_targeted_reads_the_documents_k() {
    let mut app = app("dot-gain-20-compat", gray_doc("dot-gain-20-compat"));
    app.run(crate::panels::toolbar::QUICK_MASK, json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.quick_mask_inactive = true;
    assert_k(&mut color_tab(app), [255, 0, 0], 58.0, "Quick Mask on, composite targeted");
}
