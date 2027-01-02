//! #31472: Roman hanging punctuation. The expected places are the reference application's,
//! measured in box text at both edges.

use photocraft_doc::TextLayer;
use photocraft_doc::text::{CharStyle, Orientation, ParagraphRun, ParagraphStyle, TextAlign, TextDirection, TextRun, TextShape};

use crate::{ClusterInfo, TextEngine, TextLayout};

const SIDE: f32 = 1000.0;

fn layer(text: &str, width: f32, align: TextAlign, hanging_punctuation: bool) -> TextLayer {
    let style = ParagraphStyle { align, hanging_punctuation, ..Default::default() };
    TextLayer {
        text: text.into(),
        font_family: "Inter".into(),
        size_pt: 40.0,
        paragraphs: vec![ParagraphRun { len: text.len(), style }],
        shape: TextShape::Box { x: 0.0, y: 0.0, width, height: SIDE },
        ..Default::default()
    }
}

fn lay(e: &mut TextEngine, text: &str, width: f32, align: TextAlign, hanging: bool) -> TextLayout {
    e.layout(&layer(text, width, align, hanging), 72.0)
}

fn end(c: &ClusterInfo) -> f32 {
    c.x + c.advance
}

/// The text of each line, without the spaces it wraps at or the forced break that ends it.
fn lines<'a>(text: &'a str, l: &TextLayout) -> Vec<&'a str> {
    l.lines.iter().map(|line| text[line.range.clone()].trim_end_matches([' ', '\u{3}'])).collect()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.05
}

#[test]
fn the_outermost_mark_hangs_by_its_share_at_either_edge() {
    let mut e = TextEngine::new();
    let full = ".,-'\"\u{2018}\u{2019}\u{201A}\u{201C}\u{201D}\u{201E}\u{AB}\u{BB}".chars().map(|c| (c, 1.0));
    let half = ":;*\u{2013}\u{2014}\u{2026}".chars().map(|c| (c, 0.5));
    let none = "!?()]/\u{2039}\u{203A}\u{FF0C}".chars().map(|c| (c, 0.0));
    for (mark, share) in full.chain(half).chain(none) {
        // Right edge: the mark stands `share` of its advance outside the box.
        let l = lay(&mut e, &format!("nn{mark}"), SIDE, TextAlign::Right, true);
        let c = l.clusters.last().unwrap();
        assert!(near(end(c) - SIDE, c.advance * share), "{mark:?} ends at {}, {} wide", end(c), c.advance);
        // Left edge.
        let l = lay(&mut e, &format!("{mark}nn"), SIDE, TextAlign::Left, true);
        let c = &l.clusters[0];
        assert!(near(-c.x, c.advance * share), "{mark:?} starts at {}, {} wide", c.x, c.advance);
        assert!(near(l.lines[0].x0, c.x), "the line covers its mark");
    }
    // Only the last of several, along the column in vertical type too; a point line keeps its marks in.
    let mut vertical = layer("nn..", SIDE, TextAlign::Right, true);
    vertical.orientation = Orientation::Vertical;
    for t in [layer("nn..", SIDE, TextAlign::Right, true), vertical] {
        let l = e.layout(&t, 72.0);
        assert!(near(l.clusters.last().unwrap().x, SIDE), "{:?}", l.clusters);
    }
    let point = TextLayer { shape: TextShape::Point, ..layer("nn.", SIDE, TextAlign::Right, true) };
    assert!(near(end(e.layout(&point, 72.0).clusters.last().unwrap()), 0.0));
}

