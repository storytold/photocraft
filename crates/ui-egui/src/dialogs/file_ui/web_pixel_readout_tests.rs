//! #26513: Save for Web's readout of the pixel under the pointer reads the pixels each encoded pane is handed to the
//! dialog with: the optimised preview's colours (with the colour table edits), and for GIF and PNG-8 each pixel's
//! colour table entry.

use craft::ui::patterns::form_dialogs::{HostedSaveForWeb, WebPixel, WebView};

use super::super::tests::{app, set_option};
use super::*;

/// The olive of the document the reference application was measured with.
const OLIVE: [u8; 3] = [100, 95, 15];

/// The Optimized pane of a document filled with olive, encoded as `format` with the table's `shifted` colours, as the
/// dialog's taker encodes it.
fn optimized_pane(format: WebFormat, shifted: &[([u8; 3], [u8; 3])]) -> WebVariant {
    let mut app = app();
    app.run("edit.fill", json!({"color": "#645f0f"})).unwrap();
    let id = open_web(&mut app).expect("an open document");
    set_option(&mut app, id, "format", json!(format));
    set_option(&mut app, id, "view", json!(WebView::Optimized));
    // Render the host only. The normal result taker drains wanted_variants before we can inspect it.
    let ctx = app.ctx().clone();
    ctx.run_ui(Default::default(), |ui| crate::dialogs::history_copy::run_host(&mut app, ui)).textures_delta.clear();
    let wanted = app.framework.dialogs.get_mut_by_id::<HostedSaveForWeb>(id).expect("Save for Web is open").wanted_variants();
    let pane = wanted.into_iter().filter(|w| w.index == 0).max_by_key(|w| w.request.revision).expect("the Optimized pane is wanted");
    assert_eq!(pane.request.options.format, format);
    let source = app.session.active().expect("an open document").doc.id;
    encode(&ctx, &app, source, &pane, None, shifted)
}

/// The pixel the readout shows at the top left of `variant`.
fn top_left(variant: &WebVariant) -> WebPixel {
    variant.pixels.as_ref().expect("the pane carries its pixels").at(0, 0).expect("a pixel at the top left")
}

fn near(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
}

/// GIF and PNG-8: the pixel is the optimised colour, its entry names that colour in the table the encode chose, and a
/// colour table edit recolours the pixel while its entry stays.
#[test]
fn indexed_panes_read_out_the_optimised_colour_and_its_table_entry() {
    for format in [WebFormat::Gif, WebFormat::Png8] {
        let variant = optimized_pane(format, &[]);
        let pixel = top_left(&variant);
        let [r, g, b, alpha] = pixel.rgba;
        assert!(near([r, g, b], OLIVE, 8), "{format:?}: the olive document reads olive, got {:?}", pixel.rgba);
        assert_eq!(alpha, 255, "{format:?}: an opaque document reads opaque");
        let entry = usize::from(pixel.index.unwrap_or_else(|| panic!("{format:?}: an indexed format reads out a table entry")));
        let palette = variant.palette.clone().expect("an indexed pane carries its palette");
        assert_eq!(palette.get(entry), Some(&[r, g, b]), "{format:?}: the entry names the pixel's colour in the table");

        let edited = top_left(&optimized_pane(format, &[([r, g, b], [0, 255, 0])]));
        assert_eq!(edited.rgba, [0, 255, 0, 255], "{format:?}: the readout shows the edited colour the preview shows");
        assert_eq!(edited.index, pixel.index, "{format:?}: an edit keeps the pixel's entry");
    }
}

/// JPEG, PNG-24 and WBMP have no colour table: the pixel reads out with no entry.
#[test]
fn panes_without_a_colour_table_read_out_no_entry() {
    for format in [WebFormat::Jpeg, WebFormat::Png24, WebFormat::Wbmp] {
        let pixel = top_left(&optimized_pane(format, &[]));
        assert_eq!(pixel.index, None, "{format:?} has no colour table");
        assert_eq!(pixel.rgba[3], 255, "{format:?}: an opaque document reads opaque");
        if format != WebFormat::Wbmp {
            let [r, g, b, _] = pixel.rgba;
            assert!(near([r, g, b], OLIVE, 8), "{format:?}: the olive document reads olive, got {:?}", pixel.rgba);
        }
    }
}
