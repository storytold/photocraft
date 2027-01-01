//! Indexed Color's Master palettes build one table from the colours of every open document (#29050).

use super::*;

const CMD: &str = "image.mode.indexedColor";
const RED: [u8; 3] = [220, 20, 30];
const BLUE: [u8; 3] = [20, 40, 230];
const GREEN: [u8; 3] = [30, 200, 40];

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

fn f(c: [u8; 3], a: f32) -> [f32; 4] {
    [f32::from(c[0]) / 255.0, f32::from(c[1]) / 255.0, f32::from(c[2]) / 255.0, a]
}

/// Mostly one red with a little deterministic noise: many colours near red, as in the issue's example.
fn red_noise(x: i32, y: i32) -> [f32; 4] {
    let n = ((x * 7919 + y * 104_729) % 41) as f32 / 255.0 - 20.0 / 255.0;
    let [r, g, b, a] = f(RED, 1.0);
    [(r + n).clamp(0.0, 1.0), (g + n).clamp(0.0, 1.0), (b + n).clamp(0.0, 1.0), a]
}

/// Left half blue, right half green.
fn blue_green(x: i32, _: i32) -> [f32; 4] {
    f(if x < 8 { BLUE } else { GREEN }, 1.0)
}

fn table(s: &Session) -> ColorTable {
    s.active().unwrap().doc.color_table.clone().unwrap()
}

fn near(table: &[[u8; 3]], c: [u8; 3], within: u8) -> bool {
    table.iter().any(|e| e.iter().zip(c).all(|(a, b)| a.abs_diff(b) <= within))
}

/// Whether `table` has a blue entry and a green one: what a blue/green document shows as after its colour mode's
/// conversion to the flattened view (a naive CMYK blue is a dull one under the CMYK profile).
fn blue_and_green(table: &[[u8; 3]]) -> bool {
    table.iter().any(|&[r, g, b]| b > r.saturating_add(40) && b > g) && table.iter().any(|&[r, g, b]| g > r.saturating_add(40) && g > b)
}

/// Two documents: red noise (active, index 1) and `other` in `mode`/`depth` (index 0).
fn two_docs(mode: &str, depth: u32, other: impl Fn(i32, i32) -> [f32; 4]) -> Session {
    let mut s = crate::session();
    new_doc(&mut s, mode, depth, 16, 16, other);
    new_doc(&mut s, "rgb", 8, 32, 32, red_noise);
    s
}

#[test]
fn master_table_holds_colours_of_both_documents() {
    for palette in ["masterAdaptive", "masterPerceptual", "masterSelective"] {
        let mut s = two_docs("rgb", 8, blue_green);
        s.execute(CMD, json!({"palette": palette, "colors": 16, "forced": "none", "dither": "none"})).unwrap();
        let t = table(&s).colors;
        assert!(t.len() <= 16, "{palette}: {} entries", t.len());
        // Selective snaps entries near web colours to them (up to 10 levels).
        assert!(near(&t, RED, 40) && near(&t, BLUE, 30) && near(&t, GREEN, 30), "{palette}: {t:?}");
        // Local builds from the active document only.
        let mut local = two_docs("rgb", 8, blue_green);
        local.execute(CMD, json!({"palette": palette.trim_start_matches("master").to_lowercase(), "colors": 16, "forced": "none", "dither": "none"})).unwrap();
        let t = table(&local).colors;
        assert!(!near(&t, BLUE, 30) && !near(&t, GREEN, 30), "{palette}: Local has no blue or green: {t:?}");
    }
}

#[test]
fn other_documents_of_other_modes_and_depths_count_by_their_flattened_view() {
    for (mode, depth) in [("rgb", 16), ("rgb", 32), ("lab", 8), ("lab", 16), ("cmyk", 8), ("cmyk", 16)] {
        let mut s = two_docs(mode, depth, blue_green);
        s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 16, "forced": "none", "dither": "none"})).unwrap();
        let t = table(&s).colors;
        assert!(blue_and_green(&t), "{mode} {depth}: {t:?}");
    }
    for depth in [8, 16] {
        let mut s = two_docs("grayscale", depth, |_, _| [0.5, 0.5, 0.5, 1.0]);
        s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 16, "forced": "none", "dither": "none"})).unwrap();
        let t = table(&s).colors;
        assert!(t.iter().any(|e| e.iter().all(|&v| (80..=180).contains(&v)) && e[0].abs_diff(e[2]) <= 10), "gray {depth}: {t:?}");
    }
    // The active document may be 16-bit too.
    let mut s = crate::session();
    new_doc(&mut s, "rgb", 8, 16, 16, blue_green);
    new_doc(&mut s, "rgb", 16, 32, 32, red_noise);
    s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 16, "forced": "none", "dither": "none"})).unwrap();
    let t = table(&s).colors;
    assert!(near(&t, RED, 40) && near(&t, BLUE, 30) && near(&t, GREEN, 30), "16-bit active: {t:?}");
}

