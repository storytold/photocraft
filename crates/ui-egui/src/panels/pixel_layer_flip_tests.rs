//! #31696: Properties › Transform has Flip Horizontal and Flip Vertical buttons for a pixel layer.

use egui::accesskit::Role;
use egui::vec2;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use crate::{PhotocraftApp, Services, Tool};

type H = Harness<'static, Box<PhotocraftApp>>;

const NAMES: [&str; 2] = ["Flip Horizontal", "Flip Vertical"];

/// An 800 x 600 document with a white Background and a pixel layer from 100,100 to 300,250, with a blue mark in its top left.
fn harness() -> H {
    let mut h = Harness::builder().with_size(vec2(1400.0, 900.0)).with_pixels_per_point(1.0).with_step_dt(1.0 / 60.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), Services::default());
        app.run("file.new", json!({"width": 800, "height": 600})).unwrap();
        app.run("layer.new.layer", json!({})).unwrap();
        for (width, height, color) in [(200, 150, "#cc6644"), (20, 20, "#0000ff")] {
            app.run("select.rect", json!({"x": 100, "y": 100, "width": width, "height": height})).unwrap();
            app.run("edit.fill", json!({"color": color})).unwrap();
        }
        app.run("select.deselect", json!({})).unwrap();
        app.ui.tool = Tool::Move;
        app
    });
    h.run_steps(5);
    h
}

/// Whether the panel's button `name` can be clicked; `None` when there is none.
fn button(h: &H, name: &str) -> Option<bool> {
    h.query_by_role_and_label(Role::Button, name).map(|node| !node.accesskit_node().is_disabled())
}

/// In which corner of the layer the mark is: right, bottom. And the layer's bounds.
fn mark(h: &H) -> ([bool; 2], [i32; 4]) {
    let st = h.state().session.active().unwrap();
    let surface = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
    let blue = |x: i32, y: i32| surface.pixel(x, y)[2] > 0.9;
    let corners = [[false, false], [true, false], [false, true], [true, true]];
    let found: Vec<_> = corners.into_iter().filter(|[right, bottom]| blue(if *right { 290 } else { 110 }, if *bottom { 240 } else { 110 })).collect();
    let r = surface.content_bounds();
    (found[0], [r.x0, r.y0, r.x1, r.y1])
}

#[test]
fn each_button_mirrors_the_layer_in_place_as_one_step() {
    let mut h = harness();
    // Also with an alpha channel targeted: the page's own layer is flipped, not the channel.
    let app = h.state_mut();
    app.run("select.rect", json!({"x": 10, "y": 10, "width": 30, "height": 30})).unwrap();
    app.run("select.saveSelection", json!({"name": "Saved"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.session.active_mut().unwrap().channel_view.target = photocraft_engine::channel_cmds::ChannelTarget::Alpha(0);
    h.run_steps(3);
    let channels = h.state().session.active().unwrap().doc.channels.clone();
    let bounds = [100, 100, 300, 250];
    assert_eq!(mark(&h), ([false, false], bounds));
    for (name, corner) in NAMES.into_iter().zip([[true, false], [true, true]]) {
        let before = h.state().session.active().unwrap().history.past_len();
        assert_eq!(button(&h, name), Some(true), "{name}");
        // The panel can have scrolled the button out of view.
        h.get_by_role_and_label(Role::Button, name).click_accesskit();
        h.run_steps(5);
        assert_eq!(mark(&h), (corner, bounds), "{name}: {}", h.state().ui.status);
        let history = &h.state().session.active().unwrap().history;
        assert_eq!((history.past_len(), history.undo_label()), (before + 1, Some(name)));
    }
    assert_eq!(h.state().session.active().unwrap().doc.channels, channels);
    // The layer decides, whatever the channel allows.
    for (props, works) in
        [(json!({"locks": {"all": true}}), false), (json!({"locks": {"all": false}, "visible": false}), false), (json!({"visible": true}), true)]
    {
        h.state_mut().run("layer.setProps", props.clone()).unwrap();
        h.run_steps(5);
        assert_eq!(NAMES.map(|name| button(&h, name)), [Some(works); 2], "{props}");
    }
    // Two targeted colour channels block both flips, like Edit › Transform.
    h.state_mut().run("channel.target", json!({"colors": [0, 1]})).unwrap();
    let st = h.state().session.active().unwrap();
    let (doc, steps) = (st.doc.clone(), st.history.past_len());
    h.run_steps(5);
    for name in NAMES {
        assert_eq!(button(&h, name), Some(false), "two colour channels: {name}");
        h.get_by_role_and_label(Role::Button, name).click_accesskit();
        h.run_steps(5);
    }
    let st = h.state().session.active().unwrap();
    assert!(st.doc == doc, "the layer is unchanged");
    assert_eq!(st.history.past_len(), steps);
    h.state_mut().run("channel.target", json!({"channel": "red"})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(true); 2], "one colour channel");
}

/// Not measured, so as before.
#[test]
fn a_linked_layer_has_no_buttons_and_an_empty_one_greyed_ones() {
    let mut h = harness();
    let app = h.state_mut();
    let shown = app.session.active().unwrap().active_layer.unwrap();
    let empty = app.run("layer.new.layer", json!({})).unwrap()["layer"].as_u64().unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(false); 2], "nothing to flip");
    let app = h.state_mut();
    app.run("layer.select", json!({"layer": shown.0, "mode": "add"})).unwrap();
    app.run("layer.linkLayers", json!({})).unwrap();
    app.run("layer.select", json!({"layer": shown.0})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [None; 2], "linked");
    let app = h.state_mut();
    app.run("layer.delete", json!({"layer": empty})).unwrap();
    app.run("layer.select", json!({"layer": shown.0})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(true); 2], "no partner left");
    let app = h.state_mut();
    let background = app.session.active().unwrap().doc.background().unwrap().id;
    app.run("layer.select", json!({"layer": background.0, "mode": "add"})).unwrap();
    assert_eq!(app.run("layer.linkLayers", json!({})).unwrap()["linked"], true);
    app.run("layer.select", json!({"layer": shown.0})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [None; 2], "linked to the Background only");
}

