//! #25373: Free Transform over several layers frames the union of the layers, not the part of it
//! inside the selection. One layer with a selection keeps the selection's frame.

use photocraft_doc::LayerId;
use photocraft_geom::Rect;
use serde_json::json;

use crate::PhotocraftApp;

/// A 1000 x 700 document with layer A (100,100-300,300) and layer B (500,300-800,500), a rectangular
/// selection 150,150-700,450, and the layers of `selected` (by index) selected.
fn document(selected: &[usize]) -> Box<PhotocraftApp> {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 1000, "height": 700})).unwrap();
    app.sync_views();
    let mut ids: Vec<LayerId> = Vec::new();
    for rect in [Rect::new(100, 100, 300, 300), Rect::new(500, 300, 800, 500)] {
        app.session.execute("layer.new.layer", json!({})).unwrap();
        app.session
            .edit("paint", |doc, l| {
                doc.layer_mut(l.unwrap()).unwrap().surface_mut().unwrap().fill_rect(rect, &[1.0, 0.0, 0.0, 1.0]);
                Ok(())
            })
            .unwrap();
        ids.push(app.session.active().unwrap().active_layer.unwrap());
    }
    app.session.execute("select.rect", json!({"x": 150, "y": 150, "width": 550, "height": 300})).unwrap();
    for (n, &i) in selected.iter().enumerate() {
        let params = if n == 0 { json!({"layer": ids[i].0}) } else { json!({"layer": ids[i].0, "mode": "add"}) };
        app.session.execute("layer.select", params).unwrap();
    }
    app
}

/// Edit > Free Transform, and the box it opens: `[x0, y0, x1, y1]`.
fn opened_box(app: &mut PhotocraftApp) -> [f64; 4] {
    let ctx = app.ctx().clone();
    crate::menus::invoke(app, &ctx, "edit.freeTransform", json!({})).unwrap();
    crate::tools::transform_tool::preview::finish_preview(app, &ctx, true);
    app.ui.transform.as_ref().unwrap().rect_array()
}

#[test]
fn several_layers_box_is_the_union_of_the_layers() {
    let mut app = document(&[0, 1]);
    assert_eq!(opened_box(&mut app), [100.0, 100.0, 800.0, 500.0]);
}

/// The Move tool's transform controls show the box a press on them opens.
#[test]
fn several_layers_controls_frame_the_union_too() {
    let mut app = document(&[0, 1]);
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    let b = crate::canvas::transform_controls_frame(&app).unwrap();
    assert_eq!([b.x0, b.y0, b.x1, b.y1], [100.0, 100.0, 800.0, 500.0]);
}

#[test]
fn one_layer_box_is_still_the_selection() {
    let mut app = document(&[0]);
    assert_eq!(opened_box(&mut app), [150.0, 150.0, 700.0, 450.0]);
}

/// [`document`] with A and B linked, only A selected and the selection replaced by `selection`
/// (`[x, y, width, height]`): Free Transform's box takes the whole link group.
fn linked(selection: [i32; 4]) -> Box<PhotocraftApp> {
    let mut app = document(&[0, 1]);
    app.session.execute("layer.linkLayers", json!({})).unwrap();
    let [x, y, width, height] = selection;
    app.session.execute("select.rect", json!({"x": x, "y": y, "width": width, "height": height})).unwrap();
    let st = app.session.active().unwrap();
    let a = *st.selected_layers().iter().find(|&&id| Some(id) != st.active_layer).unwrap();
    app.session.execute("layer.select", json!({"layer": a.0})).unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    app
}

/// The Move tool's transform controls, then the box a press on them opens: both `[x0, y0, x1, y1]`.
fn controls_then_box(app: &mut PhotocraftApp) -> ([f64; 4], [f64; 4]) {
    let b = crate::canvas::transform_controls_frame(app).expect("the controls show a box");
    ([b.x0, b.y0, b.x1, b.y1], opened_box(app))
}

/// The selection misses the selected layer A but meets its linked layer B: the controls still show the
/// box Free Transform opens over the link group.
#[test]
fn linked_layer_outside_the_selection_still_shows_the_link_groups_box() {
    let mut app = linked([600, 350, 100, 100]);
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(shown, opened);
}

/// An unlinked, targeted mask on a linked layer transforms by itself: the controls leave the link group
/// out and show the box Free Transform opens.
#[test]
fn a_targeted_unlinked_mask_on_a_linked_layer_shows_the_masks_box() {
    let mut app = linked([150, 150, 100, 100]);
    app.session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    app.session
        .edit("unlink", |doc, l| {
            doc.layer_mut(l.unwrap()).unwrap().mask.as_mut().unwrap().linked = false;
            Ok(())
        })
        .unwrap();
    app.sync_views();
    app.ui.mask_target = true;
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(shown, opened);
}

