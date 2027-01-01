//! The single Status Bar follows the document area's dock bounds (#19805).

use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use crate::PhotocraftApp;
use crate::state::Tool;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

fn invoke(h: &mut AppHarness, command: &str, params: Value) {
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, params).expect("apply the workspace command");
    h.run_steps(6);
}

fn assert_document_status_bounds(h: &AppHarness) -> Rect {
    let pane = h.query_by_role_and_label(Role::Group, "Status").expect("the status pane is visible");
    assert!(pane.query_by_role_and_label(Role::Status, "Status").is_some(), "the pane contains the accessible status bar");
    let status = pane.rect();
    let canvas = h.state().last_canvas_rect;
    let window = h.ctx.content_rect();
    assert!((status.left() - canvas.left()).abs() <= 1.0, "Status starts at the document edge: {status:?}, {canvas:?}");
    assert!((status.right() - canvas.right()).abs() <= 1.0, "Status ends at the document edge: {status:?}, {canvas:?}");
    assert!((status.bottom() - window.bottom()).abs() <= 1.0, "the dock fills the height available below the title and options bars");
    assert!(status.left() > window.left() && status.right() < window.right(), "Status does not underlay the side docks");
    assert!(canvas.bottom() <= status.top() + 1.0, "Status has its own room below the document");
    status
}

#[test]
fn the_status_bar_follows_the_document_area_with_an_expanded_or_icon_only_left_dock() {
    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).expect("create a document in the Essentials workspace");
        app
    });
    h.run_steps(8);
    let essentials = assert_document_status_bounds(&h);

    invoke(&mut h, "window.panel.character", json!({"show": true}));
    invoke(&mut h, "window.panel.dock", json!({"panel": "character", "side": "start"}));
    let expanded = assert_document_status_bounds(&h);
    assert!(expanded.left() > essentials.left() + 10.0, "the extra expanded column takes its own width");

    invoke(&mut h, "window.panel.iconic", json!({"panel": "character", "iconic": true}));
    let icons = assert_document_status_bounds(&h);
    assert!(icons.left() > essentials.left() && icons.left() < expanded.left(), "the collapsed column still has its own width");
}

#[test]
fn the_dimensions_readout_uses_the_matching_local_file_stamp() {
    use craft::ui::bars::StatusItem;

    let mut h = Harness::builder().with_size(vec2(1440.0, 900.0)).with_max_steps(64).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.services.file_stamp = Some(Box::new(|path| {
            let len = match path {
                "opened.png" => 163,
                "saved.png" => 297,
                _ => return None,
            };
            Some(crate::services::FileStamp { len, modified: None })
        }));
        app.run("file.new", json!({"width": 400, "height": 300})).expect("create a document");
        let active = app.session.active().map(|st| st.doc.id);
        crate::panels::chrome_ui::set_status_item(&mut app.ui.chrome, active, StatusItem::DocumentDimensions);
        app
    });
    h.run_steps(8);
    assert!(h.query_by_label("163 bytes on disk").is_none(), "an untitled document has no file size");

    h.state_mut().opened_from("opened.png");
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_some(), "dimensions show the recorded file size");

    let doc = h.state().session.active().unwrap().doc.id;
    let revision = h.state().session.active().unwrap().revision;
    h.state_mut().saved(doc, revision, "saved.png", &[], true);
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_some(), "a copy keeps the original size");
    assert!(h.query_by_label("297 bytes on disk").is_none());

    h.state_mut().saved(doc, revision, "saved.png", &[], false);
    h.run_steps(6);
    assert!(h.query_by_label("163 bytes on disk").is_none());
    assert!(h.query_by_label("297 bytes on disk").is_some(), "Save As shows the new file size");

    h.state_mut().services.file_stamp = Some(Box::new(|_| Some(crate::services::FileStamp { len: 293, modified: None })));
    h.state_mut().saved(doc, revision, "saved.png", &[], false);
    h.run_steps(6);
    assert!(h.query_by_label("297 bytes on disk").is_none());
    assert!(h.query_by_label("293 bytes on disk").is_some(), "saving the same revision and path refreshes the size");

    let active = h.state().session.active().map(|st| st.doc.id);
    crate::panels::chrome_ui::set_status_item(&mut h.state_mut().ui.chrome, active, StatusItem::DocumentSizes);
    h.run_steps(6);
    assert!(h.query_by_label("293 bytes on disk").is_none(), "the estimated sizes are a different readout");

    let active = h.state().session.active().map(|st| st.doc.id);
    crate::panels::chrome_ui::set_status_item(&mut h.state_mut().ui.chrome, active, StatusItem::DocumentDimensions);
    h.state_mut().session.active_mut().unwrap().path = None;
    h.run_steps(6);
    assert!(h.query_by_label("293 bytes on disk").is_none(), "a detached document cannot show the old stamp");
}

