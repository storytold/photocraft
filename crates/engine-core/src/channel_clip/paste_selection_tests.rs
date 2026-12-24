//! A paste into a channel or mask leaves the pasted pixels selected (#29072).

use photocraft_color::{ColorMode, PixelFormat};
use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const CANVAS: Rect = Rect { x0: 0, y0: 0, x1: 60, y1: 40 };
const SQUARE: Rect = Rect { x0: 20, y0: 10, x1: 40, y1: 30 };

fn run(s: &mut Session, id: &str, params: Value) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id}: {e}"));
}

/// A white Background under the active layer `Top`, which holds only a grey `SQUARE`.
fn session(depth: u32) -> Session {
    let mut s = crate::session();
    run(&mut s, "file.new", json!({"width": CANVAS.x1, "height": CANVAS.y1, "depth": depth}));
    run(&mut s, "layer.new.layer", json!({"name": "Top"}));
    crate::tests::fill_active(&mut s, Some(SQUARE), "#808080");
    s
}

fn copy_all(s: &mut Session, target: Value) {
    run(s, "channel.target", target);
    run(s, "select.all", json!({}));
    run(s, "edit.copy", json!({}));
    run(s, "select.deselect", json!({}));
}

fn selected(s: &Session) -> Option<Rect> {
    s.active().unwrap().doc.selection.as_ref().map(|m| m.content_bounds())
}

fn alpha(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.channels[0].surface.sample_channel(x, y, 0)
}

#[test]
fn a_colour_channel_pasted_into_an_alpha_channel_is_selected_without_the_empty_area() {
    for depth in [8, 16, 32] {
        let mut s = session(depth);
        copy_all(&mut s, json!({"channel": "red"}));
        run(&mut s, "channel.new", json!({"fill": "white"}));
        // Centred on the square, so the paste keeps its place.
        run(&mut s, "select.rect", json!({"x": 5, "y": 5, "width": 50, "height": 30}));
        let before = selected(&s);
        run(&mut s, "edit.paste", json!({}));
        assert_eq!(selected(&s), Some(SQUARE), "depth {depth}");
        assert!(alpha(&s, 30, 20) < 0.9, "depth {depth}: the square arrived");
        assert!(alpha(&s, 2, 2) > 0.99, "depth {depth}: the layer's empty area isn't pasted");
        assert!(s.undo());
        assert_eq!(selected(&s), before, "depth {depth}: undo brings the old selection back");
    }
}

#[test]
fn an_alpha_channel_pasted_into_a_colour_channel_selects_the_canvas() {
    let mut s = session(8);
    run(&mut s, "channel.new", json!({"fill": "black"}));
    copy_all(&mut s, json!({"channel": 0}));
    run(&mut s, "channel.target", json!({"channel": "red"}));
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(selected(&s), Some(CANVAS));
}

#[test]
fn several_channels_masks_and_the_quick_mask_select_the_paste_too() {
    let mut s = session(8);
    copy_all(&mut s, json!({"colors": [0, 1]}));
    run(&mut s, "edit.paste", json!({}));
    assert_eq!(selected(&s), Some(SQUARE), "two colour channels");

    copy_all(&mut s, json!({"channel": "red"}));
    run(&mut s, "layer.layerMask.revealAll", json!({}));
    run(&mut s, "edit.paste", json!({"target": "mask"}));
    assert_eq!(selected(&s), Some(SQUARE), "layer mask");

    run(&mut s, "select.deselect", json!({}));
    run(&mut s, "channel.target", json!({"channel": "composite"}));
    run(&mut s, "select.editInQuickMaskMode", json!({}));
    run(&mut s, "edit.paste", json!({"target": "quickMask"}));
    assert_eq!(selected(&s), Some(SQUARE), "Quick Mask");
}

