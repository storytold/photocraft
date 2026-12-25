//! #28276: with a shape tool, ⌥ (Alt) shows the eyedropper before the press wherever the press would pick a colour,
//! and the tool's own pointer everywhere else.

use craft::behavior::Cursor;
use craft::color_ui::ui::SampleSize;
use craft::draw::ui::VectorMode;
use egui::Modifiers;
use egui_kittest::Harness;
use photocraft_doc::Document;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::hover_sample::eyedropper_finds_color;
use crate::canvas::sampling::eyedropper_color;
use crate::guide_cursor_tests::{harness, hover};
use crate::state::Tool;

/// The pointer over (`x`, 150) of the 400 × 300 white document with `mods` held.
fn pointer(h: &mut Harness<'static, Box<PhotocraftApp>>, x: f32, mods: Modifiers) -> Option<Cursor> {
    hover(h, x, 150.0, mods);
    h.state().canvas_tools.last_response.as_ref().and_then(|r| r.cursor.clone())
}

#[test]
fn alt_shows_the_eyedropper_before_the_press() {
    let mut h = harness(Tool::Brush);
    let eyedropper = pointer(&mut h, 100.0, Modifiers::ALT);
    assert!(eyedropper.is_some(), "the Brush's Alt stand-in names its pointer");
    let foreground = h.state().session.tools.foreground;
    for tool in [Tool::Rectangle, Tool::EllipseShape, Tool::Triangle, Tool::Polygon, Tool::Star, Tool::Line, Tool::CustomShape] {
        h.state_mut().ui.tool = tool;
        let plain = pointer(&mut h, 100.0, Modifiers::NONE);
        assert_ne!(plain, eyedropper, "{tool:?}: its own pointer without Alt");
        assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), eyedropper, "{tool:?}: Alt");
        assert_eq!(pointer(&mut h, 100.0, Modifiers::NONE), plain, "{tool:?}: Alt released");
    }
    assert_eq!(h.state().session.tools.foreground, foreground, "hovering samples nothing");
}

#[test]
fn alt_keeps_the_shape_tools_pointer_where_the_press_does_not_sample() {
    let mut h = harness(Tool::Rectangle);
    let own = pointer(&mut h, 100.0, Modifiers::NONE);
    assert_eq!(pointer(&mut h, -20.0, Modifiers::ALT), pointer(&mut h, -20.0, Modifiers::NONE), "off the image");
    h.state_mut().ui.tool_options.shape_mode = VectorMode::Pixels;
    assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), own, "Pixels mode draws");
    h.state_mut().ui.tool_options.shape_mode = VectorMode::Shape;
    h.state_mut().run("shape.create", json!({"kind": "rect", "rect": [50, 50, 100, 80], "fill": "#ff0000"})).unwrap();
    assert!(crate::vector_ui::active_shape_path(h.state()).is_some(), "a shape layer is active");
    let own = pointer(&mut h, 350.0, Modifiers::NONE);
    assert_eq!(pointer(&mut h, 350.0, Modifiers::ALT), own, "a shape layer active: Alt subtracts");
}

/// Over a transparent pixel the averaged sample box decides, and its kept answer follows an edit under a still pointer.
#[test]
fn over_transparency_the_pointer_follows_the_sample_box_and_edits() {
    let mut h = harness(Tool::Rectangle);
    h.state_mut().run("file.new", json!({"width": 400, "height": 300, "background": "transparent"})).unwrap();
    h.run_steps(4);
    h.state_mut().ui.tool = Tool::Rectangle;
    h.state_mut().ui.tool_options.eyedropper.size = SampleSize::Avg11;
    let own = pointer(&mut h, 100.0, Modifiers::NONE);
    assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), own, "nothing to pick");
    // Paint beside the pointer's pixel, inside its 11 by 11 box.
    h.state_mut().run("select.rect", json!({"x": 102, "y": 100, "width": 60, "height": 100})).unwrap();
    h.state_mut().run("edit.fill", json!({"color": "#ff0000"})).unwrap();
    h.state_mut().run("select.deselect", json!({})).unwrap();
    assert_ne!(pointer(&mut h, 100.0, Modifiers::ALT), own, "the box holds paint now");
    h.state_mut().ui.tool_options.eyedropper.size = SampleSize::Point;
    assert_eq!(pointer(&mut h, 100.0, Modifiers::ALT), own, "a Point Sample still finds nothing");
}

/// A `side` × `side` transparent document with `paint` filled red.
fn painted(side: u32, paint: Option<Rect>) -> Document {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": side, "height": side, "background": "transparent"})).unwrap();
    let st = app.session.active().unwrap();
    let (mut doc, layer) = ((*st.doc).clone(), st.active_layer.unwrap());
    if let Some(paint) = paint {
        doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(paint, &[1.0, 0.0, 0.0, 1.0]);
    }
    doc
}

#[test]
fn hovering_finds_a_colour_exactly_where_the_press_does() {
    let side = 1200;
    let all = Rect::new(0, 0, side, side);
    let speck = Rect::new(600, 600, 601, 601);
    let patch = Rect::new(560, 560, 640, 640);
    let far = Rect::new(900, 900, 1000, 1000);
    for (paint, size, zoom, finds) in [
        (all, SampleSize::Avg101, 0.1, true),
        (patch, SampleSize::Avg101, 0.1, true),
        (far, SampleSize::Avg101, 0.1, true),
        (speck, SampleSize::Avg101, 0.1, false),
        (speck, SampleSize::Avg31, 1.0, false),
        (speck, SampleSize::Avg3, 1.0, true),
        (speck, SampleSize::Point, 1.0, true),
        (far, SampleSize::Point, 0.1, false),
    ] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.add_document(painted(side as u32, Some(paint)), None);
        app.sync_views();
        app.ui.views[0].zoom = zoom;
        app.ui.tool_options.eyedropper.size = size;
        let at = [600.5, 600.5];
        assert_eq!(eyedropper_color(&mut app, at).is_some(), finds, "the press: {paint:?} {size:?} at {zoom}");
        assert_eq!(eyedropper_finds_color(&mut app, at), finds, "the hover: {paint:?} {size:?} at {zoom}");
    }
}

