//! #13690: Contact Sheet II sets its captions in the chosen face (`fontStyle`) and holds their size to 4..72 pt.

use super::tests::{images, tmp};
use super::*;
use photocraft_doc::TextLayer;

/// Runs Contact Sheet II on `dir` (one 300 x 200 px, 72 ppi, 2 x 2 sheet, layers kept) with `extra`.
fn sheet(dir: &str, extra: Value) -> Result<Vec<TextLayer>> {
    let mut p = json!({"input": dir, "units": "pixels", "width": 300, "height": 200, "resolution": 72, "columns": 2, "rows": 2, "flatten": false});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    let mut s = crate::session();
    let r = s.execute("file.automate.contactSheetII", p)?;
    let first = r["documents"][0].as_u64().unwrap() as usize;
    let texts = s.documents()[first]
        .doc
        .layers
        .iter()
        .filter_map(|l| match &l.content {
            LayerContent::Text(t) => Some(t.clone()),
            _ => None,
        })
        .collect();
    Ok(texts)
}

/// Each caption's face name and size.
fn faces(texts: &[TextLayer]) -> Vec<(String, f32)> {
    texts.iter().map(|t| t.runs.first().map_or((String::new(), t.size_pt), |r| (r.style.font_style.clone(), r.style.size_pt))).collect()
}

#[test]
fn the_chosen_style_reaches_every_caption() {
    let dir = tmp("caption-style");
    images(&dir, 2, 20, 10);
    for style in ["Bold", "Italic", "Bold Italic"] {
        let texts = sheet(&dir, json!({"fontStyle": style, "fontSize": 10})).unwrap();
        assert_eq!(texts.len(), 2, "{style}: one caption per image");
        assert!(faces(&texts).iter().all(|(face, _)| face == style), "{style}: {:?}", faces(&texts));
        assert!(texts.iter().all(|t| t.runs.iter().all(|r| r.style.italic == style.contains("Italic"))), "{style}: italic follows the face");
    }
}

#[test]
fn without_a_style_the_captions_keep_the_family_default_face() {
    let dir = tmp("caption-no-style");
    images(&dir, 1, 20, 10);
    let plain = sheet(&dir, json!({"fontSize": 10})).unwrap();
    let null = sheet(&dir, json!({"fontSize": 10, "fontStyle": null})).unwrap();
    assert_eq!(faces(&plain), faces(&null));
    assert!(faces(&plain).iter().all(|(face, _)| !face.contains("Bold") && !face.contains("Italic")), "{:?}", faces(&plain));
}

#[test]
fn the_caption_size_takes_the_closest_end_of_4_to_72_pt() {
    let dir = tmp("caption-size");
    images(&dir, 1, 20, 10);
    for (size, want) in
        [(json!(2), 4.0), (json!(0), 4.0), (json!(-10), 4.0), (json!(100), 72.0), (json!(1e9), 72.0), (json!(4), 4.0), (json!(72), 72.0), (json!(12.5), 12.5)]
    {
        // A 72 pt caption needs a taller sheet to leave room for the image.
        let texts = sheet(&dir, json!({"fontSize": size, "height": 2000, "width": 2000})).unwrap();
        assert_eq!(faces(&texts).first().map(|(_, pt)| *pt), Some(want), "{size} pt");
    }
}

#[test]
fn a_size_or_style_of_the_wrong_kind_is_no_panic() {
    let dir = tmp("caption-bad");
    images(&dir, 1, 20, 10);
    let texts = sheet(&dir, json!({"fontSize": "big"})).unwrap();
    assert_eq!(faces(&texts).first().map(|(_, pt)| *pt), Some(12.0), "not a number: the default");
    for style in [json!(5), json!(true), json!(["Bold"]), json!({"style": "Bold"})] {
        let error = sheet(&dir, json!({"fontStyle": style})).expect_err("a style that is no name is refused");
        assert!(error.to_string().contains("fontStyle"), "{error}");
    }
    // A name the family has no face of is passed on as the Type tool takes it.
    assert!(sheet(&dir, json!({"fontStyle": "No Such Face"})).is_ok());
}