fn with_rulers() -> AppHarness {
    let mut h = Harness::builder().with_size(vec2(1200.0, 800.0)).with_pixels_per_point(1.0).build_eframe(|cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Default::default());
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        app.ui.extras.rulers = true;
        app.ui.panels.status_bar = true;
        app.session.prefs.edit(|prefs| prefs.tools.overscroll = true);
        app
    });
    h.run_steps(8);
    let view = &mut h.state_mut().ui.views[0];
    view.clear_pending();
    view.zoom = 1.0;
    view.center = [200.0, 150.0];
    h.run_steps(3);
    h
}

/// Whether `text` was painted and nothing was painted over its middle after it.
fn shows(h: &AppHarness, text: &str) -> bool {
    fn walk(shape: &egui::Shape, clip: Rect, text: &str, seen: &mut Option<(Pos2, bool)>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, clip, text, seen)),
            egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|part| walk(&part.shape, clip.intersect(part.clip_rect), text, seen)),
            egui::Shape::Text(shape) if shape.galley.job.text == text => {
                let middle = shape.visual_bounding_rect().center();
                *seen = Some((middle, clip.contains(middle)));
            }
            shape => {
                if let Some((middle, on_top)) = seen
                    && clip.intersect(shape.visual_bounding_rect()).contains(*middle)
                {
                    *on_top = false;
                }
            }
        }
    }
    let mut seen = None;
    h.output().shapes.iter().for_each(|part| walk(&part.shape, part.clip_rect, text, &mut seen));
    seen.is_some_and(|(_, on_top)| on_top)
}

