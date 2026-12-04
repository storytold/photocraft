//! Horizontal point Type's atomic Indexed Color and Bitmap commit (#17918).

use serde_json::json;

use super::{CMD, LayerId, Session};

const TYPE_SESSION: &str = "test-type";

fn session(mode: &str) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    match mode {
        "bitmap" => {
            s.execute("image.mode.grayscale", json!({})).unwrap();
            s.execute("image.mode.bitmap", json!({"method": "threshold", "frequency": 12, "shape": "diamond"})).unwrap();
        }
        palette => {
            if palette == "exact" {
                s.edit("Fixture", |doc, active| {
                    let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
                    surface.fill_rect(photocraft_geom::Rect::new(50, 50, 150, 150), &[220.0 / 255.0, 30.0 / 255.0, 30.0 / 255.0, 1.0]);
                    Ok(())
                })
                .unwrap();
            }
            s.execute("image.mode.indexedColor", json!({"palette": palette, "dither": "none", "forced": "none"})).unwrap();
        }
    }
    s
}

fn working_text(s: &mut Session, color: &str) -> LayerId {
    s.type_tool_working_layer = true;
    let made = s.execute("type.create", json!({"x": 60, "y": 200, "text": "Hi", "size": 50, "color": color, "coalesce": TYPE_SESSION}));
    s.type_tool_working_layer = false;
    LayerId(made.unwrap()["layer"].as_u64().unwrap())
}

fn fill(s: &mut Session, layer: LayerId) {
    s.execute(CMD, json!({"layer": layer.0, "removeLayer": true, "fillGlyphs": true, "coalesce": TYPE_SESSION})).unwrap();
}

#[test]
fn indexed_type_fills_with_the_existing_palette_in_one_history_state() {
    for (palette, text_color, want) in [("exact", "#000000", [220, 30, 30]), ("web", "#0000ff", [0, 0, 255])] {
        let mut s = session(palette);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries().len();
        let layer = working_text(&mut s, text_color);
        fill(&mut s, layer);
        let st = s.active().unwrap();
        assert_eq!(st.history.entries().len(), history + 1);
        assert_eq!(st.history.entries().last().unwrap(), "New Type Layer");
        let after = st.doc.clone();
        assert_eq!(after.layers.len(), 1);
        assert!(after.color_table == before.color_table);
        let outline = after.selection.as_ref().unwrap();
        let image = after.layers[0].surface().unwrap();
        let prior = before.layers[0].surface().unwrap();
        let mut painted = 0;
        for y in 150..215 {
            for x in 50..130 {
                let selected = outline.pixel(x, y)[0];
                assert!(selected == 0.0 || selected == 1.0);
                if selected == 1.0 {
                    let rgba = image.pixel(x, y);
                    assert_eq!(rgba[..3].iter().map(|c| (*c * 255.0).round() as u8).collect::<Vec<_>>(), want);
                    painted += 1;
                } else {
                    assert_eq!(image.pixel(x, y), prior.pixel(x, y));
                }
            }
        }
        assert!(painted > 100, "the real glyphs were painted");
        s.execute("edit.undo", json!({})).unwrap();
        let undone = &s.active().unwrap().doc;
        assert!(undone.selection == before.selection);
        assert!(undone.layers[0].surface() == before.layers[0].surface());
        s.execute("edit.redo", json!({})).unwrap();
        let redone = &s.active().unwrap().doc;
        assert!(redone.selection == after.selection);
        assert!(redone.layers[0].surface() == after.layers[0].surface());
    }
}

#[test]
fn bitmap_type_clips_the_fill_but_keeps_the_full_glyph_outline() {
    let mut whole = session("bitmap");
    let layer = working_text(&mut whole, "#000000");
    fill(&mut whole, layer);
    let outline = whole.active().unwrap().doc.selection.clone();
    for (x, width, intersects) in [(40, 40, true), (200, 150, false)] {
        let mut s = session("bitmap");
        s.execute("select.rect", json!({"x": x, "y": 150, "width": width, "height": 90})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let id = working_text(&mut s, "#000000");
        fill(&mut s, id);
        let st = s.active().unwrap();
        assert!(st.doc.selection == outline);
        let image = st.doc.layers[0].surface().unwrap();
        let glyphs = outline.as_ref().unwrap();
        let mut painted = 0;
        for y in 150..215 {
            for px in 50..130 {
                let inside = (x..x + width).contains(&px) && glyphs.pixel(px, y)[0] == 1.0;
                assert_eq!(image.pixel(px, y)[0], if inside { 0.0 } else { 1.0 });
                painted += usize::from(inside);
            }
        }
        assert_eq!(painted > 0, intersects);
        s.execute("edit.undo", json!({})).unwrap();
        let undone = &s.active().unwrap().doc;
        assert!(undone.selection == before.selection);
        assert!(undone.layers[0].surface() == before.layers[0].surface());
    }
}

#[test]
fn white_bitmap_text_and_selection_only_type_mask_keep_their_own_behaviors() {
    let mut s = session("bitmap");
    s.edit("Black fixture", |doc, active| {
        let area = doc.bounds();
        doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(area, &[0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    let id = working_text(&mut s, "#ffffff");
    let before = s.active().unwrap().doc.layers[0].surface().unwrap().clone();
    s.execute(CMD, json!({"layer": id.0, "removeLayer": true, "coalesce": TYPE_SESSION})).unwrap();
    assert!(s.active().unwrap().doc.layers[0].surface() == Some(&before));
    s.execute("edit.undo", json!({})).unwrap();
    let id = working_text(&mut s, "#ffffff");
    fill(&mut s, id);
    let doc = &s.active().unwrap().doc;
    let outline = doc.selection.as_ref().unwrap();
    let image = doc.layers[0].surface().unwrap();
    assert!((150..215).any(|y| (50..130).any(|x| outline.pixel(x, y)[0] == 1.0 && image.pixel(x, y)[0] == 1.0)));
}
