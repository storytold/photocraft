//! Convert to Shape and Create Work Path keep the underline and strikethrough of the text.

use super::*;

/// A "Hello World" type layer, with `style` set on it when it is not null.
fn styled(style: Value) -> (Session, LayerId) {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 500, "height": 300, "depth": 8, "background": "white"})).unwrap();
    let r = s.execute("type.create", json!({"x": 100, "y": 200, "text": "Hello World", "size": 48, "color": "#000000"})).unwrap();
    if !style.is_null() {
        s.execute("type.setStyle", style).unwrap();
    }
    (s, LayerId(r["layer"].as_u64().unwrap()))
}

fn work_path(s: &mut Session) -> Vec<Subpath> {
    s.execute("type.createWorkPath", json!({})).unwrap();
    s.active().unwrap().doc.work_path.clone().unwrap().subpaths
}

/// `[left, top, right, bottom]` of a subpath's anchors.
fn bounds(sp: &Subpath) -> [f64; 4] {
    sp.knots
        .iter()
        .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, k| [b[0].min(k.anchor.x), b[1].min(k.anchor.y), b[2].max(k.anchor.x), b[3].max(k.anchor.y)])
}

/// Converts the layer to a shape and asserts that the picture stays what the type layer drew.
fn assert_shape_looks_like_the_text(s: &mut Session, id: LayerId, what: &str) {
    let before = photocraft_compose::flatten(&s.active().unwrap().doc);
    s.execute("type.convertToShape", json!({})).unwrap();
    let doc = &s.active().unwrap().doc;
    assert!(matches!(doc.layer(id).unwrap().content, LayerContent::Shape(_)), "{what}");
    let after = photocraft_compose::flatten(doc);
    // Antialiasing differs at the edges; a lost line leaves pixels that went from ink to paper.
    let lost = before.px.iter().zip(&after.px).filter(|(a, b)| a[0] < 0.1 && b[0] > 0.9).count();
    assert_eq!(lost, 0, "{what}: inked pixels that became paper");
}

#[test]
fn a_decoration_adds_one_closed_subpath_where_it_is_drawn() {
    let plain = work_path(&mut styled(Value::Null).0);
    for (key, below) in [("underline", true), ("strikethrough", false)] {
        let with = work_path(&mut styled(json!({key: true})).0);
        let (line, glyphs) = with.split_last().unwrap();
        assert_eq!(glyphs, plain, "{key}: the glyphs keep their outlines");
        assert!(line.closed && line.op == PathOp::Combine, "{key}: {line:?}");
        let [x0, y0, x1, y1] = bounds(line);
        let ink = plain.iter().map(bounds).fold([f64::MAX, f64::MIN], |b, g| [b[0].min(g[0]), b[1].max(g[2])]);
        assert!(x0 <= ink[0] && x1 >= ink[1] - 1.0, "{key}: {x0}..{x1} spans the text {ink:?}");
        assert!(if below { y0 > 200.0 } else { y1 < 200.0 }, "{key}: {y0}..{y1} against the baseline 200");
    }
}

#[test]
fn a_line_on_part_of_the_text_stays_on_that_part() {
    let whole = work_path(&mut styled(json!({"underline": true})).0);
    let (mut s, id) = styled(json!({"underline": true, "range": [0, 5]}));
    let part = work_path(&mut s);
    assert_eq!(part.len(), whole.len(), "one line either way");
    let (whole, part) = (bounds(whole.last().unwrap()), bounds(part.last().unwrap()));
    assert!((part[0] - whole[0]).abs() < 0.01 && part[2] < (whole[0] + whole[2]) / 2.0 + 10.0, "{part:?} in {whole:?}");
    assert_shape_looks_like_the_text(&mut s, id, "part underlined");
}

#[test]
fn a_converted_shape_keeps_the_lines_of_flat_warped_and_vertical_text() {
    let warp = ("type.warpText", json!({"style": "arc", "bend": 50}));
    let vertical = ("type.orientation.vertical", json!({}));
    for key in ["underline", "strikethrough"] {
        for edit in [None, Some(&warp), Some(&vertical)] {
            let (mut s, id) = styled(json!({key: true}));
            if let Some((cmd, params)) = edit {
                s.execute(cmd, params.clone()).unwrap();
            }
            assert_shape_looks_like_the_text(&mut s, id, &format!("{key} {edit:?}"));
        }
    }
}

/// On a path the line bends with the text, clipped to the part of the path the text may use.
#[test]
fn a_converted_shape_keeps_the_line_of_text_on_a_path() {
    let (mut s, id) = styled(json!({"underline": true}));
    s.execute("path.set", json!({"path": {"subpaths": [{"closed": false, "knots": [[60, 220], [250, 120], [440, 220]]}]}})).unwrap();
    s.execute("type.attachToPath", json!({"start": 0})).unwrap();
    assert_shape_looks_like_the_text(&mut s, id, "on a path");
}
