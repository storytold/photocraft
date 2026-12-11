//! #18436: Use Legacy Channel Shortcuts in RGB, CMYK, Lab and Grayscale documents. ⌘` targets the composite (Gray in
//! Grayscale), ⌘1… the colour channels and then the alpha channels up to ⌘9, a key past the last channel changes
//! nothing, and ⌥ with a channel key loads that channel as a selection ("Load Selection"), saying when nothing ends
//! up more than half selected. Each key runs the command [`legacy_channel_shortcuts`] gives it, as the shell's
//! keymap does.

use super::*;
use crate::prefs::{legacy_channel_layout, legacy_channel_shortcuts};

/// A 20×10 `mode` document with `alphas` alpha channels and the setting on.
fn document(mode: &str, alphas: usize) -> Session {
    sized(mode, alphas, 20, 10)
}

fn sized(mode: &str, alphas: usize, width: u32, height: u32) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "mode": mode, "background": "white"})).unwrap();
    for _ in 0..alphas {
        s.execute("channel.new", json!({})).unwrap();
    }
    s.execute("prefs.set", json!({"path": "useLegacyChannelShortcuts", "value": true})).unwrap();
    s
}

/// What `key` (in our notation) runs in the active document, as the legacy keymap binds it.
fn press(s: &mut Session, key: &str) -> std::result::Result<Value, String> {
    let layout = legacy_channel_layout(s.active().unwrap().doc.mode).expect("the mode has legacy channel keys");
    let table = legacy_channel_shortcuts(layout);
    let (_, id) = table.iter().find(|(k, _)| k == key).ok_or_else(|| format!("{key} has no legacy command"))?;
    s.execute(id, json!({})).map_err(|e| e.to_string())
}

fn target(s: &Session) -> ChannelTarget {
    s.active().unwrap().channel_view.target
}

#[test]
fn the_keys_follow_each_mode() {
    use ChannelTarget::{Alpha, Color, Composite};
    let cases: [(&str, &[(&str, ChannelTarget)]); 4] = [
        ("rgb", &[("Cmd+1", Color(0)), ("Cmd+2", Color(1)), ("Cmd+3", Color(2)), ("Cmd+4", Alpha(0)), ("Cmd+`", Composite)]),
        ("cmyk", &[("Cmd+1", Color(0)), ("Cmd+2", Color(1)), ("Cmd+3", Color(2)), ("Cmd+4", Color(3)), ("Cmd+5", Alpha(0)), ("Cmd+`", Composite)]),
        ("lab", &[("Cmd+1", Color(0)), ("Cmd+2", Color(1)), ("Cmd+3", Color(2)), ("Cmd+4", Alpha(0)), ("Cmd+`", Composite)]),
        ("grayscale", &[("Cmd+2", Alpha(0)), ("Cmd+1", Composite), ("Cmd+2", Alpha(0)), ("Cmd+`", Composite)]),
    ];
    for (mode, keys) in cases {
        let mut s = document(mode, 1);
        for &(key, want) in keys {
            press(&mut s, key).unwrap_or_else(|e| panic!("{mode} {key}: {e}"));
            assert_eq!(target(&s), want, "{mode} {key}");
        }
    }
}

#[test]
fn a_key_past_the_last_channel_changes_nothing() {
    for (mode, past) in [("rgb", &["Cmd+5"][..]), ("cmyk", &["Cmd+6"]), ("lab", &["Cmd+5", "Cmd+6"]), ("grayscale", &["Cmd+3", "Cmd+4", "Cmd+5", "Cmd+6"])] {
        let mut s = document(mode, 1);
        press(&mut s, "Cmd+1").unwrap();
        let before = target(&s);
        for key in past {
            let err = press(&mut s, key).expect_err(&format!("{mode} {key} has no channel"));
            assert!(err.contains(&key["Cmd+".len()..]), "the error names the key that was pressed: {mode} {key}: {err}");
            assert_eq!(target(&s), before, "{mode} {key} leaves the target");
        }
    }
}