#[test]
fn master_changes_only_the_active_document() {
    let mut s = two_docs("rgb", 8, blue_green);
    let other = &s.documents()[0];
    let (doc, revision, entries, dirty) = (other.doc.clone(), other.revision, other.history.entries().len(), other.is_dirty());
    s.execute(CMD, json!({"palette": "masterSelective", "colors": 16})).unwrap();
    assert_eq!(s.active().unwrap().doc.mode, ColorMode::Indexed);
    let other = &s.documents()[0];
    assert!(std::sync::Arc::ptr_eq(&other.doc, &doc), "pixels and mode");
    assert_eq!(other.doc.mode, ColorMode::Rgb);
    assert_eq!((other.revision, other.history.entries().len(), other.is_dirty()), (revision, entries, dirty));
}

#[test]
fn master_honours_colors_forced_transparency_and_dither() {
    // Forced colours come first and count toward Colors.
    let mut s = two_docs("rgb", 8, blue_green);
    s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 8, "forced": "primaries", "dither": "none"})).unwrap();
    let t = table(&s).colors;
    assert!(t.len() <= 8, "{t:?}");
    for primary in [[0, 0, 0], [255, 255, 255], [255, 0, 0], [0, 255, 0], [0, 0, 255]] {
        assert!(t.contains(&primary), "{primary:?} in {t:?}");
    }
    // Clear pixels of the active document and Transparency on: a transparent entry, within Colors.
    let mut s = crate::session();
    new_doc(&mut s, "rgb", 8, 16, 16, blue_green);
    new_doc(&mut s, "rgb", 8, 32, 32, |x, y| if x < 4 { [0.0; 4] } else { red_noise(x, y) });
    s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 8, "forced": "none", "transparency": true})).unwrap();
    let t = table(&s);
    assert_eq!(t.transparent, Some(7), "{t:?}");
    assert_eq!(t.colors.len(), 8);
    // Dither changes the pixels, as with Local.
    let rows: Vec<Vec<[u8; 4]>> = ["none", "diffusion"]
        .map(|dither| {
            let mut s = two_docs("rgb", 8, blue_green);
            s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 4, "forced": "none", "dither": dither})).unwrap();
            let surface = s.active().unwrap().doc.layers[0].surface().unwrap().clone();
            (0..32).flat_map(|y| (0..32).map(move |x| (x, y))).map(|(x, y)| surface.rgba(x, y).map(|v| (v * 255.0).round() as u8)).collect()
        })
        .into();
    assert_ne!(rows[0], rows[1]);
    // With the same image open twice, Master builds the table Local builds from one.
    for kind in ["Adaptive", "Perceptual", "Selective"] {
        let mut s = crate::session();
        new_doc(&mut s, "rgb", 8, 32, 32, red_noise);
        new_doc(&mut s, "rgb", 8, 32, 32, red_noise);
        s.execute(CMD, json!({"palette": format!("master{kind}"), "colors": 12})).unwrap();
        let mut local = crate::session();
        new_doc(&mut local, "rgb", 8, 32, 32, red_noise);
        local.execute(CMD, json!({"palette": kind.to_lowercase(), "colors": 12})).unwrap();
        assert_eq!(table(&s), table(&local), "{kind}");
    }
}

#[test]
fn master_with_one_document_is_an_error_and_changes_nothing() {
    for palette in ["masterPerceptual", "masterSelective", "masterAdaptive"] {
        let mut s = crate::session();
        new_doc(&mut s, "rgb", 8, 8, 8, red_noise);
        let (doc, entries) = (s.active().unwrap().doc.clone(), s.active().unwrap().history.entries().len());
        let err = s.execute(CMD, json!({"palette": palette})).unwrap_err().to_string();
        assert!(err.contains("two or more open documents"), "{err}");
        assert!(std::sync::Arc::ptr_eq(&s.active().unwrap().doc, &doc));
        assert_eq!(s.active().unwrap().history.entries().len(), entries);
        assert!(s.edit_state.previous_palette.is_none());
    }
}