#[test]
fn a_soft_copy_leaves_a_soft_selection() {
    let mut s = session(16);
    s.edit("soft selection", |doc, _| {
        let mut m = photocraft_raster::Surface::new(PixelFormat::new(ColorMode::Grayscale, photocraft_color::SampleType::U8, false));
        m.fill_rect(SQUARE, &[0.5]);
        doc.selection = Some(m);
        Ok(())
    })
    .unwrap();
    run(&mut s, "channel.target", json!({"channel": "red"}));
    run(&mut s, "edit.copy", json!({}));
    run(&mut s, "select.deselect", json!({}));
    run(&mut s, "channel.target", json!({"channel": "green"}));
    run(&mut s, "edit.paste", json!({}));
    let cover = s.active().unwrap().doc.selection.as_ref().unwrap().sample_channel(30, 20, 0);
    assert!((cover - 0.5).abs() < 0.01, "{cover}");
}

#[test]
fn paste_into_selects_the_whole_paste_not_only_what_shows() {
    for target in [json!({"channel": "green"}), json!({"channel": 0})] {
        let mut s = session(8);
        copy_all(&mut s, json!({"channel": "red"}));
        run(&mut s, "channel.new", json!({"fill": "white"}));
        run(&mut s, "channel.target", target.clone());
        // Centred on the corner, so the canvas cuts the paste off.
        run(&mut s, "select.rect", json!({"x": 0, "y": 0, "width": 6, "height": 6}));
        run(&mut s, "edit.pasteSpecial.pasteInto", json!({"center": [3, 3]}));
        let b = selected(&s).unwrap();
        assert_eq!((b.x0, b.y0), (0, 0), "{target}");
        assert!(b.x1 > 6 && b.y1 > 6, "{target}: more than the old selection, {b:?}");
    }
}

#[test]
fn copying_a_channel_of_an_empty_layer_is_refused_and_keeps_the_clipboard() {
    for target in [json!({"channel": "red"}), json!({"colors": [0, 1]})] {
        let mut s = session(8);
        run(&mut s, "layer.new.layer", json!({}));
        run(&mut s, "channel.target", target.clone());
        assert!(s.execute("edit.copy", json!({})).is_err(), "{target}");
        let cut = s.execute("edit.cut", json!({})).unwrap_err().to_string();
        assert!(cut.contains("Could not cut"), "{target}: {cut}");
        assert!(s.clipboard.is_none(), "{target}");
    }
}

#[test]
fn cut_keeps_the_stored_colour_of_transparent_pixels() {
    for target in [json!({"channel": "red"}), json!({"colors": [0, 1]})] {
        let mut s = session(8);
        s.edit("colour under transparency", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 10, 10), &[0.2, 0.4, 0.6, 0.0]);
            Ok(())
        })
        .unwrap();
        let pixel = |s: &Session, x, y| {
            let st = s.active().unwrap();
            st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().pixel(x, y)
        };
        let (empty, painted) = (pixel(&s, 5, 5), pixel(&s, 30, 20));
        s.tools.background = [1.0; 4];
        run(&mut s, "channel.target", target.clone());
        run(&mut s, "edit.cut", json!({}));
        assert_eq!(pixel(&s, 5, 5), empty, "{target}");
        assert_ne!(pixel(&s, 30, 20), painted, "{target}");
    }
}

#[test]
fn copying_only_empty_pixels_is_refused_with_paint_between_the_selected_parts() {
    for target in [json!({"channel": "red"}), json!({"colors": [0, 1]}), json!({"colors": [0]})] {
        let mut s = session(8);
        run(&mut s, "channel.target", target.clone());
        // Two corners: the square lies in the selection's bounds, but no part of it is selected.
        run(&mut s, "select.rect", json!({"x": 0, "y": 0, "width": 6, "height": 6}));
        run(&mut s, "select.rect", json!({"x": 54, "y": 34, "width": 6, "height": 6, "mode": "add"}));
        assert!(s.execute("edit.copy", json!({})).is_err(), "{target}");
        assert!(s.clipboard.is_none(), "{target}");
    }
}
