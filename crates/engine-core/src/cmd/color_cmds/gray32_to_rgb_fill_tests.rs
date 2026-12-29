//! #29778: a Grayscale document widened to 32 bits keeps the colours of its fill and type layers
//! in the gray it had before (`Document::gray_before_linear`). Converting it to RGB reads them
//! in that gray, as it does without the step through 32 bits, not as linear light.

use photocraft_doc::LayerId;

use super::*;

/// Within rounding: a 32-bit conversion stores the colour as a float, the 8- and 16-bit ones as well.
const TOLERANCE: f32 = 1.0 / 255.0;

fn id(r: &Value) -> LayerId {
    LayerId(r["layer"].as_u64().unwrap())
}

/// A Grayscale document of `depth` bits (the default Dot Gain 20 % gray) with a solid fill layer
/// and a type layer, both `#808080`.
fn gray_with_fill_and_text(depth: u32) -> (Session, LayerId, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 40, "height": 20, "depth": depth, "mode": "grayscale"})).unwrap();
    let fill = id(&s.execute("layer.newFillLayer.solidColor", json!({"color": "#808080"})).unwrap());
    let text = id(&s.execute("type.create", json!({"text": "H", "size": 12, "x": 2, "y": 15, "color": "#808080"})).unwrap());
    (s, fill, text)
}

fn fill_colour(doc: &Document, id: LayerId) -> [f32; 3] {
    match &doc.layer(id).unwrap().content {
        LayerContent::Fill(Fill::Solid(c)) => {
            assert_eq!(c.mode, ColorMode::Rgb, "{c:?}");
            [c.c[0], c.c[1], c.c[2]]
        }
        other => panic!("not a solid fill: {other:?}"),
    }
}

/// The type layer's stored colour after an edit that types a character and removes it again.
fn text_colour_after_edit(s: &mut Session, id: LayerId) -> [f32; 3] {
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 1, "end": 1, "text": "I"}})).unwrap();
    s.execute("type.edit", json!({"layer": id.0, "replace": {"start": 1, "end": 2, "text": ""}})).unwrap();
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("a type layer") };
    let c = t.runs[0].style.color;
    assert_eq!(c.mode, ColorMode::Rgb, "{c:?}");
    [c.c[0], c.c[1], c.c[2]]
}

/// Fill and text colours after `steps` and Image › Mode › RGB Color.
fn converted(depth: u32, steps: &[&str]) -> ([f32; 3], [f32; 3]) {
    let (mut s, fill, text) = gray_with_fill_and_text(depth);
    for step in steps {
        s.execute(step, json!({})).unwrap();
    }
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Rgb);
    let f = fill_colour(&s.active().unwrap().doc, fill);
    (f, text_colour_after_edit(&mut s, text))
}

fn close(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= TOLERANCE)
}

/// The colours the 8- and 16-bit conversions give today (Dot Gain 20 % gray 128 in sRGB): kept
/// as they are, and the reference the widened document is held to.
#[test]
fn eight_and_sixteen_bit_gray_fill_and_text_convert_to_rgb_as_before() {
    for depth in [8, 16] {
        let (fill, text) = converted(depth, &[]);
        for c in [fill, text] {
            assert!(close(c, [0.587; 3]), "{depth}-bit: {c:?}");
        }
    }
}

/// The issue's case: 8 bits > RGB and 8 bits > 32 bits > RGB give the same fill and text colours
/// (0.737 before the fix). 16 bits widen the same way. The document is untagged, as a new one is.
#[test]
fn a_widened_32_bit_gray_document_keeps_its_fill_and_text_colours_in_rgb() {
    for depth in [8, 16] {
        let (want_fill, want_text) = converted(depth, &[]);
        let (fill, text) = converted(depth, &["image.mode.bits32"]);
        assert!(close(fill, want_fill), "{depth}-bit widened: fill {fill:?}, without widening {want_fill:?}");
        assert!(close(text, want_text), "{depth}-bit widened: text {text:?}, without widening {want_text:?}");
    }
}

/// A document tagged with a gray profile of its own (Gray Gamma 2.2) converts its colours from that
/// profile after widening, as without it.
#[test]
fn a_widened_tagged_gray_document_keeps_its_fill_and_text_colours_in_rgb() {
    let run = |widen: bool| {
        let (mut s, fill, text) = gray_with_fill_and_text(8);
        s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
        if widen {
            s.execute("image.mode.bits32", json!({})).unwrap();
        }
        s.execute("image.mode.rgb", json!({})).unwrap();
        let f = fill_colour(&s.active().unwrap().doc, fill);
        (f, text_colour_after_edit(&mut s, text))
    };
    let (want_fill, want_text) = run(false);
    let (fill, text) = run(true);
    assert!(close(fill, want_fill), "widened: fill {fill:?}, without widening {want_fill:?}");
    assert!(close(text, want_text), "widened: text {text:?}, without widening {want_text:?}");
}