#[test]
fn master_sets_the_previous_table() {
    let mut s = two_docs("rgb", 8, blue_green);
    s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 16, "forced": "none"})).unwrap();
    let master = table(&s).colors;
    assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&master));
    // Convert the other document with Previous: the same entries.
    assert!(s.set_active(0));
    s.execute(CMD, json!({"palette": "previous"})).unwrap();
    assert_eq!(table(&s).colors, master);
}

#[test]
fn local_palettes_ignore_other_open_documents() {
    for palette in ["selective", "perceptual", "adaptive", "exact", "web", "uniform", "systemMac", "systemWindows"] {
        let params = json!({"palette": palette, "colors": 16});
        let mut one = crate::session();
        new_doc(&mut one, "rgb", 8, 16, 16, |x, y| [x as f32 / 3.0 % 1.0, y as f32 / 3.0 % 1.0, 0.5, 1.0]);
        one.execute(CMD, params.clone()).unwrap();
        let mut two = crate::session();
        new_doc(&mut two, "rgb", 8, 16, 16, blue_green);
        new_doc(&mut two, "rgb", 8, 16, 16, |x, y| [x as f32 / 3.0 % 1.0, y as f32 / 3.0 % 1.0, 0.5, 1.0]);
        two.execute(CMD, params).unwrap();
        assert_eq!(table(&one), table(&two), "{palette}");
    }
}

#[test]
fn merged_histograms_add_the_counts_of_shared_colours() {
    let a = vec![([0, 0, 0], 2), ([1, 2, 3], 1), ([255, 0, 0], u32::MAX)];
    let b = vec![([0, 0, 1], 4), ([1, 2, 3], 5), ([255, 0, 0], 1)];
    assert_eq!(quantize::merge_histograms(&a, &b), vec![([0, 0, 0], 2), ([0, 0, 1], 4), ([1, 2, 3], 6), ([255, 0, 0], u32::MAX)]);
    assert_eq!(quantize::merge_histograms(&a, &[]), a);
    assert_eq!(quantize::merge_histograms(&[], &b), b);
}

#[test]
fn master_as_a_background_job_sets_the_previous_table_when_it_lands() {
    let mut s = two_docs("rgb", 8, blue_green);
    if let crate::jobs::Started::Job(job) = s.start(CMD, json!({"palette": "masterSelective", "colors": 16})).unwrap() {
        s.wait_job(job).unwrap();
    }
    let t = table(&s).colors;
    assert!(blue_and_green(&t), "{t:?}");
    assert_eq!(s.edit_state.previous_palette.as_ref(), Some(&t));
}

#[test]
fn grayscale_documents_count_in_the_same_rgb_as_the_active_one() {
    // The active Grayscale document's samples are converted to working RGB before its palette is built; another
    // Grayscale document's are too, so the same image open twice gives the table Local gives from one.
    let gray = |x: i32, y: i32| {
        let v = (x * 8 + y) as f32 / 255.0;
        [v, v, v, 1.0]
    };
    for depth in [8, 16] {
        let mut s = crate::session();
        // The other document at `depth`; the active one 8-bit (Indexed Color refuses Grayscale 16-bit).
        new_doc(&mut s, "grayscale", depth, 16, 16, gray);
        new_doc(&mut s, "grayscale", 8, 16, 16, gray);
        s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 8, "forced": "none", "dither": "none"})).unwrap();
        let mut local = crate::session();
        new_doc(&mut local, "grayscale", 8, 16, 16, gray);
        local.execute(CMD, json!({"palette": "adaptive", "colors": 8, "forced": "none", "dither": "none"})).unwrap();
        assert_eq!(table(&s), table(&local), "{depth}-bit");
    }
}

#[test]
fn forced_colours_that_fill_the_table_read_no_other_document() {
    let mut s = two_docs("rgb", 8, blue_green);
    s.execute(CMD, json!({"palette": "masterAdaptive", "colors": 2, "forced": "blackWhite"})).unwrap();
    assert_eq!(table(&s).colors, vec![[0, 0, 0], [255, 255, 255]]);
}
