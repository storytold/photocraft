//! #17842: with an unselected layer between two selected ones, the box's preview keeps it between
//! them: every pixel the preview shows is the pixel the commit makes.

use craft::behavior::kurbo::Vec2;
use photocraft_geom::Rect as PxRect;

use super::*;

const SIZE: i32 = 64;

/// A white Background and then A, M, T from the bottom, filled red, green and blue. A and T
/// overlap M's left and right halves, and A and T meet over M, so the middle layer's place in the
/// stack shows in the pixels: T over M over A. Returns the app and the three layers.
fn app_with_stack() -> (Box<PhotocraftApp>, [LayerId; 3]) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": SIZE, "height": SIZE})).unwrap();
    app.sync_views();
    let mut add = |rect: PxRect, colour: [f32; 4]| {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, l| {
                doc.layer_mut(l.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &colour);
                Ok(())
            })
            .unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let a = add(PxRect::new(8, 16, 32, 40), [1.0, 0.0, 0.0, 1.0]);
    let m = add(PxRect::new(20, 20, 44, 44), [0.0, 1.0, 0.0, 1.0]);
    let t = add(PxRect::new(32, 12, 56, 36), [0.0, 0.0, 1.0, 1.0]);
    (app, [a, m, t])
}

fn select(app: &mut PhotocraftApp, ids: &[LayerId]) {
    app.session.execute("layer.select", json!({"layer": ids[0].0})).unwrap();
    for id in &ids[1..] {
        app.session.execute("layer.select", json!({"layer": id.0, "mode": "add"})).unwrap();
    }
}

/// `over` drawn over `under`, both premultiplied.
fn over(under: Color32, over: Color32) -> Color32 {
    let keep = 255 - u16::from(over.a());
    let mix = |u: u8, o: u8| (u16::from(o) + (u16::from(u) * keep + 127) / 255).min(255) as u8;
    Color32::from_rgba_premultiplied(mix(under.r(), over.r()), mix(under.g(), over.g()), mix(under.b(), over.b()), mix(under.a(), over.a()))
}

/// The texel of `textures` at document point `p` when the texture's rect `rect` was moved by `by`.
fn moved_texel(textures: &PreviewTextures, rect: PxRect, by: [i32; 2], p: [i32; 2]) -> Color32 {
    let Some((image, _)) = textures.level_image(0) else { return Color32::TRANSPARENT };
    let (x, y) = (p[0] - by[0] - rect.x0, p[1] - by[1] - rect.y0);
    match (usize::try_from(x), usize::try_from(y)) {
        (Ok(x), Ok(y)) if x < image.size[0] && y < image.size[1] => image.pixels[y * image.size[0] + x],
        _ => Color32::TRANSPARENT,
    }
}

/// What the box shows at `p` with the layers moved by `by`, from the pieces the canvas draws in the
/// order it draws them: the document under the box, each lower run with the layers over it, the
/// moving texture, then the layers over it.
fn shown_at(app: &PhotocraftApp, by: [i32; 2], p: [i32; 2]) -> Color32 {
    let pv = app.transform_preview.as_ref().unwrap();
    let cell = PxRect::new(p[0], p[1], p[0] + 1, p[1] + 1);
    let covering = |above: &Above| {
        let Some((image, r)) = &above.shown else { return Color32::TRANSPARENT };
        let (x, y) = (usize::try_from(p[0] - r.x0), usize::try_from(p[1] - r.y0));
        match (x, y) {
            (Ok(x), Ok(y)) if x < image.size[0] && y < image.size[1] => image.pixels[y * image.size[0] + x],
            _ => Color32::TRANSPARENT,
        }
    };
    let mut px = composite_image(&pv.doc, cell, 4096).0.pixels[0];
    for lower in &pv.lower {
        px = over(px, moved_texel(&lower.textures, lower.several.rect, by, p));
        px = over(px, covering(&lower.between));
    }
    let several = pv.several.as_ref().unwrap();
    px = over(px, moved_texel(&pv.textures, several.rect, by, p));
    pv.above.as_ref().map_or(px, |above| over(px, covering(above)))
}

/// The document's composite at `p`.
fn committed_at(app: &PhotocraftApp, p: [i32; 2]) -> Color32 {
    composite_image(&app.session.active().unwrap().doc, PxRect::new(p[0], p[1], p[0] + 1, p[1] + 1), 4096).0.pixels[0]
}

fn near(a: Color32, b: Color32) -> bool {
    a.to_array().iter().zip(b.to_array()).all(|(x, y)| x.abs_diff(y) <= 1)
}

