//! The shell after review (#10903): placement notes, the count and cost before starting, consent
//! and setup fixes, and Save Fill Diagnostics.

use super::*;

#[test]
fn skipped_colour_matching_and_another_framing_are_said() {
    let note = |colour, framing| VariationNote { colour, framing };
    let plain = note(ColourMatch::Matched { drift: 0.01, changed: 0.0, shadows: 0.0, midtones: 0.0, highlights: 0.0 }, Framing::Same);
    assert!(note_lines(&plain).is_empty(), "nothing to say about a plain one");
    let skipped = note_lines(&note(ColourMatch::TooDifferent { drift: 0.4, limit: 0.25 }, Framing::Centre { returned: [1536, 1024], sent: [1024, 1024] }));
    assert_eq!(skipped.len(), 2);
    assert!(skipped[0].contains("Colour matching was skipped"), "{skipped:?}");
    assert!(skipped[1].contains("1536×1024") && skipped[1].contains("1024×1024") && skipped[1].contains("centre"), "{skipped:?}");
    assert!(note_lines(&note(ColourMatch::TooLittleOutside, Framing::Same))[0].contains("too little"));
    // The status line after a fill lands counts the skipped ones.
    let matching = json!([{"colour": {"state": "matched"}}, {"colour": {"state": "tooDifferent"}}, {"colour": {"state": "tooLittleOutside"}}]);
    assert_eq!(skipped_note(Some(&matching)).as_deref(), Some("Colour matching was skipped for 2 variations."));
    assert_eq!(skipped_note(Some(&json!([{"colour": {"state": "matched"}}]))), None);
    assert_eq!(skipped_note(None), None);
}

/// A disclosure of the source, mask and prompt plus `references` reference pictures.
fn disclosure_with(references: usize) -> Disclosure {
    let item = |input, kind, bytes| SentItem { input, kind, bytes: Some(bytes) };
    let mut items = vec![item(SentInput::Source, SentKind::Image, 100), item(SentInput::Mask, SentKind::Image, 50), item(SentInput::Prompt, SentKind::Text, 5)];
    items.extend((0..references).map(|k| item(SentInput::Reference, SentKind::Image, 1000 + k as u64)));
    Disclosure { destination: "https://fake.example".into(), connection: "Fake".into(), model: "Fake 1".into(), local: false, items }
}

#[test]
fn one_consent_prompt_lists_every_reference_any_waiting_fill_sends() {
    // The first fill sends none, the second two: the prompt still lists both of the second's.
    let asked = super::super::consent::asked(vec![1, 2], &[disclosure_with(0), disclosure_with(2)]).unwrap();
    let inputs: Vec<SentInput> = asked.items.iter().map(|(input, _)| *input).collect();
    assert_eq!(inputs, [SentInput::Source, SentInput::Mask, SentInput::Prompt, SentInput::Reference, SentInput::Reference]);
    assert_eq!(asked.items[3].1, [None, Some(1000)], "only the fill that sends it has a size");
    assert_eq!(asked.items[0].1, [Some(100), Some(100)]);
    assert_eq!(super::super::consent::item_text(SentInput::Reference, &[Some(1000)]), "A reference picture · 1 KB");
    // A fill that sends no reference keeps its place, so the size stays with the fill that sends it.
    assert_eq!(super::super::consent::item_text(SentInput::Reference, &asked.items[3].1), "A reference picture · –, 1 KB");
}