/// Going back to 8 bits afterwards keeps the colour.
#[test]
fn narrowing_the_rgb_document_afterwards_keeps_the_fill_colour() {
    let (mut s, fill, _) = gray_with_fill_and_text(8);
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("image.mode.rgb", json!({})).unwrap();
    s.execute("image.mode.bits8", json!({})).unwrap();
    let got = fill_colour(&s.active().unwrap().doc, fill);
    assert!(close(got, [0.587; 3]), "{got:?}");
}

/// A fill layer copied from a widened Grayscale document into an 8-bit RGB document takes the
/// same colour as one copied from the 8-bit Grayscale document.
#[test]
fn a_fill_copied_from_a_widened_gray_document_into_rgb_keeps_its_colour() {
    let copy = |widen: bool| {
        let (mut s, fill, text) = gray_with_fill_and_text(8);
        if widen {
            s.execute("image.mode.bits32", json!({})).unwrap();
        }
        s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
        s.set_active(0);
        let r = s.execute("layer.copyToDocument", json!({"document": 1, "layers": [fill.0, text.0]})).unwrap();
        let ids: Vec<LayerId> = r["layers"].as_array().unwrap().iter().map(|v| LayerId(v.as_u64().unwrap())).collect();
        s.set_active(1);
        let f = fill_colour(&s.active().unwrap().doc, ids[0]);
        (f, text_colour_after_edit(&mut s, ids[1]))
    };
    let (want_fill, want_text) = copy(false);
    assert!(close(want_fill, [0.587; 3]) && close(want_text, [0.587; 3]), "8-bit copy: {want_fill:?} {want_text:?}");
    let (fill, text) = copy(true);
    assert!(close(fill, want_fill), "widened copy: fill {fill:?}, 8-bit copy {want_fill:?}");
    assert!(close(text, want_text), "widened copy: text {text:?}, 8-bit copy {want_text:?}");
}

/// The solid fill layer of the active document, whatever id the copy took.
fn only_fill_colour(s: &Session) -> [f32; 3] {
    let doc = &s.active().unwrap().doc;
    let id = doc.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(_))).unwrap().id;
    fill_colour(doc, id)
}

/// Duplicate Layer into a new document carries the record, so the copy converts like the source.
#[test]
fn a_fill_duplicated_to_a_new_document_from_a_widened_gray_document_keeps_its_colour() {
    let (mut s, fill, _) = gray_with_fill_and_text(8);
    s.execute("image.mode.bits32", json!({})).unwrap();
    s.execute("layer.duplicate", json!({"layer": fill.0, "document": "new"})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Grayscale);
    s.execute("image.mode.rgb", json!({})).unwrap();
    let got = only_fill_colour(&s);
    assert!(close(got, [0.587; 3]), "{got:?}");
}

/// An RGB fill copied into a Grayscale document: the colour lands in the gray the document holds
/// its colours in, so converting to RGB afterwards gives what the 8-bit document gives.
#[test]
fn an_rgb_fill_copied_into_a_widened_gray_document_keeps_its_colour_in_rgb() {
    // `widen`: the destination is widened; `widen_src`: so is the RGB document the fill comes from,
    // whose colours stay encoded at every depth.
    let run = |widen: bool, widen_src: bool, profile: Option<&str>| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8, "mode": "grayscale"})).unwrap();
        if let Some(p) = profile {
            s.execute("edit.assignProfile", json!({"profile": p})).unwrap();
        }
        if widen {
            s.execute("image.mode.bits32", json!({})).unwrap();
        }
        s.execute("file.new", json!({"width": 40, "height": 20})).unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#c86432"})).unwrap();
        if widen_src {
            s.execute("image.mode.bits32", json!({})).unwrap();
        }
        let fill = s.active().unwrap().doc.layers.iter().find(|l| matches!(l.content, LayerContent::Fill(_))).unwrap().id;
        s.execute("layer.copyToDocument", json!({"document": 0, "layers": [fill.0]})).unwrap();
        s.set_active(0);
        assert_eq!(s.active().unwrap().doc.mode, ColorMode::Grayscale);
        s.execute("image.mode.rgb", json!({})).unwrap();
        only_fill_colour(&s)
    };
    for profile in [None, Some("gray-gamma-2.2")] {
        let want = run(false, false, profile);
        for (widen, widen_src) in [(true, false), (true, true)] {
            let got = run(widen, widen_src, profile);
            assert!(close(got, want), "{profile:?}: destination widened {widen}, source widened {widen_src}: {got:?}, 8-bit {want:?}");
        }
    }
}

