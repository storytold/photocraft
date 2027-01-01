use super::*;
use egui::accesskit::Role;
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};

type Panel = Harness<'static, Box<PhotocraftApp>>;

fn selected(h: &Panel, name: &str) -> Option<bool> {
    h.query_all_by_role(Role::ListItem)
        .find(|node| node.accesskit_node().label().is_some_and(|label| label.starts_with(name)))
        .unwrap_or_else(|| panic!("missing track {name}"))
        .accesskit_node()
        .is_selected()
}

#[test]
fn tracks_select_layers_and_report_the_layers_selection() {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    for name in ["Red", "Green", "Blue"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    app.run("timeline.create", json!({"duration": 150})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 500.0)).build_ui_state(|ui, app| body(app, ui), app);
    h.run_steps(3);
    let before = h.state().session.active().unwrap().history.past_len();
    let label = |name: &str| format!("{name}: clip from frame 1 to 150");
    let red = h.get_by_label(&label("Red")).rect();
    let pos = egui::pos2(red.left() + 10.0, red.center().y);
    h.hover_at(pos);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE });
        h.run_steps(1);
    }
    h.run_steps(3);
    assert_eq!(selected(&h, "Red:"), Some(true), "the track name selects Red");
    assert_eq!(selected(&h, "Blue:"), Some(false));
    h.get_by_label(&label("Blue")).click();
    h.run_steps(3);
    assert_eq!(selected(&h, "Blue:"), Some(true), "the clip selects Blue");
    h.get_by_label(&label("Green")).focus();
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(selected(&h, "Green:"), Some(true), "Enter selects the focused track");
    h.state_mut().run("layer.select", json!({"layer": "Red", "mode": "add"})).unwrap();
    h.run_steps(3);
    assert_eq!(selected(&h, "Green:"), Some(true));
    assert_eq!(selected(&h, "Red:"), Some(true));
    assert_eq!(selected(&h, "Blue:"), Some(false));
    assert_eq!(selected(&h, "Audio Track:"), None);
    h.set_size(egui::vec2(640.0, 40.0));
    h.run_steps(3);
    let blue_label = label("Blue");
    let blue = h.get_by_label(&blue_label);
    assert!(blue.rect().top() >= 40.0, "the track is outside the viewport");
    blue.click_accesskit();
    h.run_steps(3);
    assert_eq!(selected(&h, "Blue:"), Some(true), "AccessKit selects a clipped track");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), before);
}

#[test]
fn a_track_click_on_another_layer_targets_the_whole_layer_again() {
    use photocraft_engine::channel_cmds::ChannelTarget;
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 32, "background": "white"})).unwrap();
    for name in ["Red", "Green"] {
        app.run("layer.new.layer", json!({"name": name})).unwrap();
    }
    app.run("timeline.create", json!({"duration": 150})).unwrap();
    app.run("channel.target", json!({"colors": [0]})).unwrap();
    let mut h = Harness::builder().with_context(app.ctx().clone()).with_size(egui::vec2(1000.0, 500.0)).build_ui_state(|ui, app| body(app, ui), app);
    h.run_steps(3);
    let target = |h: &Panel| h.state().session.active().unwrap().channel_view.target;
    assert_eq!(target(&h), ChannelTarget::Color(0));
    h.get_by_label("Green: clip from frame 1 to 150").click();
    h.run_steps(3);
    assert_eq!(target(&h), ChannelTarget::Color(0), "the active layer again keeps its colour channel");
    h.get_by_label("Red: clip from frame 1 to 150").click();
    h.run_steps(3);
    assert_eq!(target(&h), ChannelTarget::Composite, "another layer takes the whole layer");
}

#[test]
fn the_selected_tracks_name_reads_on_its_fill_in_every_theme() {
    use craft::theme::{Rgba, contrast_ratio};
    for theme in crate::theme::AppTheme::all() {
        let t = theme.tokens();
        let ink = Rgba::from(selected_name_color(&t));
        for surface in [t.chrome, t.dock, t.card] {
            let ratio = contrast_ratio(ink, Rgba::from(surface.blend(t.accent_soft)));
            assert!(ratio >= 4.5, "{theme:?}: the selected name has {ratio:.2}:1 over {surface:?}");
        }
    }
}
