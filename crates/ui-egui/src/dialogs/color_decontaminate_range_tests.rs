//! #30540: Color Decontaminate's Amount takes whole numbers from 1 to 100. A typed value outside opens one alert that
//! names 1% to 100% and is titled "Color Decontaminate". The command and its parameter list agree with the lower limit.
//! Other dialogs keep their alert's title.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::Session;
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::PhotocraftApp;

const DECONTAMINATE: &str = "layer.matting.colorDecontaminate";

type H = Harness<'static, Box<PhotocraftApp>>;

/// A normal layer with an enabled layer mask (the command is refused without one, #27198).
fn dialog(command: &str) -> H {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.use_en_us_number_region_in_raw_ui();
    app.run("file.new", json!({"width": 16, "height": 16})).unwrap();
    app.run("layer.new.layerFromBackground", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    super::filter_dialog::open(&mut app, command).unwrap();
    let mut h = Harness::builder()
        .with_context(app.ctx().clone())
        .with_size(egui::vec2(1200.0, 900.0))
        .with_step_dt(1.0 / 60.0)
        .build_ui_state(|ui, app: &mut Box<PhotocraftApp>| crate::dialogs::run(app, ui), app);
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn messages(h: &H) -> Vec<String> {
    h.state().framework.dialogs.open_dialogs().iter().filter_map(|d| d.fields.as_ref()?.get("message")?.as_str().map(str::to_owned)).collect()
}

/// Types `text` into the field called `label` and leaves it with Tab.
fn type_into(h: &mut H, label: &str, text: &str) {
    h.get_by_role_and_label(Role::SpinButton, label).click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Tab);
    h.run_steps(4);
}

fn held(h: &H, label: &str) -> Option<f64> {
    h.get_by_role_and_label(Role::SpinButton, label).accesskit_node().numeric_value()
}

#[test]
fn a_typed_amount_below_1_ends_at_1_with_one_alert_titled_color_decontaminate() {
    for typed in ["0", "-5"] {
        let mut h = dialog(DECONTAMINATE);
        type_into(&mut h, "Amount", typed);
        assert_eq!(messages(&h), ["An integer between 1% and 100% is required. Closest value inserted."], "typed {typed}");
        h.get_by_role_and_label(Role::AlertDialog, "Color Decontaminate");
        assert_eq!(held(&h, "Amount"), Some(1.0), "typed {typed}");
    }
}

#[test]
fn a_typed_amount_above_100_ends_at_100_with_one_alert_titled_color_decontaminate() {
    for typed in ["101", "150", "1000"] {
        let mut h = dialog(DECONTAMINATE);
        type_into(&mut h, "Amount", typed);
        assert_eq!(messages(&h), ["An integer between 1% and 100% is required. Closest value inserted."], "typed {typed}");
        h.get_by_role_and_label(Role::AlertDialog, "Color Decontaminate");
        assert_eq!(held(&h, "Amount"), Some(100.0), "typed {typed}");
    }
}

#[test]
fn an_amount_inside_the_range_opens_no_alert() {
    for typed in ["1", "37", "100"] {
        let mut h = dialog(DECONTAMINATE);
        type_into(&mut h, "Amount", typed);
        assert!(messages(&h).is_empty(), "typed {typed}");
        assert_eq!(held(&h, "Amount"), Some(typed.parse().unwrap()), "typed {typed}");
    }
}

#[test]
fn the_slider_goes_from_1_to_100() {
    let h = dialog(DECONTAMINATE);
    let node = h.get_by_role_and_label(Role::SpinButton, "Amount");
    assert_eq!(node.accesskit_node().min_numeric_value(), Some(1.0));
    assert_eq!(node.accesskit_node().max_numeric_value(), Some(100.0));
}

#[test]
fn another_dialogs_range_alert_keeps_its_title() {
    // Defringe's Width has its own range alert from the shared form, titled "PhotoCraft" as before.
    let mut h = dialog("layer.matting.defringe");
    type_into(&mut h, "Width", "500");
    assert_eq!(messages(&h).len(), 1, "one alert");
    h.get_by_role_and_label(Role::AlertDialog, "PhotoCraft");
}

#[test]
fn the_parameter_list_gives_1_to_100() {
    let spec = photocraft_engine::commands::find(DECONTAMINATE).unwrap();
    assert!(spec.params.contains(r#""amount":1..100=50"#), "{}", spec.params);
}

/// A layer of red, green and blue bars cut out with a feathered layer mask, so the Amount changes the result.
fn masked_bars(depth: u32) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 64, "height": 64, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("bars", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (x, rgb) in [(0, [1.0, 0.0, 0.0]), (22, [0.0, 1.0, 0.0]), (44, [0.0, 0.0, 1.0])] {
            let px = photocraft_raster::from_rgba(&surf.format(), [rgb[0], rgb[1], rgb[2], 1.0]);
            surf.fill_rect(photocraft_geom::Rect::new(x, 0, 64, 64), &px);
        }
        Ok(())
    })
    .unwrap();
    s.execute("select.rect", json!({"x": 18, "y": 12, "width": 28, "height": 40})).unwrap();
    s.execute("select.modify.feather", json!({"radius": 4})).unwrap();
    s.execute("layer.layerMask.revealSelection", json!({})).unwrap();
    s
}

fn decontaminated(depth: u32, params: Value) -> Surface {
    let mut s = masked_bars(depth);
    s.execute(DECONTAMINATE, params).unwrap();
    let st = s.active().unwrap();
    st.active_layer.and_then(|id| st.doc.layer(id)).unwrap().surface().unwrap().clone()
}

#[test]
fn the_command_treats_an_amount_below_1_as_1_and_above_100_as_100() {
    for depth in [8, 16] {
        let one = decontaminated(depth, json!({"amount": 1}));
        assert!(one != decontaminated(depth, json!({"amount": 100})), "{depth} bit: Amount 1 differs from Amount 100");
        for low in [0.0, -5.0, 0.5, -1e300] {
            assert!(one == decontaminated(depth, json!({"amount": low})), "{depth} bit: Amount {low} acts as 1");
        }
        let hundred = decontaminated(depth, json!({"amount": 100}));
        for high in [101.0, 150.0, 1e300] {
            assert!(hundred == decontaminated(depth, json!({"amount": high})), "{depth} bit: Amount {high} acts as 100");
        }
    }
}

#[test]
fn the_command_does_not_panic_on_non_numeric_or_non_finite_amounts() {
    for amount in [json!("x"), json!(null), json!(true), json!([1]), json!({})] {
        let mut s = masked_bars(8);
        // Anything the command refuses is an error, not a panic; one it takes runs as the default.
        let _ = s.execute(DECONTAMINATE, json!({"amount": amount}));
    }
}
