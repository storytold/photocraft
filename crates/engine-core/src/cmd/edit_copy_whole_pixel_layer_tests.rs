//! #29629: Copy without a selection takes a pixel layer whole, so Paste gives a copy of the layer, as in the reference.

use photocraft_color::PixelFormat;
use photocraft_doc::{BlendMode, Effect, Layer, Pattern};
use photocraft_geom::Rect;
use photocraft_raster::Surface;
use serde_json::json;

use crate::Session;

/// A 100 × 80 document: a white Background and the active pixel layer "Blue", blue in 60,30 to 80,50, at 50 %, Multiply.
fn session() -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 80, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({"name": "Blue"})).unwrap();
    s.edit("paint", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        l.surface_mut().unwrap().fill_rect(Rect::new(60, 30, 80, 50), &[0.0, 0.0, 1.0, 1.0]);
        l.opacity = 0.5;
        l.blend = BlendMode::Multiply;
        Ok(())
    })
    .unwrap();
    s
}

fn active(s: &Session) -> &Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn names(s: &Session) -> Vec<&str> {
    s.active().unwrap().doc.layers.iter().map(|l| l.name.as_str()).collect()
}

fn bounds(s: &Session) -> Rect {
    active(s).surface().unwrap().content_bounds()
}

#[test]
fn a_pixel_layer_pastes_as_a_copy_of_the_layer() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Blue", "Blue"]);
    assert_eq!(s.active().unwrap().active_layer, s.active().unwrap().doc.layers.last().map(|l| l.id), "above the active layer");
    assert_eq!((active(&s).opacity, active(&s).blend, bounds(&s)), (0.5, BlendMode::Multiply, Rect::new(60, 30, 80, 50)));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Duplicate Layer"));

    // In another document it is centred on the selection, as copied pixels are.
    s.execute("file.new", json!({"width": 90, "height": 60, "background": "white"})).unwrap();
    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 40, "height": 30})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Blue"]);
    assert_eq!((active(&s).opacity, active(&s).blend), (0.5, BlendMode::Multiply));
    assert_eq!(bounds(&s), Rect::new(10, 5, 30, 25));
}

#[test]
fn a_background_pastes_as_a_normal_layer_of_its_name() {
    let mut s = session();
    let background = s.active().unwrap().doc.layers[0].id;
    s.execute("layer.select", json!({"layer": background.0})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(names(&s), ["Background", "Background", "Blue"]);
    assert_eq!(active(&s).locks, Default::default());
    let doc = &s.active().unwrap().doc;
    assert!(doc.is_background(background) && s.active().unwrap().active_layer != Some(background));
}

/// Paste Into takes the pixels of a layer copied whole, also of a locked one, which would refuse the mask. The
/// clipboard keeps the layer for the next Paste.
#[test]
fn paste_into_takes_the_pixels() {
    let mut s = session();
    s.execute("layer.setProps", json!({"locks": {"all": true}})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteInto", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision, "the clipboard is not written, so the pixels are not marked as copied anew");
    assert_ne!(active(&s).name, "Blue");
    assert_eq!(active(&s).opacity, 1.0);
    assert!(active(&s).mask.is_some());
    assert_eq!(bounds(&s), Rect::new(10, 10, 30, 30));
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Paste Into"));
    s.execute("edit.paste", json!({})).unwrap();
    assert!(active(&s).name == "Blue" && active(&s).locks.all, "the layer with its lock");
}

/// Paste Outside and a Paste Into of pixels copied with a selection leave the clipboard's revision alone too.
#[test]
fn paste_outside_and_plain_pixels_keep_the_clipboard_revision() {
    let mut s = session();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteOutside", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision);

    s.execute("select.rect", json!({"x": 0, "y": 0, "width": 100, "height": 80})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 20, "height": 20})).unwrap();
    let revision = s.clipboard.revision();
    s.execute("edit.pasteSpecial.pasteInto", json!({})).unwrap();
    assert_eq!(s.clipboard.revision(), revision);
}

/// A 2 × 2 tile of one colour, under `id`.
fn tile(id: &str, name: &str, color: [f32; 4]) -> Pattern {
    let mut surface = Surface::new(PixelFormat::RGBA8);
    surface.fill_rect(Rect::new(0, 0, 2, 2), &color);
    Pattern { id: id.into(), ..Pattern::new(name, surface, 2, 2) }
}

