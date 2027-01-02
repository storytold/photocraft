//! #29365: the selected part of a layer that is not opaque, moved over the part that stays, shows
//! the layer's opacity, fill and style once while the box is open, as after the commit. Each case
//! compares what the open box shows with the document after the commit.

use photocraft_color::BlendMode;
use photocraft_doc::{Effect, FxCommon, Layer, LayerId};
use photocraft_geom::Rect;
use serde_json::json;

use super::in_place_preview_tests::{add, compare};
use super::several_preview_stack_order_tests::{document_at, move_box, open_box, preview_points};
use crate::PhotocraftApp;
use crate::tools::transform_tool::{commit, styled_composite};

/// The issue's blue, (77, 102, 255) in 8 bits.
const BLUE: [f32; 4] = [0.3, 0.4, 1.0, 1.0];

/// A point where the moved upper half of the square lands on its lower half.
const OVERLAP: (i32, i32) = (50, 65);

/// A white 200 × 160 px document at `depth` bits.
fn white(depth: u8) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 160, "depth": depth})).unwrap();
    app.sync_views();
    assert_eq!(document_at(&app, 5, 5), [255, 255, 255, 255], "a white Background");
    app
}

/// A layer at `depth` bits with `colour` over `rect`.
fn filled(name: &str, depth: u8, rect: Rect, colour: [f32; 4]) -> Layer {
    let format = if depth == 16 { photocraft_color::PixelFormat::RGBA16 } else { photocraft_color::PixelFormat::RGBA8 };
    let mut l = Layer::raster(name, format);
    l.surface_mut().unwrap().fill_rect(rect, &colour);
    l
}

/// The blue square at 20,20-80,80, at `depth` bits, `look` applied.
fn square(depth: u8, look: impl FnOnce(&mut Layer)) -> Layer {
    let mut l = filled("square", depth, Rect::new(20, 20, 80, 80), BLUE);
    look(&mut l);
    l
}

/// A Color Overlay at 50%.
fn overlay(l: &mut Layer) {
    l.effects.items = vec![Effect::ColorOverlay { common: FxCommon::new(BlendMode::Normal, 0.5), color: photocraft_color::Color::rgb(0.9, 0.6, 0.1) }];
    l.effects.enabled = true;
}

/// Selects the upper half of the square, opens the box and moves it down over the lower half.
fn move_upper_half(app: &mut PhotocraftApp) {
    app.session.execute("select.rect", json!({"x": 20, "y": 20, "width": 60, "height": 30})).unwrap();
    open_box(app);
    assert!(app.ui.transform.is_some(), "{}", app.ui.status);
    move_box(app, 0.0, 30.0);
}

/// The square on white, `look` applied, its upper half moved over its lower half, compared with the commit at `zoom`.
fn previews_as_committed(depth: u8, zoom: f32, look: impl FnOnce(&mut Layer)) {
    let mut app = white(depth);
    add(&mut app, square(depth, look));
    move_upper_half(&mut app);
    compare(&mut app, zoom);
}

/// The issue's case: blue at 50% over white. The overlap showed 122, 140, 255 in the box and 166, 179, 255 after OK.
#[test]
fn the_overlap_of_a_half_transparent_layer_shows_the_committed_colour() {
    let mut app = white(8);
    add(&mut app, square(8, |l| l.opacity = 0.5));
    move_upper_half(&mut app);
    let shown = preview_points(&app, 1.0, &[OVERLAP])[0];
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    let committed = document_at(&app, OVERLAP.0, OVERLAP.1);
    assert_eq!(committed, [166, 179, 255, 255], "the committed overlap: blue over blue, at 50% over white");
    assert_eq!(shown, committed, "the open box shows the committed overlap");
}

#[test]
fn a_selected_part_of_a_half_transparent_layer_previews_as_committed() {
    for zoom in [1.0, 0.5] {
        previews_as_committed(8, zoom, |l| l.opacity = 0.5);
    }
}

/// Other opacities, and the Fill opacity, which the commit also lays on the joined pixels once.
#[test]
fn other_opacities_and_the_fill_preview_as_committed() {
    for (opacity, fill) in [(0.25, 1.0), (0.75, 1.0), (1.0, 0.5), (0.8, 0.5)] {
        previews_as_committed(8, 1.0, |l| (l.opacity, l.fill_opacity) = (opacity, fill));
    }
}

#[test]
fn a_16_bit_layer_previews_as_committed() {
    previews_as_committed(16, 1.0, |l| l.opacity = 0.5);
}

