use craft::behavior::CanvasView;
use craft::behavior::kurbo::{Point, Rect as DocRect, Size};
use craft::ui::canvas::{CanvasSpace, ToolHost, ViewCommands};
use egui::{Pos2, Rect, vec2};
use egui_kittest::Harness;
use serde_json::json;

use crate::canvas::document_display::{CanvasHost, active_view};
use crate::state::ViewKey;
use crate::{PhotocraftApp, Services};

type H = Harness<'static, Box<PhotocraftApp>>;

const MATCH_LOCATION: &str = "window.arrange.matchLocation";
const MATCH_ALL: &str = "window.arrange.matchAll";
const ACTIONS: [&str; 2] = [MATCH_LOCATION, MATCH_ALL];

fn harness(height: u32) -> H {
    harness_with(height, 2)
}

fn harness_with(height: u32, documents: usize) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    for _ in 0..documents {
        app.run("file.new", json!({"width": 2000, "height": height, "background": "transparent"})).unwrap();
    }
    app.session.prefs.edit(|prefs| {
        prefs.general.animated_zoom = false;
        prefs.tools.overscroll = true;
    });
    app.session.set_active(0);
    app.ui.extras.rulers = true;
    app.sync_views();
    let ctx = app.ctx().clone();
    let mut h = Harness::builder().with_size(vec2(1920.0, 1080.0)).with_context(ctx).with_pixels_per_point(1.0).build_eframe(move |_| app);
    h.run_steps(8);
    h
}

fn menu(h: &mut H, command: &str) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
}

fn set_camera(h: &mut H, tab: usize, center: [f32; 2], zoom: f32) {
    let view = &mut h.state_mut().ui.views[tab];
    view.center = center;
    view.zoom = zoom;
    view.clear_pending();
}

fn picture(view: CanvasView, height: f64) -> Rect {
    Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ZERO, Size::new(2000.0, height))))
}

fn near(actual: f32, expected: f32) {
    assert!((actual - expected).abs() <= 1.0, "expected {expected}, got {actual}");
}

#[test]
fn match_location_and_all_stop_at_both_large_image_edges_on_a_hidden_tab() {
    for action in ACTIONS {
        let mut h = harness(1500);
        let room = active_view(h.state()).unwrap().rect;
        assert_ne!(room, h.state().last_canvas_rect, "rulers make the actual scroll body smaller than the outer canvas");
        assert!(ToolHost::shown_space(&h.ctx, CanvasHost::main(1).canvas_id()).is_none(), "the destination tab has never drawn");
        let before: Vec<_> = h.state().session.documents().iter().map(|doc| (doc.revision, doc.history.past_len())).collect();
        for (requested, high) in [([497.0, 352.0], false), ([1519.0, 1161.0], true)] {
            menu(&mut h, "window.document.0");
            set_camera(&mut h, 0, requested, 1.0);
            set_camera(&mut h, 1, [1000.0, 750.0], if action == MATCH_ALL { 0.6 } else { 1.0 });
            h.run_steps(4);
            h.state_mut().ui.views[0].request(ViewCommands::ActualPixels);
            let source = h.state().ui.views[0].clone();
            let room = active_view(h.state()).unwrap().rect;
            assert!(room.width() / 2.0 > 497.0 && room.height() / 2.0 > 352.0, "the actual body must exercise both scroll limits");

            menu(&mut h, action);
            // The camera stays, but the queued Actual Pixels is dropped so it can't move the source off the match.
            let mut kept = source.clone();
            kept.clear_pending();
            assert_ne!(kept, source, "a queued view command is pending before the match");
            assert_eq!(h.state().ui.views[0], kept, "{action}: the active camera stays and its queue is cleared");
            assert_eq!(h.state().session.active_index(), Some(0));
            menu(&mut h, "window.document.1");
            h.run_steps(4);

            let shown = active_view(h.state()).unwrap();
            assert_eq!(shown.rect, room);
            assert!((shown.zoom - 1.0).abs() < 0.001, "{action}: use the target's final 100% zoom");
            let image = picture(shown, 1500.0);
            if high {
                near(image.right(), room.right());
                near(image.bottom(), room.bottom());
            } else {
                near(image.left(), room.left());
                near(image.top(), room.top());
            }
        }
        assert!(h.state().session.documents().iter().map(|doc| (doc.revision, doc.history.past_len())).eq(before));
    }
}

