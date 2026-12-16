//! Free Transform shows a layer in its blend mode while the box is open (#19869), through the real
//! session: a Multiply layer turned with the box darkens the layers under it as the committed layer
//! does, instead of showing as Normal until the commit.

use egui::ColorImage;
use photocraft_color::BlendMode;
use photocraft_doc::{Layer, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use craft::imaging::ui::transform_preview::StylePlan;

/// A 200 × 160 document on white: a green band over its left half (x < 100) on a layer of its own
/// and, over it, a 40 × 20 blue block at (80, 60) on the layer `blend`, half over the green and
/// half over the white.
fn app(blend: &str) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 160, "mode": "rgb", "depth": 8, "background": "white"})).unwrap();
    let fill = |app: &mut PhotocraftApp, name: &str, [x, y, w, h]: [u32; 4], color: &str| {
        app.run("layer.new.layer", json!({ "name": name })).unwrap();
        app.run("select.rect", json!({"x": x, "y": y, "width": w, "height": h})).unwrap();
        app.run("edit.fill", json!({ "color": color })).unwrap();
        app.run("select.deselect", json!({})).unwrap();
    };
    fill(&mut app, "green", [0, 0, 100, 160], "#00ff00");
    fill(&mut app, "blend", [80, 60, 40, 20], "#0000ff");
    let id = active(&app);
    app.run("layer.setProps", json!({ "blend": blend })).unwrap();
    assert_eq!(app.session.active().unwrap().doc.layer(id).unwrap().blend.label(), blend, "the blend mode is set");
    app.sync_views();
    app
}

fn active(app: &PhotocraftApp) -> LayerId {
    app.session.active().unwrap().active_layer.unwrap()
}

fn begin(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::transform_tool::begin(app, &ctx).unwrap();
}

fn edit_layer(app: &mut PhotocraftApp, f: impl FnOnce(&mut Layer)) {
    let id = active(app);
    app.session
        .edit("edit", |doc, _| {
            f(doc.layer_mut(id).unwrap());
            Ok(())
        })
        .unwrap();
}

/// Turn the box a quarter turn about the block's middle (100, 70): the block covers 90..110 × 50..90.
fn quarter_turn(app: &mut PhotocraftApp) {
    let (sin, cos) = 90f64.to_radians().sin_cos();
    let quad = [[-20.0, -10.0], [20.0, -10.0], [20.0, 10.0], [-20.0, 10.0]].map(|[x, y]: [f64; 2]| (100.0 + x * cos - y * sin, 70.0 + x * sin + y * cos));
    app.ui.transform.as_mut().unwrap().edit_box(|b| b.quad = quad.map(Into::into));
}

/// What the box draws for the moving layer, or `None` when it draws the bare pixels.
fn composite(app: &PhotocraftApp) -> Option<(ColorImage, StylePlan)> {
    composite_at(app, 1.0)
}

/// [`composite`] with the canvas shown at `zoom`: below 1 the box is composited at a reduced scale.
fn composite_at(app: &PhotocraftApp, zoom: f32) -> Option<(ColorImage, StylePlan)> {
    crate::transform_tool::styled_composite(app, zoom)
}

/// What the canvas shows at a document point while the box is open: the composite drawn over the
/// document under the box, as unmultiplied `[r, g, b, a]` in 0..=1.
fn shown(app: &PhotocraftApp, c: &(ColorImage, StylePlan), x: i32, y: i32) -> [f32; 4] {
    let (image, plan) = c;
    let under = &app.transform_preview.as_ref().unwrap().doc;
    let u = photocraft_compose::render(under, photocraft_geom::Rect::new(x, y, x + 1, y + 1)).px[0];
    let (px, py) = ((f64::from(x) * plan.scale).floor() as i32 - plan.shown.x0, (f64::from(y) * plan.scale).floor() as i32 - plan.shown.y0);
    let drawn = if px < 0 || py < 0 || px as usize >= image.size[0] || py as usize >= image.size[1] {
        [0.0; 4]
    } else {
        image.pixels[py as usize * image.size[0] + px as usize].to_array().map(|v| f32::from(v) / 255.0)
    };
    over(drawn, u)
}

/// Premultiplied `drawn` over straight `under`, unmultiplied.
fn over(drawn: [f32; 4], under: [f32; 4]) -> [f32; 4] {
    let a = drawn[3] + under[3] * (1.0 - drawn[3]);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let c = |i: usize| (drawn[i] + under[i] * under[3] * (1.0 - drawn[3])) / a;
    [c(0), c(1), c(2), a]
}

