use craft::behavior::PixelSize;
use egui::{Color32, ColorImage};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use photocraft_geom::Rect;

use super::*;

fn app_with_layer() -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
    app.session.execute("file.new", json!({"width": 240, "height": 160, "depth": 16})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
    app.sync_views();
    app
}

/// The dialog host's pass; it runs the `TAKERS`, which include this module's `take`.
fn draw(ui: &mut egui::Ui, app: &mut Box<PhotocraftApp>) {
    crate::dialogs::run(app, ui);
}

/// Vanishing Point opened on the active layer of `app`, as the window shows it.
fn open(app: Box<PhotocraftApp>) -> Harness<'static, Box<PhotocraftApp>> {
    let app_ctx = app.ctx().clone();
    let mut h = Harness::builder().with_context(app_ctx).with_size(egui::vec2(1200.0, 800.0)).build_ui_state(draw, app);
    let ctx = h.ctx.clone();
    begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    h
}

/// Sets workspace fields as `ui.dialog.set` would, then runs the passes that report them and waits for the preview job the
/// revision schedules (the stamp preview is painted by that job, as `ui.waitPreview` waits for it).
fn set(h: &mut Harness<'static, Box<PhotocraftApp>>, ui: Value) {
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &ui).unwrap();
    h.run_steps(4);
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &json!({"waitPreview": true})).unwrap();
    h.run_steps(2);
}

fn source(h: &Harness<'static, Box<PhotocraftApp>>) -> Arc<PcVanishingSource> {
    h.state().vanishing.as_ref().expect("Vanishing Point is open").source.clone()
}

/// The stamp preview's pixel at `(x, y)`.
fn shown(h: &Harness<'static, Box<PhotocraftApp>>, x: i32, y: i32) -> [u8; 4] {
    let source = source(h);
    let picture = source.stamp_preview().expect("a stamp preview");
    let mut out = ColorImage::new([1, 1], vec![Color32::TRANSPARENT]);
    picture.read(PixelRect::new(x, y, x + 1, y + 1), 1, &mut out);
    out.pixels[0].to_array()
}

fn close(a: [u8; 4], b: [f32; 4]) -> bool {
    (0..4).all(|i| (f32::from(a[i]) - b[i] * 255.0).abs() <= 3.0)
}

/// OK through the automation surface, with the passes that answer it and close the workspace.
fn ok(h: &mut Harness<'static, Box<PhotocraftApp>>) {
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &json!({"commit": true})).unwrap();
    h.run_steps(4);
    assert!(h.state().vanishing.is_none(), "OK closed the workspace");
}

/// What the committed command left: the layer's pixels, or the visible image when the result went to a new layer.
fn committed(app: &PhotocraftApp, layer: LayerId, new_layer: bool) -> Surface {
    let st = app.session.active().unwrap();
    if new_layer { visible_image(&st.doc) } else { st.doc.layer(layer).unwrap().surface().unwrap().clone() }
}

fn floor() -> Value {
    json!({"corners": [[70, 60], [170, 60], [220, 150], [20, 150]]})
}

fn full_plane() -> Value {
    json!({"corners": [[10, 10], [230, 10], [230, 150], [10, 150]]})
}

/// A red square on the clipboard (copied from the layer's top-left corner).
fn copy_red_square(app: &mut PhotocraftApp) {
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("edit.copy", json!({})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
}

// The OK button, not only the automation surface's commit, runs the command: the app holds OK, so the workspace must
// file it for `take` instead of closing with it (#25005).
#[test]
fn the_ok_button_pastes_onto_the_plane() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    assert!(source(&h).stamp_preview().is_none(), "no strokes, no stamp preview");
    let before = h.state().session.active().unwrap().history.past_len();
    h.get_by_label("OK").click();
    h.run_steps(6);
    let app = h.state();
    assert!(app.vanishing.is_none(), "OK closed the workspace");
    assert_eq!(app.session.active().unwrap().history.past_len(), before + 1, "OK is one history step");
    let l = committed(app, layer, false);
    let hm = VpPlane { corners: [[70.0, 60.0], [170.0, 60.0], [220.0, 150.0], [20.0, 150.0]] }.homography().unwrap();
    let (x, y) = hm.apply(0.5, 0.35);
    assert!(l.rgba(x as i32, y as i32)[0] > 0.9, "the paste landed on the plane: {:?}", l.rgba(x as i32, y as i32));
}

#[test]
fn vanishing_point_cancel_leaves_pending_paste_unapplied() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let st = app.session.active().unwrap();
    let (original, steps, revision) = (st.doc.clone(), st.history.past_len(), st.revision);

    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    let pending = describe(h.state()).expect("Vanishing Point is open");
    assert_eq!(pending["paste"].as_array().map(Vec::len), Some(1), "OK would paste onto the plane");

    let dialog = h.state().vanishing.as_ref().unwrap().dialog;
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &json!({"cancel": true})).unwrap();
    h.run_steps(4);
    let app = h.state();
    assert!(app.framework.dialogs.get_dyn(dialog).is_none(), "Cancel closes the dialog");
    assert!(app.vanishing.is_none(), "Cancel drops the workspace");
    let st = app.session.active().unwrap();
    assert_eq!(st.doc, original, "Cancel leaves the document unchanged");
    assert_eq!((st.history.past_len(), st.revision), (steps, revision), "Cancel does not edit the document or its history");
}