#[test]
fn copying_into_widened_gray_keeps_encoded_rgb_curves_at_32_bits() {
    // A synthetic tag with the built-in profile's primaries and gamma, but different
    // bytes so the CMS cannot recognize it by the original byte sequence alone.
    let mut profile = (*resolve_profile("prophoto-compat", None, None).unwrap()).clone();
    profile.description = "Test RGB gamma 1.8".into();
    let bytes = profile.with_encoded_bytes().to_bytes();
    let copy = |depth| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 8, "height": 8, "mode": "grayscale"})).unwrap();
        s.execute("image.mode.bits32", json!({})).unwrap();
        s.execute("file.new", json!({"width": 8, "height": 8, "depth": depth})).unwrap();
        s.edit("Tag source", |doc, _| {
            doc.icc_profile = Some(bytes.clone());
            Ok(())
        })
        .unwrap();
        let fill = id(&s.execute("layer.newFillLayer.solidColor", json!({"color": "#c86432"})).unwrap());
        s.execute("layer.copyToDocument", json!({"document": 0, "layers": [fill.0]})).unwrap();
        s.set_active(0);
        s.execute("image.mode.rgb", json!({})).unwrap();
        only_fill_colour(&s)
    };
    let reference = copy(8);
    let copied = copy(32);
    assert!(close(copied, reference), "32-bit {copied:?}, 8-bit {reference:?}");
}

/// Copy and Paste of a whole layer take the same record: pasted from a widened Grayscale document
/// into RGB, and between widened Grayscale documents in different grays.
#[test]
fn a_fill_pasted_from_a_widened_gray_document_keeps_its_colour() {
    let run = |widen: bool, to_gray: bool| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8, "mode": "grayscale"})).unwrap();
        s.execute("layer.newFillLayer.solidColor", json!({"color": "#808080"})).unwrap();
        s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8, "mode": if to_gray { "grayscale" } else { "rgb" }})).unwrap();
        if to_gray {
            s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
        }
        for i in [0, 1] {
            s.set_active(i);
            if widen && (to_gray || i == 0) {
                s.execute("image.mode.bits32", json!({})).unwrap();
            }
        }
        s.set_active(0);
        s.execute("edit.copy", json!({})).unwrap();
        s.set_active(1);
        s.execute("edit.paste", json!({})).unwrap();
        if to_gray {
            s.execute("image.mode.rgb", json!({})).unwrap();
        }
        only_fill_colour(&s)
    };
    for to_gray in [false, true] {
        let want = run(false, to_gray);
        let got = run(true, to_gray);
        assert!(close(got, want), "into gray {to_gray}: widened {got:?}, 8-bit {want:?}");
    }
}

/// Two widened Grayscale documents in different grays: the copy's colours move from one gray to
/// the other, though both have the same linear tag.
#[test]
fn a_fill_copied_between_widened_gray_documents_of_different_grays_keeps_its_colour() {
    let run = |widen: bool| {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8, "mode": "grayscale"})).unwrap();
        s.execute("edit.assignProfile", json!({"profile": "gray-gamma-2.2"})).unwrap();
        s.execute("file.new", json!({"width": 40, "height": 20, "depth": 8, "mode": "grayscale"})).unwrap();
        let fill = id(&s.execute("layer.newFillLayer.solidColor", json!({"color": "#808080"})).unwrap());
        if widen {
            for i in [0, 1] {
                s.set_active(i);
                s.execute("image.mode.bits32", json!({})).unwrap();
            }
        }
        s.set_active(1);
        s.execute("layer.copyToDocument", json!({"document": 0, "layers": [fill.0]})).unwrap();
        s.set_active(0);
        s.execute("image.mode.rgb", json!({})).unwrap();
        only_fill_colour(&s)
    };
    let want = run(false);
    let got = run(true);
    assert!(close(got, want), "widened {got:?}, 8-bit {want:?}");
}

/// The record of the gray before widening ends with the Grayscale mode: the RGB document has no
/// gray model colours left for it to describe.
#[test]
fn leaving_grayscale_drops_the_record_of_the_gray_before_widening() {
    let (mut s, _, _) = gray_with_fill_and_text(8);
    s.execute("image.mode.bits32", json!({})).unwrap();
    assert!(s.active().unwrap().doc.gray_before_linear.is_some(), "widening records it");
    s.execute("image.mode.rgb", json!({})).unwrap();
    assert!(s.active().unwrap().doc.gray_before_linear.is_none());
}