#[test]
fn docked_document_scrollbar_shares_the_status_row() {
    let mut h = with_rulers();
    let view = crate::canvas::active_view(h.state()).unwrap();
    let canvas = h.state().last_canvas_rect;
    let row = assert_document_status_bounds(&h);
    let zoom = h.get_by_role_and_label(Role::SpinButton, "Zoom").rect();
    let info = h.get_by_label("400 px x 300 px (72 ppi)").rect();
    let track = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    let arrow = |label| h.get_by_role_and_label(Role::Button, label).rect();
    let (left, right, up, down) = (arrow("Scroll left"), arrow("Scroll right"), arrow("Scroll up"), arrow("Scroll down"));
    assert!(view.rect.width() - up.width() > 400.0 && view.rect.height() - track.height() > 300.0);
    assert!(row.contains_rect(track) && track.y_range().contains(zoom.center().y), "track {track:?} must share the Zoom row {row:?}");
    let menu = h.get_by_role_and_label(Role::Group, "Status").get_by_label("Show").rect();
    assert!(left.left() >= menu.right() && menu.left() >= info.right() && info.left() >= zoom.right() && left.right() <= track.left());
    assert!((view.rect.bottom() - track.height() - row.top()).abs() < 0.5, "the visible picture reaches the shared row");
    assert!(up.top() < view.rect.top() && (up.top() - canvas.top()).abs() < 0.5, "up arrow beside the ruler");
    assert!((down.bottom() - track.top()).abs() < 0.5 && (right.right() - down.left()).abs() < 0.5, "the bars meet at the corner");
    assert!(shows(&h, "400 px x 300 px (72 ppi)"), "the canvas under the row is painted below the document info");

    h.get_by_role_and_label(Role::Button, "Scroll right").click();
    h.run_steps(4);
    let delta = crate::canvas::active_view(h.state()).unwrap().center - view.center;
    assert!((delta.x - f64::from(right.width())).abs() < 0.5 && delta.y.abs() < 0.5, "one horizontal step at 100%: {delta:?}");

    h.get_by_role_and_label(Role::Button, "Scroll up").click();
    h.run_steps(3);
    assert!(crate::canvas::active_view(h.state()).unwrap().center.y < view.center.y, "the ruler leaves the top arrow clickable");

    h.get_by_role_and_label(Role::SpinButton, "Zoom").click();
    h.run_steps(2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.event(Event::Text("150".into()));
    h.key_press(egui::Key::Enter);
    h.run_steps(8);
    assert!((h.state().ui.views[0].zoom - 1.5).abs() < 0.01);

    let message = "A longer message while the document is being saved";
    h.state_mut().ui.status = message.into();
    h.run_steps(1);
    let shorter = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    assert!(shorter.width() < track.width() && shorter.width() > left.width());
    assert!(h.get_by_label(message).rect().right() <= h.get_by_role_and_label(Role::Button, "Scroll left").rect().left());

    h.set_size(vec2(760.0, 600.0));
    h.run_steps(3);
    let narrow = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    assert!(narrow.width() > left.width() && narrow.width() < shorter.width());
    assert!(h.get_by_role_and_label(Role::SpinButton, "Zoom").rect().right() <= h.get_by_role_and_label(Role::Button, "Scroll left").rect().left());
}

#[test]
fn only_the_single_docked_canvas_uses_the_status_row() {
    let mut h = with_rulers();
    h.state_mut().ui.panels.status_bar = false;
    h.run_steps(1);
    assert!(h.query_by_role_and_label(Role::Group, "Status").is_none());
    let view = crate::canvas::active_view(h.state()).unwrap();
    let left = h.get_by_role_and_label(Role::Button, "Scroll left").rect();
    assert!((left.left() - view.rect.left()).abs() < 0.5 && (left.bottom() - view.rect.bottom()).abs() < 0.5);

    h.state_mut().ui.panels.status_bar = true;
    invoke(&mut h, "view.screenMode.fullScreenWithMenuBar", json!({}));
    assert!(h.query_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").is_none());
    invoke(&mut h, "view.screenMode.standard", json!({}));
    let restored = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    assert!(assert_document_status_bounds(&h).contains_rect(restored), "the shared row returns in Standard");

    invoke(&mut h, "window.arrange.floatInWindow", json!({}));
    assert!(!h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect().intersects(restored));
    invoke(&mut h, "window.arrange.consolidateAllToTabs", json!({}));
    assert!(assert_document_status_bounds(&h).contains_rect(h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect()));

    h.state_mut().run("file.new", json!({"width": 400, "height": 300})).unwrap();
    h.run_steps(3);
    let tabbed = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    assert!(assert_document_status_bounds(&h).contains_rect(tabbed), "a second tab leaves the bar on the row");
    // The status bar shows the active document, which is the floating one now.
    invoke(&mut h, "window.arrange.floatInWindow", json!({}));
    let bottom = h.state().last_canvas_rect.bottom();
    let on_canvas = h.query_all_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").any(|bar| (bar.rect().bottom() - bottom).abs() < 0.5);
    assert!(on_canvas, "beside a floating window the docked canvas keeps its bar");
    invoke(&mut h, "window.arrange.consolidateAllToTabs", json!({}));

    invoke(&mut h, "window.arrange.tileAllVertically", json!({}));
    let panes = super::arranged_panes(h.state(), h.state().last_canvas_rect).unwrap();
    assert_eq!(panes.len(), 2);
    for (_, pane) in panes {
        let in_pane = |role, label| h.query_all_by_role_and_label(role, label).map(|n| n.rect()).find(|r| pane.contains(r.center())).unwrap();
        assert!(in_pane(Role::ScrollBar, "Horizontal scroll bar").bottom() <= in_pane(Role::Group, "Status").top());
    }
}

#[test]
fn an_open_lasso_scrolls_over_the_track_but_not_the_document_info() {
    let mut h = with_rulers();
    let view = &mut h.state_mut().ui.views[0];
    view.clear_pending();
    view.zoom = 4.0;
    h.state_mut().ui.tool = Tool::PolygonLasso;
    h.run_steps(4);
    let rect = crate::canvas::active_view(h.state()).unwrap().rect;
    let start = rect.center();
    h.hover_at(start);
    h.event(button(start, true));
    h.event(button(start, false));
    h.run_steps(2);
    assert!(h.state().canvas_tools.selection.outline_open());
    let center = h.state().ui.views[0].center;
    let info = h.get_by_label("400 px x 300 px (72 ppi)").rect();
    let y = rect.bottom() - 4.0;
    h.hover_at(pos2(info.center().x, y));
    h.run_steps(3);
    assert_eq!(h.state().ui.views[0].center, center);
    let track = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
    h.hover_at(track.center());
    h.run_steps(3);
    assert_ne!(h.state().ui.views[0].center, center);
}

/// The view goes on under the shared row, and at 400 % the picture does too. What the pointer does there is the status
/// bar's: it is over no point and no layer of the document, a preset is not dropped on the picture, and the double-click
/// that selects the zoom's digits commits no crop. Neither the picture nor the outline of a brush covers the bar.
#[test]
fn the_shared_row_is_not_the_canvas() {
    use craft::behavior::kurbo::Point;

    const INFO: &str = "400 px x 300 px (72 ppi)";
    let mut h = with_rulers();
    let view = &mut h.state_mut().ui.views[0];
    view.clear_pending();
    view.zoom = 4.0;
    h.run_steps(4);
    assert!(shows(&h, INFO), "the enlarged picture is painted below the document info");
    let view = crate::canvas::active_view(h.state()).unwrap();
    let field = h.get_by_role_and_label(Role::SpinButton, "Zoom").rect();
    let on_field = pos2(field.center().x, view.rect.bottom() - 4.0);
    assert!(view.rect.contains(on_field) && field.contains(on_field), "the view reaches under the field: {view:?}, {field:?}");
    let on_canvas = pos2(on_field.x, h.state().last_canvas_rect.bottom() - 4.0);
    for (at, inside) in [(on_canvas, true), (on_field, false)] {
        h.hover_at(at);
        h.run_steps(2);
        assert_eq!(h.state().hover_doc.is_some(), inside, "the Info panel's point with the pointer at {at:?}");
        let ctx = h.ctx.clone();
        let picked = crate::menus::invoke(h.state_mut(), &ctx, "layer.selectUnderCursor", Value::Null).unwrap();
        assert_eq!(picked["layer"].is_u64(), inside, "the layer under the pointer at {at:?}: {picked}");
        assert_eq!(crate::panels::preset_browser::canvas_drop_rect(h.state()).contains(at), inside, "a preset dropped at {at:?}");
    }

    h.state_mut().ui.tool = Tool::Brush;
    h.state_mut().session.tools.brush.size = 100.0;
    h.hover_at(pos2(h.get_by_label(INFO).rect().center().x, on_canvas.y));
    h.run_steps(2);
    assert!(shows(&h, INFO), "the brush's outline ends at the row");

    h.state_mut().ui.tool = Tool::PerspectiveCrop;
    let quad = [[1.0, 1.0], [399.0, 1.0], [399.0, 299.0], [1.0, 299.0]];
    h.state_mut().canvas_tools.perspective.tool.set(Some(quad.map(|[x, y]| Point::new(x, y))));
    h.run_steps(2);
    // Both clicks in one frame, within the time of a double-click.
    h.input_mut().events.extend([true, false, true, false].map(|pressed| button(on_field, pressed)));
    h.run_steps(3);
    assert!(crate::perspective_crop_ui::pending(h.state()), "the double-click is the zoom field's");
}

fn button(pos: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE }
}

/// A guide let go over the status bar is off the canvas, as it is below any other: a new one is not placed, and one
/// dragged there goes.
#[test]
fn a_guide_let_go_over_the_status_bar_is_off_the_canvas() {
    let mut h = with_rulers();
    h.state_mut().ui.tool = Tool::Move;
    h.state_mut().ui.extras.snap = false;
    let view = crate::canvas::active_view(h.state()).unwrap();
    let (x, bottom) = (h.get_by_role_and_label(Role::SpinButton, "Zoom").rect().center().x, h.state().last_canvas_rect.bottom());
    let [ruler, on_canvas, on_bar] = [view.rect.top() - 4.0, bottom - 4.0, view.rect.bottom() - 4.0].map(|y| pos2(x, y));
    assert!(on_bar.y > bottom && view.rect.contains(on_bar), "the view reaches under the bar");
    for (from, to, left, what) in [
        (ruler, on_bar, 0, "a new guide let go over the bar"),
        (ruler, on_canvas, 1, "a new guide let go above it"),
        (on_canvas, on_bar, 0, "that guide dragged onto the bar"),
    ] {
        h.hover_at(from);
        h.event(button(from, true));
        for part in [0.3, 0.6, 1.0] {
            h.hover_at(from.lerp(to, part));
        }
        h.event(button(to, false));
        h.run_steps(3);
        assert_eq!(h.state().session.active().unwrap().doc.guides.horizontal.len(), left, "{what}");
    }
}

/// A running task's Cancel stays in view however narrow the window, and its percentage moves nothing as it gains a digit.
#[test]
fn a_task_keeps_its_cancel_button_beside_the_scroll_bar() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU8, Ordering};
    use std::time::{Duration, Instant};

    use photocraft_engine::jobs::{JobCtx, Started};

    let mut h = with_rulers();
    let percent = Arc::new(AtomicU8::new(1));
    let reported = percent.clone();
    let work = move |job: &JobCtx| -> Result<(), photocraft_engine::EngineError> {
        loop {
            job.progress((f32::from(reported.load(Ordering::Relaxed)) + 0.2) / 100.0, "");
            job.check()?;
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    let started = h.state_mut().session.start_job("test.slow", json!({}), "Slow Filter", true, work, |_, ()| Ok(json!({}))).unwrap();
    let Started::Job(job) = started else { panic!("the task must run on a worker") };
    // The window goes down to 760 points; the last width stands for wider panels in it.
    const WIDTHS: [f32; 4] = [1200.0, 1000.0, 760.0, 700.0];
    let mut first = [None; WIDTHS.len()];
    for now in [9, 10, 99] {
        percent.store(now, Ordering::Relaxed);
        let asked = Instant::now();
        while crate::jobs_ui::status_job(h.state()).and_then(|(_, task)| task.fraction).is_none_or(|done| (done * 100.0) as u8 != now) {
            assert!(asked.elapsed() < Duration::from_secs(30), "the task reports {now} %");
            h.run_steps(1);
        }
        for (width, first) in WIDTHS.into_iter().zip(&mut first) {
            h.set_size(vec2(width, 800.0));
            h.run_steps(3);
            let row = h.get_by_role_and_label(Role::Group, "Status").rect();
            let cancel = h.get_by_label("Cancel (Esc)").rect();
            let bar = h.get_by_role_and_label(Role::ScrollBar, "Horizontal scroll bar").rect();
            let beside = row.contains_rect(cancel) && cancel.is_positive() && cancel.right() <= bar.left();
            assert!(beside, "at {width} and {now} %: {cancel:?} beside {bar:?} in {row:?}");
            assert!(shows(&h, "Slow Filter"), "at {width} and {now} % the task's name is cut off");
            let start = *first.get_or_insert(bar.left());
            assert!((bar.left() - start).abs() < 0.5, "at {width} and {now} % the scroll bar moved from {start} to {}", bar.left());
        }
    }
    assert!(crate::jobs_ui::cancel(h.state_mut(), job));
}