#[test]
fn a_torn_wall_and_clone_strokes_are_one_step_and_preview_on_the_source() {
    let mut app = app_with_layer();
    // A green mark near the floor's front edge to clone.
    app.session.execute("select.rect", json!({"x": 100, "y": 135, "width": 40, "height": 8})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = open(app);
    let stroke = json!({"source": [120, 139], "points": [[118, 100], [122, 100], [126, 100]], "size": 12, "hardness": 80});
    set(&mut h, json!({"planes": [floor(), {"from": 0, "edge": "top", "angle": 90, "depth": 0.5}], "tool": "stamp", "clone": [stroke]}));
    // The command carries the torn plane as such.
    let id = h.state().vanishing.as_ref().unwrap().dialog;
    let command = h.state().framework.dialogs.get_by_id::<Hosted>(id).unwrap().workspace().command(false);
    let planes = serde_json::to_value(&command).unwrap()["planes"].clone();
    assert_eq!((planes[1]["from"].clone(), planes[1]["edge"].clone()), (json!(0), json!("top")), "{planes}");
    // The source's raster shows the stroke; the document is untouched until OK.
    assert!(shown(&h, 122, 100)[1] > 200, "{:?}", shown(&h, 122, 100));
    let st = h.state().session.active().unwrap();
    assert!(st.doc.layer(layer).unwrap().surface().unwrap().rgba(122, 100)[1] < 0.6);
    // A second stroke repaints only its own area.
    let revision = source(&h).stamp_preview().unwrap().revision();
    let second = json!({"source": [120, 139], "points": [[60, 100]], "size": 12});
    set(&mut h, json!({"clone": [stroke, second]}));
    let src = source(&h);
    let area = src.stamp_preview().unwrap().damage(revision).expect("damage since the first stroke");
    assert!(area.x0 <= 60 && 60 < area.x1 && area.x1 < 122 && area.y0 > 20, "only the new stroke: {area:?}");

    let before = h.state().session.active().unwrap().history.past_len();
    ok(&mut h);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.history.past_len(), before + 1, "one history step for the whole session");
    assert!(committed(h.state(), layer, false).rgba(122, 100)[1] > 0.8);
}

#[test]
fn overlapping_stamp_preview_matches_commit_across_batches() {
    for new_layer in [false, true] {
        let mut app = app_with_layer();
        app.session
            .edit("pattern", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for x in 0..240 {
                    surf.fill_rect(Rect::new(x, 0, x + 1, 160), &[x as f32 / 240.0, (x % 7) as f32 / 6.0, 0.3, 1.0]);
                }
                Ok(())
            })
            .unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let original = committed(&app, layer, false);
        let mut h = open(app);
        set(&mut h, json!({"planes": [full_plane()], "newLayer": new_layer}));
        let points = [[80.0, 80.0], [84.0, 80.0], [88.0, 80.0], [92.0, 80.0]];
        let stroke = |n: usize| json!({"source": [76.0, 80.0], "points": &points[..n], "size": 12, "hardness": 80});
        set(&mut h, json!({"clone": [stroke(2)]}));
        set(&mut h, json!({"clone": [stroke(4)]}));
        let at: Vec<(i32, i32)> = (70..100).step_by(2).flat_map(|x| [76, 80, 84].map(|y| (x, y))).collect();
        let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| shown(&h, x, y)).collect();
        assert!(at.iter().zip(&preview).any(|(&(x, y), p)| !close(*p, original.rgba(x, y))), "the strokes changed pixels");
        ok(&mut h);
        let done = committed(h.state(), layer, new_layer);
        for (&(x, y), p) in at.iter().zip(&preview) {
            assert!(close(*p, done.rgba(x, y)), "({x}, {y}) newLayer={new_layer}: {p:?} vs {:?}", done.rgba(x, y));
        }
    }
}

#[test]
fn the_preview_and_ok_stop_at_the_selection() {
    for new_layer in [false, true] {
        let mut app = app_with_layer();
        app.session
            .edit("pattern", |doc, active| {
                let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                for x in 0..240 {
                    surf.fill_rect(Rect::new(x, 0, x + 1, 160), &[x as f32 / 240.0, (x % 7) as f32 / 6.0, 0.3, 1.0]);
                }
                Ok(())
            })
            .unwrap();
        app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 90, "height": 160})).unwrap();
        app.session.execute("select.modify.feather", json!({"radius": 2})).unwrap();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let original = committed(&app, layer, new_layer);
        let mut h = open(app);
        set(&mut h, json!({"planes": [full_plane()], "newLayer": new_layer}));
        // The stroke comes in two batches, and a second one clones from where the first was cut off.
        let points = [[80.0, 80.0], [86.0, 80.0], [92.0, 80.0], [98.0, 80.0], [104.0, 80.0]];
        let stroke = |n: usize| json!({"source": [40.0, 80.0], "points": &points[..n], "size": 12, "hardness": 80});
        set(&mut h, json!({"clone": [stroke(3)]}));
        set(&mut h, json!({"clone": [stroke(5), {"source": [98, 80], "points": [[30, 80]], "size": 12}]}));
        let at: Vec<(i32, i32)> = (20..116).flat_map(|x| [76, 80, 84].map(|y| (x, y))).collect();
        let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| shown(&h, x, y)).collect();
        ok(&mut h);
        let done = committed(h.state(), layer, new_layer);
        for (&(x, y), p) in at.iter().zip(&preview) {
            assert!(close(*p, done.rgba(x, y)), "({x}, {y}) newLayer={new_layer}: {p:?} vs {:?}", done.rgba(x, y));
            assert!(x < 98 || close(*p, original.rgba(x, y)), "({x}, {y}) newLayer={new_layer} is not selected: {p:?}");
        }
        assert!(at.iter().zip(&preview).any(|(&(x, y), p)| x < 90 && !close(*p, original.rgba(x, y))), "the strokes changed selected pixels");
    }
}

