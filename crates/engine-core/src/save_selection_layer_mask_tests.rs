//! #31817: Save Selection saves the selection as the active layer's mask (`"channel": "mask"`): a layer without a
//! mask gets a linked one, a mask it has is replaced or combined with the selection.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::{Adjustment, Group, Layer, LayerContent, LayerId, LayerMask, ShapeLayer, SmartObject, SmartSource, TextLayer};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::Surface;
use serde_json::{Value, json};

use crate::Session;

const SAVE: &str = "select.saveSelection";

/// The measured stripes of #31815, and the selection that is their opposite.
const STRIPES: [u8; 5] = [0, 64, 128, 191, 249];
const INVERTED: [u8; 5] = [255, 191, 127, 64, 6];

/// A 5×4 mask surface with these strengths, one column each.
fn columns(strengths: [u8; 5]) -> Surface {
    let mut surface = Surface::new(PixelFormat::GRAY8);
    for (x, v) in (0..).zip(strengths) {
        surface.fill_rect(Rect::new(x, 0, x + 1, 4), &[f32::from(v) / 255.0]);
    }
    surface
}

fn select(s: &mut Session, selection: Surface) {
    s.edit("select", |doc, _| {
        doc.selection = Some(selection);
        Ok(())
    })
    .unwrap();
}

/// A `width`×`height` document at `depth` bits with a Background, and above it `layer`, which is the active one.
fn with_layer(width: u32, height: u32, depth: u32, layer: Layer) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "depth": depth})).unwrap();
    let id = layer.id;
    s.edit("layer", |doc, active| {
        doc.layers.push(layer);
        *active = Some(id);
        Ok(())
    })
    .unwrap();
    assert_eq!(s.active().unwrap().active_layer, Some(id));
    (s, id)
}

fn pixels() -> Layer {
    Layer::new("Layer 1", LayerContent::Raster(Surface::new(PixelFormat::RGBA8)))
}

fn mask_of(s: &Session, id: LayerId) -> Option<&LayerMask> {
    s.active().unwrap().doc.layer(id).unwrap().mask.as_ref()
}

/// Row 2 of the mask as 8-bit strengths.
fn row(s: &Session, id: LayerId) -> [u8; 5] {
    let mask = mask_of(s, id).expect("a mask");
    std::array::from_fn(|x| (mask.surface.pixel(x as i32, 2)[0] * 255.0).round() as u8)
}

fn near(got: [u8; 5], want: [u8; 5], what: &str) {
    assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{what}: {got:?}, not {want:?}");
}

#[test]
fn saving_to_a_layer_without_a_mask_adds_a_linked_mask_equal_to_the_selection() {
    for (depth, sample) in [(8, SampleType::U8), (16, SampleType::U16), (32, SampleType::F32)] {
        let (mut s, id) = with_layer(5, 4, depth, pixels());
        select(&mut s, columns(STRIPES));
        let view = s.active().unwrap().channel_view.clone();
        let targeted = s.tools.mask_targeted;
        let reply = s.execute(SAVE, json!({"channel": "mask"})).unwrap();
        assert_eq!(reply, json!({"channel": "mask", "layer": id.0, "name": "Layer 1 Mask", "document": 0}), "{depth} bit");
        let mask = mask_of(&s, id).expect("a mask");
        assert!(mask.linked && mask.enabled, "{depth} bit: linked and on");
        assert_eq!((mask.density, mask.feather), (1.0, 0.0), "{depth} bit");
        assert_eq!(mask.surface.format(), PixelFormat::new(ColorMode::Grayscale, sample, false), "{depth} bit: in the document's depth");
        near(row(&s, id), STRIPES, &format!("{depth} bit"));
        assert_eq!(mask.surface.pixel(40, 40)[0], 0.0, "{depth} bit: black outside the selection");
        let st = s.active().unwrap();
        assert_eq!(st.doc.selection.as_ref().map(|sel| sel.pixel(2, 2)[0]), Some(128.0 / 255.0), "{depth} bit: the selection stays");
        assert_eq!(st.active_layer, Some(id), "{depth} bit");
        assert_eq!(st.channel_view, view, "{depth} bit: what is targeted stays");
        assert_eq!(s.tools.mask_targeted, targeted, "{depth} bit: the content stays the target");
        assert!(st.doc.channels.is_empty(), "{depth} bit: no alpha channel");
    }
}

/// Without a mask there is nothing to combine with: every operation adds the mask.
#[test]
fn without_a_mask_every_operation_adds_it() {
    for operation in ["new", "replace", "add", "subtract", "intersect"] {
        let (mut s, id) = with_layer(5, 4, 8, pixels());
        select(&mut s, columns(STRIPES));
        s.execute(SAVE, json!({"channel": "mask", "operation": operation})).unwrap();
        assert_eq!(row(&s, id), STRIPES, "{operation}");
    }
}

