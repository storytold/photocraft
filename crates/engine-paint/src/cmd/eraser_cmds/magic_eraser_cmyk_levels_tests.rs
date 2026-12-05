//! #18066: in CMYK 8-bit documents, `paint.magicEraser` compares naive RGB triples built directly
//! from the stored ink levels (`R = ⌊(255 − C)·(255 − K)/255 + 0.5⌋`, G with M, B with Y) with the
//! RGB Spread distance, rather than profiling CMYK to sRGB. RGB, Grayscale, Lab and CMYK 16-bit
//! documents keep today's behaviour.

use photocraft_color::{Color, ColorMode, SampleType};
use photocraft_doc::{Document, Size};
use serde_json::json;

use crate::Session;

fn cmyk_doc(depth: SampleType, patches: &[[u8; 4]]) -> Session {
    let mut s = crate::session();
    let w = patches.len() as u32;
    let mut doc = Document::with_background("cmyk", Size::new(w, 1), ColorMode::Cmyk, depth, Color::WHITE);
    {
        let surf = doc.layers[0].surface_mut().unwrap();
        let has_alpha = surf.format().alpha;
        for (x, &[c, m, y, k]) in patches.iter().enumerate() {
            let mut px = vec![f32::from(c) / 255.0, f32::from(m) / 255.0, f32::from(y) / 255.0, f32::from(k) / 255.0];
            if has_alpha {
                px.push(1.0);
            }
            surf.write_pixel(x as i32, 0, &px);
        }
    }
    s.add_document(doc, None);
    s
}

fn erased_flags(s: &Session, n: usize) -> Vec<bool> {
    let st = s.active().unwrap();
    let surf = st.doc.layers[0].surface().unwrap();
    (0..n).map(|x| surf.rgba(x as i32, 0)[3] < 0.5).collect()
}

fn naive_rgb([c, m, y, k]: [u8; 4]) -> [i32; 3] {
    let inv_k = 255 - i32::from(k);
    let ch = |ink: u8| ((255 - i32::from(ink)) * inv_k * 2 + 255) / 510;
    [ch(c), ch(m), ch(y)]
}

fn naive_spread_matches(patch: [u8; 4], seed: [u8; 4], tol: i32) -> bool {
    let p = naive_rgb(patch);
    let s = naive_rgb(seed);
    let d = [p[0] - s[0], p[1] - s[1], p[2] - s[2]];
    let spread = d.iter().fold(0, |a, &v| a.max(v)) - d.iter().fold(0, |a, &v| a.min(v));
    spread <= tol
}

#[test]
fn cmyk8_measured_boundaries_around_seed_100_80_60_40() {
    let seed = [100, 80, 60, 40];

    // At T 10: M + 14 is kept; C+6, M-6 is erased; C+8, M-8 is kept.
    let patches_t10 = [
        seed,
        [100, 94, 60, 40], // M + 14 -> kept
        [106, 74, 60, 40], // C+6, M-6 -> erased
        [108, 72, 60, 40], // C+8, M-8 -> kept
    ];
    let mut s = cmyk_doc(SampleType::U8, &patches_t10);
    s.execute("paint.magicEraser", json!({"x": 0, "y": 0, "tolerance": 10, "contiguous": false, "antiAlias": false})).unwrap();
    assert_eq!(erased_flags(&s, patches_t10.len()), vec![true, false, true, false], "T 10 boundaries");

    // Repeated click on an identical document gives the exact same result.
    let mut s2 = cmyk_doc(SampleType::U8, &patches_t10);
    s2.execute("paint.magicEraser", json!({"x": 0, "y": 0, "tolerance": 10, "contiguous": false, "antiAlias": false})).unwrap();
    assert_eq!(erased_flags(&s2, patches_t10.len()), erased_flags(&s, patches_t10.len()), "deterministic");

    // At T 50: one ink (C, M, or Y) erases d=58 and keeps d=62.
    let patches_t50 = [
        seed,
        [158, 80, 60, 40],  // C + 58 -> erased
        [162, 80, 60, 40],  // C + 62 -> kept
        [42, 80, 60, 40],   // C - 58 -> erased
        [38, 80, 60, 40],   // C - 62 -> kept
        [100, 138, 60, 40], // M + 58 -> erased
        [100, 142, 60, 40], // M + 62 -> kept
        [100, 22, 60, 40],  // M - 58 -> erased
        [100, 18, 60, 40],  // M - 62 -> kept
        [100, 80, 118, 40], // Y + 58 -> erased
        [100, 80, 122, 40], // Y + 62 -> kept
        [100, 80, 2, 40],   // Y - 58 -> erased
    ];
    let mut s = cmyk_doc(SampleType::U8, &patches_t50);
    s.execute("paint.magicEraser", json!({"x": 0, "y": 0, "tolerance": 50, "contiguous": false, "antiAlias": false})).unwrap();
    assert_eq!(
        erased_flags(&s, patches_t50.len()),
        vec![true, true, false, true, false, true, false, true, false, true, false, true],
        "T 50 single-ink boundaries"
    );
}

