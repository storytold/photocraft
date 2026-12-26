use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Digits, TextRun};

use crate::TextEngine;
use crate::digits::{Context, styled};

fn drawn(text: &str, d: Digits) -> String {
    let mut ctx = Context::default();
    text.chars()
        .map(|ch| {
            let out = styled(ch, d, ctx);
            ctx.see(ch);
            out
        })
        .collect()
}

#[test]
fn contextual_digits_follow_the_last_letter() {
    // After Gujarati letters, Gujarati digits; after a Latin letter, Western again; punctuation
    // and spaces between don't reset the context.
    assert_eq!(drawn("ક 12, A 3", Digits::Contextual), "ક ૧૨, A 3");
    // Digits typed in one Indic script follow the context too.
    assert_eq!(drawn("क ૩", Digits::Contextual), "क ३");
    assert_eq!(drawn("३ and ૪", Digits::Western), "3 and 4");
    assert_eq!(drawn("क 12", Digits::AsTyped), "क 12");
}

fn layer(text: &str, digits: Digits) -> TextLayer {
    let style = CharStyle { font_family: "Inter".into(), size_pt: 24.0, digits, ..Default::default() };
    TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], ..Default::default() }
}

/// A digit drawn in an Indic script is three UTF-8 bytes for the one typed: glyphs, clusters and
/// carets must still point into the layer's own text.
#[test]
fn indic_digits_keep_text_offsets() {
    let mut e = TextEngine::new();
    let src = "No 12 x\n34 y";
    let typed = e.layout(&layer(src, Digits::AsTyped), 72.0);
    let deva = e.layout(&layer(src, Digits::Devanagari), 72.0);
    let ids = |l: &crate::TextLayout| l.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
    assert_ne!(ids(&typed), ids(&deva), "the digits are drawn differently");
    for r in deva.glyph_ranges.iter().chain(deva.clusters.iter().map(|c| &c.range)) {
        assert!(src.get(r.clone()).is_some(), "{r:?} is not a range of the layer text");
    }
    let x_after = |l: &crate::TextLayout| l.clusters.iter().find(|c| c.range.start == 5).map(|c| c.x);
    assert!(x_after(&deva).is_some(), "the space after the digits keeps its offset");
    assert!(deva.caret(5).0 > deva.caret(3).0, "the caret moves across the digits");
}

#[test]
fn devanagari_extended_letters_set_the_context() {
    assert_eq!(drawn("\u{A8FE}12", Digits::Contextual), "\u{A8FE}१२");
}

#[test]
fn typed_indic_digits_set_the_paragraph_direction() {
    use crate::digits::starts_rtl;

    for digit in ['१', '১', '੧', '૧', '୧', '௧', '౧', '೧', '൧'] {
        assert!(!starts_rtl(&format!("{digit} אב")), "{digit}");
    }
    for text in ["12 אב", "١٢ אב", "۱۲ אב", "אב १२", "\u{2066}१२\u{2069} אב"] {
        assert!(starts_rtl(text), "{text:?}");
    }
    assert!(!starts_rtl("\u{2067}אב\u{2069} १२ אב"));
}

/// Drawn Indic digits are left-to-right letters to the bidi algorithm; a paragraph of automatic
/// direction that opens with them still takes its direction from the typed text.
#[test]
fn indic_digits_keep_an_rtl_paragraph_rtl() {
    let mut e = TextEngine::new();
    let src = "12 אב";
    let x = |l: &crate::TextLayout, at: usize| l.clusters.iter().find(|c| c.range.start == at).map(|c| c.x).unwrap();
    let typed = e.layout(&layer(src, Digits::AsTyped), 72.0);
    let deva = e.layout(&layer(src, Digits::Devanagari), 72.0);
    let hebrew = src.find('א').unwrap();
    assert_eq!(x(&typed, 0) > x(&typed, hebrew), x(&deva, 0) > x(&deva, hebrew), "the digits stay on the same side of the word");
}

/// #6685: Arabic-Indic and Persian digit styles draw the Arabic script's digits for 0–9 typed in
/// any script, Western turns typed Arabic-script digits back into 0–9, and Contextual leaves them
/// as typed unless an Indic letter comes before them.
#[test]
fn arabic_script_digit_styles() {
    assert_eq!(drawn("Room 4209", Digits::ArabicIndic), "Room ٤٢٠٩");
    assert_eq!(drawn("Room 4209", Digits::Persian), "Room ۴۲۰۹");
    // Digits typed in another script take the style too.
    assert_eq!(drawn("۳ ३ ٣", Digits::ArabicIndic), "٣ ٣ ٣");
    assert_eq!(drawn("٣ ३ 3", Digits::Persian), "۳ ۳ ۳");
    assert_eq!(drawn("٤٢ ۴۲", Digits::Western), "42 42");
    assert_eq!(drawn("٤٢ ۴۲", Digits::Devanagari), "४२ ४२");
    // Contextual: Arabic text keeps its digits as typed; after an Indic letter they follow it.
    assert_eq!(drawn("غرفة ٤٢ و ۴۲ و 42", Digits::Contextual), "غرفة ٤٢ و ۴۲ و 42");
    assert_eq!(drawn("क ٤٢", Digits::Contextual), "क ४२");
    assert_eq!(drawn("غرفة ٤٢", Digits::AsTyped), "غرفة ٤٢");
}

/// An Arabic-script digit is two UTF-8 bytes for the one typed: the layout draws the same glyphs
/// as for the digits typed in that script, and glyphs, clusters and carets still point into the
/// layer's own text.
#[test]
fn arabic_script_digits_draw_as_typed_ones_and_keep_text_offsets() {
    let mut e = TextEngine::new();
    let src = "No 12 x\n34 y";
    let ids = |l: &crate::TextLayout| l.glyphs.iter().map(|g| g.id).collect::<Vec<_>>();
    let western = e.layout(&layer(src, Digits::AsTyped), 72.0);
    for (style, typed) in [(Digits::ArabicIndic, "No ١٢ x\n٣٤ y"), (Digits::Persian, "No ۱۲ x\n۳۴ y")] {
        let styled = e.layout(&layer(src, style), 72.0);
        let as_typed = e.layout(&layer(typed, Digits::AsTyped), 72.0);
        assert_ne!(ids(&styled), ids(&western), "{style:?}: the digits are drawn differently");
        assert_eq!(ids(&styled), ids(&as_typed), "{style:?}: drawn like the digits typed in that script");
        for r in styled.glyph_ranges.iter().chain(styled.clusters.iter().map(|c| &c.range)) {
            assert!(src.get(r.clone()).is_some(), "{style:?}: {r:?} is not a range of the layer text");
        }
        // The space after the digits is at byte 5 of the layer text and at byte 7 as typed.
        let x_at = |l: &crate::TextLayout, at: usize| l.clusters.iter().find(|c| c.range.start == at).map(|c| c.x);
        let space = x_at(&as_typed, 7);
        assert!(space.is_some(), "{style:?}: the typed text has a cluster at its space");
        assert_eq!(x_at(&styled, 5), space, "{style:?}: the space after the digits keeps its offset");
        assert!(styled.caret(5).0 > styled.caret(3).0, "{style:?}: the caret moves across the digits");
    }
}