// #32370: a paste without strokes is cut to the selection before OK too, and follows a drag as the workspace's overlay.
#[test]
fn a_paste_alone_shows_cut_to_the_selection_like_ok() {
    let read = |picture: &dyn RasterSource, x: i32, y: i32| {
        let mut out = ColorImage::new([1, 1], vec![Color32::TRANSPARENT]);
        picture.read(PixelRect::new(x, y, x + 1, y + 1), 1, &mut out);
        out.pixels[0].to_array()
    };
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 130, "height": 160})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = open(app);
    // The paste covers x 65..175 from y 45 down. The Edit Plane tool drags it.
    set(&mut h, json!({"planes": [full_plane()], "tool": "editPlane"}));
    let at: Vec<(i32, i32)> = (50..200).step_by(10).map(|x| (x, 70)).collect();
    let src = source(&h);
    assert_eq!(read(src.paste().unwrap(), 5, 5)[3], 0, "the overlay does not cover the cut paste");

    let canvas = h.get_by_role(egui::accesskit::Role::Canvas).rect().center();
    h.drag_at(canvas);
    h.run_steps(2);
    h.hover_at(canvas + egui::vec2(30.0, 0.0));
    h.run_steps(2);
    assert!(read(src.paste().unwrap(), 5, 5)[0] > 230, "a dragged paste shows under the pointer");
    h.drop_at(canvas);
    h.run_steps(4);
    assert_eq!(read(src.paste().unwrap(), 5, 5)[3], 0, "and is cut again after the drag");

    set(&mut h, json!({"pasteAt": [0.25, 0.25]}));
    let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| read(src.image(), x, y)).collect();
    ok(&mut h);
    let done = committed(h.state(), layer, false);
    for (&(x, y), p) in at.iter().zip(&preview) {
        assert!(close(*p, done.rgba(x, y)), "({x}, {y}): {p:?} vs {:?}", done.rgba(x, y));
    }
    assert!(done.rgba(100, 70)[0] > 0.9 && done.rgba(150, 70)[0] < 0.5, "OK pastes only inside the selection");
}

// With New Layer on, OK lays the paste on a new layer over the visible image: the settled picture shows the layers below
// the one the window opened on too.
#[test]
fn a_paste_alone_on_a_new_layer_shows_the_visible_image_like_ok() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    // Where the layer is clear, the picture below shows through.
    app.session
        .edit("clear", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 30, 160), &[0.0; 4]);
            Ok(())
        })
        .unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 130, "height": 160})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let below = visible_image(&app.session.active().unwrap().doc);
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()], "newLayer": true}));
    let src = source(&h);
    let at: Vec<(i32, i32)> = (10..200).step_by(10).map(|x| (x, 70)).collect();
    let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| read_at(src.image(), x, y)).collect();
    assert!(preview[0][3] == 255 && close(preview[0], below.rgba(10, 70)), "the picture below shows where the layer is clear: {:?}", preview[0]);
    ok(&mut h);
    let done = committed(h.state(), layer, true);
    for (&(x, y), p) in at.iter().zip(&preview) {
        assert!(close(*p, done.rgba(x, y)), "({x}, {y}): {p:?} vs {:?}", done.rgba(x, y));
    }
    assert!(done.rgba(100, 70)[0] > 0.9 && done.rgba(150, 70)[0] < 0.5, "OK pastes only inside the selection");
}

// OK puts the new layer directly above the layer the window opened on, so a layer above that one covers the paste.
#[test]
fn a_paste_alone_on_a_new_layer_stays_under_the_layers_above_like_ok() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let layer = app.session.active().unwrap().active_layer.unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 70, "y": 80, "width": 40, "height": 40})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
    app.session.execute("layer.select", json!({"layer": layer.0})).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 130, "height": 160})).unwrap();
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()], "newLayer": true}));
    let src = source(&h);
    let at: Vec<(i32, i32)> = (10..200).step_by(10).map(|x| (x, 100)).collect();
    let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| read_at(src.image(), x, y)).collect();
    let covered = at.iter().position(|&(x, _)| x == 80).unwrap();
    assert!(preview[covered][1] > 230 && preview[covered][0] < 30, "the layer above covers the paste: {:?}", preview[covered]);
    ok(&mut h);
    let done = committed(h.state(), layer, true);
    for (&(x, y), p) in at.iter().zip(&preview) {
        assert!(close(*p, done.rgba(x, y)), "({x}, {y}): {p:?} vs {:?}", done.rgba(x, y));
    }
    assert!(done.rgba(60, 100)[0] < 0.5 && done.rgba(120, 100)[0] > 0.9, "the paste shows where nothing covers it");
}

