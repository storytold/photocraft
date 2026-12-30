//! #17746: in an Indexed Color document the Paint Bucket fills with the colour-table entry
//! nearest to the foreground (plain RGB distance, ties to the lower index), uniform over the
//! region, never the transparent entry, and Anti-alias has no effect, so no colour outside the
//! table is written.
//!
//! The issue's test document: RGB/8 160 x 40, 16 patches of 20 x 20 (8 per row), converted with an
//! Exact palette, Forced None, Dither None and no transparency. The fill target is patch 0, grey 128.

use photocraft_geom::Rect;
use serde_json::{Value, json};

use crate::Session;

const PATCHES: [[u8; 3]; 16] = [
    [128, 128, 128],
    [255, 0, 0],
    [0, 0, 255],
    [255, 255, 255],
    [0, 0, 0],
    [200, 200, 0],
    [0, 160, 160],
    [160, 0, 160],
    [90, 40, 20],
    [40, 90, 20],
    [20, 40, 90],
    [250, 180, 120],
    [120, 250, 180],
    [180, 120, 250],
    [60, 60, 60],
    [200, 200, 200],
];

fn rgba(c: [u8; 3]) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, 1.0]
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// Paints `areas` into a new RGB/8 document and converts it to Indexed Color with an exact palette.
fn indexed(width: u32, height: u32, background: &str, areas: &[(Rect, [u8; 3])], transparency: bool) -> Session {
    let mut s = crate::session();
    s.execute("file.new", json!({"width": width, "height": height, "background": background})).unwrap();
    s.edit("setup", |doc, active| {
        let surface = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
        for (r, c) in areas {
            surface.fill_rect(*r, &rgba(*c));
        }
        Ok(())
    })
    .unwrap();
    // With Transparency the palette is Adaptive, which keeps these few colours as exactly.
    let palette = if transparency { "adaptive" } else { "exact" };
    s.execute("image.mode.indexedColor", json!({"palette": palette, "dither": "none", "forced": "none", "transparency": transparency})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, photocraft_color::ColorMode::Indexed);
    if transparency {
        // The Index layer has the Background traits (#29076); an opacity below 1 makes it an ordinary layer, which these
        // tests paint, and the opacity goes back to 1 afterwards.
        let index = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": index.0, "opacity": 0.5})).unwrap();
        s.execute("layer.setProps", json!({"layer": index.0, "opacity": 1.0})).unwrap();
        assert!(!s.active().unwrap().doc.is_background(index), "the Index layer is an ordinary layer");
    }
    s
}

fn patches() -> Session {
    let areas: Vec<(Rect, [u8; 3])> = PATCHES
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let (x, y) = ((i % 8) as i32 * 20, (i / 8) as i32 * 20);
            (Rect::new(x, y, x + 20, y + 20), *c)
        })
        .collect();
    indexed(160, 40, "white", &areas, false)
}

/// The active layer's pixels as 8-bit RGBA levels, row by row.
fn levels(s: &Session) -> Vec<[u8; 4]> {
    let d = s.active().unwrap();
    let surface = d.doc.layer(d.active_layer.unwrap()).unwrap().surface().unwrap();
    let b = d.doc.bounds();
    (b.y0..b.y1).flat_map(|y| (b.x0..b.x1).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)).collect()
}

fn opaque(c: [u8; 3]) -> [u8; 4] {
    [c[0], c[1], c[2], 255]
}

fn fill(s: &mut Session, x: i32, y: i32, color: [u8; 3], extra: Value) {
    let mut p = json!({"x": x, "y": y, "color": hex(color), "tolerance": 32, "contiguous": true, "antiAlias": true});
    for (k, v) in extra.as_object().unwrap() {
        p[k] = v.clone();
    }
    s.execute("paint.bucket", p).unwrap();
}

