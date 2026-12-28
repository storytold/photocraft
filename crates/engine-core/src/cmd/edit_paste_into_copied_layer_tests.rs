//! #29692: Paste Into and Paste Outside refuse a pixel or type layer copied without a selection.

use super::*;

const COMMANDS: [&str; 2] = ["edit.pasteSpecial.pasteInto", "edit.pasteSpecial.pasteOutside"];

/// A Background, a painted pixel layer and, when `text`, an active type layer.
fn session(text: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
    s.execute("layer.new.layer", json!({})).unwrap();
    s.edit("paint", |doc, a| {
        doc.layer_mut(a.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(5, 5, 25, 25), &[1.0, 0.0, 0.0, 1.0]);
        Ok(())
    })
    .unwrap();
    if text {
        s.execute("type.create", json!({"text": "Type", "x": 5, "y": 20})).unwrap();
    }
    s
}

fn select(s: &mut Session) {
    s.execute("select.rect", json!({"x": 10, "y": 10, "width": 10, "height": 10})).unwrap();
}

fn counts(s: &Session) -> (usize, usize) {
    let st = s.active().unwrap();
    (st.doc.walk().len(), st.history.past_len())
}

/// The active layer's mask over the canvas.
fn mask(s: &Session) -> Vec<f32> {
    let st = s.active().unwrap();
    st.doc.layer(st.active_layer.unwrap()).unwrap().mask.as_ref().unwrap().surface.read_region(Rect::new(0, 0, 60, 40))
}

#[test]
fn a_layer_copied_whole_is_refused_until_pixels_are_copied() {
    for text in [false, true] {
        for command in COMMANDS {
            let mut s = session(text);
            s.execute("edit.copy", json!({})).unwrap();
            select(&mut s);
            let before = counts(&s);
            assert!(!s.is_enabled(command), "text {text}: {command} is greyed");
            let refusal = s.execute(command, json!({})).unwrap_err().to_string();
            assert!(refusal.contains("whole layer"), "text {text}: {command}: {refusal}");
            assert_eq!(counts(&s), before, "text {text}: {command} changed nothing");
            for paste in ["edit.paste", "edit.pasteSpecial.pasteInPlace"] {
                assert!(s.is_enabled(paste), "text {text}: {paste} stays available");
            }

            // The same layer copied with a selection is pixels again.
            s.execute("edit.copy", json!({})).unwrap();
            s.execute(command, json!({})).unwrap();
            assert_eq!(counts(&s).0, before.0 + 1, "text {text}: {command} works again");
        }
    }
}

/// A document that keeps no layers takes a whole-layer clipboard's pixels, so nothing is refused there.
#[test]
fn a_layer_copied_whole_pastes_as_pixels_into_an_indexed_document() {
    for text in [false, true] {
        for (command, label) in COMMANDS.into_iter().zip(["Paste Into", "Paste Outside"]) {
            let mut s = session(text);
            s.execute("edit.copy", json!({})).unwrap();
            s.execute("file.new", json!({"width": 60, "height": 40, "background": "white"})).unwrap();
            s.execute("image.mode.indexedColor", json!({"palette": "exact", "forced": "none", "dither": "none", "transparency": false})).unwrap();
            select(&mut s);
            let (layers, steps) = counts(&s);
            assert!(s.is_enabled(command), "text {text}: {command}");
            s.execute(command, json!({})).unwrap();
            assert_eq!(counts(&s), (layers + 1, steps + 1), "text {text}: {command}");
            assert_eq!(s.active().unwrap().history.entries().last().map(|e| e.as_str()), Some(label), "text {text}: {command}");
        }
    }
}

#[test]
fn merged_pixels_unmeasured_layers_and_a_mask_target_still_paste() {
    for command in COMMANDS {
        let mut s = session(false);
        s.execute("edit.copyMerged", json!({})).unwrap();
        select(&mut s);
        let (layers, steps) = counts(&s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(counts(&s), (layers + 1, steps + 1), "Copy Merged: {command}");

        // Two layers copied together.
        let mut s = session(false);
        let ids: Vec<u64> = s.active().unwrap().doc.layers.iter().map(|l| l.id.0).collect();
        s.execute("layer.select", json!({"layers": ids})).unwrap();
        s.execute("edit.copy", json!({})).unwrap();
        assert_eq!(s.clipboard.as_ref().unwrap().layers.as_ref().unwrap().layers.len(), 2);
        select(&mut s);
        let (layers, _) = counts(&s);
        s.execute(command, json!({})).unwrap();
        assert_eq!(counts(&s).0, layers + 2, "two layers: {command}");

        // A whole pixel layer into the layer's mask, targeted in the Channels panel as the menu reads it or named.
        for named in [false, true] {
            let mut s = session(false);
            s.execute("edit.copy", json!({})).unwrap();
            s.execute("layer.layerMask.revealAll", json!({})).unwrap();
            select(&mut s);
            if !named {
                s.execute("channel.target", json!({"channel": "mask"})).unwrap();
                assert!(s.is_enabled(command), "{command} with the mask targeted");
            }
            let (before, (layers, steps)) = (mask(&s), counts(&s));
            s.execute(command, if named { json!({"target": "mask"}) } else { json!({}) }).unwrap();
            assert_eq!(counts(&s), (layers, steps + 1), "{command} into the mask, named {named}");
            assert_ne!(mask(&s), before, "{command} changed the mask, named {named}");
        }

        // And into one colour channel.
        let mut s = session(false);
        s.execute("edit.copy", json!({})).unwrap();
        s.execute("channel.target", json!({"channel": "red"})).unwrap();
        select(&mut s);
        assert!(s.is_enabled(command), "{command} with a colour channel targeted");
        let layers = counts(&s).0;
        s.execute(command, json!({})).unwrap();
        assert_eq!(counts(&s).0, layers, "{command} into a colour channel");
    }
}
