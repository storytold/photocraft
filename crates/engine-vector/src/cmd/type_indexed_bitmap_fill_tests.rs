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

fn fill(s: &mut Session, layer: LayerId) -> serde_json::Value {
    s.execute(CMD, json!({"layer": layer.0, "removeLayer": true, "fillGlyphs": true, "coalesce": TYPE_SESSION})).unwrap()
}

#[test]
fn indexed_type_fills_with_the_existing_palette_in_one_history_state() {
    for (palette, text_color, want) in [("exact", "#000000", [220, 30, 30]), ("web", "#0000ff", [0, 0, 255])] {
        let mut s = session(palette);
        let before = s.active().unwrap().doc.clone();
        let history = s.active().unwrap().history.entries().len();
        let layer = working_text(&mut s, text_color);
        assert_eq!(fill(&mut s, layer)["filled"], true, "the result reports the paint");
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
fn indexed_type_paints_only_opaque_palette_colors_and_keeps_the_document_palette() {
    use photocraft_doc::{ColorMode, ColorTable, Layer};
    use photocraft_io::{ExportOptions, export, import};

    for (colors, want) in [(vec![[0, 0, 0], [255, 255, 255], [255, 0, 0]], [1.0, 0.0, 0.0, 1.0]), (vec![[0, 0, 0]], [0.0; 4])] {
        let mut s = session("web");
        let palette = ColorTable { colors, transparent: Some(0) };
        let raster = s
            .edit("Indexed test image", |doc, active| {
                let image = Layer::raster("Image", doc.pixel_format());
                let id = image.id;
                doc.layers = vec![image].into();
                doc.color_table = Some(palette.clone());
                *active = Some(id);
                Ok(id)
            })
            .unwrap();
        let before = s.active().unwrap().doc.clone();
        let point = working_text(&mut s, "#000000");
        fill(&mut s, point);

        let after = &s.active().unwrap().doc;
        assert_eq!(after.mode, ColorMode::Indexed);
        assert_eq!(after.color_table.as_ref(), Some(&palette));
        assert!(after.layer(point).is_none());
        let outline = after.selection.as_ref().unwrap();
        let image = after.layer(raster).unwrap().surface().unwrap();
        let prior = before.layer(raster).unwrap().surface().unwrap();
        // With no opaque entry the PSD exporter falls back to another mode. Round-trip only
        // the ordinary indexed palette, using the original outline to locate its glyphs.
        let reopened = if palette.colors.len() > 1 {
            let exported = export(after, "indexed-type.psd", &ExportOptions::default()).unwrap();
            let reopened = import("indexed-type.psd", &exported.bytes).unwrap().document;
            assert_eq!(reopened.mode, ColorMode::Indexed);
            assert_eq!(reopened.color_table.as_ref(), Some(&palette));
            Some(reopened)
        } else {
            None
        };
        let reopened_image = reopened.as_ref().map(|doc| doc.layers[0].surface().unwrap());
        let mut selected = 0;
        let mut clear = 0;
        for y in 150..215 {
            for x in 50..130 {
                if outline.pixel(x, y)[0] == 1.0 {
                    assert_eq!(image.pixel(x, y).as_slice(), &want);
                    selected += 1;
                } else {
                    assert_eq!(image.pixel(x, y), prior.pixel(x, y));
                    clear += 1;
                }
                if let Some(reopened_image) = reopened_image {
                    assert_eq!(reopened_image.rgba(x, y), image.rgba(x, y), "Indexed PSD pixel at ({x}, {y})");
                }
            }
        }
        assert!(selected > 100, "the real glyphs were selected");
        assert!(clear > 0, "the samples include the transparent pixels outside the glyphs");
        if palette.colors.len() == 1 {
            assert!(image == prior, "a transparency-only palette leaves the raster untouched");
        }
        s.execute("edit.undo", json!({})).unwrap();
        let undone = &s.active().unwrap().doc;
        assert_eq!(undone.color_table.as_ref(), Some(&palette));
        assert!(undone.selection == before.selection);
        assert!(undone.layer(raster).unwrap().surface() == Some(prior));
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

#[test]
fn point_type_fills_the_only_image_and_keeps_the_committed_paragraph() {
    for (mode, visible) in [("web", true), ("bitmap", false)] {
        let mut s = session(mode);
        let raster = s.active().unwrap().doc.layers[0].id;
        s.type_tool_working_layer = true;
        let made = s.execute("type.create", json!({"box": [200, 30, 160, 100], "text": "Editable paragraph", "size": 24}));
        s.type_tool_working_layer = false;
        let paragraph = LayerId(made.unwrap()["layer"].as_u64().unwrap());
        if !visible {
            s.edit("Hide paragraph", |doc, _| {
                doc.layer_mut(paragraph).unwrap().visible = false;
                Ok(())
            })
            .unwrap();
        }
        s.execute("select.rect", json!({"x": 40, "y": 140, "width": 120, "height": 90})).unwrap();
        let before = s.active().unwrap().doc.clone();
        let retained = before.layer(paragraph).unwrap();
        assert_eq!(retained.visible, visible);
        assert!(matches!(&retained.content, photocraft_doc::LayerContent::Text(text) if matches!(text.shape, photocraft_doc::text::TextShape::Box { .. })));
        let history = s.active().unwrap().history.entries().len();

        let point = working_text(&mut s, "#000000");
        fill(&mut s, point);
        let st = s.active().unwrap();
        assert_eq!(st.history.entries().len(), history + 1);
        assert_eq!(st.history.entries().last().unwrap(), "New Type Layer");
        assert!(st.doc.layer(point).is_none());
        assert_eq!(st.doc.layer(paragraph), Some(retained));
        let outline = st.doc.selection.as_ref().unwrap();
        let image = st.doc.layer(raster).unwrap().surface().unwrap();
        let prior = before.layer(raster).unwrap().surface().unwrap();
        let mut painted = 0;
        for y in 150..215 {
            for x in 50..130 {
                if outline.pixel(x, y)[0] == 1.0 {
                    assert_eq!(prior.pixel(x, y)[0], 1.0);
                    assert_eq!(image.pixel(x, y)[0], 0.0);
                    painted += 1;
                } else {
                    assert_eq!(image.pixel(x, y), prior.pixel(x, y));
                }
            }
        }
        assert!(painted > 100, "{mode}: the real glyphs were selected and painted");

        s.execute("edit.undo", json!({})).unwrap();
        let undone = &s.active().unwrap().doc;
        assert!(undone.selection == before.selection);
        assert!(undone.layer(raster).unwrap().surface() == Some(prior));
        assert_eq!(undone.layer(paragraph), Some(retained));
        assert!(undone.layer(point).is_none());
    }
}

#[test]
fn point_type_keeps_selection_only_when_a_nested_second_image_is_present() {
    let mut s = session("bitmap");
    s.edit("Add another raster", |doc, _| {
        let second = photocraft_doc::Layer::raster("Another raster", doc.pixel_format());
        doc.layers.push(photocraft_doc::Layer::group("Group", vec![second]));
        Ok(())
    })
    .unwrap();
    let before = s.active().unwrap().doc.clone();
    let point = working_text(&mut s, "#000000");
    fill(&mut s, point);
    let after = &s.active().unwrap().doc;
    let selection = after.selection.as_ref().unwrap();
    assert!((150..215).any(|y| (50..130).any(|x| selection.pixel(x, y)[0] == 1.0)));
    assert!(after.layer(point).is_none());
    assert_eq!(after.layers[0], before.layers[0]);
    assert_eq!(after.layers[1], before.layers[1]);
}

#[test]
fn locked_or_hidden_image_keeps_its_pixels_and_commits_only_the_selection() {
    #[derive(Clone, Copy, Debug)]
    enum Blocked {
        LockedImage,
        HiddenImage,
        LockedGroup,
        HiddenGroup,
    }

    for mode in ["web", "bitmap"] {
        for blocked in [Blocked::LockedImage, Blocked::HiddenImage, Blocked::LockedGroup, Blocked::HiddenGroup] {
            let mut s = session(mode);
            let raster = s.active().unwrap().doc.layers[0].id;
            s.edit("Unpaintable image", |doc, _| {
                match blocked {
                    Blocked::LockedImage => doc.layer_mut(raster).unwrap().locks.pixels = true,
                    Blocked::HiddenImage => doc.layer_mut(raster).unwrap().visible = false,
                    Blocked::LockedGroup | Blocked::HiddenGroup => {
                        let image = doc.remove(raster).unwrap();
                        let mut group = photocraft_doc::Layer::group("Image group", vec![image]);
                        group.locks.all = matches!(blocked, Blocked::LockedGroup);
                        group.visible = !matches!(blocked, Blocked::HiddenGroup);
                        doc.layers.push(group);
                    }
                }
                Ok(())
            })
            .unwrap();
            s.execute("select.rect", json!({"x": 40, "y": 150, "width": 90, "height": 75})).unwrap();
            let before = s.active().unwrap().doc.clone();
            let history = s.active().unwrap().history.entries().len();

            let temporary = working_text(&mut s, "#000000");
            assert_eq!(fill(&mut s, temporary)["filled"], false, "{mode}, {blocked:?}: the result says nothing was painted");
            let st = s.active().unwrap();
            let after = st.doc.clone();
            assert_eq!(st.history.entries().len(), history + 1);
            assert_eq!(st.history.entries().last().unwrap(), "New Type Layer");
            assert!(after.layer(temporary).is_none(), "{mode}, {blocked:?}");
            assert!(after.layers == before.layers, "{mode}, {blocked:?}: keep the original layers, locks, visibility and pixels");
            assert!(after.selection != before.selection, "{mode}, {blocked:?}: replace the prior selection");
            assert!(!after.selection.as_ref().unwrap().content_bounds().is_empty(), "{mode}, {blocked:?}: select the glyphs");

            s.execute("edit.undo", json!({})).unwrap();
            let undone = &s.active().unwrap().doc;
            assert!(undone.layers == before.layers && undone.selection == before.selection, "{mode}, {blocked:?}: exact undo");
            s.execute("edit.redo", json!({})).unwrap();
            let redone = &s.active().unwrap().doc;
            assert!(redone.layers == after.layers && redone.selection == after.selection, "{mode}, {blocked:?}: exact redo");
        }
    }
}

#[test]
fn painted_glyphs_share_binary_alpha_while_selection_only_keeps_translucency() {
    let rendered = [[0.0, 0.0, 0.0, 0.25], [0.0, 0.0, 0.0, 0.5], [1.0, 0.0, 0.0, 0.75], [0.0, 1.0, 0.0, 1.0]];
    let mut selection_only = rendered;
    assert_eq!(super::glyph_coverage(&mut selection_only, false).collect::<Vec<_>>(), [0.25, 0.5, 0.75, 1.0]);
    assert_eq!(selection_only, rendered);

    let mut painted = rendered;
    assert_eq!(super::glyph_coverage(&mut painted, true).collect::<Vec<_>>(), [0.0, 1.0, 1.0, 1.0]);
    assert_eq!(painted, [[0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]]);
}