fn near(p: [f32; 4], rgb: [f32; 3]) -> bool {
    p[3] > 0.99 && p.iter().zip(rgb).all(|(a, b)| (a - b).abs() < 0.03)
}

const BLACK: [f32; 3] = [0.0, 0.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 1.0];
const CYAN: [f32; 3] = [0.0, 1.0, 1.0];
const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

/// The issue's case: a Multiply layer turned with the box keeps darkening what is under it. Blue
/// multiplied over green is black, over white blue; shown as Normal it would be blue on both.
#[test]
fn a_multiply_layer_turned_with_the_box_multiplies_the_layers_under_it() {
    // At half size the layers under the box are rendered reduced and the composite is lifted off
    // that render: the points checked lie inside uniform areas, so they show the same.
    for zoom in [1.0, 0.5] {
        let mut app = app("Multiply");
        begin(&mut app);
        for turned in [false, true] {
            if turned {
                quarter_turn(&mut app);
            }
            let c = composite_at(&app, zoom).expect("the Multiply layer is composited with the layers under it");
            assert_eq!(c.1.scale, f64::from(zoom), "composited at the shown size");
            let (left, right) = if turned { ((95, 70), (105, 70)) } else { ((90, 70), (110, 70)) };
            let (on_green, on_white) = (shown(&app, &c, left.0, left.1), shown(&app, &c, right.0, right.1));
            assert!(near(on_green, BLACK), "zoom={zoom} turned={turned}: over the green {on_green:?}");
            assert!(near(on_white, BLUE), "zoom={zoom} turned={turned}: over the white {on_white:?}");
            // Past the block the layers under the box show as they are.
            assert!(near(shown(&app, &c, 70, 70), GREEN) && near(shown(&app, &c, 130, 70), WHITE), "zoom={zoom} turned={turned}");
        }
    }
}

/// What the box shows is what the commit leaves: the turned Multiply layer over the layers under it.
#[test]
fn the_blended_preview_matches_the_committed_document() {
    for blend in ["Multiply", "Screen", "Difference"] {
        let mut app = app(blend);
        begin(&mut app);
        quarter_turn(&mut app);
        let c = composite(&app).unwrap_or_else(|| panic!("{blend}: composited"));
        let s = c.1.shown;
        assert_eq!(c.1.scale, 1.0, "{blend}: a small box at 100 % is composited at full size");
        let preview: Vec<[f32; 4]> = (s.y0..s.y1).flat_map(|y| (s.x0..s.x1).map(move |x| (x, y))).map(|(x, y)| shown(&app, &c, x, y)).collect();
        crate::transform_tool::commit(&mut app);
        assert!(app.ui.transform.is_none(), "{blend}: committed");
        let doc = &app.session.active().unwrap().doc;
        let committed = photocraft_compose::render(doc, photocraft_geom::Rect::new(s.x0, s.y0, s.x1, s.y1));
        assert_eq!(preview.len(), committed.px.len(), "{blend}");
        assert!(preview.len() >= 800, "{blend}: the box covers the block: {}", preview.len());
        let width = s.width() as usize;
        let differs = |(a, b): (&[f32; 4], &[f32; 4])| a.iter().zip(b).any(|(a, b)| (a - b).abs() > 0.03);
        // A quarter turn lands the pixels on pixels: inside, the preview is the commit; only the
        // outermost ring, where the box's edge may fall a hair off the pixel grid, may differ.
        for (i, pair) in preview.iter().zip(&committed.px).enumerate() {
            let (x, y) = (i % width, i / width);
            let ring = x == 0 || y == 0 || x + 1 == width || (i + width) >= preview.len();
            assert!(ring || !differs(pair), "{blend}: at ({}, {}) the preview shows {:?}, the commit {:?}", s.x0 + x as i32, s.y0 + y as i32, pair.0, pair.1);
        }
    }
}

/// A change of blend mode made while the box is open shows; back to Normal, the bare pixels are drawn.
#[test]
fn a_blend_mode_changed_while_the_box_is_open_shows() {
    let mut app = app("Multiply");
    begin(&mut app);
    assert!(near(shown(&app, &composite(&app).unwrap(), 90, 70), BLACK));
    edit_layer(&mut app, |l| l.blend = BlendMode::Screen);
    let c = composite(&app).expect("still composited in Screen");
    // Blue screened over green is cyan.
    assert!(near(shown(&app, &c, 90, 70), CYAN), "{:?}", shown(&app, &c, 90, 70));
    edit_layer(&mut app, |l| l.blend = BlendMode::Normal);
    assert!(composite(&app).is_none(), "Normal draws the bare pixels");
}