#[test]
fn the_keys_reach_up_to_cmd_9() {
    let mut s = document("rgb", 7);
    for n in 4..=9 {
        press(&mut s, &format!("Cmd+{n}")).unwrap();
        assert_eq!(target(&s), ChannelTarget::Alpha(n - 4), "Cmd+{n}");
    }
    // Alpha 7 has no key: no legacy key targets it.
    let layout = legacy_channel_layout(s.active().unwrap().doc.mode).unwrap();
    for (key, _) in legacy_channel_shortcuts(layout).iter().filter(|(key, _)| !key.contains("Alt")) {
        press(&mut s, key).unwrap();
        assert_ne!(target(&s), ChannelTarget::Alpha(6), "{key}");
    }
}

/// The measured document: 200×200 RGB, left half red, right half blue, Alpha 1 white in the top half.
fn halves() -> Session {
    let mut s = sized("rgb", 1, 200, 200);
    s.edit("Fixture", |doc, _| {
        let background = doc.background_mut().and_then(|layer| layer.surface_mut()).ok_or_else(|| EngineError::Other("no background".into()))?;
        background.fill_rect(Rect::new(0, 0, 100, 200), &[1.0, 0.0, 0.0, 1.0]);
        background.fill_rect(Rect::new(100, 0, 200, 200), &[0.0, 0.0, 1.0, 1.0]);
        doc.channels[0].surface.fill_rect(Rect::new(0, 0, 200, 100), &[1.0]);
        Ok(())
    })
    .unwrap();
    s
}

/// The selection's level at `(x, y)`, 0 where there is none.
fn selected(s: &Session, x: i32, y: i32) -> f32 {
    s.active().unwrap().doc.selection.as_ref().map_or(0.0, |mask| mask.pixel(x, y)[0])
}

#[test]
fn cmd_alt_with_a_channel_key_loads_that_channel_as_a_selection() {
    // (key, a point inside, a point outside the selection it loads)
    for (key, inside, outside) in [("Cmd+Alt+1", (50, 150), (150, 150)), ("Cmd+Alt+3", (150, 150), (50, 150)), ("Cmd+Alt+4", (150, 50), (150, 150))] {
        let mut s = halves();
        let before = target(&s);
        let reply = press(&mut s, key).unwrap();
        assert!(selected(&s, inside.0, inside.1) > 0.5 && selected(&s, outside.0, outside.1) < 0.5, "{key}");
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Load Selection"), "{key}");
        assert_eq!(reply["noPixelsAbove50Percent"], json!(false), "{key}: fully selected pixels");
        assert_eq!(target(&s), before, "{key} loads without targeting the channel");
    }
}

#[test]
fn a_load_with_nothing_over_half_selected_says_so_and_is_still_recorded() {
    // Green is 0 everywhere: no selection, but the step is recorded.
    let mut s = halves();
    let reply = press(&mut s, "Cmd+Alt+2").unwrap();
    assert_eq!(reply["noPixelsAbove50Percent"], json!(true));
    assert!(s.active().unwrap().doc.selection.is_none());
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Load Selection"));
    // The composite's luminosity: pure red and pure blue are both darker than middle gray, so every pixel is partly
    // selected and none above half.
    let mut s = halves();
    let reply = press(&mut s, "Cmd+Alt+`").unwrap();
    assert_eq!(reply["noPixelsAbove50Percent"], json!(true));
    assert!(selected(&s, 50, 50) > 0.0 && selected(&s, 150, 150) > 0.0, "the selection covers the whole image");
    assert_eq!(s.active().unwrap().history.undo_label(), Some("Load Selection"));
}

#[test]
fn the_loads_follow_the_mode_too() {
    // CMYK ⌥⌘5 and Grayscale ⌥⌘2 are Alpha 1, white in the top half.
    for (mode, key) in [("cmyk", "Cmd+Alt+5"), ("lab", "Cmd+Alt+4"), ("grayscale", "Cmd+Alt+2")] {
        let mut s = document(mode, 1);
        s.edit("Fixture", |doc, _| {
            doc.channels[0].surface.fill_rect(Rect::new(0, 0, 20, 5), &[1.0]);
            Ok(())
        })
        .unwrap();
        press(&mut s, key).unwrap();
        assert!(selected(&s, 10, 2) > 0.5 && selected(&s, 10, 7) < 0.5, "{mode} {key}");
    }
}