// OK inserts the new layer empty, so it stays on the opened layer's artboard even when the paste is centred over a
// second, higher artboard, which then hides it.
#[test]
fn a_paste_alone_on_a_new_layer_stays_on_the_opened_layers_artboard_like_ok() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let board = |app: &mut PhotocraftApp, rect: Value| {
        app.session.execute("layer.new.artboard", json!({"rect": rect, "exactFit": true})).unwrap();
        app.session.active().unwrap().active_layer.unwrap()
    };
    let lower = board(&mut app, json!([0, 0, 110, 160]));
    let upper = board(&mut app, json!([120, 0, 120, 160]));
    app.session.execute("layer.select", json!({"layer": lower.0})).unwrap();
    app.session.execute("layer.new.layer", json!({})).unwrap();
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 160})).unwrap();
    app.sync_views();
    let st = app.session.active().unwrap();
    let layer = st.active_layer.unwrap();
    assert_eq!(st.doc.bounds(), Rect::new(0, 0, 240, 160));
    assert_eq!(st.doc.artboard_of(layer), Some(lower));
    let order = |id: LayerId| st.doc.layers.iter().position(|l| l.id == id).unwrap();
    assert!(order(upper) > order(lower), "the second artboard is the higher one");
    let before = visible_image(&st.doc);

    let mut h = open(app);
    // The paste covers x 98..208, cut to 98..200 by the selection: its centre is on the second artboard.
    set(&mut h, json!({"planes": [full_plane()], "newLayer": true, "pasteAt": [0.4, 0.25]}));
    let src = source(&h);
    let at: Vec<(i32, i32)> = (5..240).step_by(10).map(|x| (x, 100)).collect();
    let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| read_at(src.image(), x, y)).collect();
    let on = |x: i32| preview[at.iter().position(|p| p.0 == x).unwrap()];
    assert!(on(105)[0] > 230 && on(105)[1] < 30, "the paste shows on the opened layer's artboard: {:?}", on(105));
    assert!(close(on(155), before.rgba(155, 100)), "the higher artboard hides the paste: {:?}", on(155));
    ok(&mut h);
    let st = h.state().session.active().unwrap();
    assert_eq!(st.doc.artboard_of(st.active_layer.unwrap()), Some(lower), "OK's new layer is on the opened layer's artboard");
    let done = visible_image(&st.doc);
    for (&(x, y), p) in at.iter().zip(&preview) {
        assert!(close(*p, done.rgba(x, y)), "({x}, {y}): {p:?} vs {:?}", done.rgba(x, y));
    }
}

#[test]
fn stamp_preview_paints_over_the_paste_like_ok() {
    for new_layer in [false, true] {
        let mut app = app_with_layer();
        copy_red_square(&mut app);
        let layer = app.session.active().unwrap().active_layer.unwrap();
        let mut h = open(app);
        set(&mut h, json!({"planes": [full_plane()], "newLayer": new_layer}));
        // The paste covers x 65..175 from y 45 down. One stroke clones it onto the base layer, the other paints across
        // its right edge.
        set(
            &mut h,
            json!({"clone": [
                {"source": [100, 60], "points": [[40, 120], [48, 120], [56, 120]], "size": 16, "hardness": 80},
                {"source": [40, 130], "points": [[150, 60], [170, 60], [190, 60]], "size": 16, "hardness": 80},
            ]}),
        );
        let at: Vec<(i32, i32)> = (30..200).step_by(10).flat_map(|x| (40..130).step_by(10).map(move |y| (x, y))).collect();
        let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| shown(&h, x, y)).collect();
        assert!(shown(&h, 100, 60)[0] > 230, "the preview shows the paste");
        ok(&mut h);
        let done = committed(h.state(), layer, new_layer);
        for (&(x, y), p) in at.iter().zip(&preview) {
            assert!(close(*p, done.rgba(x, y)), "({x}, {y}) newLayer={new_layer}: {p:?} vs {:?}", done.rgba(x, y));
        }
    }
}

/// The picture a source gives at `(x, y)`.
fn read_at(picture: &dyn RasterSource, x: i32, y: i32) -> [u8; 4] {
    let mut out = ColorImage::new([1, 1], vec![Color32::TRANSPARENT]);
    picture.read(PixelRect::new(x, y, x + 1, y + 1), 1, &mut out);
    out.pixels[0].to_array()
}

/// Sets workspace fields through the app's own frames, as `set` does in the harness, and waits for the preview job.
fn set_in_frames(app: &mut PhotocraftApp, ui: Value) {
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(app, &ctx, VP, &ui).unwrap();
    for _ in 0..4 {
        crate::canvas::testing::frame(app);
    }
    crate::control::dialogs::workspace_ui(app, &ctx, VP, &json!({"waitPreview": true})).unwrap();
    for _ in 0..2 {
        crate::canvas::testing::frame(app);
    }
}

/// ⌘Z through the app's frame: it steps the workspace's history, which reports no event.
fn undo_key(app: &mut PhotocraftApp) {
    crate::canvas::testing::key(app, egui::Key::Z, egui::Modifiers::COMMAND);
    for _ in 0..3 {
        crate::canvas::testing::frame(app);
    }
}