/// A saved copy opened after its original closed can have the same document id, revision and layer id.
#[test]
fn a_reopened_document_does_not_get_the_closed_ones_answer() {
    let blank = painted(100, None);
    let mut copy = blank.clone();
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.add_document(blank, None);
    app.sync_views();
    let state = |app: &PhotocraftApp| app.session.active().map(|st| (st.doc.id, st.revision, st.active_layer)).unwrap();
    let first = state(&app);
    copy.layer_mut(first.2.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 100, 100), &[1.0, 0.0, 0.0, 1.0]);
    assert!(!eyedropper_finds_color(&mut app, [50.5, 50.5]), "the blank document");
    drop(app.session.close(0));
    app.session.add_document(copy, None);
    app.sync_views();
    assert_eq!(state(&app), first, "the copy looks like the closed document");
    assert!(eyedropper_finds_color(&mut app, [50.5, 50.5]), "the painted copy");
}

/// Paint beside a large box shares coverage cells with it; paint in the same cells but inside the box counts, and so does
/// a line of one pixel in the box.
#[test]
fn a_large_box_counts_only_the_paint_inside_it() {
    let column = |x: i32, width: i32| Rect::new(x, 0, x + width, 4200);
    // The box is 1892..2212 both ways, the cells 16 pixels wide.
    for (paint, finds) in [(column(2212, 4), false), (column(2208, 4), true), (column(1888, 4), false), (column(1892, 4), true), (column(2003, 1), true)] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.add_document(painted(4200, Some(paint)), None);
        app.sync_views();
        app.ui.views[0].zoom = 0.1;
        app.ui.tool_options.eyedropper.size = SampleSize::Avg31;
        let at = [2051.5, 2051.5];
        assert_eq!(eyedropper_color(&mut app, at).is_some(), finds, "the press: {paint:?}");
        assert_eq!(eyedropper_finds_color(&mut app, at), finds, "the hover: {paint:?}");
    }
}

/// The coverage cells cut off by the edge of the canvas weigh only what is left of them.
#[test]
fn an_uneven_canvas_weighs_its_pixels_evenly() {
    let doc = painted(1000, Some(Rect::new(999, 0, 1000, 1000)));
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.add_document(doc, None);
    app.sync_views();
    app.ui.views[0].zoom = 0.05;
    app.ui.tool_options.eyedropper.size = SampleSize::Avg101;
    assert!(eyedropper_color(&mut app, [500.5, 500.5]).is_none(), "the press");
    assert!(!eyedropper_finds_color(&mut app, [500.5, 500.5]), "the hover");
}

/// On one pixel of very faint paint an average rounds to nothing and a Point Sample does not, over the same box.
#[test]
fn a_new_sample_size_over_the_same_box_is_judged_again() {
    let mut doc = painted(1, None);
    let layer = doc.walk()[0].2.id;
    let faint = doc.layer_mut(layer).unwrap();
    faint.opacity = 0.25;
    faint.surface_mut().unwrap().fill_rect(Rect::new(0, 0, 1, 1), &[1.0, 0.0, 0.0, 1.0 / 255.0]);
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.add_document(doc, None);
    app.sync_views();
    for (size, finds) in [(SampleSize::Avg3, false), (SampleSize::Point, true)] {
        app.ui.tool_options.eyedropper.size = size;
        assert_eq!(eyedropper_color(&mut app, [0.5, 0.5]).is_some(), finds, "the press: {size:?}");
        assert_eq!(eyedropper_finds_color(&mut app, [0.5, 0.5]), finds, "the hover: {size:?}");
    }
}

/// Paint that only just rounds to a colour, or only just does not, is judged as the press does, not by rounded means.
#[test]
fn paint_at_the_cutoff_is_judged_as_the_press_does() {
    // 510 of 510 × 510 pixels are the least that count. 120 of 300 × 220 do not, but would in the middle of the box alone.
    let least = [Rect::new(496, 0, 505, 56), Rect::new(496, 56, 502, 57)];
    let middle = [Rect::new(150, 110, 160, 122)];
    for (size, paint, zoom, at, finds) in [((510, 510), &least[..], 0.1, [255.5, 255.5], true), ((300, 220), &middle[..], 0.02, [150.5, 110.5], false)] {
        let mut doc = painted(510, None);
        (doc.size.width, doc.size.height) = size;
        let layer = doc.walk()[0].2.id;
        for paint in paint {
            doc.layer_mut(layer).unwrap().surface_mut().unwrap().fill_rect(*paint, &[1.0, 0.0, 0.0, 1.0]);
        }
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.session.add_document(doc, None);
        app.sync_views();
        app.ui.views[0].zoom = zoom;
        app.ui.tool_options.eyedropper.size = SampleSize::Avg101;
        assert_eq!(eyedropper_color(&mut app, at).is_some(), finds, "the press: {size:?}");
        assert_eq!(eyedropper_finds_color(&mut app, at), finds, "the hover: {size:?}");
    }
}
