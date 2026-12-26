//! Match Font's recognition (#17511): rasterized text ranks its own face first, the bigger text
//! decides, every colour mode reads the same, and odd boxes never panic.

use photocraft_color::{ColorMode, PixelFormat, SampleType};
use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, TextRun};
use photocraft_geom::{Affine, Rect};
use photocraft_raster::{Interrupt, Surface};

use crate::TextEngine;
use crate::match_font::{FontMatch, MatchFontError, MatchFontJob, MatchScript, recognize_fonts};

const CANVAS: Rect = Rect::new(0, 0, 1000, 500);

/// One line of text: family, weight, size (px at 72 dpi), baseline y.
type Line<'a> = (&'a str, u16, f32, f64);

/// A white 1000×500 RGBA8 composite with the lines drawn on it in black, as pixels only.
fn composite(lines: &[Line]) -> Surface {
    let mut engine = TextEngine::new();
    let mut s = Surface::with_default(PixelFormat::RGBA8, &[1.0, 1.0, 1.0, 1.0]);
    s.fill_rect(CANVAS, &[1.0, 1.0, 1.0, 1.0]);
    for &(family, weight, size, baseline) in lines {
        let text = "Handgloves Quiz 2048";
        let style = CharStyle { font_family: family.into(), weight, size_pt: size, ..Default::default() };
        let layer =
            TextLayer { text: text.into(), runs: vec![TextRun { len: text.len(), style }], transform: Affine::translate(40.0, baseline), ..Default::default() };
        let (_, r) = engine.render(&layer, 72.0, PixelFormat::RGBA8);
        let rect = r.rect.intersect(&CANVAS);
        for y in rect.y0..rect.y1 {
            for x in rect.x0..rect.x1 {
                let a = r.surface.rgba(x, y)[3];
                let under = s.rgba(x, y)[0];
                let v = under * (1.0 - a);
                s.write_pixel(x, y, &[v, v, v, 1.0]);
            }
        }
    }
    s
}

/// An engine with the four bundled faces only: a search draws every face it ranks, and CI builds
/// with craft-fonts have many more.
pub(crate) fn small_engine() -> TextEngine {
    let mut engine = TextEngine::new();
    engine.fonts.fcx.collection.clear();
    for (_, bytes) in crate::fonts::BUNDLED {
        engine.fonts.register_font_data(bytes.to_vec());
    }
    engine
}

fn search(s: &Surface, area: Rect) -> Vec<FontMatch> {
    search_with(&mut small_engine(), s, area)
}

fn search_with(engine: &mut TextEngine, s: &Surface, area: Rect) -> Vec<FontMatch> {
    match recognize_fonts(engine, s, CANVAS, area, MatchScript::Roman, &Interrupt::NONE) {
        Ok(found) => found,
        Err(e) => panic!("search failed: {e}"),
    }
}

fn position(found: &[FontMatch], family: &str, style: &str) -> usize {
    let key = |s: &str| s.to_lowercase().replace([' ', '-'], "");
    found.iter().position(|m| m.family == family && key(&m.style) == key(style)).unwrap_or(usize::MAX)
}

#[test]
fn rasterized_text_ranks_its_own_family_first() {
    // The one search of every font of the build, so it takes seconds; both samples share its shapes.
    let mut engine = TextEngine::new();
    for family in ["JetBrains Mono", "Inter"] {
        let found = search_with(&mut engine, &composite(&[(family, 400, 72.0, 200.0)]), CANVAS);
        assert!(!found.is_empty() && found.len() <= 10, "{family}: {found:?}");
        assert_eq!(found[0].family, family, "{found:?}");
    }
}

#[test]
fn a_bold_sample_ranks_the_bold_style_above_regular() {
    let found = search(&composite(&[("Inter", 600, 72.0, 200.0)]), CANVAS);
    let (bold, regular) = (position(&found, "Inter", "SemiBold"), position(&found, "Inter", "Regular"));
    assert!(bold < regular, "{found:?}");
    let found = search(&composite(&[("Inter", 400, 72.0, 200.0)]), CANVAS);
    let (bold, regular) = (position(&found, "Inter", "SemiBold"), position(&found, "Inter", "Regular"));
    assert!(regular < bold, "{found:?}");
}

#[test]
fn the_bigger_text_decides() {
    for (big, small) in [("JetBrains Mono", "Inter"), ("Inter", "JetBrains Mono")] {
        let found = search(&composite(&[(big, 400, 96.0, 180.0), (small, 400, 40.0, 320.0)]), CANVAS);
        assert_eq!(found.first().map(|m| m.family.as_str()), Some(big), "{found:?}");
    }
}

#[test]
fn another_colour_mode_and_depth_ranks_the_same_first_font() {
    let rgb = composite(&[("JetBrains Mono", 400, 72.0, 200.0)]);
    let first = search(&rgb, CANVAS).first().map(|m| (m.family.clone(), m.style.clone()));
    assert!(first.is_some());
    // Fewer and more channels than RGB, with and without alpha.
    for format in [PixelFormat::new(ColorMode::Grayscale, SampleType::U16, false), PixelFormat::CMYKA8] {
        let found = search(&rgb.convert(format), CANVAS);
        assert_eq!(found.first().map(|m| (m.family.clone(), m.style.clone())), first, "{format:?}");
    }
}

#[test]
fn a_box_without_text_finds_no_fonts() {
    let white = composite(&[]);
    assert!(search(&white, CANVAS).is_empty());
    // Beside the text on the same canvas.
    let text = composite(&[("Inter", 400, 72.0, 120.0)]);
    assert!(search(&text, Rect::new(0, 300, 1000, 500)).is_empty());
}