fn add_patterns(s: &mut Session, patterns: &[Pattern]) {
    s.edit("add patterns", |doc, _| {
        doc.patterns.extend_from_slice(patterns);
        Ok(())
    })
    .unwrap();
}

/// Gives the active layer a Pattern Overlay that records `id` and `name`, as a loaded file can.
fn overlay(s: &mut Session, pattern: &Pattern, id: &str, name: &str) {
    s.execute("layer.layerStyle.patternOverlay", json!({"pattern": pattern.id})).unwrap();
    s.edit("recorded reference", |doc, active| {
        let Some(Effect::PatternOverlay { id: held, name: named, .. }) = doc.layer_mut(active.unwrap()).unwrap().effects.items.last_mut() else {
            panic!("pattern overlay")
        };
        (*held, *named) = (id.into(), name.into());
        Ok(())
    })
    .unwrap();
}

/// The tile the active layer's Pattern Overlay draws.
fn drawn(s: &Session) -> &Surface {
    let Some(Effect::PatternOverlay { id, name, .. }) = active(s).effects.items.last() else { panic!("pattern overlay") };
    &photocraft_doc::pattern::find(&s.active().unwrap().doc.patterns, id, name).expect("a pattern").surface
}

/// A pasted pixel layer brings only the tile it uses, and draws it also where the other document holds another tile
/// under the same id.
#[test]
fn a_pasted_layer_keeps_its_tile_where_the_id_is_taken() {
    let (green, red) = (tile("shared", "Green", [0.0, 1.0, 0.0, 1.0]), tile("shared", "Red", [1.0, 0.0, 0.0, 1.0]));
    let mut s = session();
    add_patterns(&mut s, &[green.clone(), tile("unused", "Unused", [1.0; 4])]);
    overlay(&mut s, &green, "shared", "Green");
    s.execute("edit.copy", json!({})).unwrap();

    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    add_patterns(&mut s, std::slice::from_ref(&red));
    for _ in 0..2 {
        s.execute("edit.paste", json!({})).unwrap();
        assert_eq!(drawn(&s), &green.surface);
        let held = &s.active().unwrap().doc.patterns;
        assert!(held.len() == 2 && held[0] == red, "the document's own tile and one copy, also on a second paste");
    }

    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.patterns, std::slice::from_ref(&green), "a free id stays; the unused tile stays behind");
}

/// An effect of the other document that finds its tile by name keeps showing it: one whose recorded id is the pasted
/// tile's, and one matched by display name that the pasted tile's stored name would outrank.
#[test]
fn a_paste_leaves_the_tiles_of_other_layers() {
    for (recorded, held, brought) in [("shared", "Mine", "Theirs"), ("gone", "$$$/Patterns/Water=Water", "Water")] {
        let green = tile("shared", brought, [0.0, 1.0, 0.0, 1.0]);
        let mut s = session();
        add_patterns(&mut s, std::slice::from_ref(&green));
        overlay(&mut s, &green, "shared", brought);
        s.execute("edit.copy", json!({})).unwrap();

        let red = tile("own", held, [1.0, 0.0, 0.0, 1.0]);
        s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        add_patterns(&mut s, std::slice::from_ref(&red));
        let name = if held == "Mine" { held } else { brought };
        overlay(&mut s, &red, recorded, name);
        let own = active(&s).id;
        assert_eq!(drawn(&s), &red.surface);

        s.execute("edit.paste", json!({})).unwrap();
        assert_eq!(drawn(&s), &green.surface, "{held}");
        s.execute("layer.select", json!({"layer": own.0})).unwrap();
        assert_eq!(drawn(&s), &red.surface, "{held}");
    }
}

