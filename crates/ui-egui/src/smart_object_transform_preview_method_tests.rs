//! #28340: Free Transform previews a lone smart object the same way whatever Interpolation entry was last picked on a
//! pixel layer and whatever Preferences › General › Image Interpolation says. Pixel layers, and a pixel layer moved
//! together with a smart object, keep following the pick. A smart object's bar has no menu in any mode of the box nor
//! in the Warp phase (#28339), so a smart object there ignores the pick too.

use craft::draw::ui::transform::{Interpolation, TransformPhase};
use egui::{Pos2, TextureFilter};
use egui_kittest::Harness;
use photocraft_engine::prefs::Interpolation as Pref;
use serde_json::json;

use crate::PhotocraftApp;

type AppHarness = Harness<'static, Box<PhotocraftApp>>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Moving {
    Pixels,
    Smart,
    Both,
}

/// A 400 × 300 document at 100 % with a striped 200 × 150 layer: as pixels, as a smart object, or both selected.
fn harness(moving: Moving) -> AppHarness {
    let mut h = Harness::builder().with_size(egui::vec2(1600.0, 1000.0)).with_pixels_per_point(1.0).build_eframe(move |cc| {
        PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
        let mut app = PhotocraftApp::with_context(cc.egui_ctx.clone(), photocraft_engine::Session::new(), crate::Services::default());
        app.background_jobs = false;
        app.run("file.new", json!({"width": 400, "height": 300})).unwrap();
        let pixels = striped(&mut app);
        if moving != Moving::Pixels {
            if moving == Moving::Both {
                striped(&mut app);
            }
            app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
            if moving == Moving::Both {
                app.run("layer.select", json!({"layer": pixels, "mode": "add"})).unwrap();
            }
        }
        app
    });
    h.run_steps(4);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, "view.actualPixels", json!({})).unwrap();
    h.run_steps(4);
    h
}

/// Adds a grey layer with black lines and returns its id.
fn striped(app: &mut PhotocraftApp) -> u64 {
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("stripes", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(100, 75, 300, 225), &[0.5, 0.5, 0.5, 1.0]);
            for x in (100..300).step_by(10) {
                surface.fill_rect(photocraft_geom::Rect::new(x, 75, x + 1, 225), &[0.0, 0.0, 0.0, 1.0]);
            }
            Ok(())
        })
        .unwrap();
    app.session.active().unwrap().active_layer.unwrap().0
}

/// [`turned_in`] Free Transform.
fn turned(moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    turned_in("edit.freeTransform", moving, pick, preference)
}

/// Opens the box from `command` with `pick` last picked and `preference` set, and turns the box by 30°.
fn turned_in(command: &str, moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    turn(harness(moving), command, moving, pick, preference)
}

/// [`turned_in`] for the document `h` holds.
fn turn(mut h: AppHarness, command: &str, moving: Moving, pick: Option<Interpolation>, preference: Pref) -> AppHarness {
    h.state_mut().ui.tool_options.transform.interpolation = pick;
    h.state_mut().session.edit_prefs(|p| p.general.image_interpolation = preference);
    let ctx = h.ctx.clone();
    crate::menus::invoke(h.state_mut(), &ctx, command, json!({})).unwrap();
    h.run_steps(4);
    let t = h.state_mut().ui.transform.as_mut().expect("an open box");
    assert_eq!(t.layers.len(), if moving == Moving::Both { 2 } else { 0 }, "{moving:?}: the box holds what the case names");
    t.edit_box(|b| *b = b.turned_about_pivot(30.0_f64.to_radians()));
    h.run_steps(4);
    h
}

/// A mesh as drawn: its corners, its uv and the filter of its texture.
type Drawn = (Vec<(Pos2, Pos2)>, TextureFilter);

fn drawn(ctx: &egui::Context, mesh: &egui::Mesh) -> Option<Drawn> {
    let filter = ctx.tex_manager().read().meta(mesh.texture_id)?.options.magnification;
    Some((mesh.vertices.iter().map(|v| (v.pos, v.uv)).collect(), filter))
}

fn meshes<'a>(shape: &'a egui::Shape, out: &mut Vec<&'a egui::Mesh>) {
    match shape {
        egui::Shape::Mesh(mesh) => out.push(mesh),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| meshes(s, out)),
        egui::Shape::PaintChunk(shapes) => shapes.iter().for_each(|s| meshes(&s.shape, out)),
        _ => {}
    }
}

/// The moving pixels on the canvas: the one textured mesh whose sides are turned with the box.
fn on_canvas(h: &AppHarness) -> Drawn {
    let mut all = Vec::new();
    h.output().shapes.iter().for_each(|c| meshes(&c.shape, &mut all));
    let turned = |m: &&egui::Mesh| {
        let bounds = m.calc_bounds();
        bounds.width() > 200.0 && m.vertices.iter().any(|v| v.pos.x == bounds.left() && v.pos.y > bounds.top() + 20.0 && v.pos.y < bounds.bottom() - 20.0)
    };
    let found: Vec<Drawn> = all.into_iter().filter(turned).filter_map(|m| drawn(&h.ctx, m)).collect();
    assert_eq!(found.len(), 1, "one mesh of moving pixels: {found:?}");
    found.into_iter().next().unwrap()
}

/// The moving pixels as the Navigator draws them.
fn in_navigator(h: &AppHarness) -> Drawn {
    let view = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
    let shapes = crate::transform_tool::navigator_shapes(h.state(), &h.ctx, view);
    let mut all = Vec::new();
    shapes.iter().for_each(|s| meshes(s, &mut all));
    drawn(&h.ctx, all.first().expect("the Navigator draws the moving pixels")).expect("their texture")
}

