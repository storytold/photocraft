//! Indexed Color's Previous palette converts with the table of the session's last Local or Master conversion (#29049).

use super::*;

const CMD: &str = "image.mode.indexedColor";

/// A new `mode`/`depth` document of `w`×`h` whose pixel (x, y) is `paint(x, y)` (straight RGBA, 0..=1).
fn new_doc(s: &mut Session, mode: &str, depth: u32, w: i32, h: i32, paint: impl Fn(i32, i32) -> [f32; 4]) {
    s.execute("file.new", json!({"width": w, "height": h, "mode": mode, "depth": depth, "background": "transparent"})).unwrap();
    s.edit("setup", |doc, active| {
        let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        let fmt = surf.format();
        for y in 0..h {
            for x in 0..w {
                surf.write_region(Rect::new(x, y, x + 1, y + 1), &photocraft_raster::from_rgba(&fmt, paint(x, y)));
            }
        }
        Ok(())
    })
    .unwrap();
}

/// A smooth colour ramp: many more colours than a 16-entry table holds.
fn ramp(x: i32, y: i32) -> [f32; 4] {
    [x as f32 / 31.0, y as f32 / 31.0, 1.0 - x as f32 / 62.0, 1.0]
}

/// Other colours than [`ramp`], with a clear column on the left.
fn other(x: i32, y: i32) -> [f32; 4] {
    if x == 0 { [0.0; 4] } else { [1.0 - y as f32 / 15.0, 0.3, x as f32 / 15.0, 1.0] }
}

fn table(s: &Session) -> ColorTable {
    s.active().unwrap().doc.color_table.clone().unwrap()
}

/// A session whose first document was converted with Local (Selective), 16 colours, black and white forced: its table.
fn after_local() -> (Session, Vec<[u8; 3]>) {
    let mut s = crate::session();
    new_doc(&mut s, "rgb", 8, 32, 32, ramp);
    s.execute(CMD, json!({"palette": "selective", "colors": 16, "forced": "blackWhite", "dither": "none"})).unwrap();
    let t = table(&s);
    assert_eq!(t.transparent, None);
    assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t.colors), "a Local conversion remembers its table");
    (s, t.colors)
}

#[test]
fn previous_gives_the_same_table_entry_by_entry() {
    for depth in [8, 16, 32] {
        let (mut s, t) = after_local();
        new_doc(&mut s, "rgb", depth, 16, 16, other);
        // Clear pixels and Transparency on: still no entry added, the clear column is matted (white, as with the box off).
        s.execute(CMD, json!({"palette": "previous", "transparency": true, "dither": "none"})).unwrap();
        let got = table(&s);
        assert_eq!(got.colors, t, "{depth}-bit: the same entries in the same order");
        assert_eq!(got.transparent, None, "{depth}-bit: no transparent entry");
        // The second conversion used Previous, which remembers nothing new.
        assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t));
    }
}

#[test]
fn previous_ignores_colors_and_forced_but_dithers() {
    let (mut s, t) = after_local();
    let mut indices = Vec::new();
    for dither in ["none", "diffusion"] {
        new_doc(&mut s, "rgb", 8, 32, 32, ramp);
        s.execute(CMD, json!({"palette": "previous", "colors": 4, "forced": "primaries", "dither": dither})).unwrap();
        assert_eq!(table(&s).colors, t, "{dither}: colors and forced change nothing");
        let surface = s.active().unwrap().doc.layers[0].surface().unwrap().clone();
        indices
            .push((0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)).collect::<Vec<_>>());
    }
    assert_ne!(indices[0], indices[1], "Dither still applies");
}

#[test]
fn previous_without_an_earlier_table_is_an_error_and_changes_nothing() {
    let mut s = crate::session();
    new_doc(&mut s, "rgb", 8, 8, 8, ramp);
    let before = s.active().unwrap().doc.clone();
    let entries = s.active().unwrap().history.entries().len();
    let err = s.execute(CMD, json!({"palette": "previous"})).unwrap_err().to_string();
    assert!(err.contains("earlier conversion"), "{err}");
    let st = s.active().unwrap();
    assert_eq!(st.doc.mode, ColorMode::Rgb);
    assert_eq!(st.history.entries().len(), entries);
    assert!(st.doc.color_table.is_none());
    assert!(std::sync::Arc::ptr_eq(&st.doc, &before), "the document is untouched");
    // Fixed palettes don't make Previous available.
    for palette in ["exact", "web", "systemMac", "systemWindows", "uniform"] {
        let mut s = crate::session();
        new_doc(&mut s, "rgb", 8, 4, 4, |x, _| [x as f32 / 3.0, 0.0, 0.0, 1.0]);
        s.execute(CMD, json!({"palette": palette})).unwrap();
        assert!(s.edit_state.previous_palette.is_none(), "{palette}");
        new_doc(&mut s, "rgb", 8, 4, 4, ramp);
        assert!(s.execute(CMD, json!({"palette": "previous"})).is_err(), "{palette}");
    }
}