/// Every pixel of the canvas: `shown` against `expected`.
fn assert_same(shown: impl Fn([i32; 2]) -> Color32, expected: impl Fn([i32; 2]) -> Color32, what: &str) {
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (shown, want) = (shown([x, y]), expected([x, y]));
            assert!(near(shown, want), "{what}: at ({x}, {y}) the preview shows {shown:?}, the document {want:?}");
        }
    }
}

/// The preview of the open box, moved by `by`, at every pixel, read before the commit.
fn preview_of(app: &PhotocraftApp, by: [i32; 2]) -> Vec<Color32> {
    (0..SIZE * SIZE).map(|i| shown_at(app, by, [i % SIZE, i / SIZE])).collect()
}

fn at(pixels: &[Color32]) -> impl Fn([i32; 2]) -> Color32 + '_ {
    |p| pixels[(p[1] * SIZE + p[0]) as usize]
}

fn move_by(app: &mut PhotocraftApp, by: [i32; 2]) {
    app.ui.transform.as_mut().unwrap().edit_box(|b| *b = b.moved(Vec2::new(f64::from(by[0]), f64::from(by[1]))));
}

/// A and T selected with M between them: the preview shows what the document showed before the
/// box opened, at every pixel, and after a move shows what the commit makes.
#[test]
fn a_layer_between_two_moving_ones_stays_between_them_in_the_preview() {
    let (mut app, [a, m, t]) = app_with_stack();
    select(&mut app, &[a, t]);
    let before: Vec<Color32> = (0..SIZE * SIZE).map(|i| committed_at(&app, [i % SIZE, i / SIZE])).collect();
    begin(&mut app, &egui::Context::default()).unwrap();
    assert_eq!(app.ui.transform.as_ref().unwrap().layers, [a.0, t.0], "the box moves A and T, not M");
    assert_same(|p| shown_at(&app, [0, 0], p), at(&before), "box just opened");

    let by = [-5, 7];
    move_by(&mut app, by);
    let preview = preview_of(&app, by);
    commit(&mut app);
    assert!(app.ui.transform.is_none(), "{}", app.ui.status);
    assert!(app.session.active().unwrap().doc.layer(m).is_some_and(|l| l.visible));
    assert_same(at(&preview), |p| committed_at(&app, p), "moved");
}

/// Where A leaves M, M shows; where T lands on M, T covers it: M is over the lower moving layer
/// and under the upper one.
#[test]
fn the_unselected_layer_is_over_the_lower_moving_layer_and_under_the_upper_one() {
    let (mut app, [a, _, t]) = app_with_stack();
    select(&mut app, &[a, t]);
    begin(&mut app, &egui::Context::default()).unwrap();
    // A (x 8..32) now covers x 0..24 of M (x 20..44); T (x 32..56) covers x 24..48.
    move_by(&mut app, [-8, 0]);
    let rgb = |p| shown_at(&app, [-8, 0], p).to_srgba_unmultiplied()[..3].to_vec();
    assert_eq!(rgb([22, 30]), [0, 255, 0], "M over the moved A");
    assert_eq!(rgb([26, 24]), [0, 0, 255], "the moved T over M");
}

/// With a selection only its pixels move; what the selection leaves of A and T stays at their
/// places in the stack, under and over M. Outside the selection the box opens showing what the
/// document showed, and keeps one texture (M between cannot be drawn over a remainder it is
/// under). The lifted pixels themselves are still drawn as one texture, as before.
#[test]
fn a_selection_keeps_the_unselected_remainders_in_their_places() {
    let (mut app, [a, _, t]) = app_with_stack();
    select(&mut app, &[a, t]);
    // x 8..36: all of A, and the left of T. T's remainder (x 36..56) is blue over M's x 36..44.
    app.session.execute("select.rect", json!({"x": 8, "y": 0, "width": 28, "height": 64})).unwrap();
    let before: Vec<Color32> = (0..SIZE * SIZE).map(|i| committed_at(&app, [i % SIZE, i / SIZE])).collect();
    begin(&mut app, &egui::Context::default()).unwrap();
    assert!(app.transform_preview.as_ref().unwrap().lower.is_empty(), "no split while selected pixels are lifted");
    for y in 0..SIZE {
        for x in 36..SIZE {
            let (shown, want) = (shown_at(&app, [0, 0], [x, y]), at(&before)([x, y]));
            assert!(near(shown, want), "box just opened: at ({x}, {y}) the preview shows {shown:?}, the document {want:?}");
        }
    }
}

