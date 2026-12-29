//! #31471: Reset Paragraph sets the paragraph settings of the targeted type layers, or of the
//! paragraphs a range touches, back to the defaults as one history state.

use super::*;
use photocraft_doc::text::{CharStyle, TextDirection};

const CMD: &str = "type.resetParagraph";

/// A type layer whose three paragraphs have every setting changed.
fn styled(s: &mut Session) -> LayerId {
    let id = LayerId(s.execute("type.create", json!({"x": 20, "y": 40, "text": "One\nTwo\nThree", "size": 18})).unwrap()["layer"].as_u64().unwrap());
    s.execute(
        "type.setStyle",
        json!({"layer": id.0, "fauxBold": true, "tracking": 120, "align": "center", "firstLineIndent": 5, "startIndent": 6, "endIndent": 7,
               "spaceBefore": 8, "spaceAfter": 9, "autoLeading": 150, "direction": "rtl", "hyphenate": true, "list": "bullet"}),
    )
    .unwrap();
    with_text_targets(s, &json!({"layer": id.0}), "Apply Style", |t, (a, b)| {
        style_paragraphs(t, a, b, &|st| st.style_sheet = Some(3));
        Ok(())
    })
    .unwrap();
    id
}

/// The character styles and the style of each of the three paragraphs.
fn styles(s: &Session, id: LayerId) -> (Vec<CharStyle>, Vec<ParagraphStyle>) {
    let LayerContent::Text(t) = &s.active().unwrap().doc.layer(id).unwrap().content else { panic!("not text") };
    let runs = t.paragraph_runs();
    let at = |byte: usize| {
        let mut end = 0;
        let run = runs.iter().find(|r| {
            end += r.len;
            byte < end
        });
        run.unwrap().style.clone()
    };
    (t.char_runs().into_iter().map(|r| r.style).collect(), vec![at(0), at(4), at(8)])
}

#[test]
fn resets_the_carets_paragraph_or_every_paragraph_of_the_selected_layers_in_one_state() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 160, "background": "white"})).unwrap();
    let (a, b) = (styled(&mut s), styled(&mut s));
    let (chars, before) = styles(&s, a);
    assert!(before.iter().all(|p| p.align == TextAlign::Center && p.list.is_some() && p.direction == TextDirection::Rtl && p.hyphenate), "{before:?}");
    // The auto leading percentage and the applied paragraph style were not measured, so they stay.
    let reset = ParagraphStyle { auto_leading: 1.5, style_sheet: Some(3), ..Default::default() };

    // A caret in the second paragraph.
    s.execute(CMD, json!({"layer": a.0, "range": [5, 5]})).unwrap();
    assert_eq!(styles(&s, a), (chars.clone(), vec![before[0].clone(), reset.clone(), before[2].clone()]));

    s.execute("layer.select", json!({"layer": a.0, "mode": "replace"})).unwrap();
    s.execute("layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
    let history = s.active().unwrap().history.past_len();
    s.execute(CMD, json!({})).unwrap();
    for id in [a, b] {
        assert_eq!(styles(&s, id), (chars.clone(), vec![reset.clone(); 3]), "{id:?}");
    }
    let done = &s.active().unwrap().history;
    assert_eq!(done.past_len(), history + 1, "one state for both layers");
    assert_eq!(done.entries().last().map(|e| e.as_str()), Some("Clear Paragraph Overrides"));
}

#[test]
fn a_listed_type_layer_is_reset_while_a_pixel_layer_is_selected() {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 400, "height": 160, "background": "white"})).unwrap();
    let a = styled(&mut s);
    s.execute("layer.new.layer", json!({})).unwrap();
    assert_ne!(s.active().unwrap().selected_layers(), [a]);
    // Without `layers` the pixel layer is the selection, so there is nothing to reset.
    assert!(s.precheck(CMD, &json!({})).is_err());
    s.precheck(CMD, &json!({"layers": [a.0]})).unwrap();
    s.execute(CMD, json!({"layers": [a.0]})).unwrap();
    let reset = ParagraphStyle { auto_leading: 1.5, style_sheet: Some(3), ..Default::default() };
    assert_eq!(styles(&s, a).1, vec![reset; 3]);
    // A list holding no type layer is still refused.
    let pixel = s.active().unwrap().active_layer.unwrap();
    assert!(s.precheck(CMD, &json!({"layers": [pixel.0]})).is_err());
}