#[test]
fn a_fully_locked_layer_takes_the_mask() {
    let mut layer = pixels();
    layer.locks.all = true;
    let (mut s, id) = with_layer(5, 4, 8, layer);
    select(&mut s, columns(STRIPES));
    s.execute(SAVE, json!({"channel": "mask"})).unwrap();
    assert_eq!(row(&s, id), STRIPES);
}

#[test]
fn every_layer_kind_takes_the_mask() {
    let group = Group { children: vec![pixels()], expanded: true, artboard: None, frame_stroke: None };
    let smart = SmartObject::new(SmartSource::Linked { path: "photo.psd".into() }, Affine::IDENTITY, None);
    let hidden = Layer { visible: false, ..pixels() };
    for layer in [
        Layer::new("Type", LayerContent::Text(TextLayer::default())),
        Layer::new("Shape", LayerContent::Shape(ShapeLayer::default())),
        Layer::new("Invert", LayerContent::Adjustment(Adjustment::Invert)),
        Layer::new("Group", LayerContent::Group(group)),
        Layer::new("Smart", LayerContent::Smart(smart)),
        hidden,
    ] {
        let kind = format!("{} ({})", layer.name, layer.content.kind_name());
        let (mut s, id) = with_layer(5, 4, 8, layer);
        select(&mut s, columns(STRIPES));
        s.execute(SAVE, json!({"channel": "mask"})).unwrap_or_else(|e| panic!("{kind}: {e}"));
        assert_eq!(row(&s, id), STRIPES, "{kind}");
        assert!(mask_of(&s, id).unwrap().linked, "{kind}");
    }
}

/// The measured example: a mask replaced with a selection of (0,0)-(200,150) has exactly those bounds.
#[test]
fn replace_gives_a_mask_with_exactly_the_selections_bounds() {
    for operation in ["replace", "new"] {
        let mut layer = pixels();
        let mut old = Surface::with_default(PixelFormat::GRAY8, &[1.0]);
        old.fill_rect(Rect::new(250, 200, 400, 300), &[0.0]);
        layer.mask = Some(LayerMask { linked: false, enabled: false, density: 0.5, feather: 3.0, surface: old });
        let (mut s, id) = with_layer(400, 300, 8, layer);
        let mut selection = Surface::new(PixelFormat::GRAY8);
        selection.fill_rect(Rect::new(0, 0, 200, 150), &[1.0]);
        select(&mut s, selection);
        s.execute(SAVE, json!({"channel": "mask", "operation": operation})).unwrap();
        let mask = mask_of(&s, id).unwrap();
        assert_eq!(mask.surface.content_bounds(), Rect::new(0, 0, 200, 150), "{operation}");
        assert_eq!((mask.surface.pixel(199, 149)[0], mask.surface.pixel(200, 149)[0], mask.surface.pixel(300, 250)[0]), (1.0, 0.0, 0.0), "{operation}");
        assert_eq!((mask.linked, mask.enabled, mask.density, mask.feather), (false, false, 0.5, 3.0), "{operation}: the mask's settings stay");
    }
}

/// The stripes and results measured for a channel in #31815: a mask combines the same way.
#[test]
fn add_subtract_and_intersect_combine_like_load_selection() {
    for (operation, same, opposite) in [
        ("replace", STRIPES, INVERTED),
        ("add", [0, 112, 192, 239, 255], [255, 207, 191, 207, 249]),
        ("subtract", [0, 48, 64, 48, 6], [0, 16, 64, 143, 243]),
        ("intersect", [0, 16, 64, 143, 243], [0, 48, 64, 48, 6]),
    ] {
        for (selection, want) in [(STRIPES, same), (INVERTED, opposite)] {
            let mut layer = pixels();
            layer.mask = Some(LayerMask { surface: columns(STRIPES), ..LayerMask::reveal_all() });
            let (mut s, id) = with_layer(5, 4, 8, layer);
            select(&mut s, columns(selection));
            s.execute(SAVE, json!({"channel": "mask", "operation": operation})).unwrap();
            near(row(&s, id), want, &format!("{operation} {selection:?}"));
            assert!(s.active().unwrap().doc.selection.is_some(), "{operation}: the selection stays");
        }
    }
}

/// A mask that reveals what it does not hold, as Reveal All makes it, is combined over the canvas and stays white beyond it.
#[test]
fn a_reveal_all_mask_combines_over_the_canvas_only() {
    let mut layer = pixels();
    layer.mask = Some(LayerMask::reveal_all());
    let (mut s, id) = with_layer(5, 4, 8, layer);
    select(&mut s, columns(STRIPES));
    s.execute(SAVE, json!({"channel": "mask", "operation": "intersect"})).unwrap();
    near(row(&s, id), STRIPES, "intersect with white");
    assert_eq!(mask_of(&s, id).unwrap().surface.pixel(40, 40)[0], 1.0, "beyond the canvas");
}

