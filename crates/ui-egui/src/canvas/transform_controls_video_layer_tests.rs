//! #27189: Move › Show Transform Controls frames the whole canvas on a video layer with pixels, as measured in the
//! reference application, and a handle drag still scales the layer with the grip under the pointer.

use egui::Modifiers;
use serde_json::json;

use super::frame;
use crate::PhotocraftApp;
use crate::canvas::testing;
use crate::state::Tool;

const CANVAS: [f64; 4] = [0.0, 0.0, 800.0, 600.0];
const PAINTED: [f64; 4] = [450.0, 300.0, 650.0, 450.0];

/// The measured document: 800 x 600 with pixels at 450,300 to 650,450 on the layer `layer` makes.
fn app_with(layer: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 800, "height": 600, "background": "white"})).unwrap();
    app.sync_views();
    app.ui.extras.rulers = false;
    app.ui.extras.snap = false;
    app.ui.tool = Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app.run(layer, json!({})).unwrap();
    app
}

fn paint(app: &mut PhotocraftApp) {
    app.run("select.rect", json!({"x": 450, "y": 300, "width": 200, "height": 150})).unwrap();
    app.run("edit.fill", json!({"contents": "color", "color": "#2950b3"})).unwrap();
    app.run("select.deselect", json!({})).unwrap();
}

fn video_app() -> Box<PhotocraftApp> {
    let mut app = app_with("layer.videoLayers.newBlankVideoLayer");
    paint(&mut app);
    app
}

fn framed(app: &PhotocraftApp) -> Option<[f64; 4]> {
    frame(app).map(|r| [r.x0, r.y0, r.x1, r.y1])
}

fn painted_bounds(app: &PhotocraftApp) -> [i32; 4] {
    let st = app.session.active().unwrap();
    let b = photocraft_engine::transform_cmds::content_frame(&st.doc, st.doc.layer(st.active_layer.unwrap()).unwrap());
    [b.x0, b.y0, b.x1, b.y1]
}

#[test]
fn a_video_layer_with_pixels_is_framed_by_the_canvas_and_an_empty_one_by_nothing() {
    let mut app = app_with("layer.videoLayers.newBlankVideoLayer");
    assert_eq!(framed(&app), None);
    paint(&mut app);
    assert_eq!(framed(&app), Some(CANVAS));
}

#[test]
fn pixel_layers_and_smart_objects_keep_their_own_box() {
    let mut app = app_with("layer.new.layer");
    paint(&mut app);
    assert_eq!(framed(&app), Some(PAINTED));
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    assert_eq!(framed(&app), Some(PAINTED));
}

/// Not measured in the reference application, so these keep the box they had.
#[test]
fn a_selection_a_second_layer_and_loaded_footage_keep_the_content_box() {
    let mut app = video_app();
    app.run("select.rect", json!({"x": 500, "y": 320, "width": 50, "height": 40})).unwrap();
    assert_eq!(framed(&app), Some([500.0, 320.0, 550.0, 360.0]));

    let mut app = video_app();
    let video = app.session.active().unwrap().active_layer.unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    paint(&mut app);
    app.run("layer.select", json!({"layer": video.0, "mode": "add"})).unwrap();
    assert_eq!(framed(&app), Some(PAINTED));

    let mut app = video_app();
    app.session
        .edit("Footage", |doc, active| {
            let video = active.and_then(|id| doc.layer_mut(id)).and_then(|l| l.video.as_mut()).unwrap();
            video.source = photocraft_doc::VideoSource::File { path: "clip.gif".into() };
            Ok(())
        })
        .unwrap();
    assert_eq!(framed(&app), Some(PAINTED));
}