/// #20532: a tab a floating window does not show yet stops at the image edges of that window's body.
#[test]
fn match_location_clamps_a_hidden_tab_of_a_floating_window() {
    let mut h = harness_with(1500, 3);
    let ctx = h.ctx.clone();
    let ids: Vec<_> = h.state().session.documents().iter().map(|doc| doc.doc.id).collect();
    crate::menus::invoke(h.state_mut(), &ctx, "window.arrange.floatInWindow", json!({"document": ids[1].0})).unwrap();
    {
        let windows = &mut h.state_mut().ui.document_windows;
        for group in &mut windows.docked {
            group.documents.retain(|doc| *doc != ViewKey::first(ids[2]));
            group.shown = Some(ViewKey::first(ids[0]));
        }
        windows.floating[0].0.documents.push(ViewKey::first(ids[2]));
        windows.floating[0].0.shown = Some(ViewKey::first(ids[1]));
    }
    let window = h.state().ui.document_windows.floating[0].0.id;
    menu(&mut h, "window.document.0");
    set_camera(&mut h, 0, [100.0, 100.0], 1.0);
    set_camera(&mut h, 2, [1000.0, 750.0], 1.0);
    h.run_steps(6);
    let body = ToolHost::shown_space(&h.ctx, CanvasHost { idx: 1, window: Some(window), view: 0 }.canvas_id()).expect("the floating window draws").view.rect;
    assert!(body.width() / 2.0 > 100.0 && body.height() / 2.0 > 100.0, "unclamped, the window's body would show pasteboard");

    menu(&mut h, MATCH_LOCATION);
    // Pick the hidden tab in its window, as a click on the window's tab strip does.
    h.state_mut().ui.document_windows.floating[0].0.shown = Some(ViewKey::first(ids[2]));
    h.state_mut().session.set_active(2);
    h.run_steps(4);
    let shown = active_view(h.state()).unwrap();
    assert_eq!(shown.rect, body, "the picked tab uses the window's body");
    let image = picture(shown, 1500.0);
    near(image.left(), body.left());
    near(image.top(), body.top());
}

#[test]
fn match_location_and_all_clamp_a_hidden_tab_to_its_arranged_pane() {
    for action in ACTIONS {
        for layout in ["twoUpVertical", "twoUpHorizontal"] {
            for (requested, high) in [([80.0, 80.0], false), ([1920.0, 1420.0], true)] {
                let mut h = harness(1500);
                h.state_mut().run("file.new", json!({"width": 2000, "height": 1500, "background": "transparent"})).unwrap();
                h.state_mut().sync_views();
                menu(&mut h, &format!("window.arrange.{layout}"));
                h.run_steps(4);

                let windows = &h.state().ui.document_windows;
                assert_eq!(windows.docked.len(), 2);
                let group = windows.docked.iter().find(|group| group.documents.len() > 1).expect("a pane with a hidden tab");
                let shown = group.shown.expect("a shown tab");
                let hidden = *group.documents.iter().find(|&&doc| doc != shown).expect("a hidden tab in that pane");
                let source = windows.docked.iter().find(|other| other.id != group.id).and_then(|other| other.shown).expect("the other pane's document");
                let index = |key: ViewKey| h.state().session.documents().iter().position(|doc| doc.doc.id == key.doc).unwrap();
                let (source_idx, shown_idx, hidden_idx) = (index(source), index(shown), index(hidden));
                menu(&mut h, &format!("window.document.{source_idx}"));
                set_camera(&mut h, source_idx, requested, 1.0);
                set_camera(&mut h, hidden_idx, [1000.0, 750.0], if action == MATCH_ALL { 0.6 } else { 1.0 });
                h.run_steps(4);
                let space = ToolHost::shown_space(&h.ctx, CanvasHost::main(shown_idx).canvas_id()).expect("the hidden tab's pane is drawn");
                let before = h.state().ui.views[source_idx].clone();

                menu(&mut h, action);
                assert_eq!(h.state().ui.views[source_idx], before, "the source camera stays unchanged");
                menu(&mut h, &format!("window.document.{hidden_idx}"));
                h.run_steps(4);
                let actual = active_view(h.state()).expect("the hidden tab now shows");
                assert_eq!(actual.rect, space.view.rect, "the tab takes its own pane's body");
                let image = picture(actual, 1500.0);
                if high {
                    near(image.right(), actual.rect.right());
                    near(image.bottom(), actual.rect.bottom());
                } else {
                    near(image.left(), actual.rect.left());
                    near(image.top(), actual.rect.top());
                }
            }
        }
    }
}

