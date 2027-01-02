//! #29234: `path.fill` with `preserveTransparency` paints what `edit.fill` paints with it when the path is the
//! selection, in every colour mode and depth. #29204: so does each entry of its Contents.

use photocraft_engine::Session;
use photocraft_raster::Surface;
use serde_json::{Value, json};

/// A document: its name, depth and mode command.
type Document = (&'static str, u32, Option<&'static str>);

const DOCUMENTS: [Document; 7] = [
    ("RGB 8", 8, None),
    ("RGB 16", 16, None),
    ("RGB 32", 32, None),
    ("Grayscale", 8, Some("image.mode.grayscale")),
    ("CMYK", 8, Some("image.mode.cmyk")),
    ("Lab", 8, Some("image.mode.lab")),
    ("Indexed", 8, Some("image.mode.indexedColor")),
];

/// `document` with an opaque, a half transparent and an empty area, 20 px wide each.
fn session((_, depth, convert): Document) -> Session {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "transparent", "depth": depth})).unwrap();
    for (x, color, opacity) in [(0, "#ff0000", 100), (20, "#0080ff", 50)] {
        s.execute("select.rect", json!({"x": x, "y": 0, "width": 20, "height": 40})).unwrap();
        s.execute("edit.fill", json!({"color": color, "opacity": opacity})).unwrap();
    }
    s.execute("select.deselect", json!({})).unwrap();
    if let Some(id) = convert {
        s.execute(id, json!({})).unwrap_or_else(|e| panic!("{id}: {e}"));
        if id == "image.mode.indexedColor" {
            // The Index layer is the locked Background here; an opacity below 1 makes it an ordinary layer.
            let index = s.active().unwrap().active_layer.unwrap();
            for opacity in [0.5, 1.0] {
                s.execute("layer.setProps", json!({"layer": index.0, "opacity": opacity})).unwrap();
            }
        }
    }
    // History paints this state back over the green that hides it.
    let current = s.active().unwrap().history.entries().len() - 1;
    s.execute("history.setSource", json!({"state": current})).unwrap();
    s.execute("select.rect", json!({"x": 10, "y": 0, "width": 40, "height": 20})).unwrap();
    s.execute("edit.fill", json!({"color": "#33cc66"})).unwrap();
    s.execute("select.deselect", json!({})).unwrap();
    s
}

fn pixels(s: &Session) -> Surface {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().clone()
}

/// The square (5, 5) to (55, 35) filled through a path and through a selection.
fn filled_both_ways(document: Document, fill: &Value) -> [Surface; 2] {
    filled_with_colors(document, &json!({}), fill)
}

/// [`filled_both_ways`] with the Foreground and Background Color set to `colors`.
fn filled_with_colors(document: Document, colors: &Value, fill: &Value) -> [Surface; 2] {
    let mut sessions = [session(document), session(document)];
    for s in &mut sessions {
        s.execute("tools.setColors", colors.clone()).unwrap();
    }
    fill_sessions(sessions, fill)
}

fn fill_sessions([mut path, mut selection]: [Session; 2], fill: &Value) -> [Surface; 2] {
    let square = json!({"closed": true, "knots": [[5, 5], [55, 5], [55, 35], [5, 35]]});
    path.execute("path.set", json!({"path": {"subpaths": [square]}})).unwrap();
    path.execute("path.fill", fill.clone()).unwrap_or_else(|e| panic!("path.fill {fill}: {e}"));
    selection.execute("select.rect", json!({"x": 5, "y": 5, "width": 50, "height": 30})).unwrap();
    let mut fill = fill.clone();
    if fill.get("contents").is_none() {
        fill["contents"] = json!("color");
    }
    selection.execute("edit.fill", fill.clone()).unwrap_or_else(|e| panic!("edit.fill {fill}: {e}"));
    [pixels(&path), pixels(&selection)]
}

