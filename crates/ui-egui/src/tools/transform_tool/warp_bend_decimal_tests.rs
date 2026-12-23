//! #27830: Bend, H and V in the Warp options bar keep and show one decimal, and the committed layer follows the typed
//! value. Driven through the window: the style is picked, the number typed and the check mark clicked.

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::PhotocraftApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The window over a 1000 × 700 document with an opaque 400 × 300 layer at (200, 150), Warp open on it at style Arc.
fn arc() -> H {
    let mut h = Harness::builder().with_size(egui::vec2(2400.0, 1000.0)).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 1000, "height": 700})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        app.run("select.rect", json!({"x": 200, "y": 150, "width": 400, "height": 300})).unwrap();
        app.run("edit.fill", json!({"color": "#c03020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
    h.run_steps(4);
    h.get_by_role_and_label(Role::ComboBox, "Warp").click();
    h.run_steps(3);
    h.get_by_label("Arc").click();
    h.run_steps(4);
    h
}

/// `number`, written with a point, in the decimal mark the bar's fields read: the system region's.
fn local(h: &H, number: &str) -> String {
    let mark = craft::ui::runtime::env::Env::of_root(&h.ctx).units().reader(None).decimal_separator();
    number.replace('.', &mark.to_string())
}

/// Whether the field `label` shows `number`, its unit aside.
fn shows(h: &H, label: &str, number: &str) -> bool {
    let text = field(h, label).accesskit_node().value().unwrap_or_default().to_string();
    text.trim_end_matches('%').trim() == local(h, number)
}

fn field<'a>(h: &'a H, label: &str) -> egui_kittest::Node<'a> {
    let named = |n: &egui_kittest::Node<'_>| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == label);
    h.query_all_by_role(Role::SpinButton).find(named).unwrap_or_else(|| panic!("a {label} field"))
}

/// Types `number` into Bend and presses Enter, then clicks the check mark: the committed layer's bounds.
fn commit_bend(h: &mut H, number: &str) -> photocraft_geom::Rect {
    field(h, "Bend").click();
    h.run_steps(1);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    let text = local(h, number);
    h.event(egui::Event::Text(text));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
    let shown = format!("{:.1}", number.parse::<f64>().unwrap());
    assert!(shows(h, "Bend", &shown), "Bend shows {shown} after typing {number}: {:?}", field(h, "Bend").accesskit_node().value());
    let bend = h.state().ui.transform.as_ref().and_then(|t| t.session.warp()).expect("still warping").warp.bend;
    assert_eq!(format!("{bend}"), shown.trim_end_matches(".0"), "the warp holds the number the field shows");
    h.get_by_role_and_label(Role::Button, "Commit warp").click();
    h.run_steps(4);
    assert!(h.state().ui.transform.is_none(), "the check mark ends the session");
    let st = h.state().session.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().content_bounds()
}

#[test]
fn a_preset_style_opens_with_one_decimal_in_every_field() {
    let h = arc();
    for (label, number) in [("Bend", "50.0"), ("Horizontal distortion", "0.0"), ("Vertical distortion", "0.0")] {
        assert!(shows(&h, label, number), "{label} reads {number}: {:?}", field(&h, label).accesskit_node().value());
    }
}

#[test]
fn a_typed_decimal_is_shown_and_the_committed_layer_follows_it() {
    // The reference application's bounds for Bend 12.345 on this document.
    let b = commit_bend(&mut arc(), "12.345");
    for (got, want) in [(b.x0, 142), (b.y0, 130), (b.x1, 658), (b.y1, 450)] {
        assert!((got - want).abs() <= 1, "Bend 12.345 covers 142,130-658,450: {b:?}");
    }
    let back = commit_bend(&mut arc(), "-20.5");
    assert!(back.y1 > b.y1 && back.y0 >= 150 - 1, "a negative Bend arches down: {back:?}");
}