/// A piece floating on the selected layer A, which is linked to B: a press drops it and opens on the
/// whole link group, so the controls frame that, not the piece alone.
#[test]
fn a_floating_piece_on_a_linked_layer_shows_the_link_groups_box() {
    let mut app = linked([150, 150, 100, 100]);
    app.session.execute("select.float", json!({"dx": 10, "dy": 5})).unwrap();
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(shown, opened);
}

/// Without a selection the box still frames what a linked mask shows: B's mask hides its right part
/// from x 700, so the box ends there, as it did before the union ignored the selection.
#[test]
fn without_a_selection_a_linked_mask_still_trims_the_box() {
    let mut app = document(&[0, 1]);
    app.session.execute("select.deselect", json!({})).unwrap();
    app.session.execute("layer.layerMask.revealAll", json!({})).unwrap();
    app.session
        .edit("mask", |doc, b| {
            let m = doc.layer_mut(b.unwrap()).unwrap().mask.as_mut().unwrap();
            m.surface.fill_rect(Rect::new(700, 0, 1000, 700), &[0.0]);
            m.linked = true;
            Ok(())
        })
        .unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(opened, [100.0, 100.0, 700.0, 500.0]);
    assert_eq!(shown, opened);
}

/// A selection that holds none of the layers' pixels leaves nothing to move: no box, as before.
#[test]
fn a_selection_missing_every_layer_opens_no_box() {
    let mut app = document(&[0, 1]);
    app.session.execute("select.rect", json!({"x": 350, "y": 100, "width": 100, "height": 100})).unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    assert!(crate::canvas::transform_controls_frame(&app).is_none(), "the controls show no box");
    let ctx = app.ctx().clone();
    let _refused = crate::menus::invoke(&mut app, &ctx, "edit.freeTransform", json!({}));
    crate::tools::transform_tool::preview::finish_preview(&mut app, &ctx, true);
    assert!(app.ui.transform.is_none(), "Free Transform opens no box");
}

/// All of layer A floats away from A's left edge: the drop leaves nothing there, so neither the
/// controls nor the box keep the edge it left.
#[test]
fn a_whole_layer_floating_off_its_edge_moves_the_link_groups_box() {
    let mut app = linked([100, 100, 200, 200]);
    app.session.execute("select.float", json!({"dx": 300, "dy": 0})).unwrap();
    let (shown, opened) = controls_then_box(&mut app);
    assert!(shown[0] > 100.0, "A's old left edge is gone: {shown:?}");
    assert_eq!(shown, opened);
    // Floated on, the controls follow the piece's new place.
    let mut app = linked([100, 100, 200, 200]);
    app.session.execute("select.float", json!({"dx": 300, "dy": 0})).unwrap();
    crate::canvas::transform_controls_frame(&app).unwrap();
    app.session.execute("select.float", json!({"dx": -350, "dy": 0})).unwrap();
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(shown, opened);
}

/// A selection that misses every layer still opens a box when a smart object's filters render, even
/// with no pixels of its own to frame: the controls show the same box.
#[test]
fn a_filtered_smart_object_keeps_the_controls_and_the_box_alike() {
    let mut app = document(&[1]);
    app.session.execute("layer.smartObjects.convertToSmartObject", json!({})).unwrap();
    let format = app.session.active().unwrap().doc.pixel_format();
    app.session
        .edit("filter", |doc, l| {
            let photocraft_doc::LayerContent::Smart(smart) = &mut doc.layer_mut(l.unwrap()).unwrap().content else { panic!("a smart object") };
            smart.cache = Some(photocraft_raster::Surface::new(format));
            smart.smart_filters.push(photocraft_doc::SmartFilter {
                command: "filter.stylize.solarize".into(),
                params: json!({}),
                blend: photocraft_color::BlendMode::Normal,
                opacity: 1.0,
                visible: true,
            });
            Ok(())
        })
        .unwrap();
    let st = app.session.active().unwrap();
    let a = st.doc.layers.iter().map(|l| l.id).rfind(|&id| Some(id) != st.active_layer).unwrap();
    app.session.execute("layer.select", json!({"layer": a.0, "mode": "add"})).unwrap();
    app.session.execute("select.rect", json!({"x": 350, "y": 100, "width": 100, "height": 100})).unwrap();
    app.ui.tool = crate::state::Tool::Move;
    app.ui.tool_options.move_show_transform = true;
    let (shown, opened) = controls_then_box(&mut app);
    assert_eq!(shown, opened);
}
