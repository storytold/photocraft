//! #30864: in a document with artboards, empty margins of at least 1024 px between content and
//! each canvas edge are trimmed in 1024 px steps before any growth of the same change.

use super::*;
use crate::symmetry_cmds::PaintingSymmetry;
use photocraft_doc::{Fill, ShapeLayer, SmartObject, SmartSource, TextLayer};
use photocraft_geom::Rect;
use photocraft_paint::symmetry::{PresetSymmetry, SymmetryMode};

fn new_doc(w: u32, h: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": w, "height": h, "background": "white"})).unwrap();
    s
}

fn size(s: &Session) -> (u32, u32) {
    let d = &s.active().unwrap().doc;
    (d.size.width, d.size.height)
}

fn board(s: &Session, id: LayerId) -> [i32; 4] {
    let r = s.active().unwrap().doc.layer(id).unwrap().artboard().unwrap().rect;
    [r.x0, r.y0, r.x1, r.y1]
}

fn new_board(s: &mut Session, rect: [i32; 4]) -> LayerId {
    LayerId(s.execute("layer.new.artboard", json!({"rect": rect})).unwrap()["layer"].as_u64().unwrap())
}

fn add_pixel_layer(s: &mut Session, name: &str, r: Rect, visible: bool) -> LayerId {
    s.edit("Add Layer", |doc, active| {
        let fmt = doc.pixel_format();
        let mut l = Layer::raster(name, fmt);
        l.visible = visible;
        l.surface_mut().unwrap().fill_rect(r, &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
        let id = doc.insert_above(None, l);
        *active = Some(id);
        Ok(id)
    })
    .unwrap()
}

fn sym_center(s: &Session) -> Option<[f64; 2]> {
    s.active().unwrap().symmetry.as_ref().and_then(PaintingSymmetry::preset).map(|p| p.center)
}

#[test]
fn first_artboard_trims_right_margin_by_1024_ignoring_background() {
    // Table row 1: 2000x600, first artboard at 100..200 -> 976x600 (Background does not hold canvas).
    let mut s = new_doc(2000, 600);
    let b = new_board(&mut s, [100, 100, 100, 200]);
    assert_eq!(size(&s), (976, 600));
    assert_eq!(board(&s, b), [100, 100, 200, 300]);

    // Also when takeBackground adopts the Background into the artboard as Layer 0:
    // Layer 0's pixels still span 0..2000, but inside an artboard they do not hold the canvas.
    let mut s = new_doc(2000, 600);
    let res = s.execute("layer.new.artboard", json!({"rect": [100, 100, 100, 200], "takeBackground": true})).unwrap();
    let b = LayerId(res["layer"].as_u64().unwrap());
    assert_eq!(size(&s), (976, 600));
    assert_eq!(board(&s, b), [100, 100, 200, 300]);
}

#[test]
fn exact_1024_margin_trims_and_1023_margin_stays() {
    // Table row 2: 2000x600, right edge 976 (margin 1024) -> 976; right edge 977 (margin 1023) -> 2000.
    let mut s = new_doc(2000, 600);
    new_board(&mut s, [100, 100, 876, 200]);
    assert_eq!(size(&s), (976, 600), "margin of exactly 1024 px is trimmed");

    let mut s = new_doc(2000, 600);
    new_board(&mut s, [100, 100, 877, 200]);
    assert_eq!(size(&s), (2000, 600), "margin of 1023 px is kept");
}

#[test]
fn left_and_top_trim_shift_artboard_and_one_undo_restores() {
    // Table row 3: 3000x600, only an artboard at 2500..2900 -> 952 wide, artboard at 452..852.
    let mut s = new_doc(3000, 600);
    let steps_before = s.active().unwrap().history.entries().len();
    let b = new_board(&mut s, [2500, 100, 400, 200]);
    assert_eq!(size(&s), (952, 600));
    assert_eq!(board(&s, b), [452, 100, 852, 300]);
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1, "trim adds no history step");
    assert!(s.undo());
    assert_eq!(size(&s), (3000, 600));
    assert!(s.active().unwrap().doc.artboards().is_empty());

    // Symmetric vertical case: 600x3000, artboard at y = 2500..2900 -> 600x952, artboard at y = 452..852.
    let mut s = new_doc(600, 3000);
    let b = new_board(&mut s, [100, 2500, 200, 400]);
    assert_eq!(size(&s), (600, 952));
    assert_eq!(board(&s, b), [100, 452, 300, 852]);
}

