//! #19851: in a Multichannel document each ink's thumbnail reads dark where the ink prints and
//! white where there is none, as the reference shows them. Before, they drew the stored ink density
//! as grey, so ink came out white and paper black. Alpha channel and Quick Mask thumbnails keep
//! their stored values. #20455: spot channels in other modes read their ink dark the same way.

use craft::ui::primitives::textures::{ThumbRender, ThumbRequest, ThumbSource};
use serde_json::json;

use super::{ChannelThumbs, Row};
use crate::PhotocraftApp;

/// The test document of the issue: 200 x 100 px, the left half red (255,0,0) and the right half
/// blue (0,0,255), converted to Multichannel from `mode`.
fn multichannel_app(mode: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": mode, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Halves"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#ff0000"})).unwrap();
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    app.run("select.rect", json!({"x": 100, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("tools.setColors", json!({"foreground": "#0000ff"})).unwrap();
    app.run("edit.fill", json!({"contents": "foreground"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    app
}

/// The grey level of the rendered thumbnail of `row` at the horizontal `fraction` of its width.
fn level_at(app: &PhotocraftApp, row: Row, fraction: f32) -> u8 {
    let st = app.session.active().unwrap();
    let source = ChannelThumbs::new(app, st);
    let request = ThumbRequest::for_cell(56.0, 1.0);
    let ThumbRender::Ready(img) = source.render(&row, &request) else { panic!("{row:?} renders at once") };
    let x = ((img.size[0] as f32 * fraction) as usize).min(img.size[0] - 1);
    img[(x, img.size[1] / 2)].r()
}

/// "White" or "black" as the issue words it, allowing the thumbnail's resampling a margin.
fn assert_ink(app: &PhotocraftApp, row: Row, ink_on_left: bool, what: &str) {
    let (left, right) = (level_at(app, row, 0.2), level_at(app, row, 0.8));
    let (printed, paper) = if ink_on_left { (left, right) } else { (right, left) };
    assert!(printed <= 40, "{what}: ink prints dark, got {printed}");
    assert!(paper >= 215, "{what}: no ink reads white, got {paper}");
}

#[test]
fn multichannel_ink_thumbnails_read_dark_where_the_ink_prints() {
    let app = multichannel_app("rgb");
    let names: Vec<String> = app.session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Cyan", "Magenta", "Yellow"]);
    // Red is printed with magenta and yellow: cyan has nothing on the red half and prints on the
    // blue half; yellow prints on red and has nothing on blue; magenta prints on both.
    assert_ink(&app, Row::Alpha(0), false, "Cyan");
    assert!(level_at(&app, Row::Alpha(1), 0.2) <= 40 && level_at(&app, Row::Alpha(1), 0.8) <= 40, "Magenta prints on both halves");
    assert_ink(&app, Row::Alpha(2), true, "Yellow");
}

#[test]
fn a_white_document_converted_from_cmyk_shows_no_ink() {
    // A white CMYK document has no ink on any plate. Today its four ink thumbnails are black (the
    // issue's "four black thumbnails"): with ink read dark, no ink reads white.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "cmyk", "background": "white"})).unwrap();
    app.run("image.mode.multichannel", json!({})).unwrap();
    let names: Vec<String> = app.session.active().unwrap().doc.channels.iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["Cyan", "Magenta", "Yellow", "Black"]);
    for (i, name) in names.iter().enumerate() {
        assert_eq!(level_at(&app, Row::Alpha(i), 0.5), 255, "{name}: no ink reads white");
    }
}

#[test]
fn alpha_channel_thumbnails_keep_their_stored_value() {
    // An alpha channel added after the conversion is not an ink: it shows its own value, white for
    // a filled channel, as before.
    let mut app = multichannel_app("rgb");
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    assert_eq!(level_at(&app, Row::Alpha(3), 0.5), 255, "a white alpha channel reads white, not inverted to black");
    // And its dark part stays dark: the stored value is what is shown, either way round.
    app.run("channel.target", json!({"channel": "Alpha 1"})).unwrap();
    app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
    app.run("edit.fill", json!({"contents": "black"})).unwrap();
    assert_eq!(level_at(&app, Row::Alpha(3), 0.2), 0, "a black half of the alpha channel reads black");
    assert_eq!(level_at(&app, Row::Alpha(3), 0.8), 255, "its white half reads white");
}

#[test]
fn spot_channel_thumbnails_read_ink_dark_in_every_mode() {
    // #20455: a spot channel stores ink (1 = solid ink) in every mode, not only in Multichannel,
    // so its thumbnail reads dark where the ink prints there too.
    for mode in ["rgb", "cmyk", "grayscale", "lab"] {
        let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
        app.run("file.new", json!({"width": 200, "height": 100, "mode": mode, "background": "white"})).unwrap();
        app.run("channel.newSpot", json!({"name": "Spot", "color": "#c8102e"})).unwrap();
        // `channel.newSpot` starts with no ink; store solid ink on the left half only. A spot channel takes the
        // fill as the tone it shows (#10152), so Black lays solid ink.
        app.run("channel.target", json!({"channel": "Spot"})).unwrap();
        app.run("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 100})).unwrap();
        app.run("edit.fill", json!({"contents": "black"})).unwrap();
        let i = app.session.active().unwrap().doc.channels.iter().position(|c| c.name == "Spot").unwrap();
        let (ink, paper) = (level_at(&app, Row::Alpha(i), 0.2), level_at(&app, Row::Alpha(i), 0.8));
        assert!(ink < paper, "{mode}: the spot ink ({ink}) reads darker than the paper ({paper})");
    }
}

#[test]
fn making_an_alpha_channel_a_spot_channel_refreshes_its_thumbnail() {
    // `channel.options` with `indicates: "spot"` flips the stored plane so the channel keeps the
    // gray it shows; the cached thumbnail must not be kept, and it keeps showing that gray.
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 100, "mode": "rgb", "background": "white"})).unwrap();
    app.run("channel.new", json!({"name": "Alpha 1", "fill": "white"})).unwrap();
    let request = ThumbRequest::for_cell(56.0, 1.0);
    let revision = |app: &PhotocraftApp| {
        let st = app.session.active().unwrap();
        ChannelThumbs::new(app, st).revision(&Row::Alpha(0), &request)
    };
    let (before, light) = (revision(&app), level_at(&app, Row::Alpha(0), 0.5));
    app.run("channel.options", json!({"channel": "Alpha 1", "indicates": "spot"})).unwrap();
    let (after, same) = (revision(&app), level_at(&app, Row::Alpha(0), 0.5));
    assert!(same.abs_diff(light) <= 2, "the spot channel ({same}) shows the same gray as the alpha channel ({light})");
    assert_ne!(before, after, "the thumbnail's revision changes with the new look");
}