/// RGB 8 runs every row, Indexed all but Multiply, which it refuses. The opacity decides per pixel in Indexed and in Dissolve, so those
/// rows lie around the thresholds. The other documents fill in full and with the rows of their own.
#[test]
fn a_path_fill_matches_edit_fill() {
    const FULL: (&str, &str, f64) = ("normal", "#c81e1e", 100.0);
    const ROWS: [(&str, &str, f64); 9] = [
        ("normal", "#c81e1e", 60.0),
        ("multiply", "#c81e1e", 60.0),
        ("normal", "#99999999", 100.0),
        ("dissolve", "#c81e1e", 50.6),
        ("normal", "#c81e1e", 40.0),
        ("dissolve", "#c81e1e", 0.49),
        ("dissolve", "#c81e1e", 26.5),
        ("dissolve", "#99999999", 60.0),
        ("normal", "#c81e1e", 50.6),
    ];
    for document in DOCUMENTS {
        let (name, ..) = document;
        let rows: &[usize] = match name {
            "RGB 16" => &[0],
            "RGB 32" => &[1],
            "Grayscale" => &[1, 2],
            "CMYK" => &[1, 3],
            "Lab" => &[1, 4],
            _ => &[0, 1, 2, 3, 4, 5, 6, 7, 8],
        };
        for (mode, color, opacity) in std::iter::once(FULL).chain(rows.iter().map(|&row| ROWS[row])) {
            if name == "Indexed" && mode == "multiply" {
                continue; // Refused, below.
            }
            let fill = json!({"color": color, "mode": mode, "opacity": opacity, "preserveTransparency": true});
            let [path, selection] = filled_both_ways(document, &fill);
            assert_eq!(path, selection, "{name}, {color} in {mode} at {opacity} %");
        }
    }
}

/// Without Preserve Transparency only History paints as `edit.fill` in every document that takes it, the colours in RGB and in
/// Indexed Color, where they stay in the colour table; in 16 and 32 bits one colour stands for them. With Preserve
/// Transparency History fills at 60 % and the colours take turns.
#[test]
fn each_contents_entry_matches_edit_fill() {
    for (d, document) in DOCUMENTS.into_iter().enumerate() {
        let (name, ..) = document;
        for (c, contents) in ["foreground", "background", "color", "history", "black", "gray", "white"].into_iter().enumerate() {
            if name == "Indexed" && contents == "history" {
                continue; // Refused by both.
            }
            let partial = contents == "history" || (d + c) % 2 == 1;
            for (preserve, opacity) in [(true, if partial { 60 } else { 100 }), (false, 100)] {
                let paints_alike = contents == "history" || matches!(name, "RGB 8" | "Indexed") || name.starts_with("RGB") && contents == "color";
                if !preserve && !paints_alike {
                    continue;
                }
                let fill = json!({"contents": contents, "color": "#c81e1e", "opacity": opacity, "preserveTransparency": preserve});
                let [path, selection] = filled_both_ways(document, &fill);
                assert_eq!(path, selection, "{name}: {fill}");
            }
        }
    }
}

#[test]
fn history_in_dissolve_takes_a_whole_percent() {
    for opacity in [0.49, 26.5] {
        for preserve in [true, false] {
            let fill = json!({"contents": "history", "mode": "dissolve", "opacity": opacity, "preserveTransparency": preserve});
            let [path, selection] = filled_both_ways(DOCUMENTS[0], &fill);
            assert_eq!(path, selection, "{fill}");
        }
    }
}

#[test]
fn history_blends_in_the_documents_cmyk_profile() {
    let params = craft_cms::synth::CmykParams { tvi: [0.26, 0.26, 0.26, 0.3], grid_a2b: 5, grid_b2a: 9, ..Default::default() };
    let profile = craft_cms::synth::cmyk_profile(&params).unwrap().to_bytes();
    let tagged = || {
        let mut s = session(DOCUMENTS[4]);
        s.edit("Profile", |doc, _| {
            doc.icc_profile = Some(profile.clone());
            Ok(())
        })
        .unwrap();
        s
    };
    for preserve in [true, false] {
        let fill = json!({"contents": "history", "opacity": 60, "preserveTransparency": preserve});
        let [path, selection] = fill_sessions([tagged(), tagged()], &fill);
        assert_eq!(path, selection, "{fill}");
        assert_ne!(path, filled_both_ways(DOCUMENTS[4], &fill)[0], "the profile changes the blend");
    }
}