#[test]
fn loose_pixel_layer_holds_canvas_and_moving_it_trims_in_one_step() {
    // Table row 4: 3000x600, pixel layer at 1500..1600, artboard at 100..300 -> 1976 wide.
    let mut s = new_doc(3000, 600);
    let loose = add_pixel_layer(&mut s, "Loose", Rect::new(1500, 100, 1600, 200), true);
    new_board(&mut s, [100, 100, 200, 200]);
    assert_eq!(size(&s), (1976, 600));

    // Moving the loose pixel layer inward leaves >= 1024 px on the right and trims in the Move step.
    let steps_before = s.active().unwrap().history.entries().len();
    s.execute("layer.translate", json!({"layer": loose.0, "dx": -1100, "dy": 0})).unwrap();
    assert_eq!(size(&s), (952, 600));
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);

    assert!(s.undo());
    assert_eq!(size(&s), (1976, 600));
    let r = s.active().unwrap().doc.layer(loose).unwrap().surface().unwrap().content_bounds();
    assert_eq!((r.x0, r.x1), (1500, 1600));
}

#[test]
fn trim_runs_before_growth_in_the_same_change() {
    // Table row 5: 800x1400, artboard with right edge 801 -> first loses 1024 px height (800x376),
    // then grows in width by 800 -> 1600x376.
    let mut s = new_doc(800, 1400);
    let b = new_board(&mut s, [100, 100, 701, 200]);
    assert_eq!(size(&s), (1600, 376));
    assert_eq!(board(&s, b), [100, 100, 801, 300]);
}

#[test]
fn deleting_artboard_trims_canvas_in_one_step_single_and_multi() {
    // Table row 6: 3200x600 with board at 400..600 and board reaching 3000; deleting the far board -> 1152.
    let mut s = new_doc(3200, 600);
    let keep = new_board(&mut s, [400, 100, 200, 200]);
    // Put a second board reaching 3000 directly so the canvas is 3200 wide.
    let far = s
        .edit("Setup far board", |doc, _| {
            doc.size = Size::new(3200, 600);
            let mut g = Layer::group("Artboard 2", vec![]);
            set_artboard(&mut g, Artboard { rect: Rect::new(2800, 100, 3000, 300), background: ArtboardBackground::White, preset: String::new() });
            Ok(doc.insert_above(None, g))
        })
        .unwrap();
    assert_eq!(size(&s), (3200, 600));

    let steps_before = s.active().unwrap().history.entries().len();
    s.execute("layer.delete", json!({"layer": far.0})).unwrap();
    assert_eq!(size(&s), (1152, 600));
    assert_eq!(board(&s, keep), [400, 100, 600, 300]);
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);

    assert!(s.undo());
    assert_eq!(size(&s), (3200, 600));
    assert!(s.active().unwrap().doc.layer(far).is_some());

    // Multi-delete (`delete_selected`): select the far board and an extra empty layer and delete both.
    let extra = s.edit("Add Empty", |doc, _| Ok(doc.insert_above(None, Layer::raster("Empty", doc.pixel_format())))).unwrap();
    s.execute("layer.select", json!({"layers": [far.0, extra.0]})).unwrap();
    let steps_before = s.active().unwrap().history.entries().len();
    s.execute("layer.delete", json!({})).unwrap();
    assert_eq!(size(&s), (1152, 600));
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);

    assert!(s.undo());
    assert_eq!(size(&s), (3200, 600));
    assert!(s.active().unwrap().doc.layer(far).is_some());
}

#[test]
fn canvas_size_trims_empty_margin_in_one_step() {
    // Table row 7: Canvas Size set to 3000 by hand, artboard at 400..600 -> 952.
    let mut s = new_doc(800, 600);
    let b = new_board(&mut s, [400, 100, 200, 200]);
    assert_eq!(size(&s), (800, 600));

    let steps_before = s.active().unwrap().history.entries().len();
    let reply = s.execute("image.canvasSize", json!({"width": 3000, "height": 600, "anchor": "topLeft"})).unwrap();
    assert_eq!(size(&s), (952, 600));
    assert_eq!(board(&s, b), [400, 100, 600, 300]);
    assert_eq!(reply["width"], 952);
    assert_eq!(reply["height"], 600);
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);

    assert!(s.undo());
    assert_eq!(size(&s), (800, 600));
    assert_eq!(board(&s, b), [400, 100, 600, 300]);
}