/// Selected layers with nothing between them keep one texture, as before.
#[test]
fn adjacent_selected_layers_keep_one_texture() {
    let (mut app, [_, m, t]) = app_with_stack();
    select(&mut app, &[m, t]);
    begin(&mut app, &egui::Context::default()).unwrap();
    let pv = app.transform_preview.as_ref().unwrap();
    assert!(pv.lower.is_empty());
    assert_eq!(pv.several.as_ref().map(|sv| sv.ids.clone()), Some(vec![m, t]));
    let by = [3, 4];
    move_by(&mut app, by);
    let preview = preview_of(&app, by);
    commit(&mut app);
    assert_same(at(&preview), |p| committed_at(&app, p), "adjacent");
}

/// The box keeps one texture where the layers blend with each other or sit in a group that composes as a whole: a
/// selected Multiply layer is not drawn on its own, and a group's opacity is not applied once per texture.
#[test]
fn split_runs_keeps_one_texture_for_blends_and_group_opacity() {
    let (mut app, [a, m, t]) = app_with_stack();
    let split = |app: &PhotocraftApp| super::preview::split_runs(&app.session.active().unwrap().doc, &[a, t]).is_some();
    assert!(split(&app), "plain layers around a visible one are split");
    app.session
        .edit("blend", |doc, _| {
            doc.layer_mut(a).unwrap().blend = photocraft_color::BlendMode::Multiply;
            Ok(())
        })
        .unwrap();
    assert!(!split(&app), "a selected Multiply layer keeps the single texture");
    app.session
        .edit("normal", |doc, _| {
            doc.layer_mut(a).unwrap().blend = photocraft_color::BlendMode::Normal;
            Ok(())
        })
        .unwrap();
    select(&mut app, &[a, m, t]);
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    assert!(split(&app), "inside an opaque group the layers are still split");
    app.session
        .edit("fade", |doc, _| {
            let path = doc.path_of(a).unwrap();
            doc.layer_at_mut(&path[..path.len() - 1]).unwrap().opacity = 0.5;
            Ok(())
        })
        .unwrap();
    assert!(!split(&app), "a group at half opacity keeps the single texture");
    app.session
        .edit("fill", |doc, _| {
            let path = doc.path_of(a).unwrap();
            let group = doc.layer_at_mut(&path[..path.len() - 1]).unwrap();
            group.opacity = 1.0;
            group.fill_opacity = 0.5;
            Ok(())
        })
        .unwrap();
    assert!(!split(&app), "a group at half Fill keeps the single texture");
}

/// Blend If on a moving layer, layer effects on the group holding the runs, and an adjustment over them all need what
/// the other layers draw, so the box keeps one texture for them.
#[test]
fn split_runs_keeps_one_texture_for_blend_if_group_effects_and_adjustments_above() {
    use photocraft_doc::{BlendRange, Effect, FxCommon, Layer, LayerContent};
    let (mut app, [a, m, t]) = app_with_stack();
    let split = |app: &PhotocraftApp| super::preview::split_runs(&app.session.active().unwrap().doc, &[a, t]).is_some();
    let edit = |app: &mut PhotocraftApp, f: &dyn Fn(&mut photocraft_doc::Document)| {
        app.session
            .edit("setup", |doc, _| {
                f(doc);
                Ok(())
            })
            .unwrap();
    };
    assert!(split(&app), "plain layers around a visible one are split");
    edit(&mut app, &|doc| doc.layer_mut(t).unwrap().blend_if.set(0, [BlendRange::FULL, BlendRange { black: [128, 128], white: [255, 255] }]));
    assert!(!split(&app), "a moving layer with Blend If keeps the single texture");
    edit(&mut app, &|doc| doc.layer_mut(t).unwrap().blend_if = Default::default());
    assert!(split(&app));
    edit(&mut app, &|doc| doc.layers.push(Layer::new("Invert", LayerContent::Adjustment(photocraft_doc::Adjustment::Invert))));
    assert!(!split(&app), "an adjustment over the runs keeps the single texture");
    edit(&mut app, &|doc| {
        doc.layers.pop();
    });
    assert!(split(&app));
    select(&mut app, &[a, m, t]);
    app.session.execute("layer.groupLayers", json!({})).unwrap();
    assert!(split(&app), "inside a plain group the layers are still split");
    edit(&mut app, &|doc| {
        let path = doc.path_of(a).unwrap();
        let overlay =
            Effect::ColorOverlay { common: FxCommon::new(photocraft_color::BlendMode::Normal, 1.0), color: photocraft_color::Color::rgba(0.2, 0.8, 0.4, 1.0) };
        let group = doc.layer_at_mut(&path[..path.len() - 1]).unwrap();
        group.effects.enabled = true;
        group.effects.items.push(overlay);
    });
    assert!(!split(&app), "a group with layer effects keeps the single texture");
}