#[test]
fn a_failed_conversion_keeps_the_remembered_table() {
    let (mut s, t) = after_local();
    new_doc(&mut s, "rgb", 8, 32, 32, other);
    // Refused params and a failed edit (Exact over 256 colours).
    assert!(s.execute(CMD, json!({"palette": "adaptive", "colors": 1})).is_err());
    new_doc(&mut s, "rgb", 8, 32, 32, |x, y| [x as f32 / 31.0, y as f32 / 31.0, 0.5, 1.0]);
    assert!(s.execute(CMD, json!({"palette": "exact"})).is_err());
    assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t));
}

#[test]
fn fixed_palettes_leave_the_remembered_table() {
    let (mut s, t) = after_local();
    for palette in ["exact", "web", "systemMac", "systemWindows", "uniform"] {
        new_doc(&mut s, "rgb", 8, 4, 4, |x, _| [x as f32 / 3.0, 0.2, 0.0, 1.0]);
        s.execute(CMD, json!({"palette": palette})).unwrap();
        assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t), "{palette}");
    }
    // A later Local conversion replaces it.
    new_doc(&mut s, "rgb", 8, 16, 16, other);
    s.execute(CMD, json!({"palette": "adaptive", "colors": 8})).unwrap();
    let newer = table(&s);
    let opaque = &newer.colors[..newer.transparent.map_or(newer.colors.len(), usize::from)];
    assert_eq!(s.edit_state.previous_palette.as_deref(), Some(opaque), "without the transparent entry");
}

#[test]
fn previous_survives_undo_and_closing_the_source() {
    let (mut s, t) = after_local();
    assert!(s.undo());
    assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t), "undo");
    let index = s.active_index().unwrap();
    assert!(s.close(index).is_some());
    new_doc(&mut s, "rgb", 8, 16, 16, other);
    s.execute(CMD, json!({"palette": "previous"})).unwrap();
    assert_eq!(table(&s).colors, t, "closing the source");
}

#[test]
fn the_preview_table_param_is_used_before_the_sessions() {
    // A preview runs in a session of its own, which has no remembered table: the dialog passes it.
    let mut s = crate::session();
    new_doc(&mut s, "rgb", 8, 8, 8, ramp);
    let given = ["#ff0000", "#00ff00", "#0000ff"];
    s.execute(CMD, json!({"palette": "previous", "__previousColors": given})).unwrap();
    assert_eq!(table(&s).colors, vec![[255, 0, 0], [0, 255, 0], [0, 0, 255]]);
    assert!(s.edit_state.previous_palette.is_none(), "a Previous conversion remembers nothing");
}

#[test]
fn previous_and_master_refuse_bad_params() {
    let (mut s, _) = after_local();
    new_doc(&mut s, "rgb", 8, 8, 8, ramp);
    let before = s.active().unwrap().doc.clone();
    let too_many: Vec<String> = (0..300).map(|i| format!("#{:06x}", i)).collect();
    for params in [
        json!({"palette": 5}),
        json!({"palette": "masterFoo"}),
        json!({"palette": "previous", "__previousColors": "#ff0000"}),
        json!({"palette": "previous", "__previousColors": []}),
        json!({"palette": "previous", "__previousColors": too_many}),
        json!({"palette": "previous", "__previousColors": ["#ff00"]}),
        json!({"palette": "previous", "__previousColors": ["#gg0000"]}),
        json!({"palette": "previous", "__previousColors": [[255, 0, 0]]}),
        json!({"palette": "previous", "__previousColors": [null]}),
        json!({"palette": "previous", "colors": 1}),
    ] {
        assert!(s.execute(CMD, params.clone()).is_err(), "{params}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &before), "{params}");
    }
}