#[test]
fn editing_and_moving_artboard_trims_canvas_in_one_step() {
    // Narrowing an artboard via `layer.artboard.set` trims in 1024 px steps.
    let mut s = new_doc(800, 600);
    let b = new_board(&mut s, [0, 0, 3200, 400]);
    assert_eq!(size(&s), (3200, 600));

    let steps_before = s.active().unwrap().history.entries().len();
    s.execute("layer.artboard.set", json!({"layer": b.0, "width": 801})).unwrap();
    // 3200 - 801 = 2399 -> trims 2048 -> 1152.
    assert_eq!(size(&s), (1152, 600));
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);
    assert!(s.undo());
    assert_eq!(size(&s), (3200, 600));

    // Moving an artboard left via `layer.translate` trims the right margin in one step.
    let mut s = new_doc(3000, 600);
    let b = new_board(&mut s, [0, 0, 3000, 400]);
    // Put the board at 2500..2900 on a 3000 wide canvas, then move it left to 100..500.
    s.edit("Position board", |doc, _| {
        doc.layer_mut(b).unwrap().artboard_mut().unwrap().rect = Rect::new(2500, 0, 2900, 400);
        Ok(())
    })
    .unwrap();
    let steps_before = s.active().unwrap().history.entries().len();
    s.execute("layer.translate", json!({"layer": b.0, "dx": -2400, "dy": 0})).unwrap();
    // Right margin 3000 - 500 = 2500 -> trims 2048 -> 952, board at 100..500.
    assert_eq!(size(&s), (952, 600));
    assert_eq!(board(&s, b), [100, 0, 500, 400]);
    assert_eq!(s.active().unwrap().history.entries().len(), steps_before + 1);
    assert!(s.undo());
    assert_eq!(size(&s), (3000, 600));
    assert_eq!(board(&s, b), [2500, 0, 2900, 400]);
}

#[test]
fn overhanging_pixels_inside_artboard_do_not_hold_canvas() {
    let mut s = new_doc(3000, 600);
    let b = new_board(&mut s, [100, 100, 200, 200]);
    // Reset canvas to 3000 and add a child pixel layer inside the artboard reaching x = 2600.
    s.edit("Add overhanging child", |doc, _| {
        doc.size = Size::new(3000, 600);
        let fmt = doc.pixel_format();
        let mut child = Layer::raster("Overhang", fmt);
        child.surface_mut().unwrap().fill_rect(Rect::new(2400, 100, 2600, 200), &photocraft_raster::from_rgba(&fmt, [0.0, 1.0, 0.0, 1.0]));
        doc.layer_mut(b).unwrap().children_mut().unwrap().push(child);
        Ok(())
    })
    .unwrap();

    // Trigger an artboard edit: overhanging child pixels inside the board must NOT hold the canvas.
    s.execute("layer.artboard.set", json!({"layer": b.0, "height": 250})).unwrap();
    assert_eq!(size(&s), (952, 600), "only the artboard rect (100..300) holds the canvas");
}

#[test]
fn documents_without_artboards_never_shrink() {
    let mut s = new_doc(3000, 600);
    let l = add_pixel_layer(&mut s, "Spot", Rect::new(100, 100, 200, 200), true);
    let extra = add_pixel_layer(&mut s, "Extra", Rect::new(200, 100, 300, 200), true);
    s.execute("layer.translate", json!({"layer": l.0, "dx": 10, "dy": 0})).unwrap();
    assert_eq!(size(&s), (3000, 600));
    s.execute("layer.delete", json!({"layer": extra.0})).unwrap();
    assert_eq!(size(&s), (3000, 600));
    s.execute("image.canvasSize", json!({"width": 3500, "height": 600, "anchor": "topLeft"})).unwrap();
    assert_eq!(size(&s), (3500, 600));

    // Deleting the last artboard leaves a document without artboards, so no trim runs.
    let mut s = new_doc(3000, 600);
    let b = new_board(&mut s, [100, 100, 200, 200]);
    s.edit("Widen canvas", |doc, _| {
        doc.size = Size::new(3000, 600);
        Ok(())
    })
    .unwrap();
    s.execute("layer.delete", json!({"layer": b.0})).unwrap();
    assert!(s.active().unwrap().doc.artboards().is_empty());
    assert_eq!(size(&s), (3000, 600));
}

