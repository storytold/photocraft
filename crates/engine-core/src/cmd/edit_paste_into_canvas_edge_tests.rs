//! #29682: Paste Into and Paste Outside centre the pixels on the selection, then move them back
//! onto the canvas, where a plain paste with the same selection puts them.

use photocraft_geom::Rect;

use super::*;

const COMMANDS: [&str; 2] = ["edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];

/// A `canvas`-sized document and a red `clip`-sized square, copied in another one.
fn session(canvas: (u32, u32), clip: (u32, u32)) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": clip.0, "height": clip.1, "background": "white"})).unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("file.new", json!({"width": canvas.0, "height": canvas.1, "background": "white"})).unwrap();
    s
}

fn select(s: &mut Session, r: Rect) {
    s.execute("select.rect", json!({"x": r.x0, "y": r.y0, "width": r.width(), "height": r.height()})).unwrap();
}

fn active(s: &Session) -> &photocraft_doc::Layer {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap()
}

fn pasted(s: &mut Session, command: &str, params: Value) -> Rect {
    s.execute(command, params).unwrap();
    active(s).surface().unwrap().content_bounds()
}

#[test]
fn the_pixels_land_where_the_reference_application_puts_them() {
    let (canvas, clip) = ((400, 300), (100, 100));
    for (selection, at) in [
        (Rect::new(0, 0, 20, 20), (0, 0)),
        (Rect::new(380, 280, 400, 300), (300, 200)),
        (Rect::new(10, 200, 50, 280), (0, 190)),
        (Rect::new(150, 10, 250, 30), (150, 0)),
        (Rect::new(300, 20, 380, 80), (290, 0)),
        (Rect::new(100, 100, 300, 200), (150, 100)),
    ] {
        for (outside, command) in COMMANDS.into_iter().enumerate() {
            let mut s = session(canvas, clip);
            select(&mut s, selection);
            // All of the pixels are kept, also those the mask hides.
            assert_eq!(pasted(&mut s, command, json!({})), Rect::from_xywh(at.0, at.1, clip.0, clip.1), "{command} with {selection:?}");
            let mask = active(&s).mask.as_ref().unwrap();
            assert!(!mask.linked);
            let inside = mask.value(selection.x0 + 1, selection.y0 + 1);
            let beside = mask.value(if selection.x0 > 0 { selection.x0 - 1 } else { selection.x1 }, selection.y0 + 1);
            assert_eq!((inside, beside), if outside == 1 { (0.0, 1.0) } else { (1.0, 0.0) }, "{command} masks {selection:?}");
        }
        let mut s = session(canvas, clip);
        select(&mut s, selection);
        assert_eq!(pasted(&mut s, "edit.paste", json!({})), Rect::from_xywh(at.0, at.1, clip.0, clip.1), "as a plain paste");
    }
}

#[test]
fn a_clipboard_larger_than_the_canvas_starts_at_its_corner() {
    for command in COMMANDS {
        let mut s = session((200, 150), (400, 300));
        select(&mut s, Rect::new(10, 10, 60, 60));
        assert_eq!(pasted(&mut s, command, json!({})), Rect::new(0, 0, 400, 300), "{command}");
    }
}

#[test]
fn an_explicit_centre_and_a_targeted_mask_keep_their_place() {
    let selection = Rect::new(0, 0, 20, 20);
    let mut s = session((400, 300), (100, 100));
    select(&mut s, selection);
    let at = pasted(&mut s, COMMANDS[0], json!({"center": [10, 10]}));
    assert_eq!(at, Rect::new(-40, -40, 60, 60));

    // Into a mask: the clip is white with a black corner, which only a clip moved back onto the
    // canvas would put inside the selection.
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 100, "height": 100, "background": "white"})).unwrap();
    s.edit("corner", |doc, a| {
        let surface = doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap();
        let channels = surface.format().channels();
        surface.fill_rect(Rect::new(0, 0, 30, 30), &[0.0, 0.0, 0.0, 1.0][..channels]);
        Ok(())
    })
    .unwrap();
    s.execute("select.all", json!({})).unwrap();
    s.execute("edit.copy", json!({})).unwrap();
    s.execute("file.new", json!({"width": 400, "height": 300, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.execute("layer.layerMask.hideAll", json!({})).unwrap();
    select(&mut s, selection);
    s.execute(COMMANDS[0], json!({"target": "mask"})).unwrap();
    assert!(active(&s).mask.as_ref().unwrap().value(5, 5) > 0.9, "the middle of the clip lies on the selection");
}