/// A tile of the other document that a recorded Last Document State shows by name keeps showing it: the pasted tile may
/// not take over the id that state records.
#[test]
fn a_paste_leaves_the_tiles_of_the_last_document_state() {
    let green = tile("shared", "Green", [0.0, 1.0, 0.0, 1.0]);
    let mut s = session();
    add_patterns(&mut s, std::slice::from_ref(&green));
    overlay(&mut s, &green, "shared", "Green");
    s.execute("edit.copy", json!({})).unwrap();

    let red = tile("own", "Mine", [1.0, 0.0, 0.0, 1.0]);
    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    add_patterns(&mut s, std::slice::from_ref(&red));
    overlay(&mut s, &red, "shared", "Mine");
    s.edit("record the state, then clear the style", |doc, active| {
        let states = photocraft_doc::comps::capture_states(doc);
        doc.last_document_state = Some(photocraft_doc::LayerComp {
            id: 0,
            name: "Last Document State".into(),
            comment: String::new(),
            apply_visibility: true,
            apply_position: true,
            apply_appearance: true,
            states,
        });
        doc.layer_mut(active.unwrap()).unwrap().effects.items.clear();
        Ok(())
    })
    .unwrap();

    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(drawn(&s), &green.surface);
    let doc = &s.active().unwrap().doc;
    let recorded = doc.last_document_state.as_ref().unwrap().states.iter().filter_map(|st| st.appearance.as_ref()).flat_map(|a| &a.effects.items);
    let shown: Vec<&Surface> = recorded
        .filter_map(|e| match e {
            Effect::PatternOverlay { id, name, .. } => photocraft_doc::pattern::find(&doc.patterns, id, name).map(|p| &p.surface),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [&red.surface], "the saved state still shows the document's own tile");
}

/// Two tiles stored with an empty id are two tiles: each pasted reference keeps the tile it found.
#[test]
fn tiles_without_an_id_keep_their_own_binding() {
    let (green, red) = (tile("a", "Green", [0.0, 1.0, 0.0, 1.0]), tile("b", "Red", [1.0, 0.0, 0.0, 1.0]));
    let mut s = session();
    add_patterns(&mut s, &[green.clone(), red.clone()]);
    overlay(&mut s, &green, "a", "Green");
    s.edit("a second overlay and tiles stored without an id", |doc, active| {
        let l = doc.layer_mut(active.unwrap()).unwrap();
        let mut second = l.effects.items[0].clone();
        if let Effect::PatternOverlay { id, name, .. } = &mut second {
            (*id, *name) = ("b".into(), "Red".into());
        }
        l.effects.items.push(second);
        for e in &mut l.effects.items {
            if let Effect::PatternOverlay { id, .. } = e {
                id.clear();
            }
        }
        doc.patterns.iter_mut().for_each(|p| p.id.clear());
        Ok(())
    })
    .unwrap();
    s.execute("edit.copy", json!({})).unwrap();

    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    s.execute("edit.paste", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert_eq!(doc.patterns.len(), 2, "both tiles come along");
    let shown: Vec<&Surface> = active(&s)
        .effects
        .items
        .iter()
        .filter_map(|e| match e {
            Effect::PatternOverlay { id, name, .. } => photocraft_doc::pattern::find(&doc.patterns, id, name).map(|p| &p.surface),
            _ => None,
        })
        .collect();
    assert_eq!(shown, [&green.surface, &red.surface]);
}

/// The other document's tile is stored without an id and shown by its display name. The pasted tile, stored under
/// exactly that name, does not take its place.
#[test]
fn a_paste_leaves_a_tile_stored_without_an_id() {
    let green = tile("shared", "Water", [0.0, 1.0, 0.0, 1.0]);
    let mut s = session();
    add_patterns(&mut s, std::slice::from_ref(&green));
    overlay(&mut s, &green, "shared", "Water");
    s.execute("edit.copy", json!({})).unwrap();

    let red = tile("own", "$$$/Patterns/Water=Water", [1.0, 0.0, 0.0, 1.0]);
    s.execute("file.new", json!({"width": 90, "height": 60})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    add_patterns(&mut s, std::slice::from_ref(&red));
    overlay(&mut s, &red, "", "Water");
    s.edit("store the tile without an id", |doc, _| {
        doc.patterns.iter_mut().for_each(|p| p.id.clear());
        Ok(())
    })
    .unwrap();
    let own = active(&s).id;
    assert_eq!(drawn(&s), &red.surface);

    s.execute("edit.paste", json!({})).unwrap();
    assert_eq!(drawn(&s), &green.surface);
    s.execute("layer.select", json!({"layer": own.0})).unwrap();
    assert_eq!(drawn(&s), &red.surface);
}
