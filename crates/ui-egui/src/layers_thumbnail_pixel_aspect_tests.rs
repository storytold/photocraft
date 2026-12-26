//! #27931: a pixel layer's thumbnail is squashed or stretched like the canvas under View > Pixel Aspect Ratio
//! Correction.

use craft::layers::ui::thumbs::{LayerThumb, ThumbContents};
use craft::layers::ui::tree::{LayerPart, LayerTree};
use craft::ui::primitives::textures::{Revision, ThumbRender, ThumbRequest, ThumbSource};
use photocraft_engine::Session;
use serde_json::json;

use crate::PhotocraftApp;
use crate::layers_panel_nodes::{harness, thumb};
use crate::panels::layers_tree::{PhotoLayers, PhotoThumbs};

/// The thumbnail box's shape, the picture's size and its revision for the active layer.
fn thumbnail(app: &PhotocraftApp) -> (Option<craft::ui::list::ThumbAspect>, [usize; 2], Revision) {
    let st = app.session.active().unwrap();
    let key = LayerThumb::pixels(st.active_layer.unwrap(), ThumbContents::EntireDocument);
    let request = ThumbRequest::for_cell(32.0, 1.0);
    let thumbs = PhotoThumbs::new(app, &st.doc);
    let ThumbRender::Ready(image) = thumbs.render(&key, &request) else { panic!("a pixel layer renders a picture") };
    let tree = PhotoLayers::new(app, st, &app.ui.layer_filter, false, None);
    (tree.thumb_aspect(&key), image.size, thumbs.revision(&key, &request))
}

#[test]
fn a_pixel_layer_thumbnail_takes_the_pixel_aspect_while_correction_is_on() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    let shape = |w, h| Some(craft::ui::list::ThumbAspect::of_size(w, h));
    app.ui.view.pixel_aspect_correction = true;
    let (aspect, square, before) = thumbnail(&app);
    assert_eq!(aspect, shape(400.0, 300.0));
    assert!(square[0] > square[1], "{square:?}");

    app.ui.view.pixel_aspect = "custom:0.1:Narrow".into();
    let (aspect, narrow, revision) = thumbnail(&app);
    assert_eq!(aspect, shape(40.0, 300.0));
    assert!(narrow[0] * 7 < narrow[1], "{narrow:?}");
    assert_ne!(revision, before, "the picture is made again");

    app.ui.view.pixel_aspect = "custom:2:Wide".into();
    let (aspect, wide, _) = thumbnail(&app);
    assert_eq!(aspect, shape(800.0, 300.0));
    assert!(wide[0] > wide[1] * 2, "{wide:?}");

    app.ui.view.pixel_aspect_correction = false;
    let (aspect, off, _) = thumbnail(&app);
    assert_eq!(aspect, shape(400.0, 300.0));
    assert_eq!(off, square);
}

/// Masks and pictures clipped to the layer's bounds keep their shape.
#[test]
fn other_thumbnails_keep_their_shape() {
    let mut app = PhotocraftApp::new(Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    app.ui.view.pixel_aspect_correction = true;
    app.ui.view.pixel_aspect = "custom:0.1:Narrow".into();
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    let tree = PhotoLayers::new(&app, st, &app.ui.layer_filter, false, None);
    for key in [LayerThumb::mask(layer), LayerThumb::pixels(layer, ThumbContents::LayerBounds)] {
        assert_eq!(tree.thumb_aspect(&key), Some(craft::ui::list::ThumbAspect::of_size(400.0, 300.0)), "{key:?}");
    }
}

/// The open panel follows the menu's factor and the Correction switch without any change to the document.
#[test]
fn the_panel_follows_the_factor_and_the_switch_at_once() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Pix"})).unwrap();
    let mut h = harness(s);
    let ctx = h.ctx.clone();
    let mut ratio_after = |id: &str, params: serde_json::Value| {
        crate::menus::invoke(h.state_mut(), &ctx, id, params).unwrap();
        h.run_steps(4);
        let picture = thumb(&h, "Pix", LayerPart::Pixels).shrink(1.0);
        picture.width() / picture.height()
    };
    let square = ratio_after("view.pixelAspectRatioCorrection", json!({"on": true}));
    let wide = ratio_after("view.pixelAspectRatio.anamorphic2To1", json!({}));
    let off = ratio_after("view.pixelAspectRatioCorrection", json!({"on": false}));
    assert!(wide > square * 1.6, "twice as wide for its height: {square} to {wide}");
    assert!((off - square).abs() < 0.01, "square pixels again: {square} to {off}");
}
