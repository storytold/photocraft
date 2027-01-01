//! #32239: each clip in the Timeline panel shows its layer's picture and name.

use craft::behavior::IconId;
use egui::{Rect, Shape, TextureId, vec2};
use egui_kittest::Harness;
use photocraft_doc::{Adjustment, Layer, LayerContent, VideoData};
use serde_json::json;

use super::{body, clip_text, contrast, row_icon};
use crate::PhotocraftApp;
use crate::theme::AppTheme;

type H = Harness<'static, Box<PhotocraftApp>>;

/// A Timeline of a pixel layer "Sky" and `more` layers above it.
fn panel(width: f32, more: impl FnOnce(&mut PhotocraftApp)) -> H {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 48, "background": "white"})).unwrap();
    app.run("layer.new.layer", json!({"name": "Sky"})).unwrap();
    app.run("edit.fill", json!({"color": "#3060c0"})).unwrap();
    more(&mut app);
    app.run("timeline.create", json!({"duration": 10, "fps": 30.0})).unwrap();
    let mut h =
        Harness::builder().with_context(app.ctx().clone()).with_size(vec2(width, 400.0)).with_step_dt(0.001).build_ui_state(|ui, app| body(app, ui), app);
    h.run_steps(4);
    h
}

/// The shapes the last pass painted, each with the rectangle it is cut off at.
fn painted(h: &H) -> Vec<(Shape, Rect)> {
    fn leaves(shape: &Shape, clip: Rect, out: &mut Vec<(Shape, Rect)>) {
        match shape {
            Shape::Vec(inner) => inner.iter().for_each(|shape| leaves(shape, clip, out)),
            shape => out.push((shape.clone(), clip)),
        }
    }
    let mut out = Vec::new();
    h.output().shapes.iter().for_each(|clipped| leaves(&clipped.shape, clipped.clip_rect, &mut out));
    out
}

/// Where the texts `text` are painted, from the left, with what is cut off left out.
fn texts(h: &H, text: &str) -> Vec<Rect> {
    let mut found: Vec<Rect> = painted(h)
        .iter()
        .filter_map(|(shape, clip)| match shape {
            Shape::Text(painted) if painted.galley.text() == text => Some(Rect::from_min_size(painted.pos, painted.galley.size()).intersect(*clip)),
            _ => None,
        })
        .collect();
    found.sort_by(|a, b| a.left().total_cmp(&b.left()));
    found
}

/// Where pictures are painted in the row of the layer `name`: the buttons above the rows paint their icons as pictures too.
fn pictures(h: &H, name: &str) -> Vec<Rect> {
    let row = texts(h, name)[0].y_range();
    let textured = painted(h).into_iter().filter(|(shape, _)| shape.texture_id() != TextureId::default()).map(|(shape, _)| shape.visual_bounding_rect());
    textured.filter(|picture| row.contains(picture.center().y)).collect()
}

#[test]
fn a_clip_shows_the_picture_and_then_the_name() {
    let h = panel(1000.0, |_| ());
    let [_, name] = texts(&h, "Sky")[..] else { panic!("the name is in the column and on the clip") };
    let [picture] = pictures(&h, "Sky")[..] else { panic!("one picture") };
    assert!(picture.right() < name.left() && picture.y_range().contains(name.center().y), "{picture:?} {name:?}");
}

/// What is drawn in the row of the layer `name` as pictures: the texture and the part of it, of each.
fn picture_kinds(h: &H, name: &str) -> Vec<(TextureId, Vec<[u32; 2]>)> {
    let row = texts(h, name)[0].y_range();
    painted(h)
        .into_iter()
        .filter(|(shape, _)| shape.texture_id() != TextureId::default())
        .filter(|(shape, _)| row.contains(shape.visual_bounding_rect().center().y))
        .map(|(shape, _)| {
            let uvs = match &shape {
                Shape::Mesh(mesh) => mesh.vertices.iter().map(|v| [v.uv.x.to_bits(), v.uv.y.to_bits()]).collect(),
                _ => Vec::new(),
            };
            (shape.texture_id(), uvs)
        })
        .collect()
}