fn open_in_frames(app: &mut PhotocraftApp) -> Arc<PcVanishingSource> {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, VP, json!({})).unwrap();
    for _ in 0..4 {
        crate::canvas::testing::frame(app);
    }
    app.vanishing.as_ref().expect("Vanishing Point is open").source.clone()
}

// An undo inside the workspace reports no event: the picture still has to follow the session.
#[test]
fn undoing_the_last_stroke_shows_the_layer_and_the_paste_overlay_again() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let src = open_in_frames(&mut app);
    set_in_frames(&mut app, json!({"planes": [full_plane()]}));
    assert!(read_at(src.paste().unwrap(), 5, 5)[0] > 230, "the workspace's overlay shows the paste");
    set_in_frames(&mut app, json!({"clone": [{"source": [100, 60], "points": [[40, 120], [48, 120], [56, 120]], "size": 16, "hardness": 80}]}));
    assert!(read_at(src.stamp_preview().expect("a stamp preview"), 48, 120)[0] > 230, "the stroke is on the preview");
    assert_eq!(read_at(src.paste().unwrap(), 5, 5)[3], 0, "the preview carries the paste");

    undo_key(&mut app);
    assert!(app.vanishing.is_some(), "the key stepped the workspace's history and left the window open");
    assert!(src.stamp_preview().is_none(), "no strokes, no preview");
    assert!(read_at(src.image(), 48, 120)[0] < 128, "the layer shows without the undone stroke");
    assert!(read_at(src.paste().unwrap(), 5, 5)[0] > 230, "and the paste overlay is back");
}

// A preview job can start painting before an undo and take the state lock after the app hid the picture.
#[test]
fn a_preview_job_that_started_before_an_undo_does_not_bring_the_stroke_back() {
    let mut app = app_with_layer();
    let src = open_in_frames(&mut app);
    set_in_frames(&mut app, json!({"planes": [full_plane()]}));
    set_in_frames(&mut app, json!({"clone": [{"source": [100, 60], "points": [[40, 120], [48, 120], [56, 120]], "size": 16}]}));
    assert!(src.stamp_preview().is_some(), "the stroke is on the preview");
    let (id, started) = (app.vanishing.as_ref().unwrap().dialog, src.preview.epoch.load(Ordering::Acquire));
    let with_stroke = app.framework.dialogs.get_by_id::<Hosted>(id).unwrap().workspace().session().clone();

    undo_key(&mut app);
    assert!(src.stamp_preview().is_none(), "no strokes, no preview");
    assert!(!src.preview.paint_latest(&with_stroke, Some(started)), "the late job paints nothing");
    assert!(src.stamp_preview().is_none(), "and the undone stroke stays off the picture");
    assert!(src.preview.paint_latest(&with_stroke, Some(src.preview.epoch.load(Ordering::Acquire))), "a job of the current epoch still paints");
}

#[test]
fn undoing_a_paste_move_cuts_the_paste_at_its_old_place_again() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 130, "height": 160})).unwrap();
    let src = open_in_frames(&mut app);
    set_in_frames(&mut app, json!({"planes": [full_plane()]}));
    let at: Vec<i32> = (50..200).step_by(5).collect();
    let picture = |src: &PcVanishingSource| at.iter().map(|&x| read_at(src.image(), x, 100)).collect::<Vec<_>>();
    let before = picture(&src);
    set_in_frames(&mut app, json!({"pasteAt": [0.0, 0.5]}));
    assert_ne!(picture(&src), before, "the paste moved");

    undo_key(&mut app);
    assert_eq!(picture(&src), before, "the cut paste is back at its old place");
}

// With strokes left, the preview job paints the stepped session; the app does not repaint it on the UI thread, and the
// job paints with the paste the session has.
#[test]
fn undoing_a_paste_move_under_strokes_is_painted_by_the_preview_job() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let src = open_in_frames(&mut app);
    set_in_frames(&mut app, json!({"planes": [full_plane()]}));
    set_in_frames(&mut app, json!({"clone": [{"source": [200, 130], "points": [[30, 130]], "size": 8}]}));
    let preview = |src: &PcVanishingSource, x, y| read_at(src.stamp_preview().expect("a stamp preview"), x, y);
    assert!(preview(&src, 100, 60)[0] > 230, "the paste is at its first place");
    set_in_frames(&mut app, json!({"pasteAt": [0.0, 0.5]}));
    assert!(preview(&src, 30, 100)[0] > 230 && preview(&src, 100, 60)[0] < 128, "the paste moved");

    let epoch = src.preview.epoch.load(Ordering::Acquire);
    undo_key(&mut app);
    assert_eq!(src.preview.epoch.load(Ordering::Acquire), epoch, "the app did not repaint the undo itself");
    let ctx = app.ctx().clone();
    crate::control::dialogs::workspace_ui(&mut app, &ctx, VP, &json!({"waitPreview": true})).unwrap();
    for _ in 0..2 {
        crate::canvas::testing::frame(&mut app);
    }
    assert!(preview(&src, 100, 60)[0] > 230 && preview(&src, 30, 100)[0] < 128, "the job painted the paste at its old place");
}