#[test]
fn the_command_adds_one_save_selection_step_undone_in_one() {
    for existing in [None, Some(LayerMask { surface: columns(INVERTED), ..LayerMask::reveal_all() })] {
        for operation in ["new", "replace", "add"] {
            let mut layer = pixels();
            layer.mask = existing.clone();
            let (mut s, id) = with_layer(5, 4, 8, layer);
            select(&mut s, columns(STRIPES));
            let steps = s.active().unwrap().history.past_len();
            s.execute(SAVE, json!({"channel": "mask", "operation": operation})).unwrap();
            let history = &s.active().unwrap().history;
            assert_eq!(history.past_len(), steps + 1, "{operation}: one step");
            assert_eq!(history.entries().last().map(String::as_str), Some("Save Selection"), "{operation}");
            s.execute("edit.undo", json!({})).unwrap();
            assert_eq!(mask_of(&s, id), existing.as_ref(), "{operation}: one undo brings the layer back");
            assert_eq!(s.active().unwrap().history.past_len(), steps, "{operation}");
        }
    }
}

/// The Background and no layer at all are refused, and so are the cases the reference was not measured for (an
/// artboard, a layer with a vector mask) and another document's mask. Nothing changes.
#[test]
fn the_background_or_no_layer_is_refused_and_nothing_changes() {
    let refused = |s: &mut Session, params: Value, what: &str| {
        let before = (s.documents().iter().map(|st| st.doc.clone()).collect::<Vec<_>>(), s.active().unwrap().history.past_len(), s.active_index());
        let reply = s.execute(SAVE, params);
        assert!(reply.is_err(), "{what}: {reply:?}");
        let after = (s.documents().iter().map(|st| st.doc.clone()).collect::<Vec<_>>(), s.active().unwrap().history.past_len(), s.active_index());
        assert!(before == after, "{what}: nothing changes");
    };
    // The Background.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 5, "height": 4})).unwrap();
    let background = s.active().unwrap().doc.layers[0].id;
    assert!(s.active().unwrap().doc.is_background(background));
    select(&mut s, columns(STRIPES));
    refused(&mut s, json!({"channel": "mask"}), "the Background");
    refused(&mut s, json!({"channel": "layerMask", "operation": "add"}), "the Background, by the other spelling");
    // No active layer.
    s.edit("no layer", |_, active| {
        *active = None;
        Ok(())
    })
    .unwrap();
    refused(&mut s, json!({"channel": "mask"}), "no active layer");
    // An artboard.
    let board = photocraft_doc::Artboard { rect: Rect::new(0, 0, 5, 4), background: Default::default(), preset: String::new() };
    let group = Group { children: vec![pixels()], expanded: true, artboard: Some(board), frame_stroke: None };
    let (mut s, _) = with_layer(5, 4, 8, Layer::new("Artboard 1", LayerContent::Group(group)));
    select(&mut s, columns(STRIPES));
    refused(&mut s, json!({"channel": "mask"}), "an artboard");
    // A layer with a vector mask.
    let mut layer = pixels();
    layer.vector_mask = Some(photocraft_doc::VectorMask::new(Default::default()));
    let (mut s, _) = with_layer(5, 4, 8, layer);
    select(&mut s, columns(STRIPES));
    refused(&mut s, json!({"channel": "mask"}), "a layer with a vector mask");
    // Another document as the destination has no mask entry.
    let (mut s, _) = with_layer(5, 4, 8, pixels());
    s.execute("file.new", json!({"width": 5, "height": 4, "background": "transparent"})).unwrap();
    select(&mut s, columns(STRIPES));
    refused(&mut s, json!({"channel": "mask", "document": 0}), "another document");
    // An operation that is none is refused before the mask is looked at.
    refused(&mut s, json!({"channel": "mask", "operation": "bogus"}), "an unknown operation");
}

/// An alpha channel named `mask` is still reached by its name selector, and is not the layer's mask.
#[test]
fn an_alpha_channel_named_mask_is_still_its_own_destination() {
    let (mut s, id) = with_layer(5, 4, 8, pixels());
    select(&mut s, columns(STRIPES));
    s.execute(SAVE, json!({"name": "mask"})).unwrap();
    select(&mut s, columns(INVERTED));
    s.execute(SAVE, json!({"channel": {"name": "mask"}, "operation": "replace"})).unwrap();
    let st = s.active().unwrap();
    assert_eq!(st.doc.channels.len(), 1);
    assert_eq!((st.doc.channels[0].surface.pixel(0, 2)[0] * 255.0).round(), 255.0);
    assert!(mask_of(&s, id).is_none(), "the layer got no mask");
}
