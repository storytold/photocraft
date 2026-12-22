//! #27603: the angle of the Clone Source panel runs from -360 to 360 degrees with one decimal and stops at the ends;
//! `cloneSource.set` stops there too and keeps finer angles.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::kittest::{NodeT, Queryable};
use egui_kittest::{Harness, Node};
use photocraft_engine::presets::PresetsExt;
use serde_json::json;

use crate::PhotocraftApp;
use crate::app::framework::BuildApp;

type H = Harness<'static, Box<PhotocraftApp>>;

/// The Clone Source panel over a document.
fn panel() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    let mut h = Harness::builder().with_size(vec2(400.0, 700.0)).build_app(
        |ui, app: &mut PhotocraftApp| {
            if ui.ctx().fonts(|f| f.families().contains(&egui::FontFamily::Name("medium".into()))) {
                crate::panels::preset_panels::clone_source_panel(app, ui);
            }
        },
        app,
    );
    PhotocraftApp::setup_context(&h.ctx, crate::theme::AppTheme::pro());
    h.run_steps(4);
    h
}

fn angle_field(h: &H) -> Node<'_> {
    h.query_all_by_role(Role::SpinButton).find(|n| n.accesskit_node().label().is_some_and(|l| l.trim_end_matches(':') == "A")).expect("the angle field")
}

/// `text` typed over the angle, then Enter.
fn type_angle(h: &mut H, text: &str) {
    angle_field(h).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_steps(1);
    h.event(egui::Event::Text(text.into()));
    h.run_steps(1);
    h.key_press(egui::Key::Enter);
    h.run_steps(4);
}

fn stored(h: &H) -> f64 {
    h.state().session.presets().clone.active().rotation
}

/// The number the angle field shows, as text.
fn shown(h: &H) -> String {
    angle_field(h).accesskit_node().value().unwrap_or_default().trim_end_matches(['°', ' ']).to_owned()
}

#[test]
fn typed_angles_up_to_a_full_turn_are_kept() {
    let mut h = panel();
    for (typed, kept) in [("200", 200.0), ("180", 180.0), ("-180", -180.0), ("-270", -270.0), ("360", 360.0)] {
        type_angle(&mut h, typed);
        assert_eq!(stored(&h), kept, "{typed}");
    }
}

#[test]
fn typed_angles_past_a_full_turn_stop_at_the_ends() {
    let mut h = panel();
    for (typed, kept) in [("400", 360.0), ("-400", -360.0), ("720", 360.0)] {
        type_angle(&mut h, typed);
        assert_eq!(stored(&h), kept, "{typed}");
    }
}

#[test]
fn a_typed_angle_is_kept_and_shown_with_one_decimal() {
    let mut h = panel();
    assert_eq!(shown(&h), "0.0");
    type_angle(&mut h, "12.34");
    assert_eq!((stored(&h), shown(&h).as_str()), (12.3, "12.3"));
}

#[test]
fn the_command_stops_at_the_ends_and_keeps_finer_angles() {
    let mut s = photocraft_engine::session();
    for (sent, kept) in [(400.0, 360.0), (270.0, 270.0), (180.0, 180.0), (-720.0, -360.0), (0.25, 0.25)] {
        let reply = s.execute("cloneSource.set", json!({"rotation": sent})).unwrap();
        assert_eq!(reply["rotation"], json!(kept), "{sent}");
        assert_eq!(s.presets().clone.active().rotation, kept, "{sent}");
    }
}

/// A stroke that names its own rotation is not held to the panel's range: 450 degrees turn like 90.
#[test]
fn a_rotation_given_to_the_stroke_is_not_limited() {
    let pixels = |rotation: f64| {
        let mut s = photocraft_engine::session();
        s.execute("file.new", json!({"width": 64, "height": 64})).unwrap();
        s.execute("select.rect", json!({"x": 40, "y": 30, "width": 6, "height": 3})).unwrap();
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        s.execute("select.deselect", json!({})).unwrap();
        let stroke = json!({"points": [[32, 32]], "source": [32, 32], "rotation": rotation, "size": 40, "hardness": 100});
        s.execute("paint.cloneStamp", stroke).unwrap();
        let st = s.active().unwrap();
        let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        (12..52).flat_map(|y| (12..52).map(move |x| (x, y))).map(|(x, y)| (surface.rgba(x, y)[1] * 255.0).round() as u8).collect::<Vec<_>>()
    };
    assert_eq!(pixels(450.0), pixels(90.0));
    assert_ne!(pixels(450.0), pixels(360.0));
}