// A click on another plane only selects it, and the paste goes there: the picture and OK agree.
#[test]
fn selecting_another_plane_moves_the_cut_paste_with_it() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    app.session.execute("select.rect", json!({"x": 0, "y": 0, "width": 200, "height": 160})).unwrap();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = open(app);
    let small = json!({"corners": [[150, 20], [230, 20], [230, 60], [150, 60]]});
    set(&mut h, json!({"planes": [full_plane(), small]}));
    let src = source(&h);
    let at: Vec<(i32, i32)> = (10..230).step_by(10).flat_map(|x| (20..150).step_by(10).map(move |y| (x, y))).collect();
    let picture = |src: &PcVanishingSource| at.iter().map(|&(x, y)| read_at(src.image(), x, y)).collect::<Vec<_>>();
    let on_last = picture(&src);
    set(&mut h, json!({"select": 0}));
    let on_first = picture(&src);
    assert_ne!(on_first, on_last, "the paste left the plane it was on");
    ok(&mut h);
    let done = committed(h.state(), layer, false);
    for (&(x, y), p) in at.iter().zip(&on_first) {
        assert!(close(*p, done.rgba(x, y)), "({x}, {y}): {p:?} vs {:?}", done.rgba(x, y));
    }
}

#[test]
fn moving_the_paste_repaints_the_stamp_preview() {
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()]}));
    set(&mut h, json!({"clone": [{"source": [200, 130], "points": [[30, 130]], "size": 8}]}));
    assert!(shown(&h, 100, 60)[0] > 230);
    set(&mut h, json!({"pasteAt": [0.0, 0.5]}));
    assert!(shown(&h, 100, 60)[0] < 128, "the paste left its old place");
    assert!(shown(&h, 30, 100)[0] > 230, "and shows at the new one");
    set(&mut h, json!({"paste": false}));
    assert!(shown(&h, 30, 100)[0] < 128, "paste off: gone from the preview");
}

#[test]
fn new_layer_stamp_preview_stays_on_the_canvas() {
    let mut app = app_with_layer();
    // A red stripe where the first dab samples, so cloning it changes pixels.
    app.session.execute("select.rect", json!({"x": 130, "y": 70, "width": 20, "height": 20})).unwrap();
    app.session.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
    app.session.execute("select.deselect", json!({})).unwrap();
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()], "newLayer": true}));
    // The second dab lies left of the canvas and samples the canvas 100 px to its right.
    set(&mut h, json!({"clone": [{"source": [140, 80], "points": [[40, 80], [-30, 80]], "size": 16}]}));
    let src = source(&h);
    let canvas = src.preview.inputs.canvas;
    let out = locked(&src.preview.state).as_ref().unwrap().out.content_bounds();
    assert!(!out.is_empty() && canvas.contains_rect(&out), "{out:?}");
    assert_eq!(src.stamp_preview().unwrap().size(), PixelSize::new(240, 160));
}

#[test]
fn deleting_the_last_plane_drops_the_stamp_preview() {
    let mut h = open(app_with_layer());
    set(&mut h, json!({"planes": [floor()]}));
    set(&mut h, json!({"clone": [{"source": [120, 139], "points": [[118, 100], [126, 100]], "size": 12}]}));
    assert!(source(&h).stamp_preview().is_some());
    set(&mut h, json!({"planes": []}));
    assert!(source(&h).stamp_preview().is_none(), "no strokes shown without a plane");
}

#[test]
fn ok_paints_the_layer_the_workspace_was_opened_on() {
    for new_layer in [false, true] {
        let mut app = app_with_layer();
        let layer = app.session.active().unwrap().active_layer.unwrap();
        app.session
            .edit("stripe", |doc, active| {
                doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(50, 70, 70, 90), &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        let mut h = open(app);
        set(&mut h, json!({"planes": [full_plane()], "newLayer": new_layer}));
        set(&mut h, json!({"clone": [{"source": [60, 80], "points": [[120, 80], [126, 80]], "size": 12}]}));
        // Another layer is picked while the workspace is open.
        h.state_mut().session.execute("layer.new.layer", json!({"name": "other"})).unwrap();
        let other = h.state().session.active().unwrap().active_layer.unwrap();
        h.run_steps(2);
        let at = [(120, 80), (124, 80), (60, 80), (200, 30)];
        let preview: Vec<[u8; 4]> = at.iter().map(|&(x, y)| shown(&h, x, y)).collect();
        assert!(preview[0][0] > 230, "the stroke shows in the preview");
        ok(&mut h);
        let app = h.state();
        let d = &app.session.active().unwrap().doc;
        assert!(d.layer(other).unwrap().surface().unwrap().content_bounds().is_empty(), "newLayer={new_layer}");
        if !new_layer {
            assert!(d.layer(layer).unwrap().surface().unwrap().rgba(120, 80)[0] > 0.9, "the stroke lands on the workspace's layer");
            // And it becomes active, so Fade and a colour-channel target follow it.
            assert_eq!(app.session.active().unwrap().active_layer, Some(layer));
        }
        let done = committed(app, layer, new_layer);
        for (&(x, y), p) in at.iter().zip(&preview) {
            assert!(close(*p, done.rgba(x, y)), "({x}, {y}) newLayer={new_layer}");
        }
    }
}

/// Another layer selected as well while the workspace is open doesn't refuse its OK (#30202).
#[test]
fn ok_keeps_to_the_workspaces_layer_when_another_one_is_selected_as_well() {
    let app = app_with_layer();
    let layer = app.session.active().unwrap().active_layer.unwrap();
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()]}));
    set(&mut h, json!({"clone": [{"source": [60, 80], "points": [[120, 80], [126, 80]], "size": 12}]}));
    let session = &mut h.state_mut().session;
    session.execute("layer.new.layer", json!({"name": "other"})).unwrap();
    session.execute("layer.select", json!({"layer": layer.0, "mode": "add"})).unwrap();
    assert_eq!(session.active().unwrap().active_layer, Some(layer));
    assert_eq!(session.active().unwrap().selected_layers().len(), 2);
    let steps = session.active().unwrap().history.past_len();
    ok(&mut h);
    let app = h.state();
    assert!(app.vanishing.is_none(), "{}", app.ui.status);
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);

    // With both selected already the workspace doesn't open.
    let ctx = h.ctx.clone();
    h.state_mut().session.execute("layer.select", json!({"name": "other", "mode": "add"})).unwrap();
    let refused = begin(h.state_mut(), &ctx).unwrap_err();
    assert!(refused.contains("several layers"), "{refused}");
    assert!(h.state().vanishing.is_none());
}