#[test]
fn cmyk8_random_inks_around_60_150_30_90_match_naive_triple_rule_at_t12_and_t33() {
    let seed = [60u8, 150, 30, 90];
    let mut patches = vec![seed];
    // Deterministic LCG producing 240 patches within ±40 of (60, 150, 30, 90).
    let mut state = 0x0005_EED1_8066_u64;
    let mut next_delta = |lo: i32, hi: i32| -> i32 {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let span = (hi - lo + 1) as u64;
        lo + ((state >> 32) % span) as i32
    };
    for _ in 0..240 {
        let p = [
            (i32::from(seed[0]) + next_delta(-40, 40)).clamp(0, 255) as u8,
            (i32::from(seed[1]) + next_delta(-40, 40)).clamp(0, 255) as u8,
            (i32::from(seed[2]) + next_delta(-40, 40)).clamp(0, 255) as u8,
            (i32::from(seed[3]) + next_delta(-40, 40)).clamp(0, 255) as u8,
        ];
        patches.push(p);
    }

    for tol in [12, 33] {
        let mut s = cmyk_doc(SampleType::U8, &patches);
        s.execute("paint.magicEraser", json!({"x": 0, "y": 0, "tolerance": tol, "contiguous": false, "antiAlias": false})).unwrap();
        let got = erased_flags(&s, patches.len());
        let want: Vec<bool> = patches.iter().map(|&p| naive_spread_matches(p, seed, tol)).collect();
        assert_eq!(got, want, "T {tol}: erased set matches naive RGB triple + Spread rule with 0 misses");
    }
}

#[test]
fn rgb_grayscale_lab_and_cmyk16_keep_todays_behaviour() {
    // CMYK 16-bit is not measured and keeps today's rgba8 + LargestChannel path.
    let seed = [100, 80, 60, 40];
    let patches = [seed, [108, 72, 60, 40]]; // C+8, M-8: kept by CMYK 8-bit Spread at T 10, but max RGB diff differs
    let mut s16 = cmyk_doc(SampleType::U16, &patches);
    s16.execute("paint.magicEraser", json!({"x": 0, "y": 0, "tolerance": 10, "contiguous": false, "antiAlias": false})).unwrap();
    assert!(erased_flags(&s16, 2)[0], "CMYK 16-bit still erases seed");

    // RGB, Grayscale and Lab keep erasing normally.
    for mode in [ColorMode::Rgb, ColorMode::Grayscale, ColorMode::Lab] {
        let mut s = crate::session();
        s.add_document(Document::with_background("m", Size::new(16, 16), mode, SampleType::U8, Color::rgb(0.5, 0.5, 0.5)), None);
        s.execute("paint.magicEraser", json!({"x": 8, "y": 8, "tolerance": 10, "contiguous": false, "antiAlias": false})).unwrap();
        let st = s.active().unwrap();
        assert!(st.doc.layers[0].surface().unwrap().rgba(8, 8)[3] < 0.01, "{mode:?} erased");
    }
}