#[test]
fn loose_hidden_type_shape_and_smart_object_layers_hold_canvas() {
    // 1. Hidden loose pixel layer at 1500..1600 holds canvas at 1976.
    let mut s = new_doc(3000, 600);
    add_pixel_layer(&mut s, "Hidden", Rect::new(1500, 100, 1600, 200), false);
    new_board(&mut s, [100, 100, 200, 200]);
    assert_eq!(size(&s), (1976, 600), "hidden loose pixel layer holds canvas");

    // 2. Loose shape layer at 1500..1600 holds canvas at 1976.
    let mut s = new_doc(3000, 600);
    s.edit("Add Shape", |doc, _| {
        let path = photocraft_vector::shapes::rect(1500.0, 100.0, 100.0, 100.0);
        let mut shape = ShapeLayer { path, fill: Some(Fill::Solid(Color::rgba(1.0, 0.0, 0.0, 1.0))), ..Default::default() };
        crate::vector_cmds::refresh_shape(doc, &mut shape);
        doc.insert_above(None, Layer::new("Shape 1", LayerContent::Shape(shape)));
        Ok(())
    })
    .unwrap();
    new_board(&mut s, [100, 100, 200, 200]);
    assert_eq!(size(&s), (1976, 600), "loose shape layer holds canvas");

    // 3. Loose type layer at 1500..1600 holds canvas at 1976.
    let mut s = new_doc(3000, 600);
    s.edit("Add Type", |doc, _| {
        let fmt = doc.pixel_format();
        let mut cache = Surface::new(fmt);
        cache.fill_rect(Rect::new(1500, 100, 1600, 200), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 0.0, 1.0]));
        let text = TextLayer { text: "Hi".into(), cache: Some(cache), ..Default::default() };
        doc.insert_above(None, Layer::new("Hi", LayerContent::Text(text)));
        Ok(())
    })
    .unwrap();
    new_board(&mut s, [100, 100, 200, 200]);
    assert_eq!(size(&s), (1976, 600), "loose type layer holds canvas");

    // 4. Loose smart object at 1500..1600 holds canvas at 1976.
    let mut s = new_doc(3000, 600);
    s.edit("Add Smart", |doc, _| {
        let fmt = doc.pixel_format();
        let mut cache = Surface::new(fmt);
        cache.fill_rect(Rect::new(1500, 100, 1600, 200), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
        let smart = SmartObject::new(SmartSource::Embedded { file_name: "embed.png".into(), bytes: Vec::new().into() }, Affine::IDENTITY, Some(cache));
        doc.insert_above(None, Layer::new("Smart 1", LayerContent::Smart(smart)));
        Ok(())
    })
    .unwrap();
    new_board(&mut s, [100, 100, 200, 200]);
    assert_eq!(size(&s), (1976, 600), "loose smart object holds canvas");
}

#[test]
fn color_samplers_and_symmetry_follow_left_and_top_trim_and_undo() {
    // 1. New artboard trims 2048 from left and 2048 from top.
    let mut s = new_doc(3000, 3000);
    {
        let st = s.active_mut().unwrap();
        st.color_samplers.push([2600.5, 2600.5]); // on the artboard -> kept and shifted
        st.color_samplers.push([100.5, 100.5]); // in the trimmed margin -> dropped
        st.symmetry = Some(PaintingSymmetry::Preset(PresetSymmetry::new(SymmetryMode::Vertical, [2700.0, 2700.0], 0.0).unwrap(), None));
    }
    let b = new_board(&mut s, [2500, 2500, 400, 400]);
    assert_eq!(size(&s), (952, 952));
    assert_eq!(board(&s, b), [452, 452, 852, 852]);
    assert_eq!(s.active().unwrap().color_samplers, vec![[552.5, 552.5]], "sampler on content followed the left/top trim");
    assert_eq!(sym_center(&s), Some([652.0, 652.0]), "painting symmetry followed the left/top trim");

    assert!(s.undo());
    assert_eq!(size(&s), (3000, 3000));
    assert_eq!(s.active().unwrap().color_samplers, vec![[2600.5, 2600.5], [100.5, 100.5]], "undo restores both samplers");
    assert_eq!(sym_center(&s), Some([2700.0, 2700.0]), "undo restores painting symmetry");

    assert!(s.redo());
    assert_eq!(size(&s), (952, 952));
    assert_eq!(s.active().unwrap().color_samplers, vec![[552.5, 552.5]], "redo reapplies sampler shift");
    assert_eq!(sym_center(&s), Some([652.0, 652.0]), "redo reapplies symmetry shift");

    // 2. Canvas Size with center anchor: shifts +1000 then trims -1024 on left (net -24).
    let mut s = new_doc(1000, 600);
    let b = new_board(&mut s, [400, 100, 200, 200]);
    {
        let st = s.active_mut().unwrap();
        st.color_samplers.push([500.5, 200.5]);
        st.symmetry = Some(PaintingSymmetry::Preset(PresetSymmetry::new(SymmetryMode::Vertical, [500.0, 200.0], 0.0).unwrap(), None));
    }
    let reply = s.execute("image.canvasSize", json!({"width": 3000, "height": 600, "anchor": "center"})).unwrap();
    // Center shift dx = +1000 puts board at 1400..1600; left & right each trim 1024 -> width 952, board at 376..576.
    assert_eq!(size(&s), (952, 600));
    assert_eq!(board(&s, b), [376, 100, 576, 300]);
    assert_eq!(reply["offset"], json!([-24, 0]));
    assert_eq!(s.active().unwrap().color_samplers, vec![[476.5, 200.5]], "sampler followed canvasSize + trim");
    assert_eq!(sym_center(&s), Some([476.0, 200.0]), "symmetry followed canvasSize + trim");

    assert!(s.undo());
    assert_eq!(size(&s), (1000, 600));
    assert_eq!(board(&s, b), [400, 100, 600, 300]);
    assert_eq!(s.active().unwrap().color_samplers, vec![[500.5, 200.5]]);
    assert_eq!(sym_center(&s), Some([500.0, 200.0]));
}