/// Ticks the jobs (as each frame does) until `done` holds, with the passes that show a workspace given back.
fn tick_until(h: &mut Harness<'static, Box<PhotocraftApp>>, done: impl Fn(&PhotocraftApp) -> bool) {
    let ctx = h.ctx.clone();
    for _ in 0..400 {
        crate::jobs_ui::tick(h.state_mut(), &ctx);
        if done(h.state()) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run_steps(4);
}

/// OK as a background job (#210): the workspace closes while the job runs; returns the job.
fn ok_as_job(h: &mut Harness<'static, Box<PhotocraftApp>>) -> photocraft_engine::jobs::JobId {
    let before = h.state().vanishing_committing.len();
    ok(h);
    let committing = &h.state().vanishing_committing;
    assert_eq!(committing.len(), before + 1, "OK started a background job");
    committing[before].job
}

#[test]
fn a_cancelled_vanishing_point_job_gives_the_workspace_back() {
    let mut app = app_with_layer();
    app.background_jobs = true;
    copy_red_square(&mut app);
    let steps = app.session.active().unwrap().history.past_len();
    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    set(&mut h, json!({"clone": [{"source": [100, 120], "points": [[90, 80], [96, 80]], "size": 12}]}));
    let fields = describe(h.state()).expect("Vanishing Point is open");
    let job = ok_as_job(&mut h);
    // Cancelled before the result is polled, so it never lands whatever the worker has done.
    assert!(h.state_mut().session.cancel_job(job));
    h.state_mut().session.join_cancelled_jobs();
    tick_until(&mut h, |app| app.vanishing.is_some());
    assert!(h.state().vanishing.is_some(), "the workspace comes back after the cancel");
    assert_eq!(describe(h.state()), Some(fields), "the same planes, paste and strokes, ready to retry");
    assert!(source(&h).stamp_preview().is_some(), "the strokes show again");
    assert!(h.state().vanishing_committing.is_empty());
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "nothing applied");
}

#[test]
fn a_finished_vanishing_point_job_lands_as_one_step_and_stays_closed() {
    let mut app = app_with_layer();
    app.background_jobs = true;
    copy_red_square(&mut app);
    let steps = app.session.active().unwrap().history.past_len();
    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    ok_as_job(&mut h);
    tick_until(&mut h, |app| app.vanishing_committing.is_empty());
    assert!(h.state().vanishing_committing.is_empty(), "the job ended");
    assert!(h.state().vanishing.is_none(), "a landed commit does not reopen the workspace");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps + 1);
}

#[test]
fn a_commit_on_another_document_keeps_the_first_commits_session() {
    // One pending slot: a commit on B replaced A's session, so A's failed or cancelled job had nothing to give back.
    let mut app = app_with_layer();
    app.background_jobs = true;
    copy_red_square(&mut app);
    let a_doc = app.session.active().unwrap().doc.id;
    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    let a_fields = describe(h.state()).expect("Vanishing Point is open on A");
    let a_job = ok_as_job(&mut h);

    // Document B, with its own commit (the clipboard still holds the red square).
    h.state_mut().session.execute("file.new", json!({"width": 240, "height": 160, "depth": 16})).unwrap();
    h.state_mut().session.execute("layer.new.layer", json!({})).unwrap();
    h.state_mut().session.execute("edit.fill", json!({"color": "#4080c0"})).unwrap();
    h.state_mut().sync_views();
    let ctx = h.ctx.clone();
    begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    set(&mut h, json!({"planes": [full_plane()]}));
    let b_fields = describe(h.state()).expect("Vanishing Point is open on B");
    assert_ne!(a_fields["planes"], b_fields["planes"]);
    let b_job = ok_as_job(&mut h);
    assert_eq!(h.state().vanishing_committing.len(), 2, "both sessions are held");

    // Back on A, its job is cancelled: A's own session comes back, B's stays held until its job ends.
    let a_index = h.state().session.documents().iter().position(|st| st.doc.id == a_doc).unwrap();
    assert!(h.state_mut().session.set_active(a_index));
    h.state_mut().sync_views();
    assert!(h.state_mut().session.cancel_job(a_job));
    h.state_mut().session.join_cancelled_jobs();
    tick_until(&mut h, |app| app.vanishing.is_some());
    let fields = describe(h.state()).expect("A's workspace comes back after the cancel");
    assert_eq!(fields, a_fields);
    assert!(h.state().vanishing_committing.iter().all(|c| c.job != a_job), "A's entry is gone");
    // B's job ends (landed or not): its entry goes too.
    tick_until(&mut h, |app| app.vanishing_committing.is_empty());
    assert!(h.state().vanishing_committing.iter().all(|c| c.job != b_job), "B's entry goes when its job ends");
}

