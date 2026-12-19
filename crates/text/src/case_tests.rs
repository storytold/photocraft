use photocraft_doc::TextLayer;
use photocraft_doc::text::{Caps, CharStyle, TextRun};

use crate::{TextEngine, TextLayout};

fn layer(text: &str, caps: Caps, language: Option<&str>) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, caps, language: language.map(str::to_string), ..Default::default() };
    TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }
}

fn ids(l: &TextLayout) -> Vec<u32> {
    l.glyphs.iter().map(|g| g.id).collect()
}

/// The dotless `ı` is two UTF-8 bytes and its capital `I` one: all caps draws it as `I`, and
/// glyphs, clusters and carets still point into the layer's own text.
#[test]
fn all_caps_draws_dotless_i_as_capital_i() {
    let mut e = TextEngine::new();
    let src = "ılık su";
    let caps = e.layout(&layer(src, Caps::AllCaps, None), 72.0);
    let typed = e.layout(&layer("ILIK SU", Caps::Normal, None), 72.0);
    assert_eq!(ids(&caps), ids(&typed), "drawn like the capitals typed");
    for r in caps.glyph_ranges.iter().chain(caps.clusters.iter().map(|c| &c.range)) {
        assert!(src.get(r.clone()).is_some(), "{r:?} is not a range of the layer text");
    }
    // The space is at byte 6 of the layer text and at byte 4 as typed.
    let x_at = |l: &TextLayout, at: usize| l.clusters.iter().find(|c| c.range.start == at).map(|c| c.x);
    assert!(x_at(&typed, 4).is_some(), "the typed text has a cluster at its space");
    assert_eq!(x_at(&caps, 6), x_at(&typed, 4), "the space keeps its offset");
    assert!(caps.caret(2).0 > caps.caret(0).0, "the caret moves across the first letter");
}

/// In Turkish and Azerbaijani the capital of `i` is the dotted `İ`; other languages keep `I`.
#[test]
fn all_caps_draws_dotted_capital_i_in_turkish_and_azerbaijani() {
    let mut e = TextEngine::new();
    let src = "istanbul";
    let dotted = ids(&e.layout(&layer("İSTANBUL", Caps::Normal, None), 72.0));
    let plain = ids(&e.layout(&layer("ISTANBUL", Caps::Normal, None), 72.0));
    assert_ne!(dotted, plain, "the font draws İ and I differently");
    for language in ["tr", "tr-TR", "az-Latn"] {
        let caps = e.layout(&layer(src, Caps::AllCaps, Some(language)), 72.0);
        assert_eq!(ids(&caps), dotted, "{language}");
        for r in caps.clusters.iter().map(|c| &c.range) {
            assert!(src.get(r.clone()).is_some(), "{language}: {r:?} is not a range of the layer text");
        }
        assert!(caps.caret(src.len()).0 > caps.caret(1).0, "{language}: the caret moves across the text");
    }
    for language in [None, Some("en-US"), Some("de")] {
        assert_eq!(ids(&e.layout(&layer(src, Caps::AllCaps, language), 72.0)), plain, "{language:?}");
    }
}