#[test]
fn hostile_boxes_and_no_fonts_never_panic() {
    let s = composite(&[("Inter", 400, 72.0, 200.0)]);
    let mut engine = small_engine();
    let boxes = [
        Rect::new(10, 10, 10, 10),
        Rect::new(500, 300, 100, 50),
        Rect::new(2000, 2000, 3000, 3000),
        Rect::new(-500, -500, -1, -1),
        Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX),
    ];
    for area in boxes {
        let r = recognize_fonts(&mut engine, &s, CANVAS, area, MatchScript::Roman, &Interrupt::NONE);
        assert!(r.is_err() || r.is_ok_and(|f| f.len() <= 10), "{area:?}");
    }
    // A canvas larger than any document is refused, not read.
    let huge = Rect::new(i32::MIN, i32::MIN, i32::MAX, i32::MAX);
    assert_eq!(recognize_fonts(&mut engine, &s, huge, huge, MatchScript::Japanese, &Interrupt::NONE), Err(MatchFontError::TooLarge));
    // No fonts to rank.
    engine.fonts.match_cache = Some(Box::new(crate::match_font::MatchCache::new(MatchScript::Roman, Vec::new())));
    assert_eq!(recognize_fonts(&mut engine, &s, CANVAS, CANVAS, MatchScript::Roman, &Interrupt::NONE), Ok(Vec::new()));
}

#[test]
fn the_search_runs_on_its_own_thread_and_can_be_cancelled() {
    let s = composite(&[("Inter", 400, 72.0, 200.0)]);
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let job = MatchFontJob::spawn(
        move || {
            let _ = gate.recv();
            small_engine()
        },
        s,
        CANVAS,
        CANVAS,
        MatchScript::Roman,
    );
    // The engine isn't built yet: spawning returned without waiting for the search.
    assert!(job.try_result().is_none());
    job.cancel();
    let _ = go.send(());
    assert_eq!(job.wait(), Err(MatchFontError::Cancelled));
}

#[test]
fn the_japanese_option_ranks_only_fonts_with_japanese() {
    // Latin text, but neither bundled family has kana: they drop out of a Japanese search.
    let s = composite(&[("Inter", 400, 72.0, 200.0)]);
    let mut engine = TextEngine::new();
    let found = recognize_fonts(&mut engine, &s, CANVAS, CANVAS, MatchScript::Japanese, &Interrupt::NONE);
    let found = found.unwrap_or_else(|e| panic!("search failed: {e}"));
    assert!(found.len() <= 10);
    assert!(found.iter().all(|m| m.family != "Inter" && m.family != "JetBrains Mono"), "{found:?}");
}

#[test]
fn changing_the_box_reuses_shapes_but_not_scores() {
    use crate::match_font::TEMPLATE_DRAWS;
    let s = composite(&[("Inter", 400, 72.0, 120.0), ("JetBrains Mono", 400, 72.0, 360.0)]);
    let top = Rect::new(0, 0, 1000, 200);
    let bottom = Rect::new(0, 200, 1000, 500);
    let expected = search(&s, bottom);
    let mut engine = small_engine();
    let first = recognize_fonts(&mut engine, &s, CANVAS, top, MatchScript::Roman, &Interrupt::NONE).unwrap();
    let draws = TEMPLATE_DRAWS.get();
    let second = recognize_fonts(&mut engine, &s, CANVAS, bottom, MatchScript::Roman, &Interrupt::NONE).unwrap();
    assert_ne!(first, second);
    assert_eq!(second, expected);
    assert_eq!(TEMPLATE_DRAWS.get(), draws, "a new box redrew the same faces");
}

#[test]
fn changing_boxes_during_the_scan_only_returns_the_latest_result() {
    let s = composite(&[("Inter", 400, 72.0, 120.0)]);
    let empty = Rect::new(0, 300, 1000, 500);
    let (started, scanning) = std::sync::mpsc::channel();
    let (release, gate) = std::sync::mpsc::channel();
    let mut job = MatchFontJob::spawn(
        move || {
            started.send(()).unwrap();
            gate.recv().unwrap();
            small_engine()
        },
        s.clone(),
        CANVAS,
        empty,
        MatchScript::Roman,
    );
    scanning.recv().unwrap();
    job.restart(s.clone(), CANVAS, CANVAS, MatchScript::Japanese);
    job.restart(s.clone(), CANVAS, CANVAS, MatchScript::Roman);
    release.send(()).unwrap();
    assert_eq!(job.wait(), Ok(search(&s, CANVAS)));
    job.restart(s.clone(), CANVAS, empty, MatchScript::Roman);
    assert_eq!(job.wait(), Ok(Vec::new()));
    job.restart(s, CANVAS, CANVAS, MatchScript::Japanese);
    // No bundled face has kana.
    assert_eq!(job.wait(), Ok(Vec::new()));
}

#[test]
fn registering_another_face_invalidates_the_search() {
    let s = composite(&[("Inter", 400, 72.0, 120.0)]);
    let mut engine = small_engine();
    let find = |engine: &mut TextEngine| recognize_fonts(engine, &s, CANVAS, CANVAS, MatchScript::Roman, &Interrupt::NONE).unwrap();
    let before = find(&mut engine);
    let alias = "A Newly Registered Face";
    engine.register_font_data_as(crate::fonts::INTER_REGULAR.to_vec(), alias);
    assert!(!before.iter().any(|m| m.family == alias));
    assert!(find(&mut engine).iter().any(|m| m.family == alias));
}