/// The session opens on the box the grip was on: on the pixels' own box instead, the first pointer move would stretch
/// them over the canvas.
#[test]
fn dragging_a_canvas_corner_scales_the_pixels_with_the_canvas() {
    let mut app = video_app();
    let steps = |app: &PhotocraftApp| app.session.active().unwrap().history.past_len();
    let before = steps(&app);
    testing::press(&mut app, [800.0, 600.0], Modifiers::NONE);
    testing::move_to(&mut app, [600.0, 450.0], Modifiers::NONE);
    testing::move_to(&mut app, [400.0, 300.0], Modifiers::NONE);
    testing::release(&mut app, [400.0, 300.0], Modifiers::NONE);
    let quad = app.ui.transform.as_ref().expect("the drag starts Free Transform").quad_array();
    for (corner, at) in quad.iter().zip([[0.0, 0.0], [400.0, 0.0], [400.0, 300.0], [0.0, 300.0]]) {
        assert!((corner[0] - at[0]).abs() < 1.0 && (corner[1] - at[1]).abs() < 1.0, "{quad:?}");
    }
    crate::transform_tool::commit(&mut app);
    assert_eq!(steps(&app), before + 1);
    let scaled = painted_bounds(&app);
    for (edge, at) in scaled.iter().zip([225, 150, 325, 225]) {
        assert!((edge - at).abs() <= 2, "{scaled:?}");
    }
}

#[test]
fn a_drag_previews_the_pixels_past_the_canvas_too() {
    let mut app = video_app();
    app.run("layer.translate", json!({"dx": 250, "dy": 0})).unwrap();
    assert_eq!(framed(&app), Some(CANVAS));
    app.session.set_cooperative_jobs(true);
    testing::press(&mut app, [800.0, 600.0], Modifiers::NONE);
    testing::move_to(&mut app, [780.0, 585.0], Modifiers::NONE);
    testing::frame(&mut app);
    let blue = Some(egui::Color32::from_rgb(0x29, 0x50, 0xb3));
    for at in [[750, 350], [850, 350]] {
        assert_eq!(crate::transform_tool::moving_texel(&app, at).0, blue, "{at:?}");
    }
}

#[test]
fn hidden_controls_frame_no_video_layer() {
    let hide: [fn(&mut PhotocraftApp); 4] = [
        |app| app.ui.tool_options.move_show_transform = false,
        |app| app.ui.view.extras = false,
        |app| app.ui.tool = Tool::Brush,
        |app| {
            let id = app.session.active().unwrap().active_layer.unwrap();
            app.run("layer.hideLayers", json!({"layer": id.0})).unwrap();
        },
    ];
    for (case, hide) in hide.iter().enumerate() {
        let mut app = video_app();
        assert_eq!(framed(&app), Some(CANVAS));
        hide(&mut app);
        assert_eq!(framed(&app), None, "case {case}");
    }
}

/// Warp stretches the texels over its mesh, so the mesh takes the area they cover; the box comes back on the canvas.
#[test]
fn warp_from_the_controls_keeps_the_pixels_past_the_canvas_in_place() {
    let mut app = video_app();
    app.run("layer.translate", json!({"dx": 250, "dy": 0})).unwrap();
    let ctx = app.ctx().clone();
    crate::transform_tool::begin_from_controls(&mut app, &ctx).unwrap();
    crate::transform_tool::begin_warp(&mut app, &ctx).unwrap();
    let bounds = app.ui.transform.as_ref().unwrap().session.warp().expect("Warp mode").warp.bounds;
    assert_eq!(bounds, [0.0, 0.0, 900.0, 600.0]);
    let (texel, _) = crate::transform_tool::moving_texel(&app, [850, 350]);
    assert_eq!(texel, Some(egui::Color32::from_rgb(0x29, 0x50, 0xb3)));

    crate::transform_tool::leave_warp(&mut app);
    let t = app.ui.transform.as_ref().unwrap();
    assert!(t.session.warp().is_none());
    assert_eq!(t.rect_array(), CANVAS);
    assert_eq!(t.quad_array(), [[0.0, 0.0], [800.0, 0.0], [800.0, 600.0], [0.0, 600.0]]);
}
