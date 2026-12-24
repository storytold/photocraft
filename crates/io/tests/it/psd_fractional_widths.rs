//! #5608: a type layer saved with fractional widths off (EngineData's
//! `/EngineDict /UseFractionalGlyphWidths false`) keeps whole-pixel character spacing when it is
//! opened and laid out again, as on entering the type tool, so its width doesn't change.

use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_doc::{Document, Layer, LayerContent, TextLayer};
use photocraft_text::engine_data::Value as E;

/// The `UseFractionalGlyphWidths` flag of a `TySh` block's engine data.
fn engine_flag(tysh: &[u8]) -> Option<bool> {
    let t = photocraft_text::psd::parse_tysh(tysh)?;
    let e = photocraft_text::psd::engine_data(&t.text)?;
    e.path(&["EngineDict", "UseFractionalGlyphWidths"]).and_then(E::as_bool)
}

/// A point-text layer whose characters' advances at this size are not whole pixels.
fn layer(fractional_widths: bool) -> TextLayer {
    let text = "Wavy typography, 1:1";
    let style = CharStyle { font_family: "Inter".into(), size_pt: 13.0, tracking: 15.0, ..Default::default() };
    let mut t = TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], fractional_widths, ..Default::default() };
    t.sync_summary();
    t
}

/// Saved and opened again through the PSD writer and reader.
fn reopened(t: &TextLayer) -> TextLayer {
    let mut doc = Document::new("f", photocraft_geom::Size::new(240, 40), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
    let mut rendered = t.clone();
    photocraft_text::TextEngine::new().render_layer(&mut rendered, doc.resolution_dpi, doc.pixel_format());
    doc.layers.push(Layer::new("type", LayerContent::Text(rendered)));
    let bytes = photocraft_io::export(&doc, "f.psd", &Default::default()).unwrap().bytes;
    let back = photocraft_io::import("f.psd", &bytes).unwrap().document;
    let LayerContent::Text(b) = &back.layers[0].content else { panic!("not text") };
    b.clone()
}

/// Each caret stop's distance from the line start, in pixels.
fn caret_offsets(t: &TextLayer) -> Vec<f32> {
    let l = photocraft_text::TextEngine::new().layout(t, 72.0);
    let x0 = l.clusters.first().map_or(0.0, |c| c.x);
    l.clusters.iter().map(|c| c.x - x0).collect()
}

fn whole(v: f32) -> bool {
    (v - v.round()).abs() < 1e-3
}

#[test]
fn fractional_widths_off_survives_a_psd_round_trip_and_lays_out_on_whole_pixels() {
    let off = reopened(&layer(false));
    assert!(!off.fractional_widths, "the setting is read back from the file");
    let tysh = off.psd_raw.as_deref().expect("the reopened layer keeps its TySh");
    assert_eq!(engine_flag(tysh), Some(false), "EngineData carries the setting");
    let on = reopened(&layer(true));
    assert!(on.fractional_widths);
    assert_eq!(engine_flag(on.psd_raw.as_deref().unwrap()), Some(true));

    // On, some characters advance by a fraction of a pixel; off, every caret stop is whole.
    let exact = caret_offsets(&on);
    assert!(exact.iter().any(|x| !whole(*x)), "the sample needs fractional advances: {exact:?}");
    let snapped = caret_offsets(&off);
    assert_eq!(snapped.len(), exact.len());
    assert!(snapped.iter().all(|x| whole(*x)), "whole-pixel spacing: {snapped:?}");
    // The spacing is rounded per character, not stretched: no stop moves more than half a pixel
    // per character before it.
    for (i, (s, e)) in snapped.iter().zip(&exact).enumerate() {
        assert!((s - e).abs() <= 0.5 * i as f32 + 1e-3, "stop {i}: {s} vs {e}");
    }
}

/// A native document saved before its manifest kept the setting has a type layer brought in from
/// a PSD with the setting off: its `TySh` says off, its manifest says nothing. It opens with the
/// setting off, so it lays out as the PSD did and its next re-render writes off again. A setting
/// the manifest stores wins over the `TySh`.
#[test]
fn a_native_document_from_before_the_setting_takes_it_from_the_type_layers_tysh() {
    let native = |t: TextLayer| {
        let mut doc = Document::new("f", photocraft_geom::Size::new(240, 40), photocraft_color::ColorMode::Rgb, photocraft_color::SampleType::U8);
        doc.layers.push(Layer::new("type", LayerContent::Text(t)));
        let bytes = photocraft_format::save_to_bytes(&doc, &Default::default()).unwrap();
        let back = photocraft_format::load_from_bytes(&bytes).unwrap();
        let LayerContent::Text(b) = &back.layers[0].content else { panic!("not text") };
        b.clone()
    };
    let off = reopened(&layer(false));
    assert_eq!(engine_flag(off.psd_raw.as_deref().unwrap()), Some(false));
    // What a version without the setting kept of that layer: its `TySh`, and the setting's default.
    let legacy = native(TextLayer { fractional_widths: true, ..off.clone() });
    assert!(!legacy.fractional_widths, "the TySh's setting applies when the manifest has none");
    // A re-render rebuilds the `TySh` from the layer, with the old one as its template.
    let rebuilt = photocraft_text::psd::build_tysh(&legacy, 72.0, None).expect("the TySh rebuilds");
    assert_eq!(engine_flag(&rebuilt), Some(false), "a re-render keeps it off");

    assert!(!native(off).fractional_widths, "a stored setting reads back");
    let on = reopened(&layer(true));
    assert!(native(on).fractional_widths, "on in the TySh and not stored: on");
}