#[test]
fn a_hanging_mark_takes_no_room_when_lines_are_broken() {
    let mut e = TextEngine::new();
    let mut width = |text: &str| lay(&mut e, text, SIDE, TextAlign::Left, false).lines[0].x1;
    // Room for the letters and half a period.
    let room = width("nn nn") + width(".") / 2.0;
    let half = width("nn nn") + width(":") / 2.0 + 0.5;
    for (text, room, off, on) in [
        ("nn nn. nn", room, &["nn", "nn.", "nn"][..], &["nn nn.", "nn"][..]),
        (".nn nn nn", room, &[".nn", "nn nn"], &[".nn nn", "nn"]),
        (".nn nn. nn", room, &[".nn", "nn.", "nn"], &[".nn nn.", "nn"]),
        // Half a colon still needs room, and only one period of two hangs.
        ("nn nn: nn", half, &["nn", "nn:", "nn"], &["nn nn:", "nn"]),
        ("nn nn: nn", half - 1.0, &["nn", "nn:", "nn"], &["nn", "nn:", "nn"]),
        ("nn nn.. nn", room, &["nn", "nn..", "nn"], &["nn", "nn..", "nn"]),
        // A forced break after the mark starts the next line's count anew.
        ("nn nn.\u{3}nn nn. nn", room, &["nn", "nn.", "nn", "nn.", "nn"], &["nn nn.", "nn nn.", "nn"]),
    ] {
        for (hanging, want) in [(false, off), (true, on)] {
            assert_eq!(lines(text, &lay(&mut e, text, room, TextAlign::Left, hanging)), want, "{text:?} hanging {hanging}");
        }
    }
    // A word broken because it is wider than the box keeps its first mark inside.
    let l = lay(&mut e, ".nnnnnnnnnnnn", room, TextAlign::Left, true);
    assert!(l.lines.len() > 1 && near(l.clusters[0].x, 0.0), "{:?}", l.lines);
}

#[test]
fn justified_letters_fill_the_box_between_the_hanging_marks() {
    let mut e = TextEngine::new();
    let text = "\u{201C}nn nn nn. nnnnnnnn";
    let natural = lay(&mut e, "nn nn nn", SIDE, TextAlign::Left, false).lines[0].x1;
    let room = natural + 20.0;
    for (align, scale) in [(TextAlign::JustifyLeft, 1.0), (TextAlign::JustifyAll, 1.0), (TextAlign::JustifyLeft, 0.8)] {
        let mut t = layer(text, room, align, true);
        if align == TextAlign::JustifyAll {
            // The last line is filled too.
            t.text = "\u{201C}nn nn nn.".into();
            t.paragraphs[0].len = t.text.len();
        }
        let style = CharStyle { font_family: "Inter".into(), size_pt: 40.0, horizontal_scale: scale, ..Default::default() };
        t.runs = vec![TextRun { len: t.text.len(), style }];
        let l = e.layout(&t, 72.0);
        let first: Vec<_> = l.clusters.iter().filter(|c| c.line == 0 && !t.text[c.range.clone()].trim().is_empty()).collect();
        let (open, stop) = (first[0], first[first.len() - 1]);
        assert_eq!(&t.text[stop.range.clone()], ".", "{align:?} {scale}: {:?}", l.lines);
        assert!(near(end(open), 0.0) && near(stop.x, room), "{align:?} {scale}: {} to {}, box {room}", end(open), stop.x);
    }
}

#[test]
fn letters_are_aligned_without_their_marks_in_every_alignment_and_direction() {
    let mut e = TextEngine::new();
    let (mid, hebrew) = (SIDE / 2.0, "\u{5E9}\u{5DC}\u{5D5}\u{5DD}.");
    // Where the letters' left end, middle or right end stands: 0, 0.5 or 1 of the way through them.
    for (text, align, direction, part, at) in [
        ("nn.", TextAlign::Center, TextDirection::Ltr, 0.5, mid),
        ("nn.", TextAlign::JustifyCenter, TextDirection::Ltr, 0.5, mid),
        ("nn.", TextAlign::JustifyRight, TextDirection::Ltr, 1.0, SIDE),
        (hebrew, TextAlign::Left, TextDirection::Rtl, 1.0, SIDE),
        (hebrew, TextAlign::Center, TextDirection::Rtl, 0.5, mid),
    ] {
        let mut t = layer(text, SIDE, align, true);
        t.paragraphs[0].style.direction = direction;
        let l = e.layout(&t, 72.0);
        let letters = || l.clusters.iter().filter(|c| &text[c.range.clone()] != ".");
        let (x0, x1) = letters().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.x), b.max(end(c))));
        assert!(near(x0 + (x1 - x0) * part, at), "{text:?} {align:?}: {x0} to {x1}");
    }
    // A mark alone on its line hangs off the edge that line is set against.
    for (text, align, direction, right) in [
        (".\u{3}nn", TextAlign::JustifyRight, TextDirection::Ltr, false),
        (".\u{3}nn", TextAlign::JustifyCenter, TextDirection::Ltr, false),
        (".", TextAlign::JustifyRight, TextDirection::Ltr, true),
        (".", TextAlign::JustifyLeft, TextDirection::Rtl, true),
    ] {
        let mut t = layer(text, SIDE, align, true);
        t.paragraphs[0].style.direction = direction;
        let l = e.layout(&t, 72.0);
        let c = &l.clusters[0];
        assert!(if right { near(c.x, SIDE) } else { near(end(c), 0.0) }, "{text:?} {align:?}: {} to {}", c.x, end(c));
    }
}

