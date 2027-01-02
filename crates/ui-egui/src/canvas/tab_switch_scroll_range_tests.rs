//! #28289: activating a document tab brings a view past the normal scroll range back to its edge, per axis: a larger
//! picture fills the canvas, a smaller one lies fully inside it. Floating windows, panes, the full-screen modes and
//! Overscroll off keep their views.

use craft::automation::actions::ActionStep;
use craft::behavior::CanvasView;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::ui::shell::ScreenMode;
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
    crate::canvas::testing::documents_window(app, vec2(1500.0, 850.0))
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

/// The left and top edges of the shown picture lie on those of the canvas, as the view of [`PAST_THE_TOP_LEFT`] is limited.
fn is_limited(h: &mut H, way: &str) {
    h.run_steps(2);
    let shown = active_view(h.state()).unwrap();
    let corner = (picture(shown).min - shown.rect.min).abs();
    assert!(corner.x <= 1.0 && corner.y <= 1.0, "{way}: the picture starts {corner:?} away from the canvas's corner");
}

/// A centre that puts the picture's top-left corner in the middle of the canvas.
const PAST_THE_TOP_LEFT: [f32; 2] = [0.0, 0.0];

#[test]
fn every_command_and_action_step_that_activates_a_tab_limits_its_view() {
    let mut h = harness();
    let step = ActionStep::new("document.activate", json!({"document": 1}));
    h.state_mut().session.actions_mut().list.push(RecordedAction::new("Switch", vec![step])).unwrap();
    for (id, params) in [
        ("document.activate", json!({"document": 1})),
        ("window.nextDocument", json!({})),
        ("window.document.1", json!({})),
        ("actions.play", json!({"action": "Switch"})),
    ] {
        h.state_mut().session.set_active(0);
        h.run_steps(2);
        set_view(&mut h, 1, PAST_THE_TOP_LEFT, 2.0, 0.0);
        if id == "actions.play" {
            let played = h.state_mut().run(id, params).unwrap();
            assert_eq!(played["ran"], 1, "{played}");
        } else {
            invoke(&mut h, id, params);
        }
        assert_eq!(h.state().session.active_index(), Some(1), "{id}");
        is_limited(&mut h, id);
    }

    // An action can open a document and go back to a tab before the new one is drawn.
    set_view(&mut h, 1, PAST_THE_TOP_LEFT, 2.0, 0.0);
    invoke(&mut h, "file.new", json!({"width": 100, "height": 100}));
    h.state_mut().run("document.activate", json!({"document": 1})).unwrap();
    is_limited(&mut h, "from a tab not drawn yet");
}

#[test]
fn a_view_inside_the_range_and_the_active_tab_are_not_moved() {
    let mut h = harness();
    // Small and off centre, but fully inside the canvas.
    let inside = set_view(&mut h, 1, [1200.0, 900.0], 0.25, 30.0);
    click_tab(&mut h, "W1");
    assert_eq!(h.state().ui.views[1].center, inside.center);

    // Panned past the range while active, as Overscroll allows: picking its own tab again is no activation.
    let past = set_view(&mut h, 1, PAST_THE_TOP_LEFT, 2.0, 0.0);
    click_tab(&mut h, "W1");
    invoke(&mut h, "document.activate", json!({"document": 1}));
    h.run_steps(2);
    assert_eq!(h.state().ui.views[1].center, past.center);
}

/// Each arrangement's view is compared right after the activation, before the canvas applies its own limits.
#[test]
fn floating_windows_panes_full_screen_and_overscroll_off_keep_the_view() {
    let mut h = harness();
    // Activates W1 from W0 with its view past the range; returns whether the view stayed.
    let keeps = |h: &mut H| {
        h.state_mut().session.set_active(0);
        h.run_steps(2);
        assert_eq!(h.state().session.active_index(), Some(0));
        let asked = set_view(h, 1, PAST_THE_TOP_LEFT, 2.0, 0.0);
        invoke(h, "document.activate", json!({"document": 1}));
        assert_eq!(h.state().session.active_index(), Some(1));
        h.state().ui.views[1].center == asked.center
    };
    let overscroll = |h: &mut H, on: bool| h.state_mut().session.prefs.edit(|prefs| prefs.tools.overscroll = on);
    assert!(!keeps(&mut h), "an ordinary tab is limited");

    overscroll(&mut h, false);
    assert!(keeps(&mut h), "overscroll off");
    overscroll(&mut h, true);

    h.state_mut().ui.view.screen_mode = ScreenMode::FullScreenWithMenuBar;
    assert!(keeps(&mut h), "full screen");
    h.state_mut().ui.view.screen_mode = ScreenMode::Standard;
    assert!(!keeps(&mut h), "back in the standard screen mode");

    invoke(&mut h, "window.arrange.tile", json!({}));
    assert!(keeps(&mut h), "panes");
    invoke(&mut h, "window.arrange.consolidateAllToTabs", json!({}));
    assert!(!keeps(&mut h), "back in one tab bar");

    let id = h.state().session.documents()[1].doc.id.0;
    invoke(&mut h, "window.arrange.floatInWindow", json!({"document": id}));
    assert!(keeps(&mut h), "floating");
}