#[test]
fn match_location_and_all_clamp_a_docked_destination_to_the_main_body_while_the_active_document_floats() {
    for action in ACTIONS {
        let mut h = harness(1500);
        menu(&mut h, "window.arrange.floatInWindow");
        h.run_steps(8);
        let floating = h.state().session.documents()[0].doc.id;
        assert!(super::document_is_floating(h.state(), floating), "the active document floats");
        assert_eq!(h.state().session.active_index(), Some(0));
        let main = CanvasHost::main(1).canvas_id();
        set_camera(&mut h, 0, [497.0, 352.0], 1.0);
        set_camera(&mut h, 1, [1000.0, 750.0], if action == MATCH_ALL { 0.6 } else { 1.0 });
        h.run_steps(4);
        let room = ToolHost::shown_space(&h.ctx, main).expect("the main body shows the docked document").view.rect;
        assert!(room.width() / 2.0 > 497.0 && room.height() / 2.0 > 352.0, "an unclamped match would show pasteboard");

        menu(&mut h, action);
        assert_eq!(h.state().session.active_index(), Some(0), "{action}: the floating document stays active");
        h.run_steps(4);

        let shown = ToolHost::shown_space(&h.ctx, main).expect("the main body still shows the docked document").view;
        assert_eq!(shown.rect, room);
        let image = picture(shown, 1500.0);
        near(image.left(), room.left());
        near(image.top(), room.top());
    }
}

#[test]
fn match_location_and_all_clamp_to_the_tab_body_when_two_up_keeps_one_docked_group() {
    for action in ACTIONS {
        let mut h = harness_with(1500, 3);
        menu(&mut h, "window.arrange.twoUpVertical");
        h.run_steps(4);
        let windows = &h.state().ui.document_windows;
        let lone = windows.docked.iter().find(|group| group.documents.len() == 1).expect("2-up splits three documents into a lone pane").documents[0].doc;
        let lone = h.state().session.documents().iter().position(|doc| doc.doc.id == lone).unwrap();
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "file.close", json!({"document": lone})).unwrap();
        h.run_steps(8);
        let windows = &h.state().ui.document_windows;
        assert!(windows.arrangement.is_some() && windows.docked.len() == 1, "2-up Vertical stays chosen with one docked group");
        assert_eq!(h.state().session.documents().len(), 2);

        for (requested, high) in [([497.0, 352.0], false), ([1519.0, 1161.0], true)] {
            menu(&mut h, "window.document.0");
            set_camera(&mut h, 0, requested, 1.0);
            set_camera(&mut h, 1, [1000.0, 750.0], if action == MATCH_ALL { 0.6 } else { 1.0 });
            h.run_steps(4);
            let room = active_view(h.state()).unwrap().rect;
            assert!(room.width() / 2.0 > 497.0 && room.height() / 2.0 > 352.0, "an unclamped match would show pasteboard");

            menu(&mut h, action);
            menu(&mut h, "window.document.1");
            h.run_steps(4);

            let shown = active_view(h.state()).unwrap();
            assert_eq!(shown.rect, room, "the hidden tab takes over the tab body");
            let image = picture(shown, 1500.0);
            if high {
                near(image.right(), room.right());
                near(image.bottom(), room.bottom());
            } else {
                near(image.left(), room.left());
                near(image.top(), room.top());
            }
        }
    }
}