/// The two colours look the same and were picked with different inks.
#[test]
fn the_foreground_and_background_keep_their_picked_inks() {
    let cmyk = DOCUMENTS[4];
    let (red, inks) = ([0.8, 0.2, 0.2], [[0.1, 0.9, 0.9, 0.1], [0.0, 0.8, 0.8, 0.3]]);
    let colors = json!({"foreground": red, "background": red, "foregroundCmyk": inks[0], "backgroundCmyk": inks[1]});
    for preserve in [true, false] {
        for opacity in [100, 60] {
            let filled = |contents| filled_with_colors(cmyk, &colors, &json!({"contents": contents, "opacity": opacity, "preserveTransparency": preserve}));
            let [foreground, background] = ["foreground", "background"].map(|contents| {
                let [path, selection] = filled(contents);
                assert_eq!(path, selection, "{contents} at {opacity} %, Preserve Transparency {preserve}");
                path
            });
            assert_ne!(foreground, background);
        }
    }
}

/// Inks only matter in CMYK: elsewhere the Foreground Color fills as the same `color` does.
#[test]
fn picked_inks_change_nothing_outside_cmyk() {
    let red = [0.8, 0.2, 0.2];
    let colors = json!({"foreground": red, "foregroundCmyk": [0.1, 0.9, 0.9, 0.1]});
    for (i, document) in DOCUMENTS.into_iter().filter(|(name, ..)| *name != "CMYK").enumerate() {
        let preserve = i % 2 == 0;
        let filled = |contents: &str| {
            let fill = json!({"contents": contents, "color": red, "opacity": 60, "preserveTransparency": preserve});
            let [path, _] = filled_with_colors(document, &colors, &fill);
            path
        };
        assert_eq!(filled("foreground"), filled("color"), "{}, Preserve Transparency {preserve}", document.0);
    }
}

/// Without `color` the foreground's own inks are used, also when the background has the same RGB with other inks.
#[test]
fn the_foreground_fills_with_its_own_inks() {
    let red = [0.8, 0.2, 0.2];
    let colors = json!({"foreground": red, "background": red, "foregroundCmyk": [0.1, 0.9, 0.9, 0.1], "backgroundCmyk": [0.0, 0.8, 0.8, 0.3]});
    let [mut path, mut selection] = [DOCUMENTS[4]; 2].map(session);
    for s in [&mut path, &mut selection] {
        s.execute("tools.setColors", colors.clone()).unwrap();
    }
    let square = json!({"closed": true, "knots": [[5, 5], [55, 5], [55, 35], [5, 35]]});
    path.execute("path.set", json!({"path": {"subpaths": [square]}})).unwrap();
    path.execute("path.fill", json!({"preserveTransparency": true})).unwrap();
    selection.execute("select.rect", json!({"x": 5, "y": 5, "width": 50, "height": 30})).unwrap();
    selection.execute("edit.fill", json!({"contents": "foreground", "preserveTransparency": true})).unwrap();
    assert_eq!(pixels(&path), pixels(&selection));
}

#[test]
fn a_mode_edit_fill_refuses_is_refused_and_changes_nothing() {
    let mut s = session(DOCUMENTS[6]);
    let square = json!({"closed": true, "knots": [[5, 5], [55, 5], [55, 35], [5, 35]]});
    s.execute("path.set", json!({"path": {"subpaths": [square]}})).unwrap();
    let before = pixels(&s);
    let error = s.execute("path.fill", json!({"mode": "multiply", "preserveTransparency": true})).unwrap_err().to_string();
    assert!(error.contains("not available in Indexed Color documents"), "{error}");
    assert_eq!(pixels(&s), before);
}

/// After a conversion to Multichannel the image is only in the ink channels, also when the source is that same state.
#[test]
fn history_is_refused_when_the_image_is_only_in_ink_channels() {
    let mut s = Session::new();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.execute("image.mode.multichannel", json!({})).unwrap();
    assert!(s.active().unwrap().doc.is_multichannel_inks_only());
    let converted = s.active().unwrap().history.entries().len() - 1;
    s.execute("history.setSource", json!({"state": converted})).unwrap();
    let square = json!({"subpaths": [{"closed": true, "knots": [[5, 5], [55, 5], [55, 35], [5, 35]]}]});
    s.execute("path.set", json!({"name": "work", "path": square})).unwrap();
    let steps = s.active().unwrap().history.past_len();
    assert!(!photocraft_engine::history_source::fill_path_source_usable(s.active().unwrap()), "the dialog greys it");
    for fill in [json!({"contents": "history"}), json!({"contents": "history", "state": converted})] {
        let error = s.execute("path.fill", fill.clone()).unwrap_err().to_string();
        assert!(error.contains("needs a layer"), "{fill}: {error}");
    }
    assert_eq!(s.active().unwrap().history.past_len(), steps);
}
