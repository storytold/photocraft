//! Paste Layer Style keeps the printed size of the effects in a document at another resolution (#30534).

use photocraft_doc::Effect;
use serde_json::json;

use crate::Session;

/// A document at `ppi` with one layer.
fn open(s: &mut Session, ppi: f32) {
    s.execute("file.new", json!({"width": 40, "height": 40})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("Resolution", |doc, _| {
        doc.resolution_dpi = ppi;
        Ok(())
    })
    .unwrap();
}

/// A session with a 3 px stroke, a 5 px bevel 60 % opacity and 40 % fill copied at `ppi`.
fn copied_at(ppi: f32) -> Session {
    let mut s = crate::session();
    open(&mut s, ppi);
    s.execute("layer.layerStyle.stroke", json!({"size": 3, "opacity": 50})).unwrap();
    s.execute("layer.layerStyle.bevelEmboss", json!({"size": 5, "angle": 30})).unwrap();
    s.edit("Opacity", |doc, active| {
        let layer = doc.layer_mut(active.unwrap()).unwrap();
        (layer.opacity, layer.fill_opacity) = (0.6, 0.4);
        Ok(())
    })
    .unwrap();
    s.execute("layer.layerStyle.copyLayerStyle", json!({})).unwrap();
    s
}

/// The stroke and bevel sizes after a paste into the active document.
fn pasted(s: &mut Session) -> (f32, f32) {
    s.execute("layer.layerStyle.pasteLayerStyle", json!({})).unwrap();
    let st = s.active().unwrap();
    let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
    assert_eq!((layer.opacity, layer.fill_opacity), (0.6, 0.4));
    let (mut stroke, mut bevel) = (0.0, 0.0);
    for effect in &layer.effects.items {
        match effect {
            Effect::Stroke(e) => {
                assert_eq!(e.common.opacity, 0.5);
                stroke = e.size;
            }
            Effect::BevelEmboss(e) => {
                assert_eq!(e.angle, 30.0);
                bevel = e.size;
            }
            _ => {}
        }
    }
    (stroke, bevel)
}

#[test]
fn a_pasted_style_scales_with_the_resolution() {
    for (from, to, want) in
        [(72.0, 144.0, (6.0, 10.0)), (72.0, 72.0, (3.0, 5.0)), (71.9956, 72.0, (3.0, 5.0)), (72.0, 300.0, (13.0, 21.0)), (300.0, 150.0, (2.0, 3.0))]
    {
        let mut s = copied_at(from);
        open(&mut s, to);
        assert_eq!(pasted(&mut s), want, "{from} to {to} ppi");
    }
}

#[test]
fn every_paste_scales_from_the_copied_sizes() {
    let mut s = copied_at(72.0);
    open(&mut s, 144.0);
    assert_eq!([pasted(&mut s), pasted(&mut s)], [(6.0, 10.0); 2]);
    open(&mut s, 216.0);
    assert_eq!(pasted(&mut s), (9.0, 15.0));
}

/// A client can write the clipboard and the document directly.
#[test]
fn a_resolution_of_zero_leaves_the_sizes() {
    let mut s = copied_at(0.0);
    open(&mut s, 144.0);
    assert_eq!(pasted(&mut s), (3.0, 5.0));
}