#[test]
fn each_foreground_fills_the_nearest_palette_entry_over_the_patch() {
    let cases = [
        ([0, 255, 0], [40, 90, 20]),
        ([100, 100, 100], [128, 128, 128]),
        ([150, 150, 150], [128, 128, 128]),
        ([24, 37, 48], [20, 40, 90]),
        ([165, 77, 202], [180, 120, 250]),
        ([187, 29, 109], [160, 0, 160]),
        ([250, 180, 120], [250, 180, 120]),
    ];
    let mut s = patches();
    let (table, foreground) = (s.active().unwrap().doc.color_table.clone(), s.tools.foreground);
    let before = levels(&s);
    for (color, want) in cases {
        let steps = s.active().unwrap().history.past_len();
        fill(&mut s, 10, 10, color, json!({}));
        let after = levels(&s);
        for (i, (a, b)) in after.iter().zip(&before).enumerate() {
            let (x, y) = (i % 160, i / 160);
            if x < 20 && y < 20 {
                assert_eq!(*a, opaque(want), "{color:?} at ({x}, {y})");
            } else {
                assert_eq!(a, b, "{color:?}: ({x}, {y}) is outside the patch");
            }
        }
        assert_eq!(s.active().unwrap().history.past_len(), steps + 1, "{color:?}: one history state");
        assert_eq!(s.active().unwrap().doc.color_table, table, "{color:?}: the colour table is unchanged");
        s.execute("edit.undo", json!({})).unwrap();
    }
    assert_eq!(s.tools.foreground, foreground, "the foreground colour is unchanged");
}

/// With Anti-alias on, the red patch next to the target keeps its colour, and every pixel stays in
/// the palette (the RGB fill softens that edge with a colour of its own).
#[test]
fn anti_alias_has_no_effect() {
    let mut s = patches();
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    let before = levels(&s);
    fill(&mut s, 10, 10, [0, 255, 0], json!({"antiAlias": true}));
    let after = levels(&s);
    let changed = after.iter().zip(&before).enumerate().filter(|(_, (a, b))| a != b).map(|(i, _)| (i % 160, i / 160));
    assert!(changed.clone().all(|(x, y)| x < 20 && y < 20), "only the target patch changes: {:?}", changed.collect::<Vec<_>>());
    assert!(after.iter().all(|p| p[3] == 255 && table.colors.contains(&[p[0], p[1], p[2]])), "every pixel is a palette colour");
}

/// (159, 187, 146) is exactly as near (200, 200, 200) as (128, 128, 128): the entry with the lower
/// index wins, whichever of the two it is.
#[test]
fn exact_ties_take_the_lower_palette_index() {
    for (table, want) in [([[0, 0, 0], [200, 200, 200], [128, 128, 128]], [200, 200, 200]), ([[0, 0, 0], [128, 128, 128], [200, 200, 200]], [128, 128, 128])] {
        let mut s = indexed(8, 8, "white", &[(Rect::new(0, 0, 8, 8), [0, 0, 0])], false);
        s.execute("image.mode.colorTable", json!({"colors": table.map(hex)})).unwrap();
        assert!(levels(&s).iter().all(|p| *p == opaque([0, 0, 0])), "{table:?}: the canvas is black");
        fill(&mut s, 4, 4, [159, 187, 146], json!({}));
        assert!(levels(&s).iter().all(|p| *p == opaque(want)), "{table:?}: {:?}", levels(&s)[0]);
    }
}

/// A palette whose transparent entry stores white: a white fill takes the nearest opaque entry
/// instead, over an opaque patch and over the transparent area, which becomes opaque.
#[test]
fn the_transparent_entry_is_never_written() {
    let mut s = indexed(40, 20, "transparent", &[(Rect::new(0, 0, 10, 20), [128, 128, 128]), (Rect::new(10, 0, 20, 20), [250, 250, 250])], true);
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    let t = usize::from(table.transparent.expect("a transparent entry"));
    assert_eq!(table.colors[t], [255, 255, 255], "the transparent entry stores white");
    assert!(levels(&s)[39][3] == 0, "the right half is transparent");

    fill(&mut s, 30, 10, [255, 255, 255], json!({"antiAlias": false}));
    for (x, p) in levels(&s).iter().enumerate().take(40).skip(20) {
        assert_eq!(*p, opaque([250, 250, 250]), "({x}, 0): the transparent area takes the nearest opaque entry");
    }
    s.execute("edit.undo", json!({})).unwrap();

    fill(&mut s, 5, 10, [255, 255, 255], json!({}));
    assert_eq!(levels(&s)[5], opaque([250, 250, 250]), "the grey patch takes the nearest opaque entry");
}