/// A layer without a picture shows the icon of its Layers panel row: text, a filter layer, and an imported adjustment without
/// an icon of its own.
#[test]
fn a_layer_without_a_picture_shows_an_icon() {
    let filter = LayerContent::Filter(photocraft_doc::FilterLayer { command: "filter.blur.gaussianBlur".into(), params: json!({"radius": 2}) });
    let unknown = LayerContent::Adjustment(Adjustment::Unsupported { psd_key: "xyzw".into(), raw: vec![1].into() });
    let h = panel(1000.0, |app| {
        app.run("type.create", json!({"text": "Hello", "x": 5, "y": 20, "size": 12})).unwrap();
        app.session
            .edit("layers without a picture", |doc, _| {
                doc.layers.extend([Layer::new("Soft", filter), Layer::new("Mystery", unknown)]);
                Ok(())
            })
            .unwrap();
    });
    for name in ["Hello", "Soft", "Mystery", "Sky"] {
        assert_eq!(pictures(&h, name).len(), 1, "{name}");
    }
    // Which icon: a filter layer and an imported adjustment share the adjustment layer icon; a text layer has another.
    let (text, filter, unknown) = (picture_kinds(&h, "Hello"), picture_kinds(&h, "Soft"), picture_kinds(&h, "Mystery"));
    assert_eq!(filter, unknown, "the adjustment layer icon");
    assert_ne!(text, filter, "the text icon");
    // Which icon exactly: the drawn pictures above only tell the icons apart, so the text layer's icon is named here.
    let doc = h.state().session.active().unwrap();
    let icon_of = |name: &str| row_icon(doc.doc.layers.iter().find(|layer| layer.name == name).unwrap());
    assert_eq!(icon_of("Hello"), Some(IconId::new("text")), "a text layer shows the text icon, not a folder or another kind's");
    assert_eq!(icon_of("Soft"), Some(IconId::new("adjustment_layer")));
    assert_eq!(icon_of("Mystery"), Some(IconId::new("adjustment_layer")));
}

/// Whether drawing the panel hands a new picture to the screen. The harness takes the pictures itself, so this draws without it.
fn new_picture(app: &mut PhotocraftApp) -> bool {
    let ctx = app.ctx().clone();
    let mut new = false;
    for _ in 0..4 {
        let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 400.0)));
        let mut output = ctx.run_ui(egui::RawInput { screen_rect, ..Default::default() }, |ui| body(app, ui));
        new |= !output.textures_delta.set.is_empty();
        output.textures_delta.clear();
    }
    new
}

#[test]
fn renaming_and_painting_update_the_clip() {
    let mut h = panel(1000.0, |_| ());
    new_picture(h.state_mut());
    assert!(!new_picture(h.state_mut()), "nothing changes by itself");
    h.state_mut().run("edit.fill", json!({"color": "#c03020"})).unwrap();
    assert!(new_picture(h.state_mut()));
    let layer = h.state().session.active().unwrap().active_layer.unwrap();
    h.state_mut().run("layer.renameLayer", json!({"layer": layer.0, "name": "Clouds"})).unwrap();
    h.run_steps(2);
    assert_eq!((texts(&h, "Sky").len(), texts(&h, "Clouds").len()), (0, 2));
}

#[test]
fn a_long_name_ends_inside_its_clip_and_a_narrow_clip_shows_no_picture() {
    let long = "A very long layer name that does not fit on its clip";
    let rename = |app: &mut PhotocraftApp| drop(app.run("layer.renameLayer", json!({"name": long})).unwrap());
    let mut h = panel(300.0, rename);
    assert_eq!(pictures(&h, long).len(), 1);
    // A clip that ends well before the panel does: the name is cut at the clip's own end.
    h.state_mut()
        .session
        .edit("video", |doc, active| {
            let layer = doc.layer_mut(active.unwrap()).unwrap();
            layer.video = Some(VideoData::new(vec![layer.surface().unwrap().clone(); 6], 30.0));
            Ok(())
        })
        .unwrap();
    h.run_steps(2);
    let [_, name] = texts(&h, long)[..] else { panic!("the name is in the column and on the clip") };
    let bars = painted(&h).into_iter().filter_map(|(shape, _)| if let Shape::Rect(bar) = shape { Some(bar.rect) } else { None });
    let clip = bars.filter(|bar| bar.contains(name.center())).min_by(|a, b| a.width().total_cmp(&b.width())).unwrap();
    assert!(clip.right() < 250.0 && clip.contains_rect(name), "{clip:?} {name:?}");
    // The column of names takes 120 points.
    let h = panel(134.0, rename);
    assert!(pictures(&h, long).is_empty(), "no room for a picture");
}

#[test]
fn the_name_is_readable_in_every_theme() {
    for theme in AppTheme::all() {
        let t = theme.tokens();
        assert!(contrast(clip_text(&t), t.field.blend(t.accent_soft)) >= 4.5, "{theme:?}");
    }
}