#[test]
fn an_empty_layer_can_flip_when_its_mask_supplies_a_frame() {
    let mut h = harness();
    let app = h.state_mut();
    app.run("layer.new.layer", json!({})).unwrap();
    app.run("layer.layerMask.revealAll", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(false); 2], "uniform mask");

    let app = h.state_mut();
    app.run("layer.layerMask.delete", json!({})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 100, "width": 100, "height": 80})).unwrap();
    app.run("layer.layerMask.revealSelection", json!({})).unwrap();
    app.run("channel.target.composite", json!({})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(true); 2], "mask provides the frame");
    for (x, works) in [(200, false), (199, true)] {
        h.state_mut().run("select.rect", json!({"x": x, "y": 120, "width": 100, "height": 50})).unwrap();
        h.run_steps(5);
        assert_eq!(NAMES.map(|name| button(&h, name)), [Some(works); 2], "selection starts at {x}");
    }
}

#[test]
fn the_buttons_are_greyed_while_a_box_is_open_and_missing_on_the_background() {
    let mut h = harness();
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(true); 2]);
    h.state_mut().run("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(false); 2], "locked");
    h.state_mut().run("layer.setProps", json!({"locks": {"all": false}})).unwrap();
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "edit.freeTransform", json!({})).unwrap();
    h.run_steps(5);
    // The transform's own bars have buttons of these names too.
    let panel = |name| h.query_all_by_role_and_label(Role::Button, name).any(|node| node.accesskit_node().is_disabled());
    assert!(NAMES.into_iter().all(panel), "a box is open");
    crate::transform_tool::cancel(h.state_mut());
    for on in [true, false] {
        crate::canvas::compare_split::command(h.state_mut(), &json!({"on": on})).unwrap();
        h.run_steps(5);
        assert_eq!(NAMES.map(|name| button(&h, name)), [Some(!on); 2], "compared with the opened image: {on}");
    }
    let background = h.state().session.active().unwrap().doc.background().unwrap().id;
    h.state_mut().run("layer.select", json!({"layer": background.0})).unwrap();
    h.run_steps(5);
    assert_eq!(NAMES.map(|name| button(&h, name)), [None; 2], "the Background");
}

#[test]
fn a_pending_crop_greys_the_buttons() {
    use craft::behavior::{geometry::CropBox, kurbo::Rect as DocRect};
    let mut h = harness();
    h.state_mut().ui.tool = Tool::Crop;
    h.run_steps(5);
    h.state_mut().canvas_tools.crop.tool.crop_to(CropBox::new(DocRect::new(100.0, 100.0, 200.0, 160.0), 0.0));
    h.run_steps(5);
    assert!(crate::crop_ui::pending(h.state()));
    assert_eq!(NAMES.map(|name| button(&h, name)), [Some(false); 2]);
}

/// The command flips the selected pixels, so a selection beside them leaves nothing to flip.
#[test]
fn a_selection_without_pixels_of_the_layer_greys_the_buttons() {
    let mut h = harness();
    for (x, works) in [(400, false), (250, true)] {
        h.state_mut().run("select.rect", json!({"x": x, "y": 120, "width": 100, "height": 50})).unwrap();
        h.run_steps(5);
        assert_eq!(NAMES.map(|name| button(&h, name)), [Some(works); 2], "from {x}");
    }
}