/// A blend mode mixes the entry with the patch (Multiply of (40, 90, 20) over grey 128 is a colour
/// of its own): the filled pixels still end up in the palette.
#[test]
fn a_blend_mode_fill_stays_in_the_palette() {
    let mut s = patches();
    let table = s.active().unwrap().doc.color_table.clone().unwrap();
    let before = levels(&s);
    fill(&mut s, 10, 10, [0, 255, 0], json!({"mode": "multiply"}));
    let after = levels(&s);
    assert_ne!(after, before, "the fill changed the patch");
    assert!(after.iter().all(|p| p[3] == 255 && table.colors.contains(&[p[0], p[1], p[2]])), "every pixel is a palette colour");
}

/// The Index layer of a transparent Indexed Color document has its transparency locked whichever palette made
/// the transparent entry (#29076), so the Brush, Paint Bucket and Edit › Fill leave its clear pixels clear, as they do
/// after an Exact conversion. The Eraser keeps the lock and paints the background colour. An opacity below 1 makes the
/// layer an ordinary one, which these tools paint over its clear pixels.
mod index_layer {
    use photocraft_geom::Rect;
    use serde_json::json;

    use crate::Session;

    /// A 5 × 1 transparent document with an opaque red pixel at x = 0 and an opaque blue one at x = 4, converted with
    /// the default (Selective) palette. Pixels 1 to 3 are clear.
    fn selective() -> Session {
        let mut s = crate::session();
        s.execute("file.new", json!({"width": 5, "height": 1, "background": "transparent"})).unwrap();
        s.edit("setup", |doc, active| {
            let surf = doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap();
            let fmt = surf.format();
            surf.write_region(Rect::new(0, 0, 1, 1), &photocraft_raster::from_rgba(&fmt, [1.0, 0.0, 0.0, 1.0]));
            surf.write_region(Rect::new(4, 0, 5, 1), &photocraft_raster::from_rgba(&fmt, [0.0, 0.0, 1.0, 1.0]));
            Ok(())
        })
        .unwrap();
        s.execute("image.mode.indexedColor", json!({"colors": 8, "forced": "none", "dither": "none", "transparency": true})).unwrap();
        let st = s.active().unwrap();
        let layer = st.doc.layer(st.active_layer.unwrap()).unwrap();
        assert!(layer.locks.transparency, "the Index layer has its transparency locked");
        assert_eq!(layer.surface().unwrap().rgba(3, 0)[3], 0.0, "the pixel starts clear");
        s
    }

    /// [`selective`] with the Index layer made an ordinary layer (opacity 0.5, then 1.0 again).
    fn ordinary() -> Session {
        let mut s = selective();
        let index = s.active().unwrap().active_layer.unwrap();
        s.execute("layer.setProps", json!({"layer": index.0, "opacity": 0.5})).unwrap();
        s.execute("layer.setProps", json!({"layer": index.0, "opacity": 1.0})).unwrap();
        assert!(!s.active().unwrap().doc.is_background(index), "the layer is ordinary");
        s
    }

