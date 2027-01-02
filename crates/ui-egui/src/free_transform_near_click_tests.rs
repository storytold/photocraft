//! Clicks near the Free Transform box (#28323), measured in the reference application: within 200 screen points of a
//! layer's box a click leaves it open wherever it lands; past that a click applies it.

use egui::Modifiers;
use photocraft_doc::LayerId;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::testing;

/// On "Other"'s pixels, on the pasteboard, and where only the Background has pixels.
const OTHER: [f64; 2] = [240.0, 60.0];
const PASTEBOARD: [f64; 2] = [-20.0, 60.0];
const BACKGROUND: [f64; 2] = [160.0, 160.0];

/// A 300 × 200 document at 100 %: "Other" at x 220..260, "Paint" at x 40..100 (both y 40..80), Free Transform open on
/// Paint. Returns the two layers, Paint first.
fn app() -> (Box<PhotocraftApp>, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.panels.context_task_bar = false;
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_auto_select = true;
    app.ui.tool_options.move_target = "layer".into();
    let mut block = |name: &str, x: i32, width: i32| {
        let id = app.run("layer.new.layer", json!({"name": name})).unwrap()["layer"].as_u64().unwrap();
        app.run("select.rect", json!({"x": x, "y": 40, "width": width, "height": 40})).unwrap();
        app.run("edit.fill", json!({"contents": "color", "color": "#b01020"})).unwrap();
        app.run("select.deselect", json!({})).unwrap();
        LayerId(id)
    };
    let other = block("Other", 220, 40);
    let paint = block("Paint", 40, 60);
    open_box(&mut app);
    zoom(&mut app, 1.0);
    (app, paint, other)
}

fn open_box(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
}

fn scale(app: &mut PhotocraftApp) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.scaled_about_pivot(0.5, 0.5));
}

fn zoom(app: &mut PhotocraftApp, zoom: f64) {
    let index = app.session.active_index().unwrap();
    let pixels_per_point = app.ctx().pixels_per_point();
    app.ui.views[index].set_zoom(zoom, pixels_per_point);
    app.ui.views[index].center = [150.0, 60.0];
    app.ui.views[index].clear_pending();
    testing::shown(app);
}

fn click(app: &mut PhotocraftApp, at: [f64; 2]) {
    let view = testing::view(app).unwrap();
    assert!(view.rect.contains(testing::to_screen(app, at)), "{at:?} is in the window");
    testing::press(app, at, Modifiers::NONE);
    testing::release(app, at, Modifiers::NONE);
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn selected(app: &PhotocraftApp) -> Vec<LayerId> {
    app.session.active().unwrap().selected_layers().to_vec()
}

#[test]
fn a_near_click_leaves_the_box_open_wherever_it_lands() {
    for at in [OTHER, PASTEBOARD, BACKGROUND] {
        for changed in [false, true] {
            let (mut app, paint, _) = app();
            if changed {
                scale(&mut app);
            }
            let quad = app.ui.transform.as_ref().unwrap().session.quad();
            let before = steps(&app);
            click(&mut app, at);
            let open = app.ui.transform.as_ref().unwrap_or_else(|| panic!("the box stays open at {at:?} (changed: {changed})"));
            assert_eq!(open.session.quad(), quad, "and as it was");
            assert_eq!(steps(&app), before);
            assert_eq!(selected(&app), vec![paint], "the click selects nothing");
        }
    }
}

#[test]
fn a_near_double_click_on_another_layer_leaves_the_box_open() {
    let (mut app, paint, _) = app();
    scale(&mut app);
    let before = steps(&app);
    testing::double_click(&mut app, OTHER, Modifiers::NONE);
    assert!(app.ui.transform.is_some());
    assert_eq!(steps(&app), before);
    assert_eq!(selected(&app), vec![paint]);
}

/// The zone is in screen points: zoomed in, the same document points lie past it.
#[test]
fn a_click_past_the_zone_applies_the_box_and_selects_nothing() {
    for at in [OTHER, PASTEBOARD] {
        for changed in [false, true] {
            let (mut app, paint, _) = app();
            if changed {
                scale(&mut app);
            }
            zoom(&mut app, 4.0);
            let index = app.session.active_index().unwrap();
            app.ui.views[index].center = at.map(|v| v as f32);
            testing::shown(&mut app);
            let before = steps(&app);
            click(&mut app, at);
            assert!(app.ui.transform.is_none(), "applied at {at:?} (changed: {changed})");
            assert_eq!(steps(&app), before + usize::from(changed), "an untouched box adds no step");
            if changed {
                assert_eq!(app.session.active().unwrap().history.undo_label(), Some("Free Transform"));
            }
            assert_eq!(selected(&app), vec![paint], "the click selects nothing");
        }
    }
}

/// The zone follows the box as it is now: moved away, the box no longer reaches the click.
#[test]
fn the_zone_follows_the_box() {
    let (mut app, _, _) = app();
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved((-100.0, 0.0).into()));
    testing::shown(&mut app);
    click(&mut app, OTHER);
    assert!(app.ui.transform.is_none(), "OTHER is 240 points from the moved box");
}

/// Not measured in the reference, so as before: near a turned box, in another mode and for Transform Selection, a click
/// on the pasteboard applies.
#[test]
fn cases_not_measured_still_apply_on_a_near_pasteboard_click() {
    let (mut turned, _, _) = app();
    turned.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.turned_about_pivot(30.0_f64.to_radians()));

    let (mut skewing, _, _) = app();
    let ctx = skewing.ctx().clone();
    crate::menus::invoke(&mut skewing, &ctx, "edit.transform.skew", json!({})).unwrap();

    let (mut selection, _, _) = app();
    crate::transform_tool::cancel(&mut selection);
    selection.run("select.rect", json!({"x": 40, "y": 40, "width": 60, "height": 40})).unwrap();
    let ctx = selection.ctx().clone();
    crate::menus::invoke(&mut selection, &ctx, "select.transformSelection", json!({})).unwrap();

    for (case, mut app) in [("turned", turned), ("skew", skewing), ("selection", selection)] {
        testing::shown(&mut app);
        assert!(app.ui.transform.is_some(), "{case}: a box is open");
        click(&mut app, PASTEBOARD);
        assert!(app.ui.transform.is_none(), "{case}: the click applies the box");
    }
}

/// Content-Aware Scale's box does not rotate, so it reports no click outside it: one on the pasteboard leaves it open.
#[test]
fn a_pasteboard_click_leaves_the_content_aware_scale_box_open() {
    let (mut app, _, _) = app();
    crate::transform_tool::cancel(&mut app);
    let ctx = app.ctx().clone();
    crate::menus::invoke(&mut app, &ctx, "edit.contentAwareScale", json!({})).unwrap();
    testing::shown(&mut app);
    assert!(app.ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()), "its box is open");
    let before = steps(&app);
    click(&mut app, PASTEBOARD);
    assert!(app.ui.transform.as_ref().is_some_and(|t| t.content_aware.is_some()), "the box stays open");
    assert_eq!(steps(&app), before);
}