#[test]
fn match_location_and_all_keep_a_fully_visible_small_image_off_center() {
    for action in ACTIONS {
        let mut h = harness(1500);
        set_camera(&mut h, 0, [500.0, 750.0], 1.0 / 3.0);
        set_camera(&mut h, 1, [1000.0, 750.0], if action == MATCH_ALL { 1.0 } else { 1.0 / 3.0 });
        h.run_steps(4);
        let source = h.state().ui.views[0].clone();

        menu(&mut h, action);
        assert_eq!(h.state().ui.views[0], source);
        assert_eq!(h.state().ui.views[1].center, source.center);
        menu(&mut h, "window.document.1");
        h.run_steps(4);

        let shown = active_view(h.state()).unwrap();
        let image = picture(shown, 1500.0);
        assert!(shown.rect.contains_rect(image), "{action}: the smaller image stays fully visible");
        assert!(image.center().x - shown.rect.center().x > 100.0, "{action}: the image does not snap to the middle");
    }
}

#[test]
fn match_location_clamps_only_the_overflowing_axis_of_a_fully_visible_strip() {
    let mut h = harness(450);
    set_camera(&mut h, 0, [497.0, 100.0], 1.0);
    set_camera(&mut h, 1, [1000.0, 225.0], 1.0);
    h.run_steps(4);
    let source = h.state().ui.views[0].clone();
    menu(&mut h, MATCH_LOCATION);
    near(h.state().ui.views[1].center[1], source.center[1]);
    menu(&mut h, "window.document.1");
    h.run_steps(4);

    let shown = active_view(h.state()).unwrap();
    let image = picture(shown, 450.0);
    near(image.left(), shown.rect.left());
    assert!(image.top() >= shown.rect.top() && image.bottom() <= shown.rect.bottom());
    assert!(image.center().y - shown.rect.center().y > 90.0, "the fitting axis keeps its offset");
}

#[test]
fn match_location_and_all_stop_a_partly_outside_small_axis_at_the_nearest_edge() {
    for action in ACTIONS {
        let mut h = harness(450);
        let room = active_view(h.state()).unwrap().rect;
        assert!(room.width() < 2000.0 && room.height() > 450.0, "the image is wider and shorter than the canvas");
        for (y, bottom) in [((450.0 - room.height()) / 2.0 - 20.0, true), ((450.0 + room.height()) / 2.0 + 20.0, false)] {
            menu(&mut h, "window.document.0");
            h.run_steps(2);
            set_camera(&mut h, 0, [room.width() / 2.0 - 20.0, y], 1.0);
            set_camera(&mut h, 1, [1000.0, 225.0], if action == MATCH_ALL { 0.6 } else { 1.0 });
            menu(&mut h, action);
            menu(&mut h, "window.document.1");
            h.run_steps(4);

            let shown = active_view(h.state()).unwrap();
            let image = picture(shown, 450.0);
            near(image.left(), shown.rect.left());
            if bottom {
                near(image.bottom(), shown.rect.bottom());
            } else {
                near(image.top(), shown.rect.top());
            }
        }
    }
}

#[test]
fn matched_location_preserves_the_fitting_screen_axis_when_rotated() {
    let room = Rect::from_min_size(Pos2::ZERO, vec2(950.0, 600.0));
    let size = Size::new(2000.0, 450.0);
    let mut view = crate::state::View { center: [100.0, 150.0], zoom: 1.0, rotation: 90.0, ..Default::default() };
    let proposed = view.canvas_view(room, 1.0, false, 1.0);
    let original = picture(proposed, 450.0);
    super::clamp_matched_location(&mut view, size, CanvasSpace::new(proposed, 1.0), 1.0);
    let image = picture(view.canvas_view(room, 1.0, false, 1.0), 450.0);
    near(image.top(), room.top());
    near(image.left(), original.left());
    near(image.right(), original.right());
}