#[test]
fn right_aligned_right_to_left_letters_start_at_the_left_edge_without_their_mark() {
    let mut e = TextEngine::new();
    for inset in [0.0, 40.0] {
        // In logical order the first mark is on the visual right. The final one hangs left.
        for (text, on_left) in [(".\u{5E9}\u{5DC}", false), ("\u{5E9}\u{5DC}.", true)] {
            let mut t = layer(text, SIDE, TextAlign::Right, true);
            t.paragraphs[0].style.direction = TextDirection::Rtl;
            t.paragraphs[0].style.end_indent_pt = inset;
            let l = e.layout(&t, 72.0);
            let letters = l.clusters.iter().filter(|c| &text[c.range.clone()] != ".");
            let (x0, x1) = letters.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.x), b.max(end(c))));
            assert!(near(x0, inset), "{text:?} end indent {inset}: {x0} to {x1}");
            let mark = l.clusters.iter().find(|c| &text[c.range.clone()] == ".").expect("the hanging mark");
            assert!(if on_left { near(end(mark), x0) } else { near(mark.x, x1) }, "{text:?}: {} to {}", mark.x, end(mark));
        }
        // With no letters the paragraph's effective alignment determines the hanging edge.
        let mut t = layer(".", SIDE, TextAlign::Right, true);
        t.paragraphs[0].style.direction = TextDirection::Rtl;
        t.paragraphs[0].style.end_indent_pt = inset;
        let l = e.layout(&t, 72.0);
        assert!(near(end(&l.clusters[0]), inset));
    }
}

#[test]
fn a_mark_that_does_not_reach_the_edge_gets_no_room() {
    let mut e = TextEngine::new();
    // The comma belongs to the Hebrew words, so it stands left of them, inside the line.
    let text = "nn \u{5E9}\u{5DC}\u{5D5}\u{5DD}, \u{5E2}\u{5D5}\u{5DC}\u{5DD}";
    let mut t = layer(text, SIDE, TextAlign::Left, true);
    t.paragraphs[0].style.direction = TextDirection::Ltr;
    let l = e.layout(&t, 72.0);
    let width = |part: &str| l.clusters.iter().filter(|c| c.range.end <= part.len()).map(|c| c.advance).sum::<f32>();
    let (with, without) = (width(&text[..text.find(',').unwrap() + 1]), width(&text[..text.find(',').unwrap()]));
    let room = (with + without) / 2.0;
    t.shape = TextShape::Box { x: 0.0, y: 0.0, width: room, height: SIDE };
    let l = e.layout(&t, 72.0);
    let widest = l.clusters.iter().filter(|c| !text[c.range.clone()].trim().is_empty()).map(end).fold(0.0, f32::max);
    assert!(widest <= room + 0.05, "{widest} in {room}: {:?}", l.lines);
}

