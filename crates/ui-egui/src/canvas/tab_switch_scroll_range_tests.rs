//! #28289: activating a document tab brings a view past the normal scroll range back to its edge, per axis: a larger
//! picture fills the canvas, a smaller one lies fully inside it. Floating windows, panes, the full-screen modes and
//! Overscroll off keep their views.

use craft::automation::actions::ActionStep;
use craft::behavior::CanvasView;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use egui::accesskit::Role;
use egui::{Rect, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use photocraft_engine::actions_cmds::{Action as RecordedAction, ActionsExt};
use serde_json::json;

use crate::canvas::document_display::active_view;
use crate::state::View;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

/// Tabs W0, W1 and W2, each 2000 x 1500, with W0 active and Overscroll on.
fn harness() -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for n in 0..3 {
        app.run("file.new", json!({"width": 2000, "height": 1500, "name": format!("W{n}")})).unwrap();
    }
    app.session.prefs.edit(|prefs| {
        prefs.general.animated_zoom = false;
        prefs.tools.overscroll = true;
    });
    app.session.set_active(0);
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1920.0, 1080.0)).with_context(ctx).with_pixels_per_point(1.0).build_eframe(move |_| app);
    h.run_steps(8);
    h
}

fn set_view(h: &mut H, tab: usize, center: [f32; 2], zoom: f32, rotation: f32) -> View {
    let view = &mut h.state_mut().ui.views[tab];
    view.clear_pending();
    (view.center, view.zoom, view.rotation) = (center, zoom, rotation);
    view.clone()
}

fn invoke(h: &mut H, id: &str, params: serde_json::Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
}

fn click_tab(h: &mut H, name: &str) {
    h.query_all_by_role(Role::Tab).find(|n| n.accesskit_node().label().is_some_and(|label| label.starts_with(name))).expect("the tab").click();
    h.run_steps(4);
}

/// The box around the picture `view` shows, in screen points.
fn picture(view: CanvasView) -> Rect {
    Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ZERO, Size::new(2000.0, 1500.0))))
}

fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() <= 1.0, "expected {expected}, got {actual}");
}

#[test]
fn a_click_on_a_tab_brings_a_rotated_view_back_to_the_nearest_edges() {
    let mut h = harness();
    // The picture lies past the right and bottom of the canvas; then past the left and top.
    for (center, past_end) in [([-600.0, -600.0], true), ([2600.0, 2100.0], false)] {
        click_tab(&mut h, "W0");
        let asked = set_view(&mut h, 1, center, 0.5, 30.0);
        let steps = h.state().session.documents()[1].history.past_len();
        click_tab(&mut h, "W1");

        assert_eq!(h.state().session.active_index(), Some(1));
        let shown = active_view(h.state()).unwrap();
        let (image, room) = (picture(shown), shown.rect);
        assert!(image.width() < room.width() && image.height() > room.height(), "one axis fits and the other does not");
        if past_end {
            near(image.right(), room.right());
            near(image.top(), room.top());
        } else {
            near(image.left(), room.left());
            near(image.bottom(), room.bottom());
        }
        let view = &h.state().ui.views[1];
        assert_eq!((view.zoom, view.rotation), (asked.zoom, asked.rotation));
        assert_eq!(h.state().session.documents()[1].history.past_len(), steps);
    }
}

#[test]
fn every_command_that_activates_a_tab_limits_its_view() {
    for (id, params) in [("document.activate", json!({"document": 1})), ("window.nextDocument", json!({})), ("window.document.1", json!({}))] {
        let mut h = harness();
        // The picture's top-left corner in the middle of the canvas.
        set_view(&mut h, 1, [0.0, 0.0], 2.0, 0.0);
        invoke(&mut h, id, params);
        h.run_steps(4);
        let shown = active_view(h.state()).unwrap();
        near(picture(shown).left(), shown.rect.left());
        near(picture(shown).top(), shown.rect.top());
    }
}

#[test]
fn an_action_step_that_activates_a_tab_limits_its_view() {
    let mut h = harness();
    set_view(&mut h, 1, [0.0, 0.0], 2.0, 0.0);
    let app = h.state_mut();
    let step = ActionStep::new("document.activate", json!({"document": 1}));
    app.session.actions_mut().list.push(RecordedAction::new("Switch", vec![step])).unwrap();
    let played = app.run("actions.play", json!({"action": "Switch"})).unwrap();
    assert_eq!(played["ran"], 1, "{played}");
    h.run_steps(4);
    assert_eq!(h.state().session.active_index(), Some(1));
    let shown = active_view(h.state()).unwrap();
    near(picture(shown).left(), shown.rect.left());
    near(picture(shown).top(), shown.rect.top());
}

/// An action can open a document and go back to a tab before the new one is drawn.
#[test]
fn a_tab_activated_from_one_not_drawn_yet_is_limited() {
    let mut h = harness();
    set_view(&mut h, 0, [0.0, 0.0], 2.0, 0.0);
    invoke(&mut h, "file.new", json!({"width": 100, "height": 100}));
    let app = h.state_mut();
    app.run("document.activate", json!({"document": 0})).unwrap();
    h.run_steps(4);
    let shown = active_view(h.state()).unwrap();
    near(picture(shown).left(), shown.rect.left());
    near(picture(shown).top(), shown.rect.top());
}

#[test]
fn a_view_inside_the_range_and_the_active_tab_are_not_moved() {
    let mut h = harness();
    // Small and off centre, but fully inside the canvas.
    let inside = set_view(&mut h, 1, [1200.0, 900.0], 0.25, 30.0);
    click_tab(&mut h, "W1");
    assert_eq!(h.state().ui.views[1].center, inside.center);

    // Panned past the range while active, as Overscroll allows: picking its own tab again is no activation.
    let past = set_view(&mut h, 1, [0.0, 0.0], 2.0, 0.0);
    click_tab(&mut h, "W1");
    invoke(&mut h, "document.activate", json!({"document": 1}));
    h.run_steps(4);
    assert_eq!(h.state().ui.views[1].center, past.center);
}

/// Each arrangement's view is compared right after the activation, before the canvas applies its own limits.
#[test]
fn floating_windows_panes_full_screen_and_overscroll_off_keep_the_view() {
    type Setup = fn(&mut H);
    let setups: [(&str, Setup); 4] = [
        ("floating", |h| {
            let id = h.state().session.documents()[1].doc.id.0;
            invoke(h, "window.arrange.floatInWindow", json!({"document": id}));
            invoke(h, "document.activate", json!({"document": 0}));
        }),
        ("panes", |h| invoke(h, "window.arrange.tile", json!({}))),
        ("full screen", |h| invoke(h, "view.screenMode.fullScreenWithMenuBar", json!({}))),
        ("overscroll off", |h| {
            h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = false);
        }),
    ];
    for (name, setup) in setups {
        let mut h = harness();
        setup(&mut h);
        h.run_steps(6);
        assert_eq!(h.state().session.active_index(), Some(0), "{name}");
        let asked = set_view(&mut h, 1, [0.0, 0.0], 2.0, 0.0);
        invoke(&mut h, "document.activate", json!({"document": 1}));
        assert_eq!(h.state().session.active_index(), Some(1), "{name}");
        assert_eq!(h.state().ui.views[1].center, asked.center, "{name}");
    }
}
