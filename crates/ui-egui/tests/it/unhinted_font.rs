//! Text in a font without hinting instructions (#27584).

use std::sync::{Arc, mpsc};
use std::time::Duration;

/// One table: the tag and its bytes, padded to four.
fn table(tag: &[u8; 4], fields: &[&[u8]]) -> ([u8; 4], Vec<u8>) {
    let mut data = fields.concat();
    data.resize(data.len().next_multiple_of(4), 0);
    (*tag, data)
}

fn words(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| (*v as u16).to_be_bytes()).collect()
}

/// A TrueType face of 1,000 units per em with no hinting instructions, so egui draws it through the automatic hinter. Its
/// one letter, the Hebrew bet, is a bar 20 units wide and 700 tall, as the stems of thin Hebrew letters are.
fn unhinted_hebrew_face() -> Vec<u8> {
    const VERSION: &[u8] = &[0, 1, 0, 0];
    let glyph = [words(&[1, 0, 0, 20, 700, 3, 0]), vec![1; 4], words(&[0, 0, 20, 0, 0, 700, 0, -700])].concat();
    let glyph_end = (glyph.len().next_multiple_of(4) as u32).to_be_bytes();
    let tables = [
        table(b"cmap", &[&words(&[0, 1, 3, 1, 0, 12]), &words(&[4, 32, 0, 4, 4, 1, 0, 0x5d1, 0xffff, 0, 0x5d1, 0xffff, 1 - 0x5d1, 1, 0, 0])]),
        table(b"glyf", &[&glyph]),
        table(b"head", &[VERSION, &[0; 8], &[0x5f, 0x0f, 0x3c, 0xf5], &words(&[0, 1000]), &[0; 16], &words(&[0, 0, 20, 700, 0, 8, 2, 1, 0])]),
        table(b"hhea", &[VERSION, &words(&[800, -200, 0, 500, 0, 0, 20, 1, 0, 0, 0, 0, 0, 0, 0, 2])]),
        table(b"hmtx", &[&words(&[500, 0, 300, 0])]),
        table(b"loca", &[&[0; 8], &glyph_end]),
        table(b"maxp", &[VERSION, &words(&[2, 4, 1, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0])]),
    ];
    let mut font = [VERSION, &words(&[tables.len() as i32, 64, 2, 48])].concat();
    let mut offset = font.len() + 16 * tables.len();
    for (tag, data) in &tables {
        font.extend(tag);
        font.extend([0; 4]);
        font.extend((offset as u32).to_be_bytes());
        font.extend((data.len() as u32).to_be_bytes());
        offset += data.len();
    }
    for (_, data) in tables {
        font.extend(data);
    }
    font
}

/// Drawing the first Hebrew letter in such a face never returned, so the whole window froze: the automatic hinter walked
/// round the letter's outline for ever. skrifa 0.44 has to come from craft-libs, which carries the fix.
#[test]
fn a_tall_hebrew_letter_in_a_face_without_hinting_instructions_is_laid_out() {
    let (done, finished) = mpsc::channel();
    // A hinter that loops never returns, so it runs on a thread this test can leave behind.
    std::thread::spawn(move || {
        let mut fonts = egui::FontDefinitions::empty();
        fonts.font_data.insert("hebrew".into(), Arc::new(egui::FontData::from_owned(unhinted_hebrew_face())));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.insert(family, vec!["hebrew".into()]);
        }
        let ctx = egui::Context::default();
        ctx.set_fonts(fonts);
        let mut width = 0.0;
        let mut output = ctx.run_ui(Default::default(), |ui| {
            width = ui.painter().layout_no_wrap("\u{5d1}".into(), egui::FontId::proportional(13.0), egui::Color32::WHITE).size().x;
        });
        output.textures_delta.clear();
        let _ = done.send(width);
    });
    let width = finished.recv_timeout(Duration::from_secs(60)).expect("the letter is laid out");
    assert!((3.0..5.0).contains(&width), "300 of 1,000 units at 13 points: {width}");
}