/// A group other than Pass Through composites its members on their own, so a blend mode inside it
/// does not meet the layers under the group: the box keeps the plain preview there. Inside a Pass
/// Through group it does.
#[test]
fn a_blend_mode_meets_the_layers_under_the_box_only_through_pass_through_groups() {
    // A Pass Through group the compositor renders on its own (a fill below 100 %) does not either.
    let cases: [(BlendMode, f32, bool); 3] = [(BlendMode::PassThrough, 1.0, true), (BlendMode::Normal, 1.0, false), (BlendMode::PassThrough, 0.5, false)];
    for (group_blend, fill, composited) in cases {
        let mut app = app("Multiply");
        app.session
            .edit("group", |doc, active| {
                let id = active.unwrap();
                let at = doc.layers.iter().position(|l| l.id == id).unwrap();
                let child = doc.layers.remove(at);
                let mut group = Layer::group("group", vec![child]);
                group.blend = group_blend;
                group.fill_opacity = fill;
                doc.layers.insert(at, group);
                Ok(())
            })
            .unwrap();
        // The box on the Multiply layer inside the group.
        begin(&mut app);
        assert_eq!(composite(&app).is_some(), composited, "{group_blend:?} at fill {fill}");
        if composited {
            assert!(near(shown(&app, &composite(&app).unwrap(), 90, 70), BLACK), "{group_blend:?}");
        }
    }
}

/// An edit of the moving layer.
type Setter = fn(&mut Layer);

/// A blend mode switched on while the box is open shows, as one switched to another does; switched
/// off again, the bare pixels are drawn.
#[test]
fn a_blend_mode_switched_on_while_the_box_is_open_shows() {
    let mut app = app("Normal");
    begin(&mut app);
    assert!(composite(&app).is_none(), "Normal draws the bare pixels");
    edit_layer(&mut app, |l| l.blend = BlendMode::Multiply);
    crate::transform_tool::follow_edits(&mut app);
    let c = composite(&app).expect("composited once Multiply is switched on");
    assert!(near(shown(&app, &c, 90, 70), BLACK), "{:?}", shown(&app, &c, 90, 70));
    assert!(near(shown(&app, &c, 110, 70), BLUE), "{:?}", shown(&app, &c, 110, 70));
    edit_layer(&mut app, |l| l.blend = BlendMode::Normal);
    crate::transform_tool::follow_edits(&mut app);
    assert!(composite(&app).is_none(), "Normal draws the bare pixels again");
}

/// What the commit applies around the blend (adjustment layers over the layer, Blend If, channel
/// restrictions, a knockout) the box cannot show: those layers keep the plain preview, whose moving
/// pixels carry the adjustments, as before blend modes were previewed.
#[test]
fn a_blend_the_preview_cannot_show_as_the_commit_does_keeps_the_plain_preview() {
    let mut adjusted = app("Multiply");
    let id = active(&adjusted);
    adjusted.run("layer.newAdjustmentLayer.invert", json!({})).unwrap();
    adjusted.run("layer.select", json!({"layer": id.0})).unwrap();
    begin(&mut adjusted);
    assert!(composite(&adjusted).is_none(), "an adjustment layer over the layer");
    // Blue inverted is yellow.
    assert_eq!(
        crate::transform_tool::moving_texel(&adjusted, [90, 70]).0,
        Some(egui::Color32::from_rgb(255, 255, 0)),
        "the adjustment reaches the moving pixels"
    );

    let cases: [(&str, Setter); 3] = [
        ("a restricted channel", |l| l.excluded_channels = 1),
        ("a knockout", |l| l.advanced.knockout = photocraft_doc::Knockout::Shallow),
        ("Blend If", |l| l.blend_if.set(0, [photocraft_doc::BlendRange { black: [10, 10], white: [255, 255] }, photocraft_doc::BlendRange::FULL])),
    ];
    for (what, set) in cases {
        let mut app = app("Multiply");
        edit_layer(&mut app, set);
        begin(&mut app);
        assert!(composite(&app).is_none(), "{what}");
    }
}