    fn alpha(s: &Session, x: i32) -> f32 {
        let st = s.active().unwrap();
        st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 0)[3]
    }

    fn table_has(s: &Session, x: i32) -> bool {
        let st = s.active().unwrap();
        let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(x, 0);
        let rgb = [px[0], px[1], px[2]].map(|v| (v * 255.0).round() as u8);
        st.doc.color_table.as_ref().unwrap().colors.contains(&rgb)
    }

    #[test]
    fn the_brush_paints_a_clear_pixel() {
        let mut s = ordinary();
        s.execute("paint.stroke", json!({"points": [[3, 0]], "size": 1, "hardness": 1.0, "opacity": 1.0, "color": "#ff0000"})).unwrap();
        assert!(alpha(&s, 3) > 0.0, "the stroke painted the clear pixel");
        assert!(table_has(&s, 3), "with a colour of the table");
    }

    #[test]
    fn the_paint_bucket_fills_the_clear_area() {
        let mut s = ordinary();
        s.execute("paint.bucket", json!({"x": 3, "y": 0, "color": "#ff0000", "tolerance": 0, "contiguous": true, "antiAlias": false})).unwrap();
        assert!(alpha(&s, 3) > 0.0 && alpha(&s, 1) > 0.0, "the clear area took a colour");
    }

    #[test]
    fn edit_fill_paints_the_clear_pixels_unless_it_preserves_transparency() {
        let mut s = ordinary();
        s.execute("edit.fill", json!({"color": "#ff0000", "preserveTransparency": true})).unwrap();
        assert_eq!(alpha(&s, 3), 0.0, "Preserve Transparency keeps the pixel clear");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        assert!(alpha(&s, 3) > 0.0, "a plain fill paints it");
    }

    #[test]
    fn the_brush_leaves_a_clear_pixel_clear_and_paints_an_opaque_one() {
        let mut s = selective();
        s.execute("paint.stroke", json!({"points": [[3, 0]], "size": 1, "hardness": 1.0, "opacity": 1.0, "color": "#ff0000"})).unwrap();
        assert_eq!(alpha(&s, 3), 0.0, "the transparency lock keeps the clear pixel clear");
        s.execute("paint.stroke", json!({"points": [[0, 0]], "size": 1, "hardness": 1.0, "opacity": 1.0, "color": "#ff0000"})).unwrap();
        assert_eq!(alpha(&s, 0), 1.0, "the opaque pixel stays opaque");
        assert!(table_has(&s, 0), "with a colour of the table");
        s.execute("paint.stroke", json!({"points": [[0, 0]], "size": 1, "hardness": 1.0, "opacity": 1.0, "color": "#0000ff"})).unwrap();
        let st = s.active().unwrap();
        let px = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap().rgba(0, 0);
        assert_eq!(px[3], 1.0, "the opaque pixel stays opaque");
        assert!(px[2] > 0.9 && px[0] < 0.1, "the stroke wrote the second palette colour over the red pixel: {px:?}");
    }

    #[test]
    fn the_paint_bucket_leaves_the_clear_area_clear() {
        let mut s = selective();
        s.execute("paint.bucket", json!({"x": 3, "y": 0, "color": "#ff0000", "tolerance": 0, "contiguous": true, "antiAlias": false})).unwrap();
        assert!(alpha(&s, 3) == 0.0 && alpha(&s, 1) == 0.0, "the clear area stays clear");
    }

    #[test]
    fn edit_fill_leaves_the_clear_pixels_clear() {
        let mut s = selective();
        s.execute("edit.fill", json!({"color": "#ff0000", "preserveTransparency": true})).unwrap();
        assert_eq!(alpha(&s, 3), 0.0, "Preserve Transparency keeps the pixel clear");
        s.execute("edit.fill", json!({"color": "#ff0000"})).unwrap();
        assert_eq!(alpha(&s, 3), 0.0, "a plain fill keeps it clear under the lock");
    }

    #[test]
    fn the_eraser_still_paints_the_background_colour_and_keeps_the_pixel() {
        let mut s = selective();
        s.execute("paint.stroke", json!({"erase": true, "points": [[0, 0]], "size": 1, "hardness": 1.0, "opacity": 1.0})).unwrap();
        assert_eq!(alpha(&s, 0), 1.0, "the eraser cannot remove the opacity of the locked layer");
    }
}
