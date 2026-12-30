//! #28338: the Interpolation entry last picked on a pixel layer does not reach a smart object, whose bar has no such menu:
//! the commit draws it with Preferences › General › Image Interpolation. Its layer mask follows the preference too, as
//! its pixels and filter mask do (#28339), and the Move tool's own moves keep its pixels.

use craft::draw::ui::transform::Interpolation;
use photocraft_doc::{LayerContent, SmartObject};
use photocraft_engine::prefs::Interpolation as Pref;
use photocraft_raster::Surface;
use serde_json::json;

use crate::{PhotocraftApp, Services};

/// A smart object with a black and a white half, `pick` last picked on a pixel layer.
fn app(pick: Interpolation) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Services::default());
    app.background_jobs = false;
    app.ui.tool_options.transform.interpolation = Some(pick);
    app.run("file.new", json!({"width": 80, "height": 60})).unwrap();
    app.run("layer.new.layer", json!({})).unwrap();
    app.session
        .edit("Halves", |doc, active| {
            let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            surface.fill_rect(photocraft_geom::Rect::new(30, 20, 40, 40), &[0.0, 0.0, 0.0, 1.0]);
            surface.fill_rect(photocraft_geom::Rect::new(40, 20, 50, 40), &[1.0, 1.0, 1.0, 1.0]);
            Ok(())
        })
        .unwrap();
    app.run("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    app
}

fn prefer(app: &mut PhotocraftApp, method: Pref) {
    app.session.edit_prefs(|p| p.general.image_interpolation = method);
}

/// Free Transform opened, the box enlarged, and applied.
fn enlarge(app: &mut PhotocraftApp) {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    app.ui.transform.as_mut().expect("an open box").edit_box(|b| *b = b.scaled_about_pivot(1.73, 1.73));
    crate::transform_tool::commit(app);
    assert!(app.ui.transform.is_none(), "applied: {}", app.ui.status);
}

fn smart(app: &PhotocraftApp) -> &SmartObject {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Smart(sm) => sm,
        other => panic!("not a smart object: {}", other.kind_name()),
    }
}

/// Whether the row through the middle has a grey step between the halves.
fn smooth(surface: &Surface) -> bool {
    let b = surface.content_bounds();
    (b.x0 + 2..b.x1 - 2).any(|x| (0.02..0.98).contains(&surface.pixel(x, 30)[0]))
}

#[test]
fn a_committed_box_draws_a_smart_object_with_the_preference_and_keeps_the_pick() {
    for (pick, preference, is_smooth) in [(Interpolation::NearestNeighbor, Pref::BicubicAutomatic, true), (Interpolation::Bilinear, Pref::Nearest, false)] {
        let mut app = app(pick);
        prefer(&mut app, preference);
        enlarge(&mut app);
        assert_eq!(smooth(smart(&app).cache.as_ref().unwrap()), is_smooth, "{pick:?} picked, {preference:?} preferred");
        assert_eq!(app.ui.tool_options.transform.interpolation, Some(pick), "the pick waits for the next pixel layer");
    }
}

#[test]
fn the_mask_of_a_smart_object_still_follows_the_pick() {
    for (pick, preference, is_smooth) in [(Interpolation::NearestNeighbor, Pref::Bilinear, true), (Interpolation::Bilinear, Pref::Nearest, false)] {
        let mut app = app(pick);
        app.session
            .edit("Mask", |doc, active| {
                let mut mask = photocraft_doc::LayerMask::hide_all();
                // The gap shows the method: a scale gives the outer edges no grey (#28926).
                mask.surface.fill_rect(photocraft_geom::Rect::new(30, 20, 37, 40), &[1.0]);
                mask.surface.fill_rect(photocraft_geom::Rect::new(43, 20, 50, 40), &[1.0]);
                doc.layer_mut(active.unwrap()).unwrap().mask = Some(mask);
                Ok(())
            })
            .unwrap();
        prefer(&mut app, preference);
        enlarge(&mut app);
        let st = app.session.active().unwrap();
        let mask = &st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface;
        let row: Vec<f32> = (0..80).map(|x| mask.sample_channel(x, 30, 0)).collect();
        assert!(row.contains(&1.0) && row.contains(&0.0), "the mask has both ends: {row:?}");
        assert_eq!(row.iter().any(|v| (0.02..0.98).contains(v)), is_smooth, "{pick:?} picked, {preference:?} preferred: {row:?}");
    }
}

#[test]
fn an_arrow_key_move_keeps_the_pixels_after_a_preference_change() {
    let mut app = app(Interpolation::Bicubic);
    prefer(&mut app, Pref::BicubicAutomatic);
    enlarge(&mut app);
    prefer(&mut app, Pref::Nearest);
    let before = smart(&app).cache.clone().unwrap();
    crate::move_mods::nudge(&mut app, 1.0, 0.0, false);
    let after = smart(&app).cache.as_ref().unwrap();
    assert_eq!(after.content_bounds(), before.content_bounds().translate(1, 0), "it moved");
    assert!(smooth(after), "and was not drawn anew");
}