/// A Color Overlay at 50% on a layer at 50%: the commit draws both over the joined pixels once.
#[test]
fn a_layer_with_a_colour_overlay_previews_as_committed() {
    previews_as_committed(8, 1.0, |l| {
        l.opacity = 0.5;
        overlay(l);
    });
}

/// A Color Overlay on an opaque layer (opacity and fill untouched): the style alone makes the box composite.
#[test]
fn an_opaque_layer_with_a_colour_overlay_previews_as_committed() {
    let mut app = white(8);
    add(&mut app, square(8, overlay));
    move_upper_half(&mut app);
    assert!(styled_composite(&app, 1.0).is_some(), "the style alone gives a composite");
    compare(&mut app, 1.0);
}

/// A box over two layers, the square at 50% and an opaque red one beside it, both moving their selected parts.
fn several(look: impl FnOnce(&mut Layer)) -> Box<PhotocraftApp> {
    let mut app = white(8);
    let a = add(&mut app, square(8, look));
    let b: LayerId = add(&mut app, filled("red", 8, Rect::new(110, 20, 150, 80), [0.9, 0.3, 0.3, 1.0]));
    app.session.execute("layer.select", json!({ "layer": a.0 })).unwrap();
    app.session.execute("layer.select", json!({ "layer": b.0, "mode": "add" })).unwrap();
    move_upper_half_of_both(&mut app);
    app
}

/// [`move_upper_half`] with the selection across both layers.
fn move_upper_half_of_both(app: &mut PhotocraftApp) {
    app.session.execute("select.rect", json!({"x": 0, "y": 20, "width": 200, "height": 30})).unwrap();
    open_box(app);
    assert_eq!(app.ui.transform.as_ref().unwrap().layers.len(), 2, "a box over two layers");
    move_box(app, 0.0, 30.0);
}

#[test]
fn several_layers_with_a_half_transparent_one_preview_as_committed() {
    for zoom in [1.0, 0.5] {
        let mut app = several(|l| l.opacity = 0.5);
        compare(&mut app, zoom);
    }
}

#[test]
fn several_layers_with_a_colour_overlay_preview_as_committed() {
    let mut app = several(|l| {
        l.opacity = 0.5;
        overlay(l);
    });
    compare(&mut app, 1.0);
}

/// The same with several layers: an opaque one with a Color Overlay, and an opaque red one.
#[test]
fn several_layers_with_an_opaque_one_with_a_colour_overlay_preview_as_committed() {
    let mut app = several(overlay);
    assert!(app.transform_preview.as_ref().unwrap().several.as_ref().unwrap().stack.is_some(), "the style alone gives a stack");
    compare(&mut app, 1.0);
}

/// Today's behaviour, kept: an opaque layer without a style keeps its moving texture over the document (no
/// composite), which already shows what the commit does.
#[test]
fn an_opaque_layer_keeps_its_moving_texture() {
    for depth in [8, 16] {
        let mut app = white(depth);
        add(&mut app, square(depth, |_| {}));
        move_upper_half(&mut app);
        assert!(styled_composite(&app, 1.0).is_none(), "{depth} bits: no composite");
        compare(&mut app, 1.0);
    }
}

/// Today's behaviour, kept: a box over several opaque layers keeps its one texture.
#[test]
fn several_opaque_layers_keep_their_one_texture() {
    let mut app = several(|_| {});
    assert!(app.transform_preview.as_ref().unwrap().several.as_ref().unwrap().stack.is_none(), "no stack");
    assert!(styled_composite(&app, 1.0).is_none(), "no composite");
    compare(&mut app, 1.0);
}

/// A box over two opaque layers, then the square set to 50% while the box is open: the box starts its stack and
/// shows the overlap as the commit does, as the box over one layer follows the same edit (autocraft-bot's review).
#[test]
fn several_layers_follow_an_opacity_change_while_the_box_is_open() {
    let mut app = several(|_| {});
    assert!(app.transform_preview.as_ref().unwrap().several.as_ref().unwrap().stack.is_none(), "no stack while both are opaque");
    let square = app.session.active().unwrap().doc.layers.iter().find(|l| l.name == "square").unwrap().id.0;
    app.run("layer.setProps", json!({"layer": square, "opacity": 0.5})).unwrap();
    crate::tools::transform_tool::follow_edits(&mut app);
    assert!(app.transform_preview.as_ref().unwrap().several.as_ref().unwrap().stack.is_some(), "the opacity change starts the stack");
    compare(&mut app, 1.0);
}