#[test]
fn spacing_around_a_hanging_mark_keeps_its_letter_on_the_edge() {
    let mut e = TextEngine::new();
    let text = "\u{201C}nn";
    // Manual kerning, and whole-pixel spacing (fractional widths off).
    for (kerning, fractional) in [(-80.0, true), (0.0, false)] {
        let mut t = layer(text, SIDE, TextAlign::Left, true);
        t.size_pt = 37.3;
        t.fractional_widths = fractional;
        let style = CharStyle { font_family: "Inter".into(), size_pt: 37.3, kern: kerning, ..Default::default() };
        t.runs = vec![TextRun { len: text.len(), style }];
        let l = e.layout(&t, 72.0);
        assert!(l.clusters[0].x < -1.0 && near(l.clusters[1].x, 0.0), "{kerning} {fractional}: {:?}", l.clusters);
    }
    // A character without width before the mark doesn't keep it in.
    let l = lay(&mut e, "\u{200B}\u{201C}nn", SIDE, TextAlign::Left, true);
    assert!(near(l.clusters.iter().find(|c| c.range.start == 6).unwrap().x, 0.0), "{:?}", l.clusters);
    // Nor does one that tracking gives an advance, behind the mark or in its cluster.
    for text in ["nn.\u{2069}", "nn.\u{200D}", "nn.\u{34F}", "nn.\u{E0100}", "nn.\u{E007F}"] {
        let mut t = layer(text, SIDE, TextAlign::Left, true);
        let style = CharStyle { font_family: "Inter".into(), size_pt: 40.0, tracking: 50.0, ..Default::default() };
        t.runs = vec![TextRun { len: text.len(), style }];
        let natural = e.layout(&t, 72.0).lines[0].x1;
        t.paragraphs[0].style.align = TextAlign::Right;
        assert!(e.layout(&t, 72.0).lines[0].x0 > SIDE - natural + 1.0, "{text:?}");
    }
    // One word filling the last line: its letters reach both edges.
    let l = lay(&mut e, "\u{201C}nnn. ", SIDE, TextAlign::JustifyAll, true);
    let c = &l.clusters;
    assert!(near(end(&c[0]), 0.0) && near(c[1].x, 0.0) && near(end(&c[3]), SIDE) && near(c[4].x, SIDE), "{c:?}");
    // Behind a tab, only the text after it spreads, up to the mark that hangs.
    let l = lay(&mut e, "nn\tnnn.", SIDE, TextAlign::JustifyAll, true);
    let c = &l.clusters;
    let natural = lay(&mut e, "nn", SIDE, TextAlign::Left, false).lines[0].x1;
    assert!(near(end(&c[1]), natural) && near(end(&c[5]), SIDE) && near(c[6].x, SIDE), "{c:?}");
    // With only the mark behind the tab, the text before it stays where it is.
    let l = lay(&mut e, "nn\t.", SIDE, TextAlign::JustifyAll, true);
    assert!(near(end(&l.clusters[1]), natural), "{:?}", l.clusters);
    let mut hebrew = |text: &str, hanging: bool| {
        let mut t = layer(text, SIDE, TextAlign::JustifyAll, hanging);
        t.paragraphs[0].style.direction = TextDirection::Rtl;
        let l = e.layout(&t, 72.0);
        let letters = l.clusters.iter().filter(|c| text[c.range.clone()].starts_with(char::is_alphabetic));
        letters.fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), c| (a.min(c.x), b.max(end(c))))
    };
    let (x0, x1) = hebrew("\u{5E9}\u{5DC}\t.", true);
    assert!(near(x1, SIDE) && x0 > SIDE / 2.0, "{x0} to {x1}");
    // Text behind a tab that starts the line still spreads to the other edge.
    for hanging in [false, true] {
        let (x0, _) = hebrew("\t\u{5E9}\u{5DC} \u{5D5}\u{5DD}", hanging);
        assert!(near(x0, 0.0), "{x0} hanging {hanging}");
    }
}