#[test]
fn a_smart_objects_preview_is_the_same_for_every_pick_and_preference() {
    let mut shown = Vec::new();
    for pick in [None, Some(Interpolation::NearestNeighbor), Some(Interpolation::Bilinear)] {
        for preference in [Pref::Nearest, Pref::BicubicAutomatic] {
            let h = turned(Moving::Smart, pick, preference);
            shown.push((format!("{pick:?} picked, {preference:?} preferred"), on_canvas(&h), in_navigator(&h)));
        }
    }
    let (_, canvas, navigator) = &shown[0];
    for (case, c, n) in &shown[1..] {
        assert_eq!(c, canvas, "canvas, {case}");
        assert_eq!(n, navigator, "Navigator, {case}");
    }
}

#[test]
fn pixel_layers_and_mixed_boxes_keep_following_the_pick() {
    for moving in [Moving::Pixels, Moving::Both] {
        for (pick, filter) in [(Interpolation::NearestNeighbor, TextureFilter::Nearest), (Interpolation::Bilinear, TextureFilter::Linear)] {
            let h = turned(moving, Some(pick), Pref::BicubicAutomatic);
            assert_eq!(on_canvas(&h).1, filter, "canvas, {moving:?}, {pick:?}");
            assert_eq!(in_navigator(&h).1, filter, "Navigator, {moving:?}, {pick:?}");
        }
    }
}

#[test]
fn a_smart_object_in_the_warp_phase_ignores_the_pick_its_bar_hides() {
    let mut filters = Vec::new();
    for pick in [Interpolation::NearestNeighbor, Interpolation::Bilinear] {
        let mut h = turned_in("edit.transform.scale", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        let ctx = h.ctx.clone();
        crate::menus::invoke(h.state_mut(), &ctx, "edit.transform.warp", json!({})).unwrap();
        h.run_steps(4);
        let t = h.state().ui.transform.as_ref().expect("an open box");
        assert_eq!(t.session.phase(), TransformPhase::Warp, "{pick:?}: the box is in Warp");
        filters.push(in_navigator(&h).1);
    }
    assert_eq!(filters, [TextureFilter::Linear; 2], "Navigator, Nearest Neighbor then Bilinear picked");
}

#[test]
fn a_smart_object_in_skew_distort_and_perspective_ignores_the_pick_too() {
    for command in ["edit.transform.skew", "edit.transform.distort", "edit.transform.perspective"] {
        let [nearest, bilinear] = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
            let h = turned_in(command, Moving::Smart, Some(pick), Pref::BicubicAutomatic);
            (on_canvas(&h), in_navigator(&h))
        });
        assert_eq!(nearest, bilinear, "{command}");
    }
}

#[test]
fn a_smart_object_in_scale_follows_the_menu_its_bar_shows() {
    for command in ["edit.transform.scale", "edit.transform.rotate"] {
        let [nearest, bilinear] = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
            let h = turned_in(command, Moving::Smart, Some(pick), Pref::BicubicAutomatic);
            (on_canvas(&h), in_navigator(&h))
        });
        assert_eq!(nearest.0, bilinear.0, "canvas, {command}");
        assert_eq!(nearest.1, bilinear.1, "Navigator, {command}");
    }
}

#[test]
fn a_smart_object_under_a_blending_layer_ignores_the_pick_too() {
    let composites = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
        let mut h = harness(Moving::Smart);
        let app = h.state_mut();
        let smart = app.session.active().unwrap().active_layer.unwrap().0;
        let over = striped(app);
        app.session
            .edit("blend", |doc, _| {
                doc.layer_mut(photocraft_doc::LayerId(over)).unwrap().blend = photocraft_color::BlendMode::Multiply;
                Ok(())
            })
            .unwrap();
        app.run("layer.select", json!({"layer": smart})).unwrap();
        let h = turn(h, "edit.freeTransform", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place").0
    });
    assert!(composites[0] == composites[1], "the composite follows the hidden pick");
}

#[test]
fn a_smart_object_in_a_styled_masked_group_ignores_the_pick_too() {
    let composites = [Interpolation::NearestNeighbor, Interpolation::Bilinear].map(|pick| {
        let mut h = harness(Moving::Smart);
        let app = h.state_mut();
        let smart = app.session.active().unwrap().active_layer.unwrap();
        let mut group = None;
        app.session
            .edit("group", |doc, _| {
                let layer = doc.layers.pop().unwrap();
                let around = photocraft_doc::Layer::group("group", vec![layer]);
                group = Some(around.id);
                doc.layers.push(photocraft_doc::Layer { mask: Some(photocraft_doc::LayerMask::reveal_all()), ..around });
                Ok(())
            })
            .unwrap();
        app.run("layer.select", json!({"layer": group.unwrap().0})).unwrap();
        app.run("layer.layerStyle.stroke", json!({"size": 4, "color": "#ff0000", "position": "outside"})).unwrap();
        app.run("layer.select", json!({"layer": smart.0})).unwrap();
        let h = turn(h, "edit.freeTransform", Moving::Smart, Some(pick), Pref::BicubicAutomatic);
        crate::tools::transform_tool::styled_composite(h.state(), 1.0).expect("composited in its place").0
    });
    assert!(composites[0] == composites[1], "the composite follows the hidden pick");
}