#[test]
fn a_retried_commit_pastes_the_image_its_workspace_showed() {
    // The workspace given back after a cancel showed the clipboard image it opened with, but OK pasted whatever the
    // clipboard held by then: a copy made in another document while the job ran.
    let mut app = app_with_layer();
    app.background_jobs = true;
    copy_red_square(&mut app);
    let (a_doc, layer) = {
        let st = app.session.active().unwrap();
        (st.doc.id, st.active_layer.unwrap())
    };
    let steps = app.session.active().unwrap().history.past_len();
    let mut h = open(app);
    set(&mut h, json!({"planes": [floor()]}));
    let job = ok_as_job(&mut h);

    // Document B copies a green square while A's job runs.
    let s = &mut h.state_mut().session;
    s.execute("file.new", json!({"width": 240, "height": 160, "depth": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 40})).unwrap();
    s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    let a_index = s.documents().iter().position(|st| st.doc.id == a_doc).unwrap();
    assert!(s.set_active(a_index));
    h.state_mut().sync_views();

    assert!(h.state_mut().session.cancel_job(job));
    h.state_mut().session.join_cancelled_jobs();
    tick_until(&mut h, |app| app.vanishing.is_some());
    assert!(h.state().vanishing.is_some(), "the workspace comes back after the cancel");
    assert_eq!(h.state().session.active().unwrap().history.past_len(), steps, "nothing applied");

    // Retry: the paste is the red square the workspace showed, and the clipboard keeps the green one.
    ok_as_job(&mut h);
    tick_until(&mut h, |app| app.vanishing_committing.is_empty());
    let app = h.state();
    assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "the retry landed");
    let l = committed(app, layer, false);
    let hm = VpPlane { corners: [[70.0, 60.0], [170.0, 60.0], [220.0, 150.0], [20.0, 150.0]] }.homography().unwrap();
    let (x, y) = hm.apply(0.4, 0.35);
    let px = l.rgba(x as i32, y as i32);
    assert!(px[0] > 0.9 && px[1] < 0.1, "the original red image, not the newer green copy: {px:?}");
    let clip = app.session.clipboard.as_ref().expect("the clipboard keeps the newer copy");
    let b = clip.surface.content_bounds();
    assert!(clip.surface.rgba(b.x0, b.y0)[1] > 0.9, "{:?}", clip.surface.rgba(b.x0, b.y0));
    assert!(app.session.vanishing_paste.is_none(), "the captured image was taken");
}

#[test]
fn reopened_on_a_same_size_document_the_workspace_reads_the_new_layer() {
    // The canvas keeps its textures between sessions, keyed by size and revision: a new session whose pictures counted
    // from 0 again showed the last document's layer, and its paste and stamp previews (photocraft#26181).
    let mut app = app_with_layer();
    copy_red_square(&mut app);
    let stroke = json!({"source": [60, 60], "points": [[120, 80], [124, 80], [128, 80]], "size": 12, "hardness": 80});
    let mut h = open(app);
    set(&mut h, json!({"planes": [full_plane()], "tool": "stamp", "clone": [stroke.clone()]}));
    let a = source(&h);
    let a_revisions = [a.image().revision(), a.paste().expect("a paste").revision(), a.stamp_preview().expect("a stamp preview").revision()];
    let ctx = h.ctx.clone();
    crate::control::dialogs::workspace_ui(h.state_mut(), &ctx, VP, &json!({"cancel": true})).unwrap();
    h.run_steps(4);
    assert!(h.state().vanishing.is_none(), "Cancel closed the workspace");

    // A new document of the same size, filled another colour.
    let s = &mut h.state_mut().session;
    s.execute("file.new", json!({"width": 240, "height": 160, "depth": 16})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("edit.fill", json!({"color": "#00ff00"})).unwrap();
    h.state_mut().sync_views();
    begin(h.state_mut(), &ctx).unwrap();
    h.run_steps(4);
    set(&mut h, json!({"planes": [full_plane()], "tool": "stamp", "clone": [stroke.clone()]}));
    let b = source(&h);
    assert_eq!(a.image().size(), b.image().size());
    let b_revisions = [b.image().revision(), b.paste().expect("a paste").revision(), b.stamp_preview().expect("a stamp preview").revision()];
    for (picture, (was, is)) in ["layer", "paste", "stamp preview"].iter().zip(a_revisions.into_iter().zip(b_revisions)) {
        assert_ne!(was, is, "the {picture} picture does not repeat the last session's revision");
    }
    assert!(b.image().damage(a_revisions[0]).is_none(), "a display of the last session's layer reads the new one whole");
    let mut out = ColorImage::new([1, 1], vec![Color32::TRANSPARENT]);
    b.image().read(PixelRect::new(5, 5, 6, 6), 1, &mut out);
    assert!(close(out.pixels[0].to_array(), [0.0, 1.0, 0.0, 1.0]), "the new layer: {:?}", out.pixels[0]);
}