#[test]
fn a_hyphen_from_hyphenation_stays_in_the_box() {
    if craft::proof::hyphen::hyphen_points_in("hyphenation", &Default::default(), craft::proof::ProofLang::En).is_empty() {
        eprintln!("skipped: built without craft-i18n's hyphenation data (set CRAFT_I18N_DIR)");
        return;
    }
    let mut e = TextEngine::new();
    let text = "\u{201C}hyphenation nn";
    let whole = lay(&mut e, "hyphenation", SIDE, TextAlign::Left, false).lines[0].x1;
    let hyphen = lay(&mut e, "-", SIDE, TextAlign::Left, false).glyphs[0].id;
    let quote = lay(&mut e, "\u{201C}", SIDE, TextAlign::Left, false).lines[0].x1;
    let set = |e: &mut TextEngine, room: f32, hanging: bool| {
        let mut t = layer(text, room, TextAlign::Left, hanging);
        t.paragraphs[0].style.hyphenate = true;
        e.layout(&t, 72.0)
    };
    // The narrowest box that takes `hyphen-`, with the quote inside; without it, the same break fits.
    let first = |l: &TextLayout| l.lines[0].range.end;
    let fits = (1..whole as u32).map(|w| w as f32).find(|&w| first(&set(&mut e, w, false)) == "\u{201C}hyphen".len()).expect("a break after hyphen");
    let l = set(&mut e, fits - quote + 1.0, true);
    assert_eq!(first(&l), "\u{201C}hyphen".len(), "{:?}", l.lines);
    let mark = l.glyphs.iter().find(|g| g.id == hyphen).expect("a hyphen");
    assert!(mark.x > 0.0 && mark.x < fits - quote + 1.0 && l.lines[0].x1 <= fits - quote + 1.05, "{:?}", l.lines);
}

/// The space the hyphenation zone is compared with is up to the box's edge: a mark that hangs off
/// either end of the line takes none of it.
#[test]
fn the_hyphenation_zone_does_not_count_a_hanging_mark() {
    if !crate::hyphen_tests::has_hyphenation_data() {
        return;
    }
    let mut e = TextEngine::new();
    let quote = lay(&mut e, "\u{201C}", SIDE, TextAlign::Left, false).clusters[0].advance;
    // The smallest zone that keeps the second word whole, on the next line.
    let mut zone = |text: &str, hanging| {
        let kept = |zone: &u32| {
            let mut t = layer(text, 400.0, TextAlign::Left, hanging);
            t.paragraphs[0].style.hyphenate = true;
            t.paragraphs[0].style.hyphenation_zone = *zone as f32;
            lines(text, &e.layout(&t, 72.0))[0].trim_end_matches(',').ends_with("Extraordinary")
        };
        (0..400).find(kept).expect("a zone that keeps the word whole")
    };
    let plain = zone("Extraordinary international", false);
    let (inside, hanging) = (zone("\u{201C}Extraordinary international", false), zone("\u{201C}Extraordinary international", true));
    assert!(plain > 0, "the word hyphenates without a zone");
    assert!(quote > 6.0 && hanging.abs_diff(plain) <= 3 && inside + 3 < plain, "{quote}: {plain}, {inside} inside, {hanging} hanging");
    // The comma the line would end with when the word stays whole.
    let (inside, hanging) = (zone("Extraordinary, international", false), zone("Extraordinary, international", true));
    assert!(hanging.abs_diff(plain) <= 3 && inside + 3 < plain, "comma: {plain}, {inside} inside, {hanging} hanging");
}

#[test]
fn a_psd_keeps_the_setting() {
    let text = "One.\rTwo.";
    let mut t = layer(text, SIDE, TextAlign::Left, true);
    t.paragraphs[0].len = 5;
    t.paragraphs.push(ParagraphRun { len: 4, style: ParagraphStyle::default() });
    let block = crate::psd::build_tysh(&t, 72.0, None).unwrap();
    // The key the reference application writes.
    assert!(block.windows(13).any(|w| w == b"/Hanging true"));
    let back = crate::psd::text_layer_from_tysh(&block, 72.0).unwrap();
    assert_eq!(back.paragraphs.iter().map(|p| p.style.hanging_punctuation).collect::<Vec<_>>(), [true, false]);
}
